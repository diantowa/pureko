//! Set-aside vault for sign-in data of installed apps (macOS and Linux).
//!
//! Instead of deleting sign-in data outright, pureko renames it into a private `0700` folder
//! inside `platform::data_dir` (which the guard already protects) and records its original path
//! and expiry date in `manifest.tsv`. Renaming on the same filesystem is instant, takes zero
//! extra disk space, and keeps permissions intact.
//!
//! Expired entries are removed automatically the next time any `pureko` command runs (no daemon),
//! or right away with `pureko restore --purge`.

use anyhow::Result;
use std::path::Path;

#[cfg(unix)]
use crate::history::{self, History};
#[cfg(unix)]
use crate::json;
#[cfg(unix)]
use crate::model::{human, printable, tilde};
#[cfg(unix)]
use crate::platform;
#[cfg(unix)]
use crate::trace;
#[cfg(unix)]
use anyhow::{Context, bail, ensure};
#[cfg(unix)]
use std::fmt::Write as _;
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::Mutex;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
const DIR: &str = "aside";
#[cfg(unix)]
const MANIFEST: &str = "manifest.tsv";

#[cfg(unix)]
static MANIFEST_LOCK: Mutex<()> = Mutex::new(());
#[cfg(unix)]
static SEQ: AtomicU64 = AtomicU64::new(0);

/// One item waiting in the set-aside vault.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub original: PathBuf,
    pub bytes: u64,
    pub stored_at: u64,
    pub expires_at: u64,
    pub label: String,
}

#[cfg(unix)]
pub fn vault_dir(home: &Path) -> PathBuf {
    platform::data_dir(home).join(DIR)
}

#[cfg(unix)]
fn manifest_path(home: &Path) -> PathBuf {
    vault_dir(home).join(MANIFEST)
}

/// Moves `path` into the private set-aside vault by `rename` and records its expiry date.
#[cfg(unix)]
pub fn set_aside(home: &Path, path: &Path, label: &str, bytes: u64, days: u64) -> Result<Entry> {
    let _guard = MANIFEST_LOCK.lock().ok();
    let dir = vault_dir(home);
    ensure_private_dir(&dir)?;

    let orig = path.to_str().context("path is not valid UTF-8")?;
    ensure!(!orig.contains(['\n', '\r', '\t']), "path contains control characters");

    let stored_at = now();
    let expires_at = stored_at.saturating_add(days.max(1).saturating_mul(86_400));
    let id = format!("{stored_at}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
    let dest = dir.join(&id);

    fs::rename(path, &dest).with_context(|| format!("can't move {} into set-aside vault (must be on the same volume)", path.display()))?;

    let entry = Entry { id, original: path.to_path_buf(), bytes, stored_at, expires_at, label: label.replace(['\t', '\n', '\r'], " ") };
    let mut entries = load_manifest(&manifest_path(home));
    entries.push(entry.clone());
    if let Err(e) = save_manifest(&dir, &entries) {
        // Put the user's file back if recording the manifest failed.
        let _ = fs::rename(&dest, path);
        return Err(e);
    }
    Ok(entry)
}

#[cfg(windows)]
pub fn set_aside(_home: &Path, path: &Path, _label: &str, _bytes: u64, _days: u64) -> Result<()> {
    anyhow::bail!("set-aside is not on Windows yet ({})", path.display())
}

/// Removes expired items from the set-aside vault. Fast path: one `stat` call when nothing is set
/// aside. Never fails: a broken manifest must never stop a normal pureko run.
pub fn purge_expired(home: &Path) -> usize {
    #[cfg(windows)]
    {
        let _ = home;
        0
    }
    #[cfg(unix)]
    {
        let manifest = manifest_path(home);
        if !manifest.is_file() {
            return 0;
        }
        let _guard = MANIFEST_LOCK.lock().ok();
        let entries = load_manifest(&manifest);
        if entries.is_empty() {
            return 0;
        }
        let current = now();
        let (expired, kept): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| current >= e.expires_at);
        if expired.is_empty() {
            return 0;
        }
        let dir = vault_dir(home);
        let history = History::open(home, false);
        let mut removed = 0;
        let mut remaining = kept;
        for entry in expired {
            let stored = dir.join(&entry.id);
            let res = if stored.exists() || fs::symlink_metadata(&stored).is_ok() { remove_any(&stored) } else { Ok(()) };
            match res {
                Ok(()) => {
                    history.record_event("expired set-aside", entry.bytes, &entry.original, None);
                    removed += 1;
                }
                Err(e) => {
                    history.record_event("expired set-aside", entry.bytes, &entry.original, Some(&format!("{e:#}")));
                    remaining.push(entry);
                }
            }
        }
        let _ = save_manifest(&dir, &remaining);
        removed
    }
}

/// CLI handler for `pureko restore`.
#[allow(clippy::too_many_arguments)]
pub fn run_cli(
    home: &Path,
    target: Option<&str>,
    all: bool,
    purge: bool,
    dry_run: bool,
    yes: bool,
    as_json: bool,
    interactive: bool,
    procs: Option<&[String]>,
) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = (home, target, all, purge, dry_run, yes, as_json, interactive, procs);
        anyhow::bail!("`pureko restore` is not on Windows yet");
    }
    #[cfg(unix)]
    run_unix(home, target, all, purge, dry_run, yes, as_json, interactive, procs)
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn run_unix(
    home: &Path,
    target: Option<&str>,
    all: bool,
    purge: bool,
    dry_run: bool,
    yes: bool,
    as_json: bool,
    interactive: bool,
    procs: Option<&[String]>,
) -> Result<()> {
    if purge {
        ensure!(!as_json, "`--json` is only for listing `pureko restore`");
        return run_purge(home, target, dry_run, yes, interactive);
    }

    let entries = list(home);
    if target.is_none() && !all {
        return print_list(&entries, home, as_json);
    }
    ensure!(!as_json, "`--json` is only for listing `pureko restore`");
    if entries.is_empty() {
        println!("Nothing is set aside right now.");
        return Ok(());
    }

    let selected: Vec<Entry> = if all {
        entries
    } else if let Some(q) = target {
        vec![find_entry(&entries, q, home)?]
    } else {
        Vec::new()
    };

    if dry_run {
        println!("Would restore {} {}:", selected.len(), crate::ui::plural(selected.len(), "item"));
        for e in &selected {
            println!("  {:>10}  {} → {}", human(e.bytes), e.id, tilde(&e.original, home));
        }
        return Ok(());
    }

    let history = History::open(home, interactive);
    for e in &selected {
        let swapped = restore_entry(home, e, procs)?;
        history.record_event("restored", e.bytes, &e.original, None);
        if let Some(aside_copy) = swapped {
            println!(
                "  ✓ Restored {} ({}) · existing folder was moved aside to {}",
                tilde(&e.original, home),
                human(e.bytes),
                tilde(&aside_copy, home)
            );
        } else {
            println!("  ✓ Restored {} ({})", tilde(&e.original, home), human(e.bytes));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn list(home: &Path) -> Vec<Entry> {
    let dir = vault_dir(home);
    load_manifest(&dir.join(MANIFEST)).into_iter().filter(|e| fs::symlink_metadata(dir.join(&e.id)).is_ok()).collect()
}

#[cfg(unix)]
fn print_list(entries: &[Entry], home: &Path, as_json: bool) -> Result<()> {
    if as_json {
        let rows: Vec<String> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                format!(
                    "{{\"index\":{},\"id\":{},\"label\":{},\"original_path\":{},\"display_path\":{},\"bytes\":{},\"stored_at\":{},\"expires_at\":{},\"expires_date\":{}}}",
                    i + 1,
                    json::string(&e.id),
                    json::string(&e.label),
                    json::string(&e.original.display().to_string()),
                    json::string(&tilde(&e.original, home)),
                    e.bytes,
                    e.stored_at,
                    e.expires_at,
                    json::string(&history::date_only(e.expires_at)),
                )
            })
            .collect();
        let total: u64 = entries.iter().map(|e| e.bytes).sum();
        println!("{{\"total_bytes\":{},\"count\":{},\"items\":[{}]}}", total, entries.len(), rows.join(","));
        return Ok(());
    }
    if entries.is_empty() {
        println!("Nothing is set aside right now.");
        return Ok(());
    }
    let total: u64 = entries.iter().map(|e| e.bytes).sum();
    println!("Set aside ({} {}, {}):", entries.len(), crate::ui::plural(entries.len(), "item"), human(total));
    for (i, e) in entries.iter().enumerate() {
        println!(
            "  {:>2}  {:>10}  {}  (auto-removed {}, id {})",
            i + 1,
            human(e.bytes),
            tilde(&e.original, home),
            history::date_only(e.expires_at),
            e.id
        );
    }
    println!("\nRestore with `pureko restore <number|id>` or `pureko restore --all`.");
    println!("Free this space now with `pureko restore --purge`.");
    Ok(())
}

#[cfg(unix)]
fn find_entry(entries: &[Entry], query: &str, home: &Path) -> Result<Entry> {
    if let Ok(index) = query.parse::<usize>()
        && index >= 1
        && let Some(e) = entries.get(index - 1)
    {
        return Ok(e.clone());
    }
    if let Some(e) = entries.iter().find(|e| e.id == query) {
        return Ok(e.clone());
    }
    let expanded = trace::expand(query, home);
    if let Some(e) = entries.iter().find(|e| e.original == expanded) {
        return Ok(e.clone());
    }
    bail!("no set-aside item matches `{query}` (run `pureko restore` to list them)")
}

/// Restores `entry` back to `entry.original`. If a fresh file/folder already appeared there,
/// swaps it safely aside instead of deleting it.
#[cfg(unix)]
fn restore_entry(home: &Path, entry: &Entry, procs: Option<&[String]>) -> Result<Option<PathBuf>> {
    if let Some(why) = trace::path_in_use(&entry.original, home, procs) {
        bail!("can't restore {}: {why}", tilde(&entry.original, home));
    }
    if let Some(lines) = platform::command_lines() {
        let target_str = entry.original.to_string_lossy();
        if lines.iter().any(|l| l.contains(target_str.as_ref())) {
            bail!("can't restore {}: a running program is using it (quit it first)", tilde(&entry.original, home));
        }
    }

    let _guard = MANIFEST_LOCK.lock().ok();
    let dir = vault_dir(home);
    let stored = dir.join(&entry.id);
    ensure!(fs::symlink_metadata(&stored).is_ok(), "stored data for {} is no longer in the vault", entry.id);

    if let Some(parent) = entry.original.parent() {
        fs::create_dir_all(parent).with_context(|| format!("can't create {}", parent.display()))?;
    }

    let mut replaced_copy = None;
    if fs::symlink_metadata(&entry.original).is_ok() {
        let swap = dir.join(format!("replaced-{}", entry.id));
        fs::rename(&entry.original, &swap).with_context(|| format!("can't move existing {} aside", entry.original.display()))?;
        if let Err(e) = fs::rename(&stored, &entry.original) {
            let _ = fs::rename(&swap, &entry.original);
            return Err(e).with_context(|| format!("can't restore {}", entry.original.display()));
        }
        replaced_copy = Some(swap);
    } else {
        fs::rename(&stored, &entry.original).with_context(|| format!("can't restore {}", entry.original.display()))?;
    }

    let entries: Vec<Entry> = load_manifest(&dir.join(MANIFEST)).into_iter().filter(|e| e.id != entry.id).collect();
    save_manifest(&dir, &entries)?;
    Ok(replaced_copy)
}

#[cfg(unix)]
fn run_purge(home: &Path, target: Option<&str>, dry_run: bool, yes: bool, interactive: bool) -> Result<()> {
    let entries = list(home);
    if entries.is_empty() {
        println!("Nothing is set aside right now.");
        return Ok(());
    }
    let selected: Vec<Entry> = match target {
        Some(q) => vec![find_entry(&entries, q, home)?],
        None => entries,
    };
    let bytes: u64 = selected.iter().map(|e| e.bytes).sum();
    println!("Delete set-aside items for good: {} {}, {}", selected.len(), crate::ui::plural(selected.len(), "item"), human(bytes));
    for e in &selected {
        println!("  {:>10}  {} (id {})", human(e.bytes), tilde(&e.original, home), e.id);
    }
    if dry_run {
        return Ok(());
    }
    if !yes {
        if !interactive {
            println!("\nPreview only: add --yes to go ahead.");
            return Ok(());
        }
        print!("\nDelete for good? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            println!("Nothing deleted.");
            return Ok(());
        }
    }

    let _guard = MANIFEST_LOCK.lock().ok();
    let dir = vault_dir(home);
    let history = History::open(home, interactive);
    let mut removed_ids = Vec::new();
    let mut failures = 0usize;
    for e in &selected {
        match remove_any(&dir.join(&e.id)) {
            Ok(()) => {
                history.record_event("purged set-aside", e.bytes, &e.original, None);
                println!("  ✓ {:>10}  {}", human(e.bytes), tilde(&e.original, home));
                removed_ids.push(e.id.as_str());
            }
            Err(err) => {
                let msg = format!("{err:#}");
                history.record_event("purged set-aside", e.bytes, &e.original, Some(&msg));
                println!("  ✗ {:>10}  {}: {msg}", human(e.bytes), tilde(&e.original, home));
                failures += 1;
            }
        }
    }
    let kept: Vec<Entry> = load_manifest(&dir.join(MANIFEST)).into_iter().filter(|e| !removed_ids.contains(&e.id.as_str())).collect();
    save_manifest(&dir, &kept)?;
    ensure!(failures == 0, "{failures} items failed");
    Ok(())
}

#[cfg(unix)]
fn ensure_private_dir(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).with_context(|| format!("can't create {}", parent.display()))?;
    }
    if !dir.is_dir() {
        fs::DirBuilder::new().mode(0o700).create(dir).with_context(|| format!("can't create {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn load_manifest(file: &Path) -> Vec<Entry> {
    let Ok(text) = fs::read_to_string(file) else { return Vec::new() };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(6, '\t');
            let id = parts.next()?.to_string();
            let original = PathBuf::from(parts.next()?);
            let bytes = parts.next()?.parse().ok()?;
            let stored_at = parts.next()?.parse().ok()?;
            let expires_at = parts.next()?.parse().ok()?;
            let label = parts.next().unwrap_or_default().to_string();
            (!id.is_empty()).then_some(Entry { id, original, bytes, stored_at, expires_at, label })
        })
        .collect()
}

#[cfg(unix)]
fn save_manifest(dir: &Path, entries: &[Entry]) -> Result<()> {
    let file = dir.join(MANIFEST);
    if entries.is_empty() {
        let _ = fs::remove_file(&file);
        return Ok(());
    }
    let mut text = String::new();
    for e in entries {
        let Some(orig) = e.original.to_str() else { continue };
        let _ = writeln!(text, "{}\t{orig}\t{}\t{}\t{}\t{}", e.id, e.bytes, e.stored_at, e.expires_at, printable(&e.label));
    }
    let aside = dir.join(format!("{MANIFEST}.new.{}", std::process::id()));
    fs::write(&aside, text).with_context(|| format!("can't write {}", aside.display()))?;
    fs::rename(&aside, &file).with_context(|| format!("can't save {}", file.display()))?;
    Ok(())
}

#[cfg(unix)]
fn remove_any(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.with_context(|| format!("can't remove {}", path.display()))
}

#[cfg(unix)]
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::testing::TempHome;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn set_aside_and_restore_round_trips_and_swaps_replacement() {
        let home = TempHome::new("aside-roundtrip");
        let profile = home.dir(".cache/example-tool/profile");
        let cookies = home.file(".cache/example-tool/profile/Cookies", 32);
        fs::write(&cookies, b"original-cookie").unwrap();

        let entry = set_aside(home.path(), &profile, "example-tool profile", 32, 3).unwrap();
        assert!(!profile.exists(), "moved out of original spot");
        assert_eq!(fs::metadata(vault_dir(home.path())).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(list(home.path()).len(), 1);

        // App recreated a fresh profile before the user noticed and restored.
        let fresh_cookies = home.file(".cache/example-tool/profile/Cookies", 10);
        fs::write(&fresh_cookies, b"empty").unwrap();

        let swapped = restore_entry(home.path(), &entry, Some(&[])).unwrap();
        assert!(swapped.is_some(), "fresh folder should be moved aside safely");
        assert_eq!(fs::read(&cookies).unwrap(), b"original-cookie");
        assert!(list(home.path()).is_empty());
    }

    #[test]
    fn expired_entries_are_removed_automatically() {
        let home = TempHome::new("aside-expire");
        let file = home.file(".cache/tool/Cookies", 16);
        let mut entry = set_aside(home.path(), &file, "Cookies", 16, 3).unwrap();
        // Force expiry into the past.
        entry.expires_at = 1;
        save_manifest(&vault_dir(home.path()), &[entry.clone()]).unwrap();

        assert_eq!(purge_expired(home.path()), 1);
        assert!(!vault_dir(home.path()).join(&entry.id).exists());
        assert!(list(home.path()).is_empty());
    }
}
