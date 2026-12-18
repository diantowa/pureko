//! Counts-only AI-agent skill usage extractor and merger.
//!
//! Ported from `skill_usage.py`: reads local Claude Code (`~/.claude/projects/**/*.jsonl`) and
//! Codex (`~/.codex/sessions/**/*.jsonl`) session logs and counts explicit skill invocations:
//! - Claude `Skill` tool calls (`name == "Skill"`, `input.skill`)
//! - Claude user `<command-name>/?...</command-name>` slash commands
//! - Claude `Read` / `Bash` tool calls opening `skills/<name>/SKILL.md`
//! - Codex `function_call` / `custom_tool_call` / `local_shell_call` opening `skills/<name>/SKILL.md`
//!
//! Skill listings inside system or developer prompts are ignored.
//! Saves counts, dates and agent names only (never prompt text, file contents, or message bodies)
//! to `platform::data_dir(home)/skill-usage.json`, merging with any previous summary without
//! double-counting already-scanned sessions.

use crate::history;
use crate::json::{self, Value};
use crate::model::{Item, tilde};
use crate::platform;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "skill-usage.json";
const USAGE_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillStats {
    pub uses: u64,
    pub sessions: u64,
    pub projects: u64,
    pub last_used: String,
    pub agents: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct UsageSummary {
    pub skills: BTreeMap<String, SkillStats>,
    /// Opaque session filenames and the byte offset already scanned, so repeat runs never double-count.
    seen_sessions: BTreeMap<String, u64>,
    /// Non-reversible 64-bit hashes of distinct project dirs seen per skill (no paths stored).
    seen_projects: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveReport {
    pub path: PathBuf,
    pub total_skills: usize,
    pub new_uses: u64,
    pub new_sessions: usize,
}

/// Where pureko stores the merged counts-only skill usage summary (protected by `Guard::NEVER`).
pub fn summary_path(home: &Path) -> PathBuf {
    platform::data_dir(home).join(FILE)
}

/// Whether a cleanup list includes AI agent logs whose deletion warrants saving usage evidence.
pub fn has_agent_logs(items: &[Item], home: &Path) -> bool {
    let roots = [home.join(".codex"), home.join(".gemini"), home.join(".claude")];
    items.iter().any(|item| roots.iter().any(|r| platform::fold(&item.path).starts_with(platform::fold(r))))
}

/// Scans Claude Code and Codex logs, merges with any existing `skill-usage.json`, and atomically
/// saves the updated summary. Never errors when log folders are absent.
pub fn save_merged(home: &Path) -> Result<SaveReport> {
    let path = summary_path(home);
    let mut summary = load(&path);
    let (new_uses, new_sessions) = scan_into(home, &mut summary);
    write_atomic(&path, &summary)?;
    Ok(SaveReport { path, total_skills: summary.skills.len(), new_uses, new_sessions })
}

/// Runs `pureko skill --save-usage [--json]`.
pub fn run_cli(home: &Path, as_json: bool) -> Result<()> {
    let report = save_merged(home)?;
    if as_json {
        let text = fs::read_to_string(&report.path).unwrap_or_else(|_| "{}".to_string());
        println!("{text}");
    } else {
        println!(
            "Saved skill usage summary ({} skills, +{} new uses from {} sessions) to {}.",
            report.total_skills,
            report.new_uses,
            report.new_sessions,
            tilde(&report.path, home)
        );
    }
    Ok(())
}

/// Loads an existing summary if present and valid; returns an empty summary otherwise.
pub fn load(path: &Path) -> UsageSummary {
    let Ok(text) = fs::read_to_string(path) else { return UsageSummary::default() };
    let Ok(root) = json::parse(&text) else { return UsageSummary::default() };
    let mut out = UsageSummary::default();

    if let Some(skills_obj) = root.get("skills").and_then(Value::as_object) {
        for (name, val) in skills_obj {
            let uses = val.get("uses").and_then(Value::as_u64).unwrap_or(0);
            let sessions = val.get("sessions").and_then(Value::as_u64).unwrap_or(0);
            let projects = val.get("projects").and_then(Value::as_u64).unwrap_or(0);
            let last_used = val.get("last_used").and_then(Value::as_str).unwrap_or_default().to_string();
            let agents = val
                .get("agents")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            out.skills.insert(name.clone(), SkillStats { uses, sessions, projects, last_used, agents });
        }
    }
    if let Some(state) = root.get("state") {
        if let Some(sessions) = state.get("sessions").and_then(Value::as_object) {
            for (k, v) in sessions {
                if let Some(off) = v.as_u64() {
                    out.seen_sessions.insert(k.clone(), off);
                }
            }
        }
        if let Some(projs) = state.get("skill_projects").and_then(Value::as_object) {
            for (skill, arr) in projs {
                if let Some(items) = arr.as_array() {
                    let set: BTreeSet<String> = items.iter().filter_map(Value::as_str).map(str::to_string).collect();
                    out.seen_projects.insert(skill.clone(), set);
                }
            }
        }
    }
    out
}

fn write_atomic(path: &Path, summary: &UsageSummary) -> Result<()> {
    let dir = path.parent().context("usage path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let aside = dir.join(format!(".{FILE}.pureko.{}", std::process::id()));
    let _ = fs::remove_file(&aside);

    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let skills_pairs: Vec<(String, Value)> = summary
        .skills
        .iter()
        .map(|(name, st)| {
            let agents = st.agents.iter().cloned().map(Value::String).collect();
            (
                name.clone(),
                Value::Object(vec![
                    ("uses".into(), Value::Number(st.uses.to_string())),
                    ("sessions".into(), Value::Number(st.sessions.to_string())),
                    ("projects".into(), Value::Number(st.projects.to_string())),
                    ("last_used".into(), Value::String(st.last_used.clone())),
                    ("agents".into(), Value::Array(agents)),
                ]),
            )
        })
        .collect();

    let session_pairs: Vec<(String, Value)> =
        summary.seen_sessions.iter().map(|(k, v)| (k.clone(), Value::Number(v.to_string()))).collect();
    let proj_pairs: Vec<(String, Value)> =
        summary.seen_projects.iter().map(|(k, set)| (k.clone(), Value::Array(set.iter().cloned().map(Value::String).collect()))).collect();

    let root = Value::Object(vec![
        ("schema".into(), Value::Number(USAGE_SCHEMA.to_string())),
        ("updated_at".into(), Value::String(history::stamp(now))),
        ("skills".into(), Value::Object(skills_pairs)),
        (
            "state".into(),
            Value::Object(vec![("sessions".into(), Value::Object(session_pairs)), ("skill_projects".into(), Value::Object(proj_pairs))]),
        ),
    ]);

    let mut rendered = json::format(&root, 0);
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
    res.with_context(|| format!("can't write {}", path.display()))
}

struct SessionAccumulator<'a> {
    summary: &'a mut UsageSummary,
    session_skills: BTreeSet<String>,
    is_new_session: bool,
    new_uses: u64,
}

impl SessionAccumulator<'_> {
    fn hit(&mut self, raw_name: &str, agent: &str, cwd: &str, ts: &str) {
        let name = raw_name.rsplit(':').next().unwrap_or(raw_name);
        if name.is_empty() {
            return;
        }
        let stats = self.summary.skills.entry(name.to_string()).or_default();
        stats.uses = stats.uses.saturating_add(1);
        self.new_uses = self.new_uses.saturating_add(1);
        if self.is_new_session && self.session_skills.insert(name.to_string()) {
            stats.sessions = stats.sessions.saturating_add(1);
        }
        stats.agents.insert(agent.to_string());
        if !cwd.is_empty() {
            let hash = fnv1a64_hex(cwd);
            let seen = self.summary.seen_projects.entry(name.to_string()).or_default();
            if seen.insert(hash) {
                stats.projects = stats.projects.max(seen.len() as u64);
            }
        }
        let date = ts.get(..10).unwrap_or("");
        if date.len() == 10 && date > stats.last_used.as_str() {
            stats.last_used = date.to_string();
        }
    }
}

fn scan_into(home: &Path, summary: &mut UsageSummary) -> (u64, usize) {
    let mut new_uses = 0u64;
    let mut new_sessions = 0usize;

    let claude_root = home.join(".claude").join("projects");
    for file in collect_jsonl(&claude_root) {
        let (uses, counted) = scan_claude_file(&file, summary);
        new_uses = new_uses.saturating_add(uses);
        new_sessions += usize::from(counted);
    }

    let codex_root = home.join(".codex").join("sessions");
    for file in collect_jsonl(&codex_root) {
        let (uses, counted) = scan_codex_file(&file, summary);
        new_uses = new_uses.saturating_add(uses);
        new_sessions += usize::from(counted);
    }

    (new_uses, new_sessions)
}

fn scan_claude_file(path: &Path, summary: &mut UsageSummary) -> (u64, bool) {
    let Some(meta) = fs::symlink_metadata(path).ok().filter(fs::Metadata::is_file) else { return (0, false) };
    let file_len = meta.len();
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { return (0, false) };
    let session_key = format!("claude:{name}");
    let prev_offset = summary.seen_sessions.get(&session_key).copied().unwrap_or(0);
    if prev_offset == file_len {
        return (0, false);
    }
    let start_offset = if file_len > prev_offset { prev_offset } else { 0 };
    let Ok(mut file) = File::open(path) else { return (0, false) };
    if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
        return (0, false);
    }

    let mut acc = SessionAccumulator { summary, session_skills: BTreeSet::new(), is_new_session: start_offset == 0, new_uses: 0 };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else { break };
        if n == 0 {
            break;
        }
        line.clear();
        line.push_str(&String::from_utf8_lossy(&buf));
        if !line.contains("\"Skill\"") && !line.contains("command-name") && !line.contains("SKILL.md") {
            continue;
        }
        let Ok(obj) = json::parse(line.trim()) else { continue };
        let ts = obj.get("timestamp").and_then(Value::as_str).unwrap_or("");
        let cwd = obj.get("cwd").and_then(Value::as_str).unwrap_or("");
        let is_user = obj.get("type").and_then(Value::as_str) == Some("user");
        let Some(content) = obj.get("message").and_then(|m| m.get("content")) else { continue };

        if is_user && let Some(text) = content.as_str() {
            for cmd in extract_command_names(text) {
                acc.hit(&cmd, "claude", cwd, ts);
            }
        }
        if let Some(items) = content.as_array() {
            for item in items {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                if is_user
                    && kind == "text"
                    && let Some(text) = item.get("text").and_then(Value::as_str)
                {
                    for cmd in extract_command_names(text) {
                        acc.hit(&cmd, "claude", cwd, ts);
                    }
                }
                if kind != "tool_use" {
                    continue;
                }
                let tool_name = item.get("name").and_then(Value::as_str).unwrap_or("");
                let Some(input) = item.get("input") else { continue };
                if tool_name == "Skill" {
                    if let Some(skill) = input.get("skill").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        acc.hit(skill, "claude", cwd, ts);
                    }
                } else if matches!(tool_name, "Read" | "Bash") {
                    let serialized = json::compact(input);
                    for skill in extract_skill_paths(&serialized) {
                        acc.hit(&skill, "claude", cwd, ts);
                    }
                }
            }
        }
    }

    let uses = acc.new_uses;
    let counted = acc.is_new_session && uses > 0;
    summary.seen_sessions.insert(session_key, file_len);
    (uses, counted)
}

fn scan_codex_file(path: &Path, summary: &mut UsageSummary) -> (u64, bool) {
    let Some(meta) = fs::symlink_metadata(path).ok().filter(fs::Metadata::is_file) else { return (0, false) };
    let file_len = meta.len();
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { return (0, false) };
    let session_key = format!("codex:{name}");
    let prev_offset = summary.seen_sessions.get(&session_key).copied().unwrap_or(0);
    if prev_offset == file_len {
        return (0, false);
    }
    let start_offset = if file_len > prev_offset { prev_offset } else { 0 };
    let Ok(file) = File::open(path) else { return (0, false) };

    let mut acc = SessionAccumulator { summary, session_skills: BTreeSet::new(), is_new_session: start_offset == 0, new_uses: 0 };
    let mut reader = BufReader::new(file);
    let mut cwd = String::new();
    let mut offset = 0u64;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut buf) else { break };
        if n == 0 {
            break;
        }
        let line_start = offset;
        offset = offset.saturating_add(n as u64);
        let line = String::from_utf8_lossy(&buf);

        let is_meta = line.contains("session_meta") || line.contains("turn_context");
        let has_skill = line_start >= start_offset && line.contains("SKILL.md");
        if !is_meta && !has_skill {
            continue;
        }
        let Ok(obj) = json::parse(line.trim()) else { continue };
        let Some(payload) = obj.get("payload") else { continue };
        if matches!(obj.get("type").and_then(Value::as_str), Some("session_meta" | "turn_context"))
            && let Some(c) = payload.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty())
        {
            cwd = c.to_string();
        }
        if !has_skill {
            continue;
        }
        if !matches!(payload.get("type").and_then(Value::as_str), Some("function_call" | "custom_tool_call" | "local_shell_call")) {
            continue;
        }
        let Some(arg) = payload.get("arguments").or_else(|| payload.get("input")).or_else(|| payload.get("action")) else {
            continue;
        };
        let serialized = json::compact(arg);
        let ts = obj.get("timestamp").and_then(Value::as_str).unwrap_or("");
        for skill in extract_skill_paths(&serialized) {
            acc.hit(&skill, "codex", &cwd, ts);
        }
    }

    let uses = acc.new_uses;
    let counted = acc.is_new_session && uses > 0;
    summary.seen_sessions.insert(session_key, file_len);
    (uses, counted)
}

fn collect_jsonl(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk_jsonl(root, 0, &mut files);
    files.sort();
    files
}

fn walk_jsonl(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_jsonl(&path, depth + 1, out);
        } else if ft.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            out.push(path);
        }
    }
}

fn is_skill_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
}

/// Extracts every `<command-name>/?([A-Za-z0-9_.:-]+)</command-name>` occurrence.
fn extract_command_names(text: &str) -> Vec<String> {
    const OPEN: &str = "<command-name>";
    const CLOSE: &str = "</command-name>";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else { break };
        let body = after[..end].strip_prefix('/').unwrap_or(&after[..end]);
        if !body.is_empty() && body.bytes().all(is_skill_char) {
            out.push(body.to_string());
        }
        rest = &after[end + CLOSE.len()..];
    }
    out
}

/// Extracts unique skill names matching `skills/<name>/SKILL.md` (or Windows `skills\<name>\SKILL.md`).
fn extract_skill_paths(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 7 < bytes.len() {
        let Some(rel) = text.get(i..).and_then(|s| s.find("skills")) else { break };
        i += rel + 6;
        // Accept `/` or `\` or JSON-escaped `\\` separator.
        let sep_len = if text.get(i..).is_some_and(|s| s.starts_with('/')) {
            1
        } else if text.get(i..).is_some_and(|s| s.starts_with("\\\\")) {
            2
        } else if text.get(i..).is_some_and(|s| s.starts_with('\\')) {
            1
        } else {
            continue;
        };
        let name_start = i + sep_len;
        let mut name_end = name_start;
        while bytes.get(name_end).is_some_and(|&b| is_skill_char(b)) {
            name_end += 1;
        }
        if name_end == name_start {
            continue;
        }
        let after = text.get(name_end..).unwrap_or("");
        if (after.starts_with("/SKILL.md") || after.starts_with("\\SKILL.md") || after.starts_with("\\\\SKILL.md"))
            && let Some(name) = text.get(name_start..name_end)
        {
            out.insert(name.to_string());
            i = name_end;
        }
    }
    out
}

fn fnv1a64_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;

    #[test]
    fn extracts_skill_invocations_and_ignores_prompt_listings() {
        let home = TempHome::new("usage-extract");
        let claude_proj = home.dir(".claude/projects/demo");
        let claude_log = [
            // Prompt listing only — MUST NOT count!
            r#"{"type":"user","timestamp":"2026-12-10T10:00:00Z","cwd":"/proj/a","message":{"content":"Available skills: /Users/me/.agents/skills/unused-skill/SKILL.md"}}"#,
            // Slash command — counts!
            r#"{"type":"user","timestamp":"2026-12-10T10:01:00Z","cwd":"/proj/a","message":{"content":"<command-name>/plugin:diagnosing-bugs</command-name>"}}"#,
            // Skill tool call — counts!
            r#"{"type":"assistant","timestamp":"2026-12-11T10:02:00Z","cwd":"/proj/a","message":{"content":[{"type":"tool_use","name":"Skill","input":{"skill":"pureko"}}]}}"#,
            // Read tool opening SKILL.md — counts!
            r#"{"type":"assistant","timestamp":"2026-12-12T10:03:00Z","cwd":"/proj/b","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/Users/me/.agents/skills/grill-me/SKILL.md"}}]}}"#,
        ]
        .join("\n");
        fs::write(claude_proj.join("sess-1.jsonl"), format!("{claude_log}\n")).unwrap();

        let codex_dir = home.dir(".codex/sessions/2026/12");
        let codex_log = [
            r#"{"type":"session_meta","timestamp":"2026-12-13T08:00:00Z","payload":{"cwd":"/proj/b"}}"#,
            r#"{"type":"response_item","timestamp":"2026-12-13T08:01:00Z","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"cat ~/.agents/skills/pureko/SKILL.md\"}"}}"#,
        ]
        .join("\n");
        fs::write(codex_dir.join("codex-1.jsonl"), format!("{codex_log}\n")).unwrap();

        let first = save_merged(home.path()).unwrap();
        assert_eq!(first.total_skills, 3);
        assert_eq!(first.new_uses, 4);

        let loaded = load(&first.path);
        assert!(!loaded.skills.contains_key("unused-skill"), "prompt listings must never count");
        let pureko = loaded.skills.get("pureko").unwrap();
        assert_eq!(pureko.uses, 2);
        assert_eq!(pureko.sessions, 2);
        assert_eq!(pureko.projects, 2);
        assert_eq!(pureko.last_used, "2026-12-13");
        assert_eq!(pureko.agents, BTreeSet::from(["claude".into(), "codex".into()]));

        let bugs = loaded.skills.get("diagnosing-bugs").unwrap();
        assert_eq!(bugs.uses, 1);
        assert_eq!(bugs.last_used, "2026-12-10");

        // Running again on the same logs is idempotent (no double-counting).
        let second = save_merged(home.path()).unwrap();
        assert_eq!(second.new_uses, 0);
        assert_eq!(load(&second.path).skills.get("pureko").unwrap().uses, 2);

        // Delete the original logs and add one new session: old counts MUST survive and merge!
        fs::remove_dir_all(&claude_proj).unwrap();
        fs::remove_dir_all(&codex_dir).unwrap();
        let claude_proj2 = home.dir(".claude/projects/demo2");
        fs::write(
            claude_proj2.join("sess-2.jsonl"),
            "{\"type\":\"assistant\",\"timestamp\":\"2026-12-15T09:00:00Z\",\"cwd\":\"/proj/c\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Skill\",\"input\":{\"skill\":\"pureko\"}}]}}\n",
        )
        .unwrap();
        let third = save_merged(home.path()).unwrap();
        assert_eq!(third.new_uses, 1);
        let merged = load(&third.path);
        let pureko = merged.skills.get("pureko").unwrap();
        assert_eq!(pureko.uses, 3);
        assert_eq!(pureko.sessions, 3);
        assert_eq!(pureko.projects, 3);
        assert_eq!(pureko.last_used, "2026-12-15");

        // Never stores prompt text or file paths in the output JSON.
        let raw = fs::read_to_string(&third.path).unwrap();
        assert!(!raw.contains("Available skills"));
        assert!(!raw.contains("/proj/a"));
    }
}
