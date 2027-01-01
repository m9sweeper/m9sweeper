//! Pure safe-Rust (`unsafe_code = "forbid"`) YAML 1.2 Core Schema parser to `serde_json::Value`.
//!
//! Replaces `serde_yaml_ng` + C-transpiled `unsafe-libyaml` with a bounded-depth, zero-dependency
//! parser covering all Kubernetes manifest, Kubeconfig, and OPA Gatekeeper Rego blueprint syntax:
//! - Multi-document streams (`---` / `...`)
//! - Block mappings, block sequences (including inline `- key: value` list-of-maps and zero-indent sequences under keys)
//! - Literal (`|`, `|-`, `|+`) and folded (`>`, `>-`, `>+`) block scalars with optional explicit indent indicators
//! - Multi-line flow sequences (`[...]`) and flow mappings (`{...}`)
//! - Single-quoted (`'...'`) and double-quoted (`"..."`) strings with full escape sequences
//! - YAML 1.2 Core Schema scalars (`null`/`~`, `true`/`false`, decimal/hex/octal integers, floats)
//! - Simple anchors (`&name`), aliases (`*name`), merge keys (`<<: *name`), and type tags (`!!str`, `!!int`, `!!bool`)
//! - Hard recursion depth cap (`MAX_DEPTH = 64`) preventing stack-overflow DoS on untrusted input

use std::collections::HashMap;

use serde_json::{Map, Number, Value};

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone)]
struct Line<'a> {
    no: usize,
    raw: &'a str,
    indent: usize,
    trimmed: &'a str,
}

/// Parses a single YAML 1.2 (or JSON) document into a [`serde_json::Value`].
pub fn parse_yaml(input: &str) -> Result<Value, String> {
    let docs = parse_yaml_documents(input)?;
    match docs.into_iter().next() {
        Some(v) => Ok(v),
        None => Ok(Value::Null),
    }
}

/// Parses a multi-document YAML 1.2 stream (`---` / `...`) into a list of [`serde_json::Value`]s.
pub fn parse_yaml_documents(input: &str) -> Result<Vec<Value>, String> {
    let cleaned = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();

    // Split into document line slices respecting top-level `---` and `...` markers.
    let mut doc_chunks: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut current: Vec<(usize, &str)> = Vec::new();
    let mut in_block_scalar_indent: Option<usize> = None;

    for (idx, &raw) in raw_lines.iter().enumerate() {
        let line_no = idx + 1;
        let leading_spaces = raw.bytes().take_while(|&b| b == b' ').count();

        if let Some(min_indent) = in_block_scalar_indent {
            if raw.trim().is_empty() || leading_spaces > min_indent {
                current.push((line_no, raw));
                continue;
            }
            in_block_scalar_indent = None;
        }

        let trimmed_end = raw.trim_end();
        if leading_spaces == 0
            && (trimmed_end == "---"
                || trimmed_end.starts_with("--- ")
                || trimmed_end.starts_with("---\t"))
        {
            if !current.is_empty() {
                doc_chunks.push(std::mem::take(&mut current));
            }
            let after = trimmed_end.strip_prefix("---").unwrap_or("").trim();
            if !after.is_empty() && !after.starts_with('#') {
                current.push((line_no, after));
            }
            continue;
        }
        if leading_spaces == 0
            && (trimmed_end == "..."
                || trimmed_end.starts_with("... ")
                || trimmed_end.starts_with("...\t"))
        {
            if !current.is_empty() {
                doc_chunks.push(std::mem::take(&mut current));
            }
            continue;
        }

        // Track block scalar headers so `---` inside embedded Rego/text isn't treated as a doc break
        let trimmed = raw.trim();
        if !trimmed.starts_with('#') && is_line_starting_block_scalar(trimmed) {
            in_block_scalar_indent = Some(leading_spaces);
        }
        current.push((line_no, raw));
    }
    if !current.is_empty() {
        doc_chunks.push(current);
    }

    let mut out = Vec::new();
    for chunk in doc_chunks {
        let has_content = chunk.iter().any(|(_, l)| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#') && !t.starts_with('%')
        });
        if !has_content {
            continue;
        }

        // Fast path for pure JSON documents
        let joined: String = chunk.iter().map(|(_, l)| *l).collect::<Vec<_>>().join("\n");
        let jt = joined.trim();
        if (jt.starts_with('{') || jt.starts_with('['))
            && let Ok(v) = serde_json::from_str::<Value>(jt)
        {
            check_value_depth(&v, 0)?;
            out.push(v);
            continue;
        }

        let mut lines = Vec::with_capacity(chunk.len());
        for (no, raw) in chunk {
            let mut indent = 0usize;
            for b in raw.bytes() {
                match b {
                    b' ' => indent += 1,
                    b'\t' => {
                        if !raw.trim().is_empty() && !raw.trim_start().starts_with('#') {
                            return Err(format!(
                                "YAML error at line {no}: tab indentation is not allowed"
                            ));
                        }
                        break;
                    }
                    _ => break,
                }
            }
            let trimmed = raw[indent..].trim_end();
            if indent == 0 && trimmed.starts_with('%') {
                // Skip %YAML / %TAG directives
                continue;
            }
            lines.push(Line {
                no,
                raw,
                indent,
                trimmed,
            });
        }

        let mut parser = Parser {
            lines: &lines,
            pos: 0,
            anchors: HashMap::new(),
        };
        parser.skip_blank_and_comments();
        if parser.pos < parser.lines.len() {
            let val = parser.parse_node(parser.lines[parser.pos].indent, 0)?;
            parser.skip_blank_and_comments();
            if parser.pos < parser.lines.len() {
                let extra = &parser.lines[parser.pos];
                return Err(format!(
                    "YAML error at line {}: unexpected trailing content {:?}",
                    extra.no, extra.trimmed
                ));
            }
            out.push(val);
        }
    }

    Ok(out)
}

fn check_value_depth(v: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("YAML error: maximum nesting depth exceeded".into());
    }
    match v {
        Value::Array(arr) => {
            for item in arr {
                check_value_depth(item, depth + 1)?;
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                check_value_depth(item, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn is_line_starting_block_scalar(trimmed: &str) -> bool {
    let candidate = if let Some(rest) = trimmed.strip_prefix("- ") {
        rest.trim()
    } else if let Some(idx) = find_mapping_colon(trimmed) {
        trimmed[idx + 1..].trim()
    } else {
        trimmed
    };
    parse_block_scalar_header(strip_inline_comment(candidate)).is_some()
}

struct Parser<'a> {
    lines: &'a [Line<'a>],
    pos: usize,
    anchors: HashMap<String, Value>,
}

#[derive(Debug, Clone, Copy)]
struct BlockScalarHeader {
    folded: bool,
    chomp: Chomp,
    explicit_indent: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chomp {
    Clip,
    Strip,
    Keep,
}

impl<'a> Parser<'a> {
    fn skip_blank_and_comments(&mut self) {
        while self.pos < self.lines.len() {
            let t = self.lines[self.pos].trimmed;
            if t.is_empty() || t.starts_with('#') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_node(&mut self, min_indent: usize, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("YAML error: maximum nesting depth exceeded".into());
        }
        self.skip_blank_and_comments();
        if self.pos >= self.lines.len() {
            return Ok(Value::Null);
        }
        let line = &self.lines[self.pos];
        if line.indent < min_indent {
            return Ok(Value::Null);
        }
        let cur_indent = line.indent;
        let t = line.trimmed;

        if is_sequence_line(t) {
            self.parse_sequence(cur_indent, depth + 1)
        } else if t.starts_with('{') || t.starts_with('[') {
            self.parse_multiline_flow(depth + 1)
        } else if find_mapping_colon(t).is_some() {
            self.parse_mapping(cur_indent, depth + 1)
        } else if let Some(hdr) = parse_block_scalar_header(strip_inline_comment(t)) {
            self.pos += 1;
            Ok(Value::String(self.parse_block_scalar(cur_indent, hdr)?))
        } else {
            let line_no = line.no;
            self.pos += 1;
            self.parse_inline_value(t, line_no, depth + 1)
        }
    }

    fn parse_sequence(&mut self, seq_indent: usize, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("YAML error: maximum nesting depth exceeded".into());
        }
        let mut items = Vec::new();
        loop {
            self.skip_blank_and_comments();
            if self.pos >= self.lines.len() {
                break;
            }
            let line = self.lines[self.pos].clone();
            if line.indent < seq_indent
                || line.indent != seq_indent
                || !is_sequence_line(line.trimmed)
            {
                break;
            }

            let after_dash = line.trimmed.strip_prefix('-').unwrap_or("");
            let spaces_after_dash = after_dash.bytes().take_while(|&b| b == b' ').count();
            let rest = after_dash[spaces_after_dash..].trim_end();
            let rest_col = seq_indent + 1 + spaces_after_dash;

            if rest.is_empty() || rest.starts_with('#') {
                self.pos += 1;
                self.skip_blank_and_comments();
                if self.pos < self.lines.len() && self.lines[self.pos].indent > seq_indent {
                    let child_indent = self.lines[self.pos].indent;
                    items.push(self.parse_node(child_indent, depth + 1)?);
                } else {
                    items.push(Value::Null);
                }
            } else if is_sequence_line(rest) {
                // Nested inline sequence: `- - item`
                let item = self.parse_inline_sequence_item(rest, rest_col, line.no, depth + 1)?;
                items.push(item);
            } else if let Some(hdr) = parse_block_scalar_header(strip_inline_comment(rest)) {
                self.pos += 1;
                items.push(Value::String(self.parse_block_scalar(seq_indent, hdr)?));
            } else if (rest.starts_with('{') || rest.starts_with('['))
                && find_mapping_colon(rest).is_none()
            {
                let item = self.parse_flow_starting_with(rest, line.no, depth + 1)?;
                items.push(item);
            } else if find_mapping_colon(rest).is_some() {
                let obj = self.parse_inline_mapping_item(rest, rest_col, line.no, depth + 1)?;
                items.push(obj);
            } else {
                self.pos += 1;
                items.push(self.parse_inline_value(rest, line.no, depth + 1)?);
            }
        }
        Ok(Value::Array(items))
    }

    fn parse_inline_sequence_item(
        &mut self,
        first_rest: &str,
        item_indent: usize,
        line_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        let mut inner = Vec::new();
        let after = first_rest.strip_prefix('-').unwrap_or("").trim();
        self.pos += 1;
        if after.is_empty() || after.starts_with('#') {
            inner.push(Value::Null);
        } else {
            inner.push(self.parse_inline_value(after, line_no, depth + 1)?);
        }
        self.skip_blank_and_comments();
        if self.pos < self.lines.len()
            && self.lines[self.pos].indent == item_indent
            && is_sequence_line(self.lines[self.pos].trimmed)
            && let Value::Array(more) = self.parse_sequence(item_indent, depth + 1)?
        {
            inner.extend(more);
        }
        Ok(Value::Array(inner))
    }

    fn parse_inline_mapping_item(
        &mut self,
        first_entry: &str,
        map_indent: usize,
        line_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("YAML error: maximum nesting depth exceeded".into());
        }
        let mut map = Map::new();
        self.pos += 1;
        self.insert_mapping_entry(&mut map, first_entry, map_indent, line_no, depth + 1)?;
        self.parse_mapping_entries_into(&mut map, map_indent, depth + 1)?;
        Ok(Value::Object(map))
    }

    fn parse_mapping(&mut self, map_indent: usize, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("YAML error: maximum nesting depth exceeded".into());
        }
        let mut map = Map::new();
        self.parse_mapping_entries_into(&mut map, map_indent, depth + 1)?;
        Ok(Value::Object(map))
    }

    fn parse_mapping_entries_into(
        &mut self,
        map: &mut Map<String, Value>,
        map_indent: usize,
        depth: usize,
    ) -> Result<(), String> {
        loop {
            self.skip_blank_and_comments();
            if self.pos >= self.lines.len() {
                break;
            }
            let line = self.lines[self.pos].clone();
            if line.indent < map_indent {
                break;
            }
            if line.indent > map_indent {
                return Err(format!(
                    "YAML error at line {}: unexpected indentation {} (expected {map_indent})",
                    line.no, line.indent
                ));
            }
            if is_sequence_line(line.trimmed) {
                break;
            }
            if find_mapping_colon(line.trimmed).is_none() {
                return Err(format!(
                    "YAML error at line {}: expected mapping key ':' in {:?}",
                    line.no, line.trimmed
                ));
            }
            self.pos += 1;
            self.insert_mapping_entry(map, line.trimmed, map_indent, line.no, depth)?;
        }
        Ok(())
    }

    fn insert_mapping_entry(
        &mut self,
        map: &mut Map<String, Value>,
        entry: &str,
        map_indent: usize,
        line_no: usize,
        depth: usize,
    ) -> Result<(), String> {
        let Some(colon_idx) = find_mapping_colon(entry) else {
            return Err(format!(
                "YAML error at line {line_no}: expected ':' in mapping entry {entry:?}"
            ));
        };
        let raw_key = entry[..colon_idx].trim();
        let key = parse_key(raw_key, line_no)?;
        let raw_val = entry[colon_idx + 1..].trim();

        // Check for optional leading anchor `&name` before block value or scalar
        let (anchor, val_after_anchor) = split_leading_anchor(raw_val);
        let val_no_comment = strip_inline_comment(val_after_anchor);

        let value = if val_no_comment.is_empty() {
            self.skip_blank_and_comments();
            if self.pos < self.lines.len() {
                let next = &self.lines[self.pos];
                if next.indent > map_indent {
                    let child_indent = next.indent;
                    self.parse_node(child_indent, depth + 1)?
                } else if next.indent == map_indent && is_sequence_line(next.trimmed) {
                    // YAML 1.2 permits block sequences at the same indent as their parent key
                    self.parse_sequence(map_indent, depth + 1)?
                } else {
                    Value::Null
                }
            } else {
                Value::Null
            }
        } else if let Some(hdr) = parse_block_scalar_header(val_no_comment) {
            Value::String(self.parse_block_scalar(map_indent, hdr)?)
        } else if val_after_anchor.starts_with('{') || val_after_anchor.starts_with('[') {
            self.parse_flow_starting_with_already_advanced(val_after_anchor, line_no, depth + 1)?
        } else {
            self.parse_inline_value(val_after_anchor, line_no, depth + 1)?
        };

        if let Some(name) = anchor {
            self.anchors.insert(name.to_string(), value.clone());
        }

        // Support YAML merge key (`<<: *anchor` or `<<: [*a, *b]`)
        if key == "<<" {
            match value {
                Value::Object(merged) => {
                    for (mk, mv) in merged {
                        map.entry(mk).or_insert(mv);
                    }
                }
                Value::Array(arr) => {
                    for item in arr {
                        if let Value::Object(merged) = item {
                            for (mk, mv) in merged {
                                map.entry(mk).or_insert(mv);
                            }
                        }
                    }
                }
                _ => {
                    map.insert(key, value);
                }
            }
        } else {
            map.insert(key, value);
        }
        Ok(())
    }

    fn parse_block_scalar(
        &mut self,
        parent_indent: usize,
        hdr: BlockScalarHeader,
    ) -> Result<String, String> {
        let mut block_indent: Option<usize> = hdr.explicit_indent.map(|d| parent_indent + d);
        let mut collected: Vec<Option<String>> = Vec::new();

        while self.pos < self.lines.len() {
            let line = &self.lines[self.pos];
            let raw = line.raw;
            if raw.trim().is_empty() {
                collected.push(None);
                self.pos += 1;
                continue;
            }
            let leading = raw.bytes().take_while(|&b| b == b' ').count();
            let target_indent = match block_indent {
                Some(i) => i,
                None => {
                    if leading <= parent_indent {
                        break;
                    }
                    block_indent = Some(leading);
                    leading
                }
            };
            if leading < target_indent {
                break;
            }
            let content = raw.get(target_indent..).unwrap_or("");
            collected.push(Some(content.to_string()));
            self.pos += 1;
        }

        // Count & separate trailing blank lines
        let mut trailing_blanks = 0usize;
        while matches!(collected.last(), Some(None)) {
            collected.pop();
            trailing_blanks += 1;
        }

        if collected.is_empty() {
            return Ok(match hdr.chomp {
                Chomp::Keep => "\n".repeat(trailing_blanks),
                Chomp::Clip | Chomp::Strip => String::new(),
            });
        }

        let mut out = String::new();
        if !hdr.folded {
            for (i, item) in collected.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                if let Some(text) = item {
                    out.push_str(text);
                }
            }
        } else {
            // YAML 1.2 folded scalar (`>`): fold single newlines between non-indented text lines into spaces
            let mut prev_was_more_indented = false;
            let mut blank_run = 0usize;
            for (i, item) in collected.iter().enumerate() {
                match item {
                    None => {
                        blank_run += 1;
                    }
                    Some(text) => {
                        let more_indented = text.starts_with(' ') || text.starts_with('\t');
                        if i > 0 {
                            if blank_run > 0 {
                                for _ in 0..blank_run {
                                    out.push('\n');
                                }
                                if prev_was_more_indented || more_indented {
                                    out.push('\n');
                                }
                            } else if prev_was_more_indented || more_indented {
                                out.push('\n');
                            } else {
                                out.push(' ');
                            }
                        }
                        blank_run = 0;
                        out.push_str(text);
                        prev_was_more_indented = more_indented;
                    }
                }
            }
        }

        match hdr.chomp {
            Chomp::Strip => {}
            Chomp::Clip => out.push('\n'),
            Chomp::Keep => {
                out.push('\n');
                for _ in 0..trailing_blanks {
                    out.push('\n');
                }
            }
        }

        Ok(out)
    }

    fn parse_multiline_flow(&mut self, depth: usize) -> Result<Value, String> {
        let start_no = self.lines[self.pos].no;
        let first = self.lines[self.pos].trimmed.to_string();
        self.pos += 1;
        self.parse_flow_starting_with_already_advanced(&first, start_no, depth)
    }

    fn parse_flow_starting_with(
        &mut self,
        first: &str,
        start_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        self.pos += 1;
        self.parse_flow_starting_with_already_advanced(first, start_no, depth)
    }

    fn parse_flow_starting_with_already_advanced(
        &mut self,
        first: &str,
        start_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        let mut buf = String::from(strip_inline_comment(first));
        while !flow_delimiters_balanced(&buf) && self.pos < self.lines.len() {
            buf.push(' ');
            buf.push_str(strip_inline_comment(self.lines[self.pos].trimmed));
            self.pos += 1;
        }
        let mut fp = FlowParser {
            src: buf.as_bytes(),
            pos: 0,
            line_no: start_no,
            anchors: &mut self.anchors,
        };
        let val = fp.parse_value(depth)?;
        fp.skip_ws();
        if fp.pos < fp.src.len() {
            return Err(format!(
                "YAML error at line {start_no}: unexpected trailing token in flow collection"
            ));
        }
        Ok(val)
    }

    fn parse_inline_value(
        &mut self,
        raw: &str,
        line_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        let (anchor, rest) = split_leading_anchor(raw.trim());
        let val = self.parse_inline_no_anchor(rest, line_no, depth)?;
        if let Some(name) = anchor {
            self.anchors.insert(name.to_string(), val.clone());
        }
        Ok(val)
    }

    fn parse_inline_no_anchor(
        &mut self,
        raw: &str,
        line_no: usize,
        depth: usize,
    ) -> Result<Value, String> {
        let trimmed = raw.trim();
        if let Some(alias) = trimmed.strip_prefix('*') {
            let name = strip_inline_comment(alias).trim();
            return self
                .anchors
                .get(name)
                .cloned()
                .ok_or_else(|| format!("YAML error at line {line_no}: unknown alias *{name}"));
        }

        // Handle optional YAML tags (`!!str`, `!!int`, `!!bool`, `!!null`, `!!float`)
        if let Some(after_tag) = trimmed.strip_prefix("!!") {
            let (tag, remainder) = match after_tag.find(char::is_whitespace) {
                Some(idx) => (&after_tag[..idx], after_tag[idx..].trim()),
                None => (after_tag, ""),
            };
            let clean = strip_inline_comment(remainder);
            return match tag {
                "str" => Ok(Value::String(parse_string_value(clean, line_no)?)),
                "null" => Ok(Value::Null),
                "bool" => match clean.to_ascii_lowercase().as_str() {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    _ => Err(format!(
                        "YAML error at line {line_no}: invalid !!bool value {clean:?}"
                    )),
                },
                "int" => parse_int(clean)
                    .map(|n| Value::Number(n.into()))
                    .ok_or_else(|| {
                        format!("YAML error at line {line_no}: invalid !!int value {clean:?}")
                    }),
                _ => self.parse_inline_no_anchor(remainder, line_no, depth),
            };
        }

        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            return self.parse_flow_starting_with_already_advanced(trimmed, line_no, depth + 1);
        }

        if trimmed.starts_with('"') {
            let (s, rem) = parse_double_quoted(trimmed, line_no)?;
            let rem = strip_inline_comment(rem.trim());
            if !rem.is_empty() {
                return Err(format!(
                    "YAML error at line {line_no}: unexpected trailing characters {rem:?} after quoted string"
                ));
            }
            return Ok(Value::String(s));
        }

        if trimmed.starts_with('\'') {
            let (s, rem) = parse_single_quoted(trimmed, line_no)?;
            let rem = strip_inline_comment(rem.trim());
            if !rem.is_empty() {
                return Err(format!(
                    "YAML error at line {line_no}: unexpected trailing characters {rem:?} after quoted string"
                ));
            }
            return Ok(Value::String(s));
        }

        Ok(parse_plain_scalar(strip_inline_comment(trimmed)))
    }
}

struct FlowParser<'a> {
    src: &'a [u8],
    pos: usize,
    line_no: usize,
    anchors: &'a mut HashMap<String, Value>,
}

impl<'a> FlowParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len()
            && matches!(self.src[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("YAML error: maximum nesting depth exceeded".into());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'"') => {
                let rest = std::str::from_utf8(&self.src[self.pos..])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?;
                let (s, after) = parse_double_quoted(rest, self.line_no)?;
                self.pos = self.src.len() - after.len();
                Ok(Value::String(s))
            }
            Some(b'\'') => {
                let rest = std::str::from_utf8(&self.src[self.pos..])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?;
                let (s, after) = parse_single_quoted(rest, self.line_no)?;
                self.pos = self.src.len() - after.len();
                Ok(Value::String(s))
            }
            Some(b'*') => {
                self.pos += 1;
                let start = self.pos;
                while self.pos < self.src.len()
                    && !matches!(
                        self.src[self.pos],
                        b',' | b']' | b'}' | b' ' | b'\t' | b'\n' | b'\r'
                    )
                {
                    self.pos += 1;
                }
                let name = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?;
                self.anchors.get(name).cloned().ok_or_else(|| {
                    format!("YAML error at line {}: unknown alias *{name}", self.line_no)
                })
            }
            Some(_) => {
                let start = self.pos;
                while self.pos < self.src.len() && !matches!(self.src[self.pos], b',' | b']' | b'}')
                {
                    self.pos += 1;
                }
                let raw = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?
                    .trim();
                Ok(parse_plain_scalar(raw))
            }
            None => Err(format!(
                "YAML error at line {}: unexpected end of flow collection",
                self.line_no
            )),
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1; // skip '['
        let mut arr = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(arr));
                }
                None => {
                    return Err(format!(
                        "YAML error at line {}: unclosed '[' in flow sequence",
                        self.line_no
                    ));
                }
                _ => {}
            }
            arr.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(arr));
                }
                _ => {
                    return Err(format!(
                        "YAML error at line {}: expected ',' or ']' in flow sequence",
                        self.line_no
                    ));
                }
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1; // skip '{'
        let mut map = Map::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(map));
                }
                None => {
                    return Err(format!(
                        "YAML error at line {}: unclosed '{{' in flow mapping",
                        self.line_no
                    ));
                }
                _ => {}
            }
            let key = self.parse_flow_key()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!(
                    "YAML error at line {}: expected ':' after flow key {key:?}",
                    self.line_no
                ));
            }
            self.pos += 1;
            self.skip_ws();
            let val = if matches!(self.peek(), Some(b',' | b'}')) {
                Value::Null
            } else {
                self.parse_value(depth)?
            };
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(map));
                }
                _ => {
                    return Err(format!(
                        "YAML error at line {}: expected ',' or '}}' in flow mapping",
                        self.line_no
                    ));
                }
            }
        }
    }

    fn parse_flow_key(&mut self) -> Result<String, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {
                let rest = std::str::from_utf8(&self.src[self.pos..])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?;
                let (s, after) = parse_double_quoted(rest, self.line_no)?;
                self.pos = self.src.len() - after.len();
                Ok(s)
            }
            Some(b'\'') => {
                let rest = std::str::from_utf8(&self.src[self.pos..])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?;
                let (s, after) = parse_single_quoted(rest, self.line_no)?;
                self.pos = self.src.len() - after.len();
                Ok(s)
            }
            _ => {
                let start = self.pos;
                while self.pos < self.src.len() {
                    let b = self.src[self.pos];
                    if b == b':'
                        && (self.pos + 1 >= self.src.len()
                            || matches!(
                                self.src[self.pos + 1],
                                b' ' | b'\t' | b'\n' | b'\r' | b',' | b'}' | b']'
                            ))
                    {
                        break;
                    }
                    if matches!(b, b',' | b'}' | b']') {
                        break;
                    }
                    self.pos += 1;
                }
                let raw = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| format!("YAML error at line {}: invalid UTF-8", self.line_no))?
                    .trim();
                Ok(raw.to_string())
            }
        }
    }
}

fn is_sequence_line(trimmed: &str) -> bool {
    trimmed == "-" || trimmed.starts_with("- ") || trimmed.starts_with("-\t")
}

/// Finds the first unquoted, unnested mapping separator `:` followed by whitespace or end-of-line.
fn find_mapping_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'#' if i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t' => break,
            b':' if brace_depth == 0
                && bracket_depth == 0
                && (i + 1 == bytes.len() || matches!(bytes[i + 1], b' ' | b'\t')) =>
            {
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Strips an inline `# comment` that is outside single/double quotes and preceded by whitespace.
fn strip_inline_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
        } else if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else {
            match b {
                b'\'' => in_single = true,
                b'"' => in_double = true,
                b'#' if i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t' => {
                    return s[..i].trim_end();
                }
                _ => {}
            }
        }
        i += 1;
    }
    s.trim_end()
}

fn flow_delimiters_balanced(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
        } else if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else {
            match b {
                b'\'' => in_single = true,
                b'"' => in_double = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    !in_single && !in_double && depth <= 0
}

fn split_leading_anchor(s: &str) -> (Option<&str>, &str) {
    if let Some(after) = s.strip_prefix('&') {
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}'))
            .unwrap_or(after.len());
        if end > 0 {
            return (Some(&after[..end]), after[end..].trim_start());
        }
    }
    (None, s)
}

fn parse_block_scalar_header(s: &str) -> Option<BlockScalarHeader> {
    let mut chars = s.chars();
    let folded = match chars.next()? {
        '|' => false,
        '>' => true,
        _ => return None,
    };
    let mut chomp = Chomp::Clip;
    let mut explicit_indent = None;
    for ch in chars {
        match ch {
            '-' if chomp == Chomp::Clip => chomp = Chomp::Strip,
            '+' if chomp == Chomp::Clip => chomp = Chomp::Keep,
            '1'..='9' if explicit_indent.is_none() => {
                explicit_indent = ch.to_digit(10).map(|d| d as usize);
            }
            _ => return None,
        }
    }
    Some(BlockScalarHeader {
        folded,
        chomp,
        explicit_indent,
    })
}

fn parse_key(raw: &str, line_no: usize) -> Result<String, String> {
    if raw.starts_with('"') {
        let (s, rem) = parse_double_quoted(raw, line_no)?;
        if !rem.trim().is_empty() {
            return Err(format!("YAML error at line {line_no}: invalid quoted key"));
        }
        Ok(s)
    } else if raw.starts_with('\'') {
        let (s, rem) = parse_single_quoted(raw, line_no)?;
        if !rem.trim().is_empty() {
            return Err(format!("YAML error at line {line_no}: invalid quoted key"));
        }
        Ok(s)
    } else {
        Ok(raw.to_string())
    }
}

fn parse_string_value(raw: &str, line_no: usize) -> Result<String, String> {
    if raw.starts_with('"') {
        Ok(parse_double_quoted(raw, line_no)?.0)
    } else if raw.starts_with('\'') {
        Ok(parse_single_quoted(raw, line_no)?.0)
    } else {
        Ok(raw.to_string())
    }
}

fn parse_single_quoted(s: &str, line_no: usize) -> Result<(String, &str), String> {
    let inner = s
        .strip_prefix('\'')
        .ok_or_else(|| format!("YAML error at line {line_no}: expected opening single quote"))?;
    let mut out = String::new();
    let mut chars = inner.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\'' {
            if let Some(&(_, '\'')) = chars.peek() {
                chars.next();
                out.push('\'');
            } else {
                return Ok((out, &inner[idx + 1..]));
            }
        } else {
            out.push(ch);
        }
    }
    Err(format!(
        "YAML error at line {line_no}: unterminated single-quoted string"
    ))
}

fn parse_double_quoted(s: &str, line_no: usize) -> Result<(String, &str), String> {
    let inner = s
        .strip_prefix('"')
        .ok_or_else(|| format!("YAML error at line {line_no}: expected opening double quote"))?;
    let mut out = String::new();
    let mut chars = inner.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &inner[idx + 1..])),
            '\\' => {
                let Some((_, esc)) = chars.next() else {
                    return Err(format!(
                        "YAML error at line {line_no}: trailing backslash in double-quoted string"
                    ));
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    'a' => out.push('\x07'),
                    'b' => out.push('\x08'),
                    'v' => out.push('\x0b'),
                    'f' => out.push('\x0c'),
                    'e' => out.push('\x1b'),
                    ' ' => out.push(' '),
                    'x' => out.push(parse_hex_escape(&mut chars, 2, line_no)?),
                    'u' => out.push(parse_hex_escape(&mut chars, 4, line_no)?),
                    'U' => out.push(parse_hex_escape(&mut chars, 8, line_no)?),
                    other => {
                        return Err(format!(
                            "YAML error at line {line_no}: unknown escape sequence \\{other}"
                        ));
                    }
                }
            }
            _ => out.push(ch),
        }
    }
    Err(format!(
        "YAML error at line {line_no}: unterminated double-quoted string"
    ))
}

fn parse_hex_escape(
    chars: &mut std::str::CharIndices<'_>,
    digits: usize,
    line_no: usize,
) -> Result<char, String> {
    let mut hex = String::with_capacity(digits);
    for _ in 0..digits {
        let Some((_, c)) = chars.next() else {
            return Err(format!(
                "YAML error at line {line_no}: truncated hex escape"
            ));
        };
        hex.push(c);
    }
    let code = u32::from_str_radix(&hex, 16)
        .map_err(|_| format!("YAML error at line {line_no}: invalid hex escape {hex:?}"))?;
    char::from_u32(code)
        .ok_or_else(|| format!("YAML error at line {line_no}: invalid Unicode scalar U+{hex}"))
}

fn parse_int(s: &str) -> Option<i64> {
    if let Some(hex) = s.strip_prefix("0x") {
        return i64::from_str_radix(hex, 16).ok();
    }
    if let Some(oct) = s.strip_prefix("0o") {
        return i64::from_str_radix(oct, 8).ok();
    }
    // Disallow leading plus-only or underscore or leading zeros like "0123" (keep octal/strings clean)
    let digits = s
        .strip_prefix('-')
        .or_else(|| s.strip_prefix('+'))
        .unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    s.parse::<i64>().ok()
}

fn parse_plain_scalar(s: &str) -> Value {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ => {
            if let Some(n) = parse_int(s) {
                return Value::Number(n.into());
            }
            if (s.contains('.') || s.contains('e') || s.contains('E'))
                && !s.contains(':')
                && !s.contains('/')
                && let Ok(f) = s.parse::<f64>()
                && f.is_finite()
                && let Some(num) = Number::from_f64(f)
            {
                return Value::Number(num);
            }
            Value::String(s.to_string())
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_kubeconfig_yaml_accurately() {
        let kubeconfig = r#"
apiVersion: v1
kind: Config
clusters:
- name: prod-eks
  cluster:
    server: https://10.0.0.1:6443
    certificate-authority-data: LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0t
users:
- name: m9-sa
  user:
    token: eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig
contexts:
- name: default
  context:
    cluster: prod-eks
    user: m9-sa
current-context: default
"#;
        let doc = parse_yaml(kubeconfig).unwrap();
        assert_eq!(
            doc.pointer("/clusters/0/cluster/server")
                .and_then(Value::as_str),
            Some("https://10.0.0.1:6443")
        );
        assert_eq!(
            doc.pointer("/clusters/0/cluster/certificate-authority-data")
                .and_then(Value::as_str),
            Some("LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0t")
        );
        assert_eq!(
            doc.pointer("/users/0/user/token").and_then(Value::as_str),
            Some("eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig")
        );
    }

    #[test]
    fn parses_gatekeeper_constraint_template_with_literal_rego_v1() {
        let yaml = r#"
apiVersion: templates.gatekeeper.sh/v1
kind: ConstraintTemplate
metadata:
  name: k8srequiredlabels
  annotations:
    description: Requires all resources to contain specified labels.
spec:
  crd:
    spec:
      names:
        kind: K8sRequiredLabels
      validation:
        openAPIV3Schema:
          type: object
          properties: {}
  targets:
    - target: admission.k8s.gatekeeper.sh
      code:
        - engine: Rego
          source:
            version: "v1"
            rego: |
              package k8srequiredlabels

              # comment inside rego must be preserved!
              violation contains {"msg": msg} if {
                provided := {label | input.review.object.metadata.labels[label]}
                count(provided) == 0
                msg := "missing labels"
              }
"#;
        let doc = parse_yaml(yaml).unwrap();
        assert_eq!(doc["apiVersion"], "templates.gatekeeper.sh/v1");
        assert_eq!(doc["metadata"]["name"], "k8srequiredlabels");
        assert_eq!(
            doc["spec"]["crd"]["spec"]["names"]["kind"],
            "K8sRequiredLabels"
        );
        assert_eq!(
            doc["spec"]["crd"]["spec"]["validation"]["openAPIV3Schema"]["properties"],
            json!({})
        );
        assert_eq!(
            doc["spec"]["targets"][0]["code"][0]["source"]["version"],
            "v1"
        );
        let rego = doc["spec"]["targets"][0]["code"][0]["source"]["rego"]
            .as_str()
            .unwrap();
        assert!(rego.starts_with(
            "package k8srequiredlabels\n\n# comment inside rego must be preserved!\n"
        ));
        assert!(rego.contains("violation contains {\"msg\": msg} if {"));
        assert!(rego.ends_with("}\n"));
    }

    #[test]
    fn parses_multi_document_k8s_manifests_with_flow_and_comments() {
        let multi = r#"
---
# First document: ConfigMap
apiVersion: v1
kind: ConfigMap
metadata:
  name: cfg # inline comment
  labels: {app: "m9-dash", tier: 'control-plane', enabled: true, replicas: 3}
data:
  url: "https://example.com:8443/path#anchor"
  single: 'it''s a test'
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  replicas: 2
  template:
    spec:
      containers:
        - name: web
          image: ghcr.io/m9sweeper/dash:2.0.0-alpha.1
          securityContext:
            readOnlyRootFilesystem: true
            capabilities:
              drop: ["ALL"]
...
"#;
        let docs = parse_yaml_documents(multi).unwrap();
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0]["kind"], "ConfigMap");
        assert_eq!(docs[0]["metadata"]["name"], "cfg");
        assert_eq!(docs[0]["metadata"]["labels"]["app"], "m9-dash");
        assert_eq!(docs[0]["metadata"]["labels"]["tier"], "control-plane");
        assert_eq!(docs[0]["metadata"]["labels"]["enabled"], true);
        assert_eq!(docs[0]["metadata"]["labels"]["replicas"], 3);
        assert_eq!(
            docs[0]["data"]["url"],
            "https://example.com:8443/path#anchor"
        );
        assert_eq!(docs[0]["data"]["single"], "it's a test");
        assert_eq!(docs[1]["kind"], "Deployment");
        assert_eq!(docs[1]["spec"]["replicas"], 2);
        assert_eq!(
            docs[1]["spec"]["template"]["spec"]["containers"][0]["securityContext"]["capabilities"]
                ["drop"],
            json!(["ALL"])
        );
    }

    #[test]
    fn parses_block_scalar_chomping_and_folded_variants() {
        let yaml = "clip: |\n  a\n  b\n\nstrip: |-\n  a\n  b\n\nkeep: |+\n  a\n\nfolded: >-\n  hello\n  world\n\n  next para\n";
        let doc = parse_yaml(yaml).unwrap();
        assert_eq!(doc["clip"], "a\nb\n");
        assert_eq!(doc["strip"], "a\nb");
        assert_eq!(doc["keep"], "a\n\n");
        assert_eq!(doc["folded"], "hello world\nnext para");
    }

    #[test]
    fn parses_anchors_merge_keys_tags_and_json_subset() {
        let yaml = r#"
defaults: &def
  runAsNonRoot: true
  port: !!str 8080
service:
  <<: *def
  name: api
"#;
        let doc = parse_yaml(yaml).unwrap();
        assert_eq!(doc["service"]["runAsNonRoot"], true);
        assert_eq!(doc["service"]["port"], "8080");
        assert_eq!(doc["service"]["name"], "api");

        // JSON is valid YAML 1.2
        let json_doc = parse_yaml(r#"{"kind":"Pod","metadata":{"name":"j1"}}"#).unwrap();
        assert_eq!(json_doc["kind"], "Pod");
    }

    #[test]
    fn rejects_invalid_yaml_and_excessive_nesting() {
        assert!(parse_yaml("a:\n\tb: 1\n").is_err());
        assert!(parse_yaml("a: \"unterminated\n").is_err());
        assert!(parse_yaml("a: [1, 2\n").is_err());
        // Adversarial deep nesting exceeds MAX_DEPTH without overflowing stack
        let deep = "[".repeat(120) + &"]".repeat(120);
        assert!(parse_yaml(&deep).is_err());
    }
}
