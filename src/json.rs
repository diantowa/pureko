//! Compact JSON writer for scan previews (`--json`) and `trace --json`.
//!
//! Hand-written on purpose: pureko only emits a handful of flat shapes, so avoiding a
//! general-purpose serialiser keeps the binary small and startup memory low.

use crate::growth::Grown;
use crate::model::{Item, tilde};
use anyhow::{Context, Result, bail, ensure};
use std::fmt::Write as _;
use std::path::Path;

/// Current scan preview schema version.
pub const SCAN_SCHEMA: u32 = 1;

/// Encodes a string as a JSON string literal, escaping quotes, backslashes and control characters
/// (so terminal escape codes inside file names can never reach a terminal raw).
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Encodes an optional string as `"..."` or `null`.
pub fn opt_string(s: Option<&str>) -> String {
    s.map_or_else(|| "null".to_string(), string)
}

/// Encodes an optional unsigned integer as a JSON number or `null`.
pub fn opt_u64(n: Option<u64>) -> String {
    n.map_or_else(|| "null".to_string(), |v| v.to_string())
}

/// Formats a full scan preview (`pureko -n --json`, `pureko dev -n --json`, `pureko junk -n --json`)
/// as a single JSON object.
pub fn scan_preview(items: &[Item], grown: &[Grown], notices: &[String], free_bytes: Option<u64>, home: &Path) -> String {
    let mut preselected_bytes: u64 = 0;
    let mut preselected_count: usize = 0;
    let mut pick_yourself_bytes: u64 = 0;
    let mut pick_yourself_count: usize = 0;
    let mut blocked_bytes: u64 = 0;
    let mut blocked_count: usize = 0;
    let mut unknown_size = false;

    for item in items {
        if item.blocked.is_some() {
            blocked_bytes = blocked_bytes.saturating_add(item.bytes);
            blocked_count += 1;
        } else if item.preselected() {
            preselected_bytes = preselected_bytes.saturating_add(item.bytes);
            preselected_count += 1;
            unknown_size |= item.unknown_size;
        } else {
            pick_yourself_bytes = pick_yourself_bytes.saturating_add(item.bytes);
            pick_yourself_count += 1;
            unknown_size |= item.unknown_size;
        }
    }

    let item_rows: Vec<String> = items
        .iter()
        .map(|item| {
            let loses = item.loses();
            let path_str = item.path.display().to_string();
            let display_path = tilde(&item.path, home);
            format!(
                concat!(
                    "{{\"category\":{},\"category_title\":{},\"label\":{},\"path\":{},\"display_path\":{},",
                    "\"detail\":{},\"bytes\":{},\"size\":{},\"approx\":{},\"unknown_size\":{},",
                    "\"action\":{},\"tier\":{},\"risk\":{},\"preselected\":{},",
                    "\"what\":{},\"why\":{},\"comes_back\":{},\"loses\":{},\"blocked\":{}}}"
                ),
                string(item.category.slug()),
                string(item.category.title()),
                string(&item.label),
                string(&path_str),
                string(&display_path),
                string(&item.detail),
                item.bytes,
                string(&item.size()),
                item.approx,
                item.unknown_size,
                string(item.action.slug()),
                item.risk.tier(),
                string(item.risk.slug()),
                item.preselected(),
                string(&item.explain.what),
                string(&item.explain.why),
                string(&item.explain.comes_back),
                opt_string(loses.as_deref()),
                opt_string(item.blocked.as_deref()),
            )
        })
        .collect();

    let grown_rows: Vec<String> = grown
        .iter()
        .map(|g| {
            let path_str = g.path.display().to_string();
            let display_path = tilde(&g.path, home);
            format!(
                "{{\"path\":{},\"display_path\":{},\"bytes\":{},\"grew_bytes\":{},\"secs\":{}}}",
                string(&path_str),
                string(&display_path),
                g.bytes,
                g.grew,
                g.secs,
            )
        })
        .collect();

    let tips = if crate::scan::dev::needs_cargo_tip(items) { vec![string(crate::scan::dev::CARGO_TIP)] } else { Vec::new() };
    let notice_rows: Vec<String> = notices.iter().map(|n| string(n)).collect();

    format!(
        concat!(
            "{{\"schema\":{},\"os\":{},\"free_bytes\":{},",
            "\"summary\":{{\"preselected_bytes\":{},\"preselected_count\":{},",
            "\"pick_yourself_bytes\":{},\"pick_yourself_count\":{},",
            "\"blocked_bytes\":{},\"blocked_count\":{},\"unknown_size\":{}}},",
            "\"items\":[{}],\"grown\":[{}],\"tips\":[{}],\"notices\":[{}]}}"
        ),
        SCAN_SCHEMA,
        string(crate::platform::TEXT.os),
        opt_u64(free_bytes),
        preselected_bytes,
        preselected_count,
        pick_yourself_bytes,
        pick_yourself_count,
        blocked_bytes,
        blocked_count,
        unknown_size,
        item_rows.join(","),
        grown_rows.join(","),
        tips.join(","),
        notice_rows.join(","),
    )
}

// --- Minimal, spec-compliant, order-preserving JSON DOM ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        let Value::Object(pairs) = self else { return None };
        pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Number(n) => n.parse::<u64>().ok(),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Object(pairs) => Some(pairs.as_slice()),
            _ => None,
        }
    }

    pub fn ensure_object_field(&mut self, key: &str) -> Result<&mut Value> {
        let Value::Object(pairs) = self else { bail!("expected JSON object") };
        if let Some(pos) = pairs.iter().position(|(k, _)| k == key) {
            let entry = &mut pairs[pos].1;
            ensure!(matches!(entry, Value::Object(_)), "field `{key}` is not a JSON object");
            return Ok(entry);
        }
        pairs.push((key.to_string(), Value::Object(Vec::new())));
        pairs.last_mut().map(|(_, v)| v).context("unreachable empty object")
    }

    pub fn ensure_array_field(&mut self, key: &str) -> Result<&mut Vec<Value>> {
        let Value::Object(pairs) = self else { bail!("expected JSON object") };
        if let Some(pos) = pairs.iter().position(|(k, _)| k == key) {
            let Value::Array(arr) = &mut pairs[pos].1 else { bail!("field `{key}` is not a JSON array") };
            return Ok(arr);
        }
        pairs.push((key.to_string(), Value::Array(Vec::new())));
        match pairs.last_mut().map(|(_, v)| v) {
            Some(Value::Array(arr)) => Ok(arr),
            _ => bail!("expected JSON array"),
        }
    }

    pub fn get_object_field_mut(&mut self, key: &str) -> Option<&mut Value> {
        let Value::Object(pairs) = self else { return None };
        let (_, val) = pairs.iter_mut().find(|(k, _)| k == key)?;
        matches!(val, Value::Object(_)).then_some(val)
    }

    pub fn get_array_field_mut(&mut self, key: &str) -> Option<&mut Vec<Value>> {
        let Value::Object(pairs) = self else { return None };
        let (_, val) = pairs.iter_mut().find(|(k, _)| k == key)?;
        match val {
            Value::Array(arr) => Some(arr),
            _ => None,
        }
    }
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
}

pub fn parse(text: &str) -> Result<Value> {
    let mut p = Parser { src: text.as_bytes(), pos: 0 };
    let val = p.value(64)?;
    p.ws();
    ensure!(p.pos == p.src.len(), "trailing characters at byte {}", p.pos);
    Ok(val)
}

impl Parser<'_> {
    fn ws(&mut self) {
        while let Some(&b) = self.src.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure!(depth > 0, "JSON nested too deeply");
        self.ws();
        match self.peek() {
            Some(b'{') => self.object(depth - 1),
            Some(b'[') => self.array(depth - 1),
            Some(b'"') => self.string().map(Value::String),
            Some(b't') => self.literal(b"true").map(|()| Value::Bool(true)),
            Some(b'f') => self.literal(b"false").map(|()| Value::Bool(false)),
            Some(b'n') => self.literal(b"null").map(|()| Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number().map(Value::Number),
            _ => bail!("unexpected token at byte {}", self.pos),
        }
    }

    fn literal(&mut self, expected: &[u8]) -> Result<()> {
        let end = self.pos + expected.len();
        ensure!(self.src.get(self.pos..end) == Some(expected), "invalid literal at byte {}", self.pos);
        self.pos = end;
        Ok(())
    }

    fn object(&mut self, depth: usize) -> Result<Value> {
        self.pos += 1;
        self.ws();
        let mut pairs = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(pairs));
        }
        loop {
            self.ws();
            ensure!(self.peek() == Some(b'"'), "expected string key at byte {}", self.pos);
            let key = self.string()?;
            self.ws();
            ensure!(self.peek() == Some(b':'), "expected ':' at byte {}", self.pos);
            self.pos += 1;
            let val = self.value(depth)?;
            pairs.push((key, val));
            self.ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(pairs));
                }
                _ => bail!("expected ',' or '}}' at byte {}", self.pos),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value> {
        self.pos += 1;
        self.ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => bail!("expected ',' or ']' at byte {}", self.pos),
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.src.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.src.get(self.pos).context("unterminated escape")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            ensure!(self.src.get(self.pos..self.pos + 2) == Some(b"\\u"), "unpaired surrogate at byte {}", self.pos);
                            self.pos += 2;
                            let low = self.hex4()?;
                            ensure!((0xDC00..=0xDFFF).contains(&low), "invalid low surrogate");
                            let cp = 0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            let c = char::from_u32(cp).context("invalid unicode scalar")?;
                            out.push(c);
                        } else {
                            let c = char::from_u32(u32::from(code)).context("invalid unicode scalar")?;
                            out.push(c);
                        }
                    }
                    _ => bail!("invalid escape at byte {}", self.pos),
                }
            } else {
                ensure!(b >= 0x20, "unescaped control character at byte {}", self.pos);
                let rest = std::str::from_utf8(self.src.get(self.pos..).unwrap_or_default()).context("invalid UTF-8")?;
                let c = rest.chars().next().context("unexpected EOF")?;
                out.push(c);
                self.pos += c.len_utf8();
            }
        }
        bail!("unterminated string")
    }

    fn hex4(&mut self) -> Result<u16> {
        let slice = self.src.get(self.pos..self.pos + 4).context("short \\u escape")?;
        let text = std::str::from_utf8(slice).context("invalid \\u escape")?;
        let val = u16::from_str_radix(text, 16).context("invalid hex in \\u escape")?;
        self.pos += 4;
        Ok(val)
    }

    fn number(&mut self) -> Result<String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => bail!("invalid number at byte {}", self.pos),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            ensure!(self.peek().is_some_and(|b| b.is_ascii_digit()), "expected digit after '.'");
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            ensure!(self.peek().is_some_and(|b| b.is_ascii_digit()), "expected digit in exponent");
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let slice = self.src.get(start..self.pos).context("number slice out of range")?;
        Ok(std::str::from_utf8(slice).context("invalid number UTF-8")?.to_string())
    }
}

pub fn format(val: &Value, indent: usize) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.clone(),
        Value::String(s) => string(s),
        Value::Array(items) if items.is_empty() => "[]".to_string(),
        Value::Array(items) => {
            let mut out = String::from("[\n");
            let pad = " ".repeat(indent + 2);
            for (i, item) in items.iter().enumerate() {
                let _ = write!(out, "{pad}{}", format(item, indent + 2));
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            let _ = write!(out, "{}]", " ".repeat(indent));
            out
        }
        Value::Object(pairs) if pairs.is_empty() => "{}".to_string(),
        Value::Object(pairs) => {
            let mut out = String::from("{\n");
            let pad = " ".repeat(indent + 2);
            for (i, (k, v)) in pairs.iter().enumerate() {
                let _ = write!(out, "{pad}{}: {}", string(k), format(v, indent + 2));
                if i + 1 < pairs.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            let _ = write!(out, "{}}}", " ".repeat(indent));
            out
        }
    }
}

/// Compact single-line JSON rendering of a `Value` (used when scanning tool inputs for paths).
pub fn compact(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.clone(),
        Value::String(s) => string(s),
        Value::Array(items) => format!("[{}]", items.iter().map(compact).collect::<Vec<_>>().join(",")),
        Value::Object(pairs) => {
            format!("{{{}}}", pairs.iter().map(|(k, v)| format!("{}:{}", string(k), compact(v))).collect::<Vec<_>>().join(","))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Category, Risk, SIGNED_OUT_ON_REINSTALL};
    use std::path::PathBuf;

    #[test]
    fn escapes_control_characters_and_quotes() {
        assert_eq!(string("a\"b\\c\nd\r\t\u{1b}[2J"), "\"a\\\"b\\\\c\\nd\\r\\t\\u001b[2J\"");
    }

    #[test]
    fn scan_preview_sums_tiers_and_blocked_separately() {
        let home = PathBuf::from("/Users/me");
        let mut free_item =
            Item::new(Category::App, "wonder-client-updater", home.join("Library/Caches/wonder-client-updater"), Action::Remove)
                .with_detail("~/Library/Caches")
                .with_explain("Downloaded update files for wonder-client", "Staged by auto-updater.", "Downloaded again on next check.");
        free_item.bytes = 1_600_000_000;

        let mut costs_item =
            Item::new(Category::Leftovers, "Ardia · app data", home.join("Library/Application Support/Ardia"), Action::Remove)
                .with_detail("com.ardia.browser");
        costs_item.bytes = 700_000_000;
        costs_item.risk = Risk::Costs(SIGNED_OUT_ON_REINSTALL);

        let mut yours_item = Item::new(Category::Installers, "setup.dmg", home.join("Downloads/setup.dmg"), Action::Trash);
        yours_item.bytes = 200_000_000;

        let mut blocked_item = Item::new(Category::App, "net.imput.helium", home.join("Library/Caches/net.imput.helium"), Action::Remove);
        blocked_item.bytes = 2_000_000_000;
        blocked_item.blocked = Some("quit Helium first".to_string());

        let grown = [Grown { path: home.join(".gemini/logs"), bytes: 6_000_000_000, grew: 5_000_000_000, secs: 3600 }];

        let out = scan_preview(&[free_item, costs_item, yours_item, blocked_item], &grown, &[], Some(45_000_000_000), &home);

        assert!(out.contains("\"schema\":1"));
        assert!(out.contains("\"free_bytes\":45000000000"));
        assert!(out.contains("\"preselected_bytes\":1600000000,\"preselected_count\":1"));
        assert!(out.contains("\"pick_yourself_bytes\":900000000,\"pick_yourself_count\":2"));
        assert!(out.contains("\"blocked_bytes\":2000000000,\"blocked_count\":1"));
        assert!(out.contains("\"tier\":1,\"risk\":\"free\",\"preselected\":true"));
        assert!(out.contains("\"tier\":2,\"risk\":\"costs\",\"preselected\":false"));
        assert!(out.contains("\"loses\":\"sign-in lost if you reinstall\""));
        assert!(out.contains("\"tier\":3,\"risk\":\"yours\",\"preselected\":false"));
        assert!(out.contains("\"blocked\":\"quit Helium first\""));
        assert!(out.contains("\"grew_bytes\":5000000000"));
    }

    #[test]
    fn empty_scan_is_still_valid_json() {
        let out = scan_preview(&[], &[], &[], None, Path::new("/home/me"));
        assert!(out.starts_with("{\"schema\":1,"));
        assert!(out.contains("\"free_bytes\":null"));
        assert!(out.contains("\"items\":[],\"grown\":[],\"tips\":[],\"notices\":[]}"));
    }
}
