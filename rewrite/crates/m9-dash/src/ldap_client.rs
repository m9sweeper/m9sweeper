//! Pure safe-Rust (`unsafe_code = "forbid"`) RFC 4511 / RFC 4515 LDAPv3 client over `tokio` + `tokio-rustls`.
//!
//! Replaces `ldap3` and its 26 transitive crates (`asn1-rs`, `der-parser`, `x509-parser`,
//! `oid-registry`, `lber`, `futures`, `rustls-native-certs`, etc.) with a compact, auditable
//! ASN.1 BER implementation covering everything m9sweeper needs:
//! - Plain `ldap://` and TLS `ldaps://` connections with explicit timeouts
//! - RFC 4511 `SimpleBind` (`[0]`), `SearchRequest` (`[3]`, wholeSubtree), `SearchResultEntry` (`[4]`),
//!   `SearchResultReference` (`[19]` skipped gracefully for Active Directory), `SearchResultDone` (`[5]`),
//!   and `UnbindRequest` (`[2]`)
//! - Full RFC 4515 search filter parser (`&`, `|`, `!`, `=`, `=*`, substrings `*`, `>=`, `<=`, `~=`, `\XX` hex escapes)
//!   plus [`ldap_escape`] to neutralize LDAP filter injection

use std::{collections::HashMap, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream, rustls::pki_types::ServerName};

use crate::tls;

const MAX_LDAP_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILTER_DEPTH: usize = 32;

// ASN.1 Universal tags
const TAG_BOOLEAN: u8 = 0x01;
const TAG_INTEGER: u8 = 0x02;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_ENUMERATED: u8 = 0x0A;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_SET: u8 = 0x31;

// RFC 4511 Application tags
const APP_BIND_REQUEST: u8 = 0x60;
const APP_BIND_RESPONSE: u8 = 0x61;
const APP_UNBIND_REQUEST: u8 = 0x42;
const APP_SEARCH_REQUEST: u8 = 0x63;
const APP_SEARCH_RESULT_ENTRY: u8 = 0x64;
const APP_SEARCH_RESULT_DONE: u8 = 0x65;
const APP_SEARCH_RESULT_REF: u8 = 0x73;

// Context-specific tags
const CTX_SIMPLE_AUTH: u8 = 0x80;
const CTX_FILTER_AND: u8 = 0xA0;
const CTX_FILTER_OR: u8 = 0xA1;
const CTX_FILTER_NOT: u8 = 0xA2;
const CTX_FILTER_EQ: u8 = 0xA3;
const CTX_FILTER_SUBSTR: u8 = 0xA4;
const CTX_FILTER_GE: u8 = 0xA5;
const CTX_FILTER_LE: u8 = 0xA6;
const CTX_FILTER_PRESENT: u8 = 0x87;
const CTX_FILTER_APPROX: u8 = 0xA8;

/// A single LDAP directory entry returned by [`LdapClient::search_subtree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdapEntry {
    pub dn: String,
    pub attrs: HashMap<String, Vec<String>>,
}

impl LdapEntry {
    /// Case-insensitive LDAP attribute lookup (per RFC 4512 attribute names are case-insensitive).
    pub fn get_attr(&self, name: &str) -> Option<&[String]> {
        if let Some(v) = self.attrs.get(name) {
            return Some(v.as_slice());
        }
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_slice())
    }

    /// Returns the first value of attribute `name` (case-insensitive).
    pub fn first_attr(&self, name: &str) -> Option<&str> {
        self.get_attr(name)
            .and_then(|vals| vals.first())
            .map(String::as_str)
    }
}

/// Escapes an untrusted string for safe interpolation into an RFC 4515 LDAP search filter.
pub fn ldap_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\5c"),
            '*' => out.push_str("\\2a"),
            '(' => out.push_str("\\28"),
            ')' => out.push_str("\\29"),
            '\0' => out.push_str("\\00"),
            c => out.push(c),
        }
    }
    out
}

/// Parsed LDAP endpoint `(use_tls, host, port)`.
pub fn parse_ldap_url(url: &str) -> Result<(bool, String, u16), String> {
    let trimmed = url.trim().trim_end_matches('/');
    let (use_tls, rest, default_port) = if let Some(r) = trimmed.strip_prefix("ldaps://") {
        (true, r, 636u16)
    } else if let Some(r) = trimmed.strip_prefix("ldap://") {
        (false, r, 389u16)
    } else {
        return Err(format!(
            "LDAP URL must start with ldap:// or ldaps:// (got {url:?})"
        ));
    };

    // Strip any path/DN suffix after host[:port]
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err(format!("LDAP URL missing host: {url:?}"));
    }

    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, tail)) = bracketed.split_once(']') else {
            return Err(format!("unclosed IPv6 host in LDAP URL: {url:?}"));
        };
        let port = if let Some(p_str) = tail.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| format!("invalid LDAP port in {url:?}"))?
        } else if tail.is_empty() {
            default_port
        } else {
            return Err(format!("invalid LDAP authority in {url:?}"));
        };
        return Ok((use_tls, host.to_string(), port));
    }

    if let Some((host, p_str)) = authority.rsplit_once(':') {
        let port = p_str
            .parse::<u16>()
            .map_err(|_| format!("invalid LDAP port in {url:?}"))?;
        if host.is_empty() {
            return Err(format!("LDAP URL missing host: {url:?}"));
        }
        Ok((use_tls, host.to_string(), port))
    } else {
        Ok((use_tls, authority.to_string(), default_port))
    }
}

enum LdapStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl LdapStream {
    async fn write_all(&mut self, data: &[u8], io_timeout: Duration) -> Result<(), String> {
        let res = match self {
            Self::Plain(s) => timeout(io_timeout, s.write_all(data)).await,
            Self::Tls(s) => timeout(io_timeout, s.write_all(data)).await,
        };
        res.map_err(|_| "LDAP write timed out".to_string())?
            .map_err(|e| format!("LDAP write error: {e}"))
    }

    async fn read_exact(&mut self, buf: &mut [u8], io_timeout: Duration) -> Result<(), String> {
        let res = match self {
            Self::Plain(s) => timeout(io_timeout, s.read_exact(buf)).await,
            Self::Tls(s) => timeout(io_timeout, s.read_exact(buf)).await,
        };
        res.map_err(|_| "LDAP read timed out".to_string())?
            .map_err(|e| format!("LDAP read error: {e}"))?;
        Ok(())
    }
}

/// Async pure-Rust LDAPv3 client supporting `SimpleBind`, `Search` (subtree), and `Unbind`.
pub struct LdapClient {
    stream: LdapStream,
    next_msg_id: i32,
    io_timeout: Duration,
}

impl LdapClient {
    /// Connects to an `ldap://` or `ldaps://` endpoint with the specified timeout.
    pub async fn connect(url: &str, io_timeout: Duration) -> Result<Self, String> {
        let (use_tls, host, port) = parse_ldap_url(url)?;
        let tcp = timeout(io_timeout, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| format!("LDAP connect to {host}:{port} timed out"))?
            .map_err(|e| format!("LDAP connect to {host}:{port} failed: {e}"))?;

        let stream = if use_tls {
            let cfg = tls::build_client_config()?;
            let server_name = ServerName::try_from(host.clone())
                .map_err(|_| format!("invalid TLS server name for LDAP host {host:?}"))?;
            let connector = TlsConnector::from(cfg);
            let tls_stream = timeout(io_timeout, connector.connect(server_name, tcp))
                .await
                .map_err(|_| "LDAPS TLS handshake timed out".to_string())?
                .map_err(|e| format!("LDAPS TLS handshake failed: {e}"))?;
            LdapStream::Tls(Box::new(tls_stream))
        } else {
            LdapStream::Plain(tcp)
        };

        Ok(Self {
            stream,
            next_msg_id: 1,
            io_timeout,
        })
    }

    fn alloc_msg_id(&mut self) -> i32 {
        let id = self.next_msg_id;
        self.next_msg_id = self.next_msg_id.wrapping_add(1).max(1);
        id
    }

    /// Performs an LDAPv3 Simple Bind (`dn` + `password`).
    pub async fn simple_bind(&mut self, dn: &str, password: &str) -> Result<(), String> {
        let msg_id = self.alloc_msg_id();
        let mut req_body = Vec::new();
        encode_integer(&mut req_body, 3); // LDAP v3
        encode_octet_string(&mut req_body, dn.as_bytes());
        encode_tlv(&mut req_body, CTX_SIMPLE_AUTH, password.as_bytes());

        let packet = encode_ldap_message(msg_id, APP_BIND_REQUEST, &req_body);
        self.stream.write_all(&packet, self.io_timeout).await?;

        let (resp_id, op_tag, op_body) = self.read_ldap_message().await?;
        if resp_id != msg_id || op_tag != APP_BIND_RESPONSE {
            return Err(format!(
                "unexpected LDAP bind response (id={resp_id}, tag=0x{op_tag:02x})"
            ));
        }
        let (code, diag) = decode_ldap_result(&op_body)?;
        if code != 0 {
            return Err(format!("LDAP bind failed (resultCode={code}): {diag}"));
        }
        Ok(())
    }

    /// Performs a `wholeSubtree` LDAPv3 search with an RFC 4515 filter and requested attribute list.
    pub async fn search_subtree(
        &mut self,
        base_dn: &str,
        filter: &str,
        attributes: &[&str],
    ) -> Result<Vec<LdapEntry>, String> {
        let msg_id = self.alloc_msg_id();
        let filter_bytes = encode_filter_str(filter)?;

        let mut req_body = Vec::new();
        encode_octet_string(&mut req_body, base_dn.as_bytes());
        encode_enumerated(&mut req_body, 2); // scope: wholeSubtree(2)
        encode_enumerated(&mut req_body, 0); // derefAliases: neverDerefAliases(0)
        encode_integer(&mut req_body, 0); // sizeLimit: 0 (no limit)
        encode_integer(&mut req_body, 10); // timeLimit: 10s
        encode_boolean(&mut req_body, false); // typesOnly: false
        req_body.extend_from_slice(&filter_bytes);

        let mut attr_list = Vec::new();
        for attr in attributes {
            encode_octet_string(&mut attr_list, attr.as_bytes());
        }
        encode_tlv(&mut req_body, TAG_SEQUENCE, &attr_list);

        let packet = encode_ldap_message(msg_id, APP_SEARCH_REQUEST, &req_body);
        self.stream.write_all(&packet, self.io_timeout).await?;

        let mut entries = Vec::new();
        loop {
            let (resp_id, op_tag, op_body) = self.read_ldap_message().await?;
            if resp_id != msg_id {
                continue;
            }
            match op_tag {
                APP_SEARCH_RESULT_ENTRY => {
                    entries.push(decode_search_result_entry(&op_body)?);
                }
                APP_SEARCH_RESULT_REF => {
                    // Active Directory search referrals — ignore cleanly
                    continue;
                }
                APP_SEARCH_RESULT_DONE => {
                    let (code, diag) = decode_ldap_result(&op_body)?;
                    if code != 0 {
                        return Err(format!("LDAP search failed (resultCode={code}): {diag}"));
                    }
                    return Ok(entries);
                }
                other => {
                    return Err(format!("unexpected LDAP search response tag 0x{other:02x}"));
                }
            }
        }
    }

    /// Sends an LDAPv3 `UnbindRequest` cleanly closing the session.
    pub async fn unbind(&mut self) {
        let msg_id = self.alloc_msg_id();
        let packet = encode_ldap_message(msg_id, APP_UNBIND_REQUEST, &[]);
        let _ = self.stream.write_all(&packet, self.io_timeout).await;
    }

    /// Reads one complete BER-framed `LDAPMessage` (`SEQUENCE { messageID, protocolOp, ... }`).
    async fn read_ldap_message(&mut self) -> Result<(i32, u8, Vec<u8>), String> {
        let mut tag = [0u8; 1];
        self.stream.read_exact(&mut tag, self.io_timeout).await?;
        if tag[0] != TAG_SEQUENCE {
            return Err(format!(
                "expected LDAPMessage SEQUENCE (0x30), got 0x{:02x}",
                tag[0]
            ));
        }

        let mut len_first = [0u8; 1];
        self.stream
            .read_exact(&mut len_first, self.io_timeout)
            .await?;
        let msg_len = if len_first[0] & 0x80 == 0 {
            len_first[0] as usize
        } else {
            let num_octets = (len_first[0] & 0x7f) as usize;
            if num_octets == 0 || num_octets > 4 {
                return Err(format!(
                    "unsupported BER length prefix 0x{:02x}",
                    len_first[0]
                ));
            }
            let mut octets = [0u8; 4];
            self.stream
                .read_exact(&mut octets[..num_octets], self.io_timeout)
                .await?;
            let mut len = 0usize;
            for &b in &octets[..num_octets] {
                len = (len << 8) | (b as usize);
            }
            len
        };

        if msg_len > MAX_LDAP_FRAME_BYTES {
            return Err(format!(
                "LDAP response frame {msg_len} exceeds safety limit"
            ));
        }

        let mut payload = vec![0u8; msg_len];
        self.stream
            .read_exact(&mut payload, self.io_timeout)
            .await?;

        let mut reader = BerReader::new(&payload);
        let (id_tag, id_bytes) = reader.read_tlv()?;
        if id_tag != TAG_INTEGER {
            return Err(format!("expected messageID INTEGER, got 0x{id_tag:02x}"));
        }
        let msg_id = decode_ber_i32(id_bytes)?;
        let (op_tag, op_bytes) = reader.read_tlv()?;
        Ok((msg_id, op_tag, op_bytes.to_vec()))
    }
}

// ============================================================================
// ASN.1 BER Encoding & Decoding Helpers (RFC 4511 §5.1)
// ============================================================================

fn encode_ldap_message(msg_id: i32, op_tag: u8, op_body: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(op_body.len() + 16);
    encode_integer(&mut inner, msg_id);
    encode_tlv(&mut inner, op_tag, op_body);
    let mut out = Vec::with_capacity(inner.len() + 6);
    encode_tlv(&mut out, TAG_SEQUENCE, &inner);
    out
}

fn encode_ber_length(out: &mut Vec<u8>, len: usize) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xFFFF {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push((len & 0xFF) as u8);
    } else if len <= 0xFF_FFFF {
        out.push(0x83);
        out.push((len >> 16) as u8);
        out.push(((len >> 8) & 0xFF) as u8);
        out.push((len & 0xFF) as u8);
    } else {
        out.push(0x84);
        out.push(((len >> 24) & 0xFF) as u8);
        out.push(((len >> 16) & 0xFF) as u8);
        out.push(((len >> 8) & 0xFF) as u8);
        out.push((len & 0xFF) as u8);
    }
}

fn encode_tlv(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    encode_ber_length(out, value.len());
    out.extend_from_slice(value);
}

fn encode_boolean(out: &mut Vec<u8>, val: bool) {
    encode_tlv(out, TAG_BOOLEAN, &[if val { 0xFF } else { 0x00 }]);
}

fn encode_int_bytes(val: i32) -> Vec<u8> {
    let raw = val.to_be_bytes();
    let mut start = 0usize;
    while start < 3 {
        let cur = raw[start];
        let next_sign = raw[start + 1] & 0x80;
        if (cur == 0x00 && next_sign == 0x00) || (cur == 0xFF && next_sign == 0x80) {
            start += 1;
        } else {
            break;
        }
    }
    raw[start..].to_vec()
}

fn encode_integer(out: &mut Vec<u8>, val: i32) {
    let bytes = encode_int_bytes(val);
    encode_tlv(out, TAG_INTEGER, &bytes);
}

fn encode_enumerated(out: &mut Vec<u8>, val: i32) {
    let bytes = encode_int_bytes(val);
    encode_tlv(out, TAG_ENUMERATED, &bytes);
}

fn encode_octet_string(out: &mut Vec<u8>, bytes: &[u8]) {
    encode_tlv(out, TAG_OCTET_STRING, bytes);
}

struct BerReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BerReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    const fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn read_byte(&mut self) -> Result<u8, String> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| "truncated BER stream".to_string())?;
        self.pos += 1;
        Ok(b)
    }

    fn read_tlv(&mut self) -> Result<(u8, &'a [u8]), String> {
        let tag = self.read_byte()?;
        let first = self.read_byte()?;
        let len = if first & 0x80 == 0 {
            first as usize
        } else {
            let n = (first & 0x7f) as usize;
            if n == 0 || n > 4 {
                return Err(format!("invalid BER length byte 0x{first:02x}"));
            }
            let mut acc = 0usize;
            for _ in 0..n {
                acc = (acc << 8) | (self.read_byte()? as usize);
            }
            acc
        };
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "BER length overflow".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "truncated BER value".to_string())?;
        self.pos = end;
        Ok((tag, slice))
    }
}

fn decode_ber_i32(bytes: &[u8]) -> Result<i32, String> {
    if bytes.is_empty() || bytes.len() > 4 {
        return Err(format!("invalid BER integer length {}", bytes.len()));
    }
    let mut val: i32 = if bytes[0] & 0x80 != 0 { -1 } else { 0 };
    for &b in bytes {
        val = (val << 8) | (b as i32);
    }
    Ok(val)
}

fn decode_ldap_result(body: &[u8]) -> Result<(i32, String), String> {
    let mut r = BerReader::new(body);
    let (code_tag, code_bytes) = r.read_tlv()?;
    if code_tag != TAG_ENUMERATED {
        return Err(format!(
            "expected resultCode ENUMERATED, got 0x{code_tag:02x}"
        ));
    }
    let result_code = decode_ber_i32(code_bytes)?;
    let (_, _matched_dn) = r.read_tlv()?;
    let (_, diag_bytes) = r.read_tlv()?;
    let diag = String::from_utf8_lossy(diag_bytes).into_owned();
    Ok((result_code, diag))
}

fn decode_search_result_entry(body: &[u8]) -> Result<LdapEntry, String> {
    let mut r = BerReader::new(body);
    let (dn_tag, dn_bytes) = r.read_tlv()?;
    if dn_tag != TAG_OCTET_STRING {
        return Err(format!(
            "expected entry DN OCTET STRING, got 0x{dn_tag:02x}"
        ));
    }
    let dn = String::from_utf8_lossy(dn_bytes).into_owned();

    let (attrs_tag, attrs_bytes) = r.read_tlv()?;
    if attrs_tag != TAG_SEQUENCE {
        return Err(format!(
            "expected PartialAttributeList SEQUENCE, got 0x{attrs_tag:02x}"
        ));
    }

    let mut attrs: HashMap<String, Vec<String>> = HashMap::new();
    let mut ar = BerReader::new(attrs_bytes);
    while !ar.is_empty() {
        let (pa_tag, pa_bytes) = ar.read_tlv()?;
        if pa_tag != TAG_SEQUENCE {
            return Err(format!(
                "expected PartialAttribute SEQUENCE, got 0x{pa_tag:02x}"
            ));
        }
        let mut pr = BerReader::new(pa_bytes);
        let (_, name_bytes) = pr.read_tlv()?;
        let attr_name = String::from_utf8_lossy(name_bytes).into_owned();
        let (vals_tag, vals_bytes) = pr.read_tlv()?;
        if vals_tag != TAG_SET {
            return Err(format!("expected AttributeValue SET, got 0x{vals_tag:02x}"));
        }
        let mut vr = BerReader::new(vals_bytes);
        let mut values = Vec::new();
        while !vr.is_empty() {
            let (_, val_bytes) = vr.read_tlv()?;
            values.push(String::from_utf8_lossy(val_bytes).into_owned());
        }
        attrs.entry(attr_name).or_default().extend(values);
    }

    Ok(LdapEntry { dn, attrs })
}

// ============================================================================
// RFC 4515 LDAP Search Filter Parser -> RFC 4511 BER Encoder
// ============================================================================

/// Parses an RFC 4515 LDAP filter string into RFC 4511 BER wire bytes.
pub fn encode_filter_str(filter: &str) -> Result<Vec<u8>, String> {
    let trimmed = filter.trim();
    let mut parser = FilterParser {
        src: trimmed.as_bytes(),
        pos: 0,
    };
    let encoded = parser.parse_filter(0)?;
    if parser.pos != parser.src.len() {
        return Err(format!(
            "unexpected trailing characters in LDAP filter: {:?}",
            &trimmed[parser.pos..]
        ));
    }
    Ok(encoded)
}

struct FilterParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> FilterParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn parse_filter(&mut self, depth: usize) -> Result<Vec<u8>, String> {
        if depth > MAX_FILTER_DEPTH {
            return Err("LDAP filter exceeded maximum nesting depth".into());
        }
        if self.peek() != Some(b'(') {
            return Err("LDAP filter must start with '('".into());
        }
        self.pos += 1;

        let encoded = match self.peek() {
            Some(b'&') => {
                self.pos += 1;
                let mut children = Vec::new();
                while self.peek() == Some(b'(') {
                    children.extend_from_slice(&self.parse_filter(depth + 1)?);
                }
                if children.is_empty() {
                    return Err("LDAP AND filter requires at least one child".into());
                }
                let mut out = Vec::new();
                encode_tlv(&mut out, CTX_FILTER_AND, &children);
                out
            }
            Some(b'|') => {
                self.pos += 1;
                let mut children = Vec::new();
                while self.peek() == Some(b'(') {
                    children.extend_from_slice(&self.parse_filter(depth + 1)?);
                }
                if children.is_empty() {
                    return Err("LDAP OR filter requires at least one child".into());
                }
                let mut out = Vec::new();
                encode_tlv(&mut out, CTX_FILTER_OR, &children);
                out
            }
            Some(b'!') => {
                self.pos += 1;
                let child = self.parse_filter(depth + 1)?;
                let mut out = Vec::new();
                encode_tlv(&mut out, CTX_FILTER_NOT, &child);
                out
            }
            Some(_) => self.parse_simple_item()?,
            None => return Err("unexpected end of LDAP filter".into()),
        };

        if self.peek() != Some(b')') {
            return Err("LDAP filter missing closing ')'".into());
        }
        self.pos += 1;
        Ok(encoded)
    }

    fn parse_simple_item(&mut self) -> Result<Vec<u8>, String> {
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos] != b')' {
            self.pos += 1;
        }
        let item = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| "LDAP filter item is not valid UTF-8".to_string())?;

        if let Some((attr, val)) = item.split_once(">=") {
            return encode_ava(CTX_FILTER_GE, attr, val);
        }
        if let Some((attr, val)) = item.split_once("<=") {
            return encode_ava(CTX_FILTER_LE, attr, val);
        }
        if let Some((attr, val)) = item.split_once("~=") {
            return encode_ava(CTX_FILTER_APPROX, attr, val);
        }
        let Some((attr, val)) = item.split_once('=') else {
            return Err(format!("invalid LDAP filter assertion: {item:?}"));
        };
        if attr.is_empty() {
            return Err("LDAP filter attribute name cannot be empty".into());
        }
        if val == "*" {
            let mut out = Vec::new();
            encode_tlv(&mut out, CTX_FILTER_PRESENT, attr.as_bytes());
            return Ok(out);
        }
        if val.contains('*') {
            return encode_substring_filter(attr, val);
        }
        encode_ava(CTX_FILTER_EQ, attr, val)
    }
}

fn encode_ava(tag: u8, attr: &str, raw_val: &str) -> Result<Vec<u8>, String> {
    if attr.is_empty() {
        return Err("LDAP filter attribute name cannot be empty".into());
    }
    let val_bytes = unescape_rfc4515(raw_val)?;
    let mut inner = Vec::new();
    encode_octet_string(&mut inner, attr.as_bytes());
    encode_octet_string(&mut inner, &val_bytes);
    let mut out = Vec::new();
    encode_tlv(&mut out, tag, &inner);
    Ok(out)
}

fn encode_substring_filter(attr: &str, raw_val: &str) -> Result<Vec<u8>, String> {
    let parts: Vec<&str> = raw_val.split('*').collect();
    let mut seq = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let decoded = unescape_rfc4515(part)?;
        let choice_tag = if idx == 0 {
            0x80 // initial [0]
        } else if idx + 1 == parts.len() {
            0x82 // final [2]
        } else {
            0x81 // any [1]
        };
        encode_tlv(&mut seq, choice_tag, &decoded);
    }
    let mut inner = Vec::new();
    encode_octet_string(&mut inner, attr.as_bytes());
    encode_tlv(&mut inner, TAG_SEQUENCE, &seq);
    let mut out = Vec::new();
    encode_tlv(&mut out, CTX_FILTER_SUBSTR, &inner);
    Ok(out)
}

/// Decodes RFC 4515 `\XX` hex escapes in a filter assertion value into raw bytes.
fn unescape_rfc4515(raw: &str) -> Result<Vec<u8>, String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let hi = bytes
                .get(i + 1)
                .ok_or_else(|| "truncated RFC 4515 escape".to_string())?;
            let lo = bytes
                .get(i + 2)
                .ok_or_else(|| "truncated RFC 4515 escape".to_string())?;
            let hex = [*hi, *lo];
            let s = std::str::from_utf8(&hex).map_err(|_| "invalid RFC 4515 escape".to_string())?;
            let val = u8::from_str_radix(s, 16)
                .map_err(|_| format!("invalid RFC 4515 hex escape \\{s}"))?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn escapes_ldap_filter_injection_payloads() {
        assert_eq!(ldap_escape("admin)(|(uid=*"), "admin\\29\\28|\\28uid=\\2a");
        assert_eq!(ldap_escape("a\\b\0c"), "a\\5cb\\00c");
        assert_eq!(
            unescape_rfc4515(&ldap_escape("admin)(|(uid=*")).unwrap(),
            b"admin)(|(uid=*"
        );
    }

    #[test]
    fn parses_ldap_and_ldaps_urls() {
        assert_eq!(
            parse_ldap_url("ldap://127.0.0.1:389").unwrap(),
            (false, "127.0.0.1".to_string(), 389)
        );
        assert_eq!(
            parse_ldap_url("ldaps://ad.corp.internal").unwrap(),
            (true, "ad.corp.internal".to_string(), 636)
        );
        assert_eq!(
            parse_ldap_url("ldap://[::1]:1389/").unwrap(),
            (false, "::1".to_string(), 1389)
        );
        assert!(parse_ldap_url("http://example.com").is_err());
    }

    #[test]
    fn ber_integer_and_length_round_trips_short_and_multibyte() {
        for v in [
            0, 1, 49, 127, 128, 255, 256, 32767, 65535, 1_000_000, -1, -128, -129,
        ] {
            let mut buf = Vec::new();
            encode_integer(&mut buf, v);
            let mut r = BerReader::new(&buf);
            let (tag, bytes) = r.read_tlv().unwrap();
            assert_eq!(tag, TAG_INTEGER);
            assert_eq!(decode_ber_i32(bytes).unwrap(), v);
        }

        for len in [0usize, 127, 128, 255, 256, 70_000] {
            let payload = vec![0xABu8; len];
            let mut buf = Vec::new();
            encode_tlv(&mut buf, TAG_OCTET_STRING, &payload);
            let mut r = BerReader::new(&buf);
            let (tag, decoded) = r.read_tlv().unwrap();
            assert_eq!(tag, TAG_OCTET_STRING);
            assert_eq!(decoded.len(), len);
        }
    }

    #[test]
    fn parses_and_encodes_rfc_4515_filters_accurately() {
        // Simple equality filter: (uid=alice)
        let eq = encode_filter_str("(uid=alice)").unwrap();
        let mut r = BerReader::new(&eq);
        let (tag, body) = r.read_tlv().unwrap();
        assert_eq!(tag, CTX_FILTER_EQ);
        let mut ar = BerReader::new(body);
        assert_eq!(ar.read_tlv().unwrap().1, b"uid");
        assert_eq!(ar.read_tlv().unwrap().1, b"alice");

        // Compound AND filter used in group lookups
        let and_f = encode_filter_str("(&(objectClass=posixGroup)(memberUid=aliceuser))").unwrap();
        let mut r2 = BerReader::new(&and_f);
        let (t2, b2) = r2.read_tlv().unwrap();
        assert_eq!(t2, CTX_FILTER_AND);
        let mut cr = BerReader::new(b2);
        assert_eq!(cr.read_tlv().unwrap().0, CTX_FILTER_EQ);
        assert_eq!(cr.read_tlv().unwrap().0, CTX_FILTER_EQ);
        assert!(cr.is_empty());

        // Presence, OR, NOT, and Substring filters
        assert_eq!(
            encode_filter_str("(objectClass=*)").unwrap()[0],
            CTX_FILTER_PRESENT
        );
        assert_eq!(
            encode_filter_str("(|(cn=a*)(mail=*@example.org))").unwrap()[0],
            CTX_FILTER_OR
        );
        assert_eq!(
            encode_filter_str("(!(disabled=true))").unwrap()[0],
            CTX_FILTER_NOT
        );
        assert_eq!(
            encode_filter_str("(cn=al*ce)").unwrap()[0],
            CTX_FILTER_SUBSTR
        );

        // Escaped injection stays a single equality filter with literal payload
        let injected = format!("(uid={})", ldap_escape("admin)(|(uid=*"));
        let enc = encode_filter_str(&injected).unwrap();
        assert_eq!(enc[0], CTX_FILTER_EQ);
    }

    fn build_ldap_result_body(code: i32, diag: &str) -> Vec<u8> {
        let mut body = Vec::new();
        encode_enumerated(&mut body, code);
        encode_octet_string(&mut body, b"");
        encode_octet_string(&mut body, diag.as_bytes());
        body
    }

    fn build_search_entry_body(dn: &str, attrs: &[(&str, &[&str])]) -> Vec<u8> {
        let mut body = Vec::new();
        encode_octet_string(&mut body, dn.as_bytes());
        let mut list = Vec::new();
        for (name, vals) in attrs {
            let mut pa = Vec::new();
            encode_octet_string(&mut pa, name.as_bytes());
            let mut set = Vec::new();
            for v in *vals {
                encode_octet_string(&mut set, v.as_bytes());
            }
            encode_tlv(&mut pa, TAG_SET, &set);
            encode_tlv(&mut list, TAG_SEQUENCE, &pa);
        }
        encode_tlv(&mut body, TAG_SEQUENCE, &list);
        body
    }

    #[tokio::test]
    async fn full_ldap_v3_bind_search_and_unbind_against_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut client_helper = LdapClient {
                stream: LdapStream::Plain(sock),
                next_msg_id: 1,
                io_timeout: Duration::from_secs(5),
            };
            loop {
                let Ok((msg_id, op_tag, op_body)) = client_helper.read_ldap_message().await else {
                    break;
                };
                match op_tag {
                    APP_BIND_REQUEST => {
                        let mut r = BerReader::new(&op_body);
                        let (_, ver_b) = r.read_tlv().unwrap();
                        assert_eq!(decode_ber_i32(ver_b).unwrap(), 3);
                        let (_, dn_b) = r.read_tlv().unwrap();
                        let (_, pw_b) = r.read_tlv().unwrap();
                        let dn = std::str::from_utf8(dn_b).unwrap();
                        let pw = std::str::from_utf8(pw_b).unwrap();
                        let (code, diag) = if (dn == "cn=admin,dc=example,dc=org" && pw == "admin")
                            || (dn == "uid=aliceuser,dc=example,dc=org" && pw == "password123")
                        {
                            (0, "")
                        } else {
                            (49, "invalidCredentials")
                        };
                        let resp = encode_ldap_message(
                            msg_id,
                            APP_BIND_RESPONSE,
                            &build_ldap_result_body(code, diag),
                        );
                        client_helper
                            .stream
                            .write_all(&resp, Duration::from_secs(5))
                            .await
                            .unwrap();
                    }
                    APP_SEARCH_REQUEST => {
                        let mut r = BerReader::new(&op_body);
                        let (_, base_b) = r.read_tlv().unwrap();
                        let base = std::str::from_utf8(base_b).unwrap();
                        if base.contains("ou=groups") {
                            let entry = encode_ldap_message(
                                msg_id,
                                APP_SEARCH_RESULT_ENTRY,
                                &build_search_entry_body(
                                    "cn=superadmins,ou=groups,dc=example,dc=org",
                                    &[("cn", &["superadmins"])],
                                ),
                            );
                            client_helper
                                .stream
                                .write_all(&entry, Duration::from_secs(5))
                                .await
                                .unwrap();
                        } else {
                            let entry = encode_ldap_message(
                                msg_id,
                                APP_SEARCH_RESULT_ENTRY,
                                &build_search_entry_body(
                                    "uid=aliceuser,dc=example,dc=org",
                                    &[
                                        ("mail", &["alice.superadminuser@example.org"]),
                                        ("givenName", &["Alice"]),
                                        ("sn", &["Superadminuser"]),
                                        ("uid", &["aliceuser"]),
                                    ],
                                ),
                            );
                            // Also emit a SearchResultReference to verify AD referral skipping
                            let mut ref_body = Vec::new();
                            encode_octet_string(&mut ref_body, b"ldap://referral.example.org/");
                            let referral =
                                encode_ldap_message(msg_id, APP_SEARCH_RESULT_REF, &ref_body);
                            client_helper
                                .stream
                                .write_all(&entry, Duration::from_secs(5))
                                .await
                                .unwrap();
                            client_helper
                                .stream
                                .write_all(&referral, Duration::from_secs(5))
                                .await
                                .unwrap();
                        }
                        let done = encode_ldap_message(
                            msg_id,
                            APP_SEARCH_RESULT_DONE,
                            &build_ldap_result_body(0, ""),
                        );
                        client_helper
                            .stream
                            .write_all(&done, Duration::from_secs(5))
                            .await
                            .unwrap();
                    }
                    APP_UNBIND_REQUEST => break,
                    _ => break,
                }
            }
            // Drop socket cleanly
            if let LdapStream::Plain(s) = client_helper.stream {
                sock = s;
                drop(sock);
            }
        });

        let mut client =
            LdapClient::connect(&format!("ldap://127.0.0.1:{port}"), Duration::from_secs(5))
                .await
                .unwrap();
        // 1. Admin bind
        client
            .simple_bind("cn=admin,dc=example,dc=org", "admin")
            .await
            .unwrap();
        // 2. Subtree user search
        let users = client
            .search_subtree(
                "dc=example,dc=org",
                "(uid=aliceuser)",
                &["dn", "mail", "givenName", "sn", "uid"],
            )
            .await
            .unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].dn, "uid=aliceuser,dc=example,dc=org");
        assert_eq!(
            users[0].first_attr("mail"),
            Some("alice.superadminuser@example.org")
        );
        assert_eq!(users[0].first_attr("givenname"), Some("Alice")); // case-insensitive lookup

        // 3. Wrong password rejected with resultCode=49
        let bad = client
            .simple_bind(&users[0].dn, "wrongpass")
            .await
            .unwrap_err();
        assert!(bad.contains("49"));

        // 4. Correct user password succeeds
        client
            .simple_bind(&users[0].dn, "password123")
            .await
            .unwrap();

        // 5. Group search
        let groups = client
            .search_subtree(
                "ou=groups,dc=example,dc=org",
                "(&(objectClass=posixGroup)(memberUid=aliceuser))",
                &["cn"],
            )
            .await
            .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].first_attr("cn"), Some("superadmins"));

        client.unbind().await;
        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires live OpenLDAP server (docker compose -f docker/compose.yaml up -d openldap)"]
    async fn live_openldap_bind_user_search_and_group_lookup() {
        let mut client = LdapClient::connect("ldap://127.0.0.1:389", Duration::from_secs(10))
            .await
            .unwrap();
        client
            .simple_bind("cn=admin,dc=example,dc=org", "admin")
            .await
            .unwrap();

        let users = client
            .search_subtree(
                "dc=example,dc=org",
                "(uid=aliceuser)",
                &["dn", "mail", "givenName", "sn", "uid"],
            )
            .await
            .unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].dn, "uid=aliceuser,dc=example,dc=org");
        assert_eq!(
            users[0].first_attr("mail"),
            Some("alice.superadminuser@example.org")
        );

        // Wrong password must fail bind
        assert!(
            client
                .simple_bind(&users[0].dn, "wrong-password")
                .await
                .is_err()
        );

        // Correct user password must succeed
        client
            .simple_bind(&users[0].dn, "password123")
            .await
            .unwrap();

        // Re-bind as admin DN for group lookup (matches locked-down OpenLDAP/AD ACLs)
        client
            .simple_bind("cn=admin,dc=example,dc=org", "admin")
            .await
            .unwrap();

        // Group lookup must resolve aliceuser -> superadmins
        let groups = client
            .search_subtree(
                "ou=groups,dc=example,dc=org",
                "(&(objectClass=posixGroup)(memberUid=aliceuser))",
                &["cn"],
            )
            .await
            .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].first_attr("cn"), Some("superadmins"));

        client.unbind().await;
    }
}
