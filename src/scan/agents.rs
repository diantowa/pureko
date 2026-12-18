//! AI-agent skill and plugin storage hygiene:
//! - Old cached versions of Claude Code plugins under `~/.claude/plugins/cache`, using
//!   `installed_plugins.json` (never mtime) to determine which version is active (Tier 1).
//! - Leftover `.trash` folders under `~/.claude/skills/.trash` and `~/.claude/plugins/.trash` (Tier 1).
//! - Duplicate real-directory skill copies existing in both `~/.claude/skills/<name>` and
//!   `~/.agents/skills/<name>`, never picking a winner, with a content diff summary and lock
//!   provenance from `~/.agents/.skill-lock.json` (Tier 3 → Trash).
//! - Provenance audit (`audit`, `notices`, `provenance`) flagging manual/unmanaged skills and
//!   stale lock records without treating stale records as junk.

use super::{Ctx, children, is_real_dir, runs_from};
use crate::json::{self, Value};
use crate::model::{Action, Category, Item, Risk, tilde};
use crate::platform;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

const MAX_DIFF_DEPTH: usize = 8;
const MAX_DIFF_FILES: usize = 500;
const UNMANAGED_MSG: &str = "No record of where this came from; once removed, it's gone.";

/// A single entry from `~/.agents/.skill-lock.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockEntry {
    pub source: String,
    pub source_url: Option<String>,
    pub skill_folder_hash: Option<String>,
}

/// Parsed `~/.agents/.skill-lock.json`.
#[derive(Clone, Debug, Default)]
pub struct SkillLock {
    pub present: bool,
    pub skills: BTreeMap<String, LockEntry>,
}

impl SkillLock {
    pub fn load(home: &Path) -> Self {
        let path = home.join(".agents").join(".skill-lock.json");
        let Ok(text) = fs::read_to_string(&path) else { return Self::default() };
        let Ok(val) = json::parse(&text) else { return Self { present: true, skills: BTreeMap::new() } };
        let mut skills = BTreeMap::new();
        if let Some(entries) = val.get("skills").and_then(Value::as_object) {
            for (name, entry) in entries {
                let source = entry
                    .get("source")
                    .and_then(Value::as_str)
                    .or_else(|| entry.get("sourceUrl").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_string();
                let source_url = entry.get("sourceUrl").and_then(Value::as_str).map(str::to_string);
                let skill_folder_hash = entry.get("skillFolderHash").and_then(Value::as_str).map(str::to_string);
                skills.insert(name.clone(), LockEntry { source, source_url, skill_folder_hash });
            }
        }
        Self { present: true, skills }
    }

    pub fn reinstall_hint(&self, name: &str) -> Option<String> {
        let entry = self.skills.get(name)?;
        if entry.source.is_empty() {
            return None;
        }
        Some(format!("npx skills add {} -s {name}", entry.source))
    }
}

/// Provenance of a skill directory on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillProvenance {
    Managed,
    Unmanaged,
}

/// Non-junk audit of `~/.agents/skills` against `~/.agents/.skill-lock.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillAudit {
    pub managed: Vec<(String, String)>,
    pub unmanaged: Vec<String>,
    pub stale_lock: Vec<String>,
}

/// Inspects `~/.agents/skills` and `~/.agents/.skill-lock.json` for provenance and stale records.
pub fn audit(home: &Path) -> SkillAudit {
    let lock = SkillLock::load(home);
    let skills_dir = home.join(".agents").join("skills");
    let on_disk: BTreeSet<String> = children(&skills_dir)
        .into_iter()
        .filter(|(name, path)| !name.starts_with('.') && is_real_dir(path))
        .map(|(name, _)| name)
        .collect();

    let mut out = SkillAudit::default();
    for name in &on_disk {
        match lock.skills.get(name) {
            Some(entry) if !entry.source.is_empty() => out.managed.push((name.clone(), entry.source.clone())),
            Some(_) => out.managed.push((name.clone(), String::new())),
            None => out.unmanaged.push(name.clone()),
        }
    }
    if lock.present {
        for name in lock.skills.keys() {
            if !on_disk.contains(name) && !skills_dir.join(name).exists() {
                out.stale_lock.push(name.clone());
            }
        }
    }
    out
}

/// Advisory notices for `-n --json` and CLI previews (never cleanable junk).
pub fn notices(home: &Path) -> Vec<String> {
    let report = audit(home);
    let mut out = Vec::new();
    if !report.stale_lock.is_empty() {
        out.push(format!(
            "Stale entries in ~/.agents/.skill-lock.json (no folder on disk, not junk): {}",
            sample_list(&report.stale_lock, 8)
        ));
    }
    if !report.unmanaged.is_empty() {
        out.push(format!("Manual skills in ~/.agents/skills with no lock record ({UNMANAGED_MSG}): {}", sample_list(&report.unmanaged, 8)));
    }
    out
}

/// If `path` is a skill folder under `~/.agents/skills/<name>` or `~/.claude/skills/<name>`,
/// reports whether `.skill-lock.json` knows how to reinstall it.
pub fn provenance(home: &Path, path: &Path) -> Option<SkillProvenance> {
    if !is_real_dir(path) {
        return None;
    }
    let parent = path.parent()?;
    let in_agents = platform::fold(parent) == platform::fold(&home.join(".agents").join("skills"));
    let in_claude = platform::fold(parent) == platform::fold(&home.join(".claude").join("skills"));
    if !in_agents && !in_claude {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.starts_with('.') {
        return None;
    }
    let lock = SkillLock::load(home);
    match lock.skills.get(&name) {
        Some(_) => Some(SkillProvenance::Managed),
        None => Some(SkillProvenance::Unmanaged),
    }
}

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();
    items.extend(old_plugin_caches(ctx));
    items.extend(claude_trash(ctx));
    items.extend(duplicate_skills(ctx));
    items
}

/// Old cached plugin versions under `~/.claude/plugins/cache/<marketplace>/<plugin>/<version>`.
/// Active versions come strictly from `~/.claude/plugins/installed_plugins.json` (`installPath`);
/// if that file is absent or unreadable, nothing is returned (never guesses from mtime).
fn old_plugin_caches(ctx: &Ctx) -> Vec<Item> {
    let plugins_dir = ctx.home.join(".claude").join("plugins");
    let cache_dir = plugins_dir.join("cache");
    if !is_real_dir(&cache_dir) {
        return Vec::new();
    }
    let Some(active) = active_plugin_paths(&plugins_dir.join("installed_plugins.json")) else {
        return Vec::new();
    };

    let mut items = Vec::new();
    for (marketplace, mkt_dir) in children(&cache_dir) {
        if marketplace.starts_with('.') || !is_real_dir(&mkt_dir) {
            continue;
        }
        for (plugin, plugin_dir) in children(&mkt_dir) {
            if plugin.starts_with('.') || !is_real_dir(&plugin_dir) {
                continue;
            }
            for (version, ver_dir) in children(&plugin_dir) {
                if version.starts_with('.') || !is_real_dir(&ver_dir) {
                    continue;
                }
                if is_active_path(&ver_dir, &active) {
                    continue;
                }
                let mut item = Item::new(Category::Agents, format!("plugin cache · {plugin} {version}"), ver_dir.clone(), Action::Remove)
                    .with_detail(format!("old version ({marketplace})"))
                    .with_explain(
                        format!("Old cached version of Claude plugin {plugin} ({version})"),
                        format!(
                            "Left behind in {} after updating; installed_plugins.json points to a different version.",
                            tilde(&plugin_dir, &ctx.home)
                        ),
                        "Not needed; the active version stays untouched and Claude Code can re-download it if needed.",
                    );
                item.blocked = runs_from(ctx.procs.as_deref(), &ver_dir);
                items.push(item);
            }
        }
    }
    items
}

/// Reads all active `installPath` values from `installed_plugins.json`.
/// Returns `None` if the file is missing, invalid JSON, or missing the `"plugins"` object.
fn active_plugin_paths(manifest: &Path) -> Option<HashSet<PathBuf>> {
    let text = fs::read_to_string(manifest).ok()?;
    let root = json::parse(&text).ok()?;
    let plugins = root.get("plugins")?.as_object()?;
    let mut active = HashSet::new();
    for (_, versions) in plugins {
        let Some(entries) = versions.as_array() else { continue };
        for entry in entries {
            let Some(raw) = entry.get("installPath").and_then(Value::as_str) else { continue };
            if raw.is_empty() {
                continue;
            }
            let path = PathBuf::from(raw);
            active.insert(platform::fold(&path));
            if let Ok(canon) = platform::canonicalize(&path) {
                active.insert(platform::fold(&canon));
            }
        }
    }
    Some(active)
}

fn is_active_path(ver_dir: &Path, active: &HashSet<PathBuf>) -> bool {
    let folded = platform::fold(ver_dir);
    if active.contains(&folded) || active.iter().any(|a| a.starts_with(&folded)) {
        return true;
    }
    if let Ok(canon) = platform::canonicalize(ver_dir) {
        let cf = platform::fold(&canon);
        if active.contains(&cf) || active.iter().any(|a| a.starts_with(&cf)) {
            return true;
        }
    }
    false
}

/// Leftover `.trash` folders under `~/.claude/skills/.trash` and `~/.claude/plugins/.trash`.
fn claude_trash(ctx: &Ctx) -> Vec<Item> {
    let places = [
        ("Claude skills .trash", ctx.home.join(".claude").join("skills").join(".trash")),
        ("Claude plugins .trash", ctx.home.join(".claude").join("plugins").join(".trash")),
    ];
    let mut items = Vec::new();
    for (label, dir) in places {
        if !is_real_dir(&dir) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let count = entries.flatten().count();
        if count == 0 {
            continue;
        }
        let detail = format!("{count} leftover {}", if count == 1 { "entry" } else { "entries" });
        let item = Item::new(Category::Agents, label, dir.clone(), Action::Empty).with_detail(detail).with_explain(
            format!("Already-trashed entries in {}", tilde(&dir, &ctx.home)),
            "Left behind by Claude Code after removing or replacing skills or plugins.",
            "Already thrown away; nothing active depends on it.",
        );
        items.push(item);
    }
    items
}

/// Skills existing as real directories (not symlinks) in BOTH `~/.claude/skills/<name>` and
/// `~/.agents/skills/<name>`. Emits both copies as Tier 3 (`Risk::Yours`, `Action::Trash`) with a
/// diff summary and lock provenance; never chooses a winner.
fn duplicate_skills(ctx: &Ctx) -> Vec<Item> {
    let claude_root = ctx.home.join(".claude").join("skills");
    let agents_root = ctx.home.join(".agents").join("skills");
    if !is_real_dir(&claude_root) || !is_real_dir(&agents_root) {
        return Vec::new();
    }
    let lock = SkillLock::load(&ctx.home);
    let claude_dirs: BTreeMap<String, PathBuf> =
        children(&claude_root).into_iter().filter(|(name, path)| !name.starts_with('.') && is_real_dir(path)).collect();

    let mut items = Vec::new();
    for (name, claude_path) in claude_dirs {
        let agents_path = agents_root.join(&name);
        if !is_real_dir(&agents_path) {
            continue;
        }
        // If both paths resolve to the exact same directory (e.g. parent symlink), not a duplicate.
        if let (Ok(a), Ok(b)) = (platform::canonicalize(&claude_path), platform::canonicalize(&agents_path))
            && platform::fold(&a) == platform::fold(&b)
        {
            continue;
        }
        let diff = diff_dirs(&claude_path, &agents_path);
        let comes_back = match lock.reinstall_hint(&name) {
            Some(cmd) => format!("Tracked in ~/.agents/.skill-lock.json. Reinstall with: {cmd}"),
            None => UNMANAGED_MSG.to_string(),
        };

        let claude_detail = format!("{} · also in ~/.agents/skills", diff.short_for_first());
        let agents_detail = format!("{} · also in ~/.claude/skills", diff.short_for_second());

        let mut claude_item = Item::new(Category::Agents, format!("duplicate skill · {name} (~/.claude)"), claude_path, Action::Trash)
            .with_detail(claude_detail)
            .with_explain(
                format!("Duplicate skill `{name}` in ~/.claude/skills (real directory, not a symlink)"),
                format!(
                    "Another real copy exists in ~/.agents/skills/{name} ({}). Pick only the copy you want to remove; pureko never picks a winner.",
                    diff.sentence("~/.claude", "~/.agents")
                ),
                comes_back.clone(),
            );
        claude_item.risk = Risk::Yours;
        items.push(claude_item);

        let mut agents_item = Item::new(Category::Agents, format!("duplicate skill · {name} (~/.agents)"), agents_path, Action::Trash)
            .with_detail(agents_detail)
            .with_explain(
                format!("Duplicate skill `{name}` in ~/.agents/skills (real directory, not a symlink)"),
                format!(
                    "Another real copy exists in ~/.claude/skills/{name} ({}). Pick only the copy you want to remove; pureko never picks a winner.",
                    diff.sentence("~/.claude", "~/.agents")
                ),
                comes_back,
            );
        agents_item.risk = Risk::Yours;
        items.push(agents_item);
    }
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DiffSummary {
    Identical,
    Different { changed: usize, only_first: usize, only_second: usize, truncated: bool },
}

impl DiffSummary {
    fn short_for_first(&self) -> String {
        match self {
            Self::Identical => "identical copy".to_string(),
            Self::Different { changed, only_first, only_second, truncated } => {
                format_diff_short(*changed, *only_first, *only_second, *truncated)
            }
        }
    }

    fn short_for_second(&self) -> String {
        match self {
            Self::Identical => "identical copy".to_string(),
            Self::Different { changed, only_first, only_second, truncated } => {
                format_diff_short(*changed, *only_second, *only_first, *truncated)
            }
        }
    }

    fn sentence(&self, first: &str, second: &str) -> String {
        match self {
            Self::Identical => "both copies have identical file contents".to_string(),
            Self::Different { changed, only_first, only_second, truncated } => {
                let mut parts = Vec::new();
                if *changed > 0 {
                    parts.push(format!("{changed} {} differ", if *changed == 1 { "file" } else { "files" }));
                }
                if *only_first > 0 {
                    parts.push(format!("{only_first} only in {first}"));
                }
                if *only_second > 0 {
                    parts.push(format!("{only_second} only in {second}"));
                }
                if *truncated {
                    parts.push("partial check: folder has many files".to_string());
                }
                parts.join(", ")
            }
        }
    }
}

fn format_diff_short(changed: usize, only_here: usize, only_other: usize, truncated: bool) -> String {
    let mut parts = Vec::new();
    if changed > 0 {
        parts.push(format!("{changed} changed"));
    }
    if only_here > 0 {
        parts.push(format!("{only_here} only here"));
    }
    if only_other > 0 {
        parts.push(format!("{only_other} only in other"));
    }
    if truncated {
        parts.push("partial".to_string());
    }
    format!("differs: {}", parts.join(", "))
}

fn diff_dirs(first: &Path, second: &Path) -> DiffSummary {
    let (files_a, trunc_a) = collect_rel_files(first);
    let (files_b, trunc_b) = collect_rel_files(second);
    let mut changed = 0usize;
    let mut only_first = 0usize;
    let mut only_second = 0usize;

    for (rel, path_a) in &files_a {
        match files_b.get(rel) {
            Some(path_b) => {
                if !files_equal(path_a, path_b) {
                    changed += 1;
                }
            }
            None => only_first += 1,
        }
    }
    for rel in files_b.keys() {
        if !files_a.contains_key(rel) {
            only_second += 1;
        }
    }
    let truncated = trunc_a || trunc_b;
    if changed == 0 && only_first == 0 && only_second == 0 && !truncated {
        DiffSummary::Identical
    } else {
        DiffSummary::Different { changed, only_first, only_second, truncated }
    }
}

fn collect_rel_files(root: &Path) -> (BTreeMap<PathBuf, PathBuf>, bool) {
    let mut out = BTreeMap::new();
    let mut truncated = false;
    walk_files(root, root, 0, &mut out, &mut truncated);
    (out, truncated)
}

fn walk_files(root: &Path, dir: &Path, depth: usize, out: &mut BTreeMap<PathBuf, PathBuf>, truncated: &mut bool) {
    if depth > MAX_DIFF_DEPTH || out.len() >= MAX_DIFF_FILES {
        *truncated = true;
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_DIFF_FILES {
            *truncated = true;
            return;
        }
        let name = entry.file_name();
        if name == ".DS_Store" {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_files(root, &path, depth + 1, out, truncated);
        } else if ft.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.insert(rel.to_path_buf(), path);
        }
    }
}

fn files_equal(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else { return false };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (File::open(a), File::open(b)) else { return false };
    let mut buf_a = [0u8; 8192];
    let mut buf_b = [0u8; 8192];
    loop {
        let (Ok(na), Ok(nb)) = (fa.read(&mut buf_a), fb.read(&mut buf_b)) else { return false };
        if na != nb || buf_a.get(..na) != buf_b.get(..nb) {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
}

fn sample_list(names: &[String], limit: usize) -> String {
    if names.len() <= limit {
        return names.join(", ");
    }
    let head: Vec<&str> = names.iter().take(limit).map(String::as_str).collect();
    format!("{}, and {} more ({} total)", head.join(", "), names.len() - limit, names.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;
    use std::time::Duration;

    fn ctx(home: &TempHome) -> Ctx {
        Ctx::new(
            home.path().to_path_buf(),
            vec![home.path().to_path_buf()],
            Duration::from_secs(7 * 86_400),
            Duration::from_secs(7 * 86_400),
            None,
            Some(Vec::new()),
        )
    }

    #[test]
    fn prunes_only_inactive_plugin_cache_versions_per_manifest() {
        let home = TempHome::new("agents-plugins");
        let active_dir = home.dir(".claude/plugins/cache/mkt/frontend-design/1.1.1-active");
        home.file(".claude/plugins/cache/mkt/frontend-design/1.1.1-active/index.js", 64);
        let old_a = home.dir(".claude/plugins/cache/mkt/frontend-design/1.1.0-old");
        home.file(".claude/plugins/cache/mkt/frontend-design/1.1.0-old/index.js", 64);
        let old_b = home.dir(".claude/plugins/cache/mkt/frontend-design/1.0.9-older");
        home.file(".claude/plugins/cache/mkt/frontend-design/1.0.9-older/index.js", 64);

        // Make an old version newer in mtime than the active version: pureko must STILL trust installed_plugins.json!
        let manifest = format!(
            r#"{{
  "version": 2,
  "plugins": {{
    "frontend-design@mkt": [
      {{
        "scope": "user",
        "installPath": {}
      }}
    ]
  }}
}}"#,
            json::string(&active_dir.display().to_string())
        );
        fs::write(home.path().join(".claude/plugins/installed_plugins.json"), manifest).unwrap();

        let items = scan(&ctx(&home));
        let paths: BTreeSet<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
        assert_eq!(paths, BTreeSet::from([old_a, old_b]));
        assert!(!paths.contains(&active_dir), "active plugin version must never be touched");
        assert!(items.iter().all(|i| i.risk == Risk::Free && i.preselected()));
    }

    #[test]
    fn skips_plugin_cache_when_manifest_is_missing_or_corrupt() {
        let home = TempHome::new("agents-plugins-no-manifest");
        home.file(".claude/plugins/cache/mkt/tool/1.0.0/index.js", 64);
        assert!(scan(&ctx(&home)).is_empty(), "never guess active versions without manifest");

        fs::write(home.path().join(".claude/plugins/installed_plugins.json"), "{broken").unwrap();
        assert!(scan(&ctx(&home)).is_empty(), "never guess active versions on invalid JSON");
    }

    #[test]
    fn finds_trash_and_duplicate_skills_with_diff_and_provenance() {
        let home = TempHome::new("agents-dups-and-trash");
        home.file(".claude/skills/.trash/old-entry/SKILL.md", 32);
        home.file(".claude/plugins/.trash/old-plugin/plugin.json", 32);

        // Duplicate 1: identical + tracked in lockfile
        home.file(".claude/skills/alpha/SKILL.md", 16);
        home.file(".agents/skills/alpha/SKILL.md", 16);

        // Duplicate 2: differs + unmanaged (not in lockfile)
        fs::create_dir_all(home.path().join(".claude/skills/beta")).unwrap();
        fs::create_dir_all(home.path().join(".agents/skills/beta")).unwrap();
        fs::write(home.path().join(".claude/skills/beta/SKILL.md"), "local edit").unwrap();
        fs::write(home.path().join(".agents/skills/beta/SKILL.md"), "original").unwrap();
        fs::write(home.path().join(".claude/skills/beta/extra.txt"), "extra").unwrap();

        // Symlinked skill in ~/.claude/skills -> NOT a duplicate!
        #[cfg(unix)]
        {
            let target = home.dir(".agents/skills/linked");
            home.file(".agents/skills/linked/SKILL.md", 16);
            std::os::unix::fs::symlink(&target, home.path().join(".claude/skills/linked")).unwrap();
        }

        // Lockfile with one managed entry and one stale entry (missing folder)
        let lock = r#"{
  "skills": {
    "alpha": { "source": "acme/skills", "sourceUrl": "https://github.com/acme/skills.git", "skillFolderHash": "abc" },
    "ghost": { "source": "acme/ghost", "sourceUrl": "https://github.com/acme/ghost.git", "skillFolderHash": "def" }
  }
}"#;
        fs::write(home.path().join(".agents/.skill-lock.json"), lock).unwrap();

        let items = scan(&ctx(&home));
        // 2 trash folders (Tier 1) + 4 duplicate entries (2 for alpha, 2 for beta; Tier 3)
        let trash: Vec<&Item> = items.iter().filter(|i| i.risk == Risk::Free).collect();
        let dups: Vec<&Item> = items.iter().filter(|i| i.risk == Risk::Yours).collect();
        assert_eq!(trash.len(), 2);
        assert_eq!(dups.len(), 4);
        assert!(dups.iter().all(|i| !i.preselected() && matches!(i.action, Action::Trash)));

        let alpha_claude = dups.iter().find(|i| i.label.contains("alpha") && i.label.contains(".claude")).unwrap();
        assert!(alpha_claude.detail.contains("identical"));
        assert!(alpha_claude.explain.comes_back.contains("npx skills add acme/skills -s alpha"));

        let beta_claude = dups.iter().find(|i| i.label.contains("beta") && i.label.contains(".claude")).unwrap();
        assert!(beta_claude.detail.contains("1 changed"));
        assert!(beta_claude.detail.contains("1 only here"));
        assert!(beta_claude.explain.comes_back.contains("No record of where this came from"));

        // Audit reports stale lock & unmanaged skills without putting them in scan items
        let report = audit(home.path());
        assert_eq!(report.stale_lock, vec!["ghost"]);
        assert!(report.unmanaged.contains(&"beta".to_string()));
        assert!(report.managed.iter().any(|(n, s)| n == "alpha" && s == "acme/skills"));

        let adv = notices(home.path());
        assert!(adv.iter().any(|n| n.contains("ghost") && n.contains("not junk")));
        assert!(adv.iter().any(|n| n.contains("beta") && n.contains("No record of where this came from")));
    }
}
