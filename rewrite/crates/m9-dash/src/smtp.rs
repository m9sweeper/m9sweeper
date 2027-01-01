//! Minimal pure-Rust (`unsafe_code = "forbid"`) async SMTP client (RFC 5321 / RFC 3207 / RFC 4954).
//!
//! Replaces `lettre` + `nom` + `email_address` + `email-encoding` + `quoted_printable` with a focused
//! async implementation over `tokio::net::TcpStream` and `tokio-rustls`:
//! - Strict CRLF / header-injection validation on addresses and subjects
//! - Multi-line RFC 5321 response parsing with bounded response limits
//! - Implicit SMTPS (port 465) and automatic `STARTTLS` upgrade (RFC 3207) when advertised
//! - `AUTH PLAIN` and `AUTH LOGIN` authentication (RFC 4954)
//! - RFC 2822 + RFC 2045 UTF-8 HTML MIME framing (76-char Base64) and RFC 5321 dot-stuffing

use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chrono::Utc;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream, rustls::pki_types::ServerName};
use uuid::Uuid;

use crate::tls;

const IO_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REPLY_LINES: usize = 64;
const MAX_LINE_BYTES: usize = 4096;

/// Configuration for a single outbound SMTP HTML message.
pub struct SmtpMessage<'a> {
    pub host: &'a str,
    pub port: u16,
    pub username: Option<&'a str>,
    pub password: Option<&'a str>,
    pub from: &'a str,
    pub to: &'a str,
    pub subject: &'a str,
    pub html_body: &'a str,
}

enum SmtpTransport {
    Plain(BufReader<TcpStream>),
    Tls(Box<BufReader<TlsStream<TcpStream>>>),
}

impl SmtpTransport {
    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        let res = match self {
            Self::Plain(s) => timeout(IO_TIMEOUT, s.get_mut().write_all(bytes)).await,
            Self::Tls(s) => timeout(IO_TIMEOUT, s.get_mut().write_all(bytes)).await,
        };
        res.map_err(|_| "SMTP write timed out".to_string())?
            .map_err(|e| format!("SMTP write error: {e}"))
    }

    async fn flush(&mut self) -> Result<(), String> {
        let res = match self {
            Self::Plain(s) => timeout(IO_TIMEOUT, s.get_mut().flush()).await,
            Self::Tls(s) => timeout(IO_TIMEOUT, s.get_mut().flush()).await,
        };
        res.map_err(|_| "SMTP flush timed out".to_string())?
            .map_err(|e| format!("SMTP flush error: {e}"))
    }

    async fn read_line(&mut self, buf: &mut String) -> Result<usize, String> {
        buf.clear();
        let res = match self {
            Self::Plain(s) => timeout(IO_TIMEOUT, s.read_line(buf)).await,
            Self::Tls(s) => timeout(IO_TIMEOUT, s.read_line(buf)).await,
        };
        let n = res
            .map_err(|_| "SMTP read timed out".to_string())?
            .map_err(|e| format!("SMTP read error: {e}"))?;
        if n > MAX_LINE_BYTES {
            return Err("SMTP server reply line exceeded safety limit".to_string());
        }
        Ok(n)
    }

    async fn read_reply(&mut self) -> Result<(u16, Vec<String>), String> {
        let mut lines = Vec::new();
        let mut buf = String::new();
        for _ in 0..MAX_REPLY_LINES {
            let n = self.read_line(&mut buf).await?;
            if n == 0 {
                return Err("SMTP server closed connection unexpectedly".to_string());
            }
            let trimmed = buf.trim_end_matches(['\r', '\n']);
            if trimmed.len() < 3 {
                return Err(format!("malformed SMTP reply: {trimmed:?}"));
            }
            let code: u16 = trimmed[..3]
                .parse()
                .map_err(|_| format!("invalid SMTP status code in {trimmed:?}"))?;
            let sep = trimmed.as_bytes().get(3).copied();
            let text = trimmed.get(4..).unwrap_or("").to_string();
            lines.push(text);
            match sep {
                Some(b'-') => continue,
                Some(b' ') | None => return Ok((code, lines)),
                _ => return Err(format!("malformed SMTP continuation in {trimmed:?}")),
            }
        }
        Err("SMTP reply exceeded maximum line count".to_string())
    }

    async fn command(&mut self, cmd: &str) -> Result<(u16, Vec<String>), String> {
        self.write_all(cmd.as_bytes()).await?;
        self.write_all(b"\r\n").await?;
        self.flush().await?;
        self.read_reply().await
    }

    async fn upgrade_starttls(self, host: &str) -> Result<Self, String> {
        let Self::Plain(reader) = self else {
            return Ok(self);
        };
        let tcp = reader.into_inner();
        let cfg = tls::build_client_config()?;
        let server_name = ServerName::try_from(host.to_string())
            .map_err(|_| format!("invalid TLS server name for SMTP host {host:?}"))?;
        let connector = TlsConnector::from(cfg);
        let tls_stream = timeout(IO_TIMEOUT, connector.connect(server_name, tcp))
            .await
            .map_err(|_| "SMTP STARTTLS handshake timed out".to_string())?
            .map_err(|e| format!("SMTP STARTTLS handshake failed: {e}"))?;
        Ok(Self::Tls(Box::new(BufReader::new(tls_stream))))
    }
}

/// Validates an email address and prevents SMTP command / CRLF header injection.
pub fn validate_email_addr(raw: &str) -> Result<&str, String> {
    let addr = raw.trim();
    if addr.is_empty()
        || addr.len() > 254
        || addr
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || matches!(b, b'<' | b'>' | b',' | b';'))
    {
        return Err(format!("invalid email address: {raw:?}"));
    }
    let Some((local, domain)) = addr.split_once('@') else {
        return Err(format!("email address missing '@': {raw:?}"));
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return Err(format!("malformed email address: {raw:?}"));
    }
    Ok(addr)
}

/// Validates an email subject header (rejects CR/LF/NUL header-injection attempts).
pub fn sanitize_subject(raw: &str) -> Result<String, String> {
    if raw.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0')) {
        return Err("email subject contains forbidden control characters".to_string());
    }
    if raw.is_ascii() {
        Ok(raw.to_string())
    } else {
        Ok(format!("=?UTF-8?B?{}?=", B64.encode(raw.as_bytes())))
    }
}

/// Applies RFC 5321 §4.5.2 transparency dot-stuffing to CRLF-delimited message data.
pub fn dot_stuff(message: &str) -> String {
    let normalized = message.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 16);
    for line in normalized.split('\n') {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out
}

/// Encodes an HTML email as a standards-compliant RFC 2822 + RFC 2045 Base64 MIME payload.
pub fn build_html_mime_message(
    from: &str,
    to: &str,
    subject: &str,
    html_body: &str,
) -> Result<String, String> {
    let from = validate_email_addr(from)?;
    let to = validate_email_addr(to)?;
    let safe_subject = sanitize_subject(subject)?;
    let date = Utc::now().to_rfc2822();
    let msg_id = format!("<{}@m9sweeper.local>", Uuid::new_v4());

    let encoded = B64.encode(html_body.as_bytes());
    let mut body_wrapped = String::with_capacity(encoded.len() + encoded.len() / 38 + 4);
    for chunk in encoded.as_bytes().chunks(76) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            body_wrapped.push_str(line);
            body_wrapped.push_str("\r\n");
        }
    }

    Ok(format!(
        "From: <{from}>\r\n\
         To: <{to}>\r\n\
         Subject: {safe_subject}\r\n\
         Date: {date}\r\n\
         Message-ID: {msg_id}\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {body_wrapped}"
    ))
}

fn ehlo_advertises(capabilities: &[String], keyword: &str) -> bool {
    capabilities.iter().any(|line| {
        let up = line.trim().to_ascii_uppercase();
        up == keyword
            || up.starts_with(&format!("{keyword} "))
            || up.starts_with(&format!("{keyword}="))
    })
}

fn ehlo_auth_mechanisms(capabilities: &[String]) -> String {
    for line in capabilities {
        let up = line.trim().to_ascii_uppercase();
        if let Some(rest) = up
            .strip_prefix("AUTH ")
            .or_else(|| up.strip_prefix("AUTH="))
        {
            return rest.to_string();
        }
    }
    String::new()
}

/// Sends a single HTML email via pure-Rust async SMTP (implicit TLS on 465, automatic STARTTLS if advertised).
pub async fn send_html_email(msg: &SmtpMessage<'_>) -> Result<(), String> {
    let from = validate_email_addr(msg.from)?;
    let to = validate_email_addr(msg.to)?;
    let mime = build_html_mime_message(from, to, msg.subject, msg.html_body)?;
    let stuffed = dot_stuff(&mime);

    let tcp = timeout(IO_TIMEOUT, TcpStream::connect((msg.host, msg.port)))
        .await
        .map_err(|_| format!("SMTP connect to {}:{} timed out", msg.host, msg.port))?
        .map_err(|e| format!("SMTP connect to {}:{} failed: {e}", msg.host, msg.port))?;

    let mut transport = if msg.port == 465 {
        SmtpTransport::Plain(BufReader::new(tcp))
            .upgrade_starttls(msg.host)
            .await?
    } else {
        SmtpTransport::Plain(BufReader::new(tcp))
    };

    // 1. Server greeting (220)
    let (code, lines) = transport.read_reply().await?;
    if code != 220 {
        return Err(format!(
            "SMTP greeting rejected ({code}): {}",
            lines.join(" ")
        ));
    }

    // 2. EHLO
    let (code, mut caps) = transport.command("EHLO m9sweeper.local").await?;
    if code != 250 {
        return Err(format!("SMTP EHLO failed ({code}): {}", caps.join(" ")));
    }

    // 3. Upgrade via STARTTLS if advertised on non-TLS connection
    if matches!(transport, SmtpTransport::Plain(_)) && ehlo_advertises(&caps, "STARTTLS") {
        let (tls_code, tls_lines) = transport.command("STARTTLS").await?;
        if tls_code != 220 {
            return Err(format!(
                "SMTP STARTTLS rejected ({tls_code}): {}",
                tls_lines.join(" ")
            ));
        }
        transport = transport.upgrade_starttls(msg.host).await?;
        let (ehlo2_code, caps2) = transport.command("EHLO m9sweeper.local").await?;
        if ehlo2_code != 250 {
            return Err(format!(
                "SMTP post-TLS EHLO failed ({ehlo2_code}): {}",
                caps2.join(" ")
            ));
        }
        caps = caps2;
    }

    // 4. Optional SMTP AUTH (PLAIN preferred, LOGIN fallback)
    if let (Some(user), Some(pass)) = (msg.username, msg.password)
        && !user.is_empty()
    {
        let mechs = ehlo_auth_mechanisms(&caps);
        if mechs.contains("LOGIN") && !mechs.contains("PLAIN") {
            let (c1, l1) = transport.command("AUTH LOGIN").await?;
            if c1 != 334 {
                return Err(format!("SMTP AUTH LOGIN failed ({c1}): {}", l1.join(" ")));
            }
            let (c2, l2) = transport.command(&B64.encode(user.as_bytes())).await?;
            if c2 != 334 {
                return Err(format!(
                    "SMTP AUTH LOGIN user rejected ({c2}): {}",
                    l2.join(" ")
                ));
            }
            let (c3, l3) = transport.command(&B64.encode(pass.as_bytes())).await?;
            if c3 != 235 {
                return Err(format!(
                    "SMTP AUTH LOGIN password rejected ({c3}): {}",
                    l3.join(" ")
                ));
            }
        } else {
            let mut auth_buf = Vec::with_capacity(user.len() + pass.len() + 2);
            auth_buf.push(0);
            auth_buf.extend_from_slice(user.as_bytes());
            auth_buf.push(0);
            auth_buf.extend_from_slice(pass.as_bytes());
            let (c, l) = transport
                .command(&format!("AUTH PLAIN {}", B64.encode(&auth_buf)))
                .await?;
            if c != 235 {
                return Err(format!("SMTP AUTH PLAIN failed ({c}): {}", l.join(" ")));
            }
        }
    }

    // 5. MAIL FROM / RCPT TO / DATA
    let (c, l) = transport.command(&format!("MAIL FROM:<{from}>")).await?;
    if c != 250 {
        return Err(format!("SMTP MAIL FROM rejected ({c}): {}", l.join(" ")));
    }
    let (c, l) = transport.command(&format!("RCPT TO:<{to}>")).await?;
    if c != 250 && c != 251 {
        return Err(format!("SMTP RCPT TO rejected ({c}): {}", l.join(" ")));
    }
    let (c, l) = transport.command("DATA").await?;
    if c != 354 {
        return Err(format!("SMTP DATA rejected ({c}): {}", l.join(" ")));
    }

    transport.write_all(stuffed.as_bytes()).await?;
    transport.write_all(b".\r\n").await?;
    transport.flush().await?;
    let (c, l) = transport.read_reply().await?;
    if c != 250 {
        return Err(format!(
            "SMTP message delivery failed ({c}): {}",
            l.join(" ")
        ));
    }

    let _ = transport.command("QUIT").await;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn validates_addresses_and_rejects_crlf_injection() {
        assert_eq!(
            validate_email_addr("alerts@m9sweeper.io").unwrap(),
            "alerts@m9sweeper.io"
        );
        assert!(validate_email_addr("evil@a.com\r\nRCPT TO:<victim@b.com>").is_err());
        assert!(validate_email_addr("no-at-sign").is_err());
        assert!(validate_email_addr("<wrapped@a.com>").is_err());
        assert!(sanitize_subject("Normal Subject 123").is_ok());
        assert!(sanitize_subject("Injected\r\nBcc: spy@evil.com").is_err());
        assert!(
            sanitize_subject("Alert 🚨 Critical")
                .unwrap()
                .starts_with("=?UTF-8?B?")
        );
    }

    #[test]
    fn dot_stuffs_leading_periods_per_rfc_5321() {
        let stuffed = dot_stuff("hello\n.leading\n..\nnormal");
        assert_eq!(stuffed, "hello\r\n..leading\r\n...\r\nnormal\r\n");
    }

    #[test]
    fn builds_valid_utf8_mime_html_message() {
        let mime = build_html_mime_message(
            "noreply@m9sweeper.io",
            "ops@example.org",
            "Falco Alert",
            "<h1>Critical</h1><p>Container shell spawned</p>",
        )
        .unwrap();
        assert!(mime.contains("From: <noreply@m9sweeper.io>\r\n"));
        assert!(mime.contains("To: <ops@example.org>\r\n"));
        assert!(mime.contains("Subject: Falco Alert\r\n"));
        assert!(mime.contains("Content-Type: text/html; charset=utf-8\r\n"));
        assert!(mime.contains("Content-Transfer-Encoding: base64\r\n"));
        let (_, encoded_body) = mime.split_once("\r\n\r\n").unwrap();
        let decoded = B64.decode(encoded_body.replace("\r\n", "")).unwrap();
        assert_eq!(
            String::from_utf8(decoded).unwrap(),
            "<h1>Critical</h1><p>Container shell spawned</p>"
        );
    }

    #[tokio::test]
    async fn sends_html_email_with_auth_plain_against_mock_smtp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            reader
                .get_mut()
                .write_all(b"220 mock-smtp.local ESMTP Ready\r\n")
                .await
                .unwrap();

            let mut received_auth = String::new();
            let mut received_data = String::new();
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let cmd = line.trim_end_matches(['\r', '\n']);
                if cmd.starts_with("EHLO ") {
                    reader
                        .get_mut()
                        .write_all(b"250-mock-smtp.local\r\n250 AUTH PLAIN LOGIN\r\n")
                        .await
                        .unwrap();
                } else if let Some(b64) = cmd.strip_prefix("AUTH PLAIN ") {
                    received_auth = String::from_utf8(B64.decode(b64).unwrap()).unwrap();
                    reader
                        .get_mut()
                        .write_all(b"235 Authentication successful\r\n")
                        .await
                        .unwrap();
                } else if cmd.starts_with("MAIL FROM:") || cmd.starts_with("RCPT TO:") {
                    reader.get_mut().write_all(b"250 OK\r\n").await.unwrap();
                } else if cmd == "DATA" {
                    reader
                        .get_mut()
                        .write_all(b"354 End data with <CRLF>.<CRLF>\r\n")
                        .await
                        .unwrap();
                    loop {
                        line.clear();
                        reader.read_line(&mut line).await.unwrap();
                        if line == ".\r\n" {
                            break;
                        }
                        received_data.push_str(&line);
                    }
                    reader.get_mut().write_all(b"250 Queued\r\n").await.unwrap();
                } else if cmd == "QUIT" {
                    reader.get_mut().write_all(b"221 Bye\r\n").await.unwrap();
                    break;
                }
            }
            (received_auth, received_data)
        });

        send_html_email(&SmtpMessage {
            host: "127.0.0.1",
            port,
            username: Some("m9user"),
            password: Some("s3cret"),
            from: "noreply@m9sweeper.io",
            to: "admin@example.org",
            subject: "Security Notice",
            html_body: "<p>Verified pure-Rust SMTP</p>",
        })
        .await
        .unwrap();

        let (auth, data) = server.await.unwrap();
        assert_eq!(auth, "\0m9user\0s3cret");
        assert!(data.contains("Subject: Security Notice\r\n"));
        let (_, b64_part) = data.split_once("\r\n\r\n").unwrap();
        let decoded = B64.decode(b64_part.replace("\r\n", "")).unwrap();
        assert_eq!(
            String::from_utf8(decoded).unwrap(),
            "<p>Verified pure-Rust SMTP</p>"
        );
    }

    #[tokio::test]
    async fn sends_html_email_with_auth_login_and_surfaces_auth_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            reader
                .get_mut()
                .write_all(b"220 login-only.local ESMTP\r\n")
                .await
                .unwrap();
            let mut line = String::new();
            let mut auth_step = 0u8;
            loop {
                line.clear();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let cmd = line.trim_end_matches(['\r', '\n']);
                if auth_step == 1 {
                    assert_eq!(
                        String::from_utf8(B64.decode(cmd).unwrap()).unwrap(),
                        "alice"
                    );
                    auth_step = 2;
                    reader
                        .get_mut()
                        .write_all(b"334 UGFzc3dvcmQ6\r\n")
                        .await
                        .unwrap();
                    continue;
                }
                if auth_step == 2 {
                    let pass = String::from_utf8(B64.decode(cmd).unwrap()).unwrap();
                    auth_step = 0;
                    if pass == "badpass" {
                        reader
                            .get_mut()
                            .write_all(b"535 Invalid credentials\r\n")
                            .await
                            .unwrap();
                        break;
                    }
                    reader.get_mut().write_all(b"235 OK\r\n").await.unwrap();
                    continue;
                }
                if cmd.starts_with("EHLO ") {
                    reader
                        .get_mut()
                        .write_all(b"250-login-only.local\r\n250 AUTH LOGIN\r\n")
                        .await
                        .unwrap();
                } else if cmd == "AUTH LOGIN" {
                    auth_step = 1;
                    reader
                        .get_mut()
                        .write_all(b"334 VXNlcm5hbWU6\r\n")
                        .await
                        .unwrap();
                } else {
                    break;
                }
            }
        });

        let err = send_html_email(&SmtpMessage {
            host: "127.0.0.1",
            port,
            username: Some("alice"),
            password: Some("badpass"),
            from: "noreply@m9sweeper.io",
            to: "admin@example.org",
            subject: "Test",
            html_body: "<p>Hi</p>",
        })
        .await
        .unwrap_err();
        assert!(err.contains("535"), "expected 535 error, got: {err}");
        server.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires live Mailpit SMTP server (docker compose -f docker/compose.yaml up -d mailpit)"]
    async fn live_mailpit_smtp_delivery_and_http_verification() {
        let subject = format!("m9sweeper-live-smtp-{}", Uuid::new_v4());
        send_html_email(&SmtpMessage {
            host: "127.0.0.1",
            port: 1025,
            username: None,
            password: None,
            from: "noreply@m9sweeper.io",
            to: "secops@example.org",
            subject: &subject,
            html_body: "<h1>Pure-Rust SMTP</h1><p>Delivered to Mailpit</p>",
        })
        .await
        .unwrap();

        let body: serde_json::Value = reqwest::get("http://127.0.0.1:8025/api/v1/messages")
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let messages = body["messages"].as_array().unwrap();
        assert!(
            messages
                .iter()
                .any(|m| m["Subject"].as_str() == Some(subject.as_str())),
            "Mailpit did not receive message with subject {subject}"
        );
    }
}
