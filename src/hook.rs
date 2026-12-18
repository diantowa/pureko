//! Opt-in Claude Code `SessionStart` hook and `permissions.ask` guardrails (`pureko skill --hook`).
//!
//! Reads and edits `~/.claude/settings.json` with a small order-preserving JSON DOM so every
//! existing setting, hook, plugin and key order is kept intact, without adding `serde_json`.

use crate::json;
use crate::model::tilde;
use anyhow::{Context, Result, bail, ensure};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;

const HOOK_MARKER: &str = "pureko check --hook";
const HOOK_COMMAND: &str = "/bin/sh -c 'command -v pureko >/dev/null 2>&1 && pureko check --hook || true'";

/// Claude Code permission patterns that force a confirmation prompt before destructive pureko runs.
const ASK_RULES: [&str; 5] =
    ["Bash(pureko delete*)", "Bash(pureko trash*)", "Bash(pureko cut*)", "Bash(pureko *--yes*)", "Bash(pureko *-y*)"];

#[derive(Debug, PartialEq, Eq)]
pub enum HookOutcome {
    Installed,
    Current,
    Removed,
    Absent,
    NoClaude,
}

/// Installs (or verifies) pureko's `SessionStart` hook and `permissions.ask` rules in
/// `~/.claude/settings.json`.
pub fn install_claude(home: &Path) -> Result<HookOutcome> {
    let claude_dir = home.join(".claude");
    if !claude_dir.is_dir() {
        return Ok(HookOutcome::NoClaude);
    }
    let settings_path = claude_dir.join("settings.json");
    let mut root = read_settings(&settings_path)?;
    let changed = add_to_settings(&mut root)?;
    if !changed {
        return Ok(HookOutcome::Current);
    }
    write_settings(&settings_path, &root).with_context(|| format!("can't update {}", tilde(&settings_path, home)))?;
    Ok(HookOutcome::Installed)
}

/// Removes pureko's `SessionStart` hook and `permissions.ask` rules from `~/.claude/settings.json`,
/// leaving every other setting untouched.
pub fn remove_claude(home: &Path) -> Result<HookOutcome> {
    let settings_path = home.join(".claude/settings.json");
    if !settings_path.is_file() {
        return Ok(HookOutcome::Absent);
    }
    let mut root = read_settings(&settings_path)?;
    let changed = remove_from_settings(&mut root)?;
    if !changed {
        return Ok(HookOutcome::Absent);
    }
    write_settings(&settings_path, &root).with_context(|| format!("can't update {}", tilde(&settings_path, home)))?;
    Ok(HookOutcome::Removed)
}

fn read_settings(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(Value::Object(Vec::new()));
    }
    let text = fs::read_to_string(path).with_context(|| format!("can't read {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(Value::Object(Vec::new()));
    }
    let val = parse_json(&text).with_context(|| format!("{} is not valid JSON; leaving it untouched", path.display()))?;
    ensure!(matches!(val, Value::Object(_)), "{} must contain a JSON object", path.display());
    Ok(val)
}

fn write_settings(path: &Path, val: &Value) -> Result<()> {
    let parent = path.parent().context("settings path has no parent")?;
    let aside = parent.join(format!(".settings.json.pureko.{}", std::process::id()));
    let _ = fs::remove_file(&aside);
    let mut rendered = format_json(val, 0);
    rendered.push('\n');
    let res = (|| -> Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&aside)?;
        out.write_all(rendered.as_bytes())?;
        out.sync_all()?;
        fs::rename(&aside, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&aside);
    }
    res
}

fn add_to_settings(root: &mut Value) -> Result<bool> {
    let mut changed = false;

    // 1. hooks.SessionStart
    let hooks_obj = root.ensure_object_field("hooks")?;
    let session_start = hooks_obj.ensure_array_field("SessionStart")?;
    let already_hooked = session_start.iter().any(is_pureko_hook_entry);
    if !already_hooked {
        let hook_cmd = Value::Object(vec![
            ("type".into(), Value::String("command".into())),
            ("command".into(), Value::String(HOOK_COMMAND.into())),
            ("timeout".into(), Value::Number("5".into())),
        ]);
        let entry = Value::Object(vec![("hooks".into(), Value::Array(vec![hook_cmd]))]);
        session_start.push(entry);
        changed = true;
    }

    // 2. permissions.ask
    let perms_obj = root.ensure_object_field("permissions")?;
    let ask_arr = perms_obj.ensure_array_field("ask")?;
    for rule in ASK_RULES {
        let exists = ask_arr.iter().any(|v| matches!(v, Value::String(s) if s == rule));
        if !exists {
            ask_arr.push(Value::String(rule.into()));
            changed = true;
        }
    }

    Ok(changed)
}

fn remove_from_settings(root: &mut Value) -> Result<bool> {
    let mut changed = false;

    if let Some(hooks) = root.get_object_field_mut("hooks")
        && let Some(session_start) = hooks.get_array_field_mut("SessionStart")
    {
        let before = session_start.len();
        session_start.retain(|e| !is_pureko_hook_entry(e));
        if session_start.len() != before {
            changed = true;
        }
    }

    if let Some(perms) = root.get_object_field_mut("permissions")
        && let Some(ask_arr) = perms.get_array_field_mut("ask")
    {
        let before = ask_arr.len();
        ask_arr.retain(|v| !matches!(v, Value::String(s) if ASK_RULES.contains(&s.as_str())));
        if ask_arr.len() != before {
            changed = true;
        }
    }

    Ok(changed)
}

fn is_pureko_hook_entry(entry: &Value) -> bool {
    let Value::Object(pairs) = entry else { return false };
    let Some((_, Value::Array(hooks))) = pairs.iter().find(|(k, _)| k == "hooks") else { return false };
    hooks.iter().any(|h| {
        let Value::Object(hp) = h else { return false };
        hp.iter().any(|(k, v)| k == "command" && matches!(v, Value::String(s) if s.contains(HOOK_MARKER)))
    })
}

// --- Minimal, spec-compliant, order-preserving JSON DOM ---

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    fn ensure_object_field(&mut self, key: &str) -> Result<&mut Value> {
        let Value::Object(pairs) = self else { bail!("expected JSON object") };
        if let Some(pos) = pairs.iter().position(|(k, _)| k == key) {
            let entry = &mut pairs[pos].1;
            ensure!(matches!(entry, Value::Object(_)), "field `{key}` is not a JSON object");
            return Ok(entry);
        }
        pairs.push((key.to_string(), Value::Object(Vec::new())));
        pairs.last_mut().map(|(_, v)| v).context("unreachable empty object")
    }

    fn ensure_array_field(&mut self, key: &str) -> Result<&mut Vec<Value>> {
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

    fn get_object_field_mut(&mut self, key: &str) -> Option<&mut Value> {
        let Value::Object(pairs) = self else { return None };
        let (_, val) = pairs.iter_mut().find(|(k, _)| k == key)?;
        matches!(val, Value::Object(_)).then_some(val)
    }

    fn get_array_field_mut(&mut self, key: &str) -> Option<&mut Vec<Value>> {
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

fn parse_json(text: &str) -> Result<Value> {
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
        self.pos += 1; // '{'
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
        self.pos += 1; // '['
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
        self.pos += 1; // '"'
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

fn format_json(val: &Value, indent: usize) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.clone(),
        Value::String(s) => json::string(s),
        Value::Array(items) if items.is_empty() => "[]".to_string(),
        Value::Array(items) => {
            let mut out = String::from("[\n");
            let pad = " ".repeat(indent + 2);
            for (i, item) in items.iter().enumerate() {
                let _ = write!(out, "{pad}{}", format_json(item, indent + 2));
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
                let _ = write!(out, "{pad}{}: {}", json::string(k), format_json(v, indent + 2));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;

    #[test]
    fn installs_is_idempotent_and_removes_cleanly_preserving_existing_settings() {
        let home = TempHome::new("claude-hook");
        let claude = home.dir(".claude");
        let existing = r#"{
  "model": "claude-sonnet-4",
  "permissions": {
    "allow": ["Read"],
    "defaultMode": "default"
  },
  "hooks": {
    "SessionStart": [
      {
        "matcher": "startup",
        "hooks": [
          {
            "type": "command",
            "command": "echo hi",
            "timeout": 5
          }
        ]
      }
    ]
  },
  "extra": [true, false, null, -1.5e2, "unicode \u00e9"]
}"#;
        fs::write(claude.join("settings.json"), existing).unwrap();

        assert_eq!(install_claude(home.path()).unwrap(), HookOutcome::Installed);
        assert_eq!(install_claude(home.path()).unwrap(), HookOutcome::Current);

        let after_install = fs::read_to_string(claude.join("settings.json")).unwrap();
        assert!(after_install.contains("pureko check --hook"));
        assert!(after_install.contains("Bash(pureko delete*)"));
        assert!(after_install.contains("\"echo hi\""));
        assert!(after_install.contains("\"claude-sonnet-4\""));

        assert_eq!(remove_claude(home.path()).unwrap(), HookOutcome::Removed);
        assert_eq!(remove_claude(home.path()).unwrap(), HookOutcome::Absent);

        let after_remove = fs::read_to_string(claude.join("settings.json")).unwrap();
        assert!(!after_remove.contains("pureko check --hook"));
        assert!(!after_remove.contains("Bash(pureko delete*)"));
        assert!(after_remove.contains("\"echo hi\""));
        assert!(after_remove.contains("\"claude-sonnet-4\""));
        assert!(parse_json(&after_remove).is_ok());
    }
}
