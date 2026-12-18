//! Fast, low-memory disk health check (`pureko check`) and guarded active-log truncation
//! (`pureko cut <file> --yes`).
//!
//! `pureko check` intentionally avoids `rayon` and `lsof` so it stays well below 5 MB RSS and
//! 200 ms, making it safe to run in every Claude Code `SessionStart` hook.

use crate::clean;
use crate::config::Config;
use crate::guard::Guard;
use crate::history::History;
use crate::json;
use crate::model::{Action, Category, Item, human, printable, tilde};
use crate::platform;
use crate::scan::agent_log_dirs;
use crate::trace;
use crate::watch;
use anyhow::{Context, Result, ensure};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GB: u64 = 1_000_000_000;
/// Single actively-written log file big enough to flag during a quick check.
const RUNAWAY_LOG_BYTES: u64 = 500_000_000;
/// Modified this recently = actively written.
const ACTIVE_LOG_AGE: Duration = Duration::from_secs(600);
/// Hard cap on stat calls so `pureko check` always stays fast even in huge log directories.
const MAX_STAT_CALLS: usize = 4_000;
/// Monitor alerts older than 24 hours are stale and ignored.
const ALERT_MAX_AGE_SECS: u64 = 86_400;

/// One actively-written log file that grew huge.
#[derive(Clone, Debug)]
pub struct RunawayLog {
    pub path: PathBuf,
    pub bytes: u64,
}

/// One persisted alert written by `pureko monitor` (surfaced to CLI and agent hooks).
#[derive(Clone, Debug)]
pub struct Alert {
    pub at: u64,
    pub kind: String,
    pub message: String,
}

/// Result of a fast `pureko check`.
pub struct Report {
    pub free_bytes: Option<u64>,
    pub low_disk_gb: u64,
    pub low_disk: bool,
    pub runaway_logs: Vec<RunawayLog>,
    pub alerts: Vec<Alert>,
}

impl Report {
    pub fn ok(&self) -> bool {
        !self.low_disk && self.runaway_logs.is_empty() && self.alerts.is_empty()
    }
}

/// Runs `pureko check` (`--json`, `--hook`, or silent-when-ok text).
pub fn run(home: &Path, cfg: &Config, as_json: bool, hook: bool) -> Result<()> {
    let report = collect(home, cfg);

    if as_json {
        let logs: Vec<String> = report
            .runaway_logs
            .iter()
            .map(|l| {
                format!(
                    "{{\"path\":{},\"display_path\":{},\"bytes\":{},\"size\":{}}}",
                    json::string(&l.path.display().to_string()),
                    json::string(&tilde(&l.path, home)),
                    l.bytes,
                    json::string(&human(l.bytes)),
                )
            })
            .collect();
        let alerts: Vec<String> = report
            .alerts
            .iter()
            .map(|a| format!("{{\"at\":{},\"kind\":{},\"message\":{}}}", a.at, json::string(&a.kind), json::string(&a.message)))
            .collect();
        println!(
            "{{\"ok\":{},\"free_bytes\":{},\"low_disk_gb\":{},\"low_disk\":{},\"runaway_logs\":[{}],\"alerts\":[{}]}}",
            report.ok(),
            json::opt_u64(report.free_bytes),
            report.low_disk_gb,
            report.low_disk,
            logs.join(","),
            alerts.join(","),
        );
        return Ok(());
    }

    if hook {
        // ~30-token hygiene reminder injected once per Claude Code session.
        println!(
            "pureko: Keep temp files, logs and test outputs in a temp folder and clean them up when done; never write unbounded logs."
        );
        if report.low_disk
            && let Some(free) = report.free_bytes
        {
            println!(
                "pureko alert: Low disk space ({} free, below {} GB). Tell the user and offer `pureko junk -n --json`.",
                human(free),
                report.low_disk_gb
            );
        }
        for log in report.runaway_logs.iter().take(3) {
            let shown = tilde(&log.path, home);
            println!(
                "pureko alert: Active log is huge: {shown} ({}). Explain it to the user and ask before running `pureko cut {shown} --yes`.",
                human(log.bytes)
            );
        }
        for alert in report.alerts.iter().take(3) {
            println!("pureko alert: {}", printable(&alert.message));
        }
        return Ok(());
    }

    // Default mode: completely silent when everything is normal.
    if report.ok() {
        return Ok(());
    }
    if report.low_disk
        && let Some(free) = report.free_bytes
    {
        println!("Low disk space: {} free (below {} GB). Run `pureko` to free space.", human(free), report.low_disk_gb);
    }
    for log in report.runaway_logs.iter().take(5) {
        let shown = tilde(&log.path, home);
        println!("Active log growing large: {}  {shown} (cut with `pureko cut {shown} --yes`)", human(log.bytes));
    }
    for alert in report.alerts.iter().take(5) {
        println!("Alert: {}", printable(&alert.message));
    }
    Ok(())
}

/// Fast sequential disk health check (no rayon, no lsof, no ps).
pub fn collect(home: &Path, cfg: &Config) -> Report {
    let free_bytes = platform::free_space(home);
    let threshold = cfg.low_disk_gb.saturating_mul(GB);
    let low_disk = free_bytes.is_some_and(|b| b < threshold);
    let runaway_logs = find_runaway_logs(home, RUNAWAY_LOG_BYTES, ACTIVE_LOG_AGE);
    let alerts = load_alerts(home);
    Report { free_bytes, low_disk_gb: cfg.low_disk_gb, low_disk, runaway_logs, alerts }
}

/// Scans well-known log roots sequentially (bounded depth & stat count) for single huge,
/// actively-written log files.
fn find_runaway_logs(home: &Path, min_bytes: u64, max_age: Duration) -> Vec<RunawayLog> {
    let mut roots: Vec<PathBuf> = platform::APP_LOGS.iter().map(|rel| home.join(rel)).collect();
    for rel in platform::APP_DATA {
        if let Ok(entries) = fs::read_dir(home.join(rel)) {
            for entry in entries.flatten() {
                if entry.file_name().to_str().is_some_and(platform::is_system_entry) {
                    continue;
                }
                let logs = entry.path().join("logs");
                if logs.is_dir() {
                    roots.push(logs);
                }
            }
        }
    }
    roots.extend(agent_log_dirs(home).into_iter().map(|(_, p)| p));

    let mut found = Vec::new();
    let mut budget = MAX_STAT_CALLS;
    for root in roots {
        if budget == 0 {
            break;
        }
        walk_logs(&root, 3, min_bytes, max_age, &mut budget, &mut found);
    }
    found.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    found
}

fn walk_logs(dir: &Path, depth: usize, min_bytes: u64, max_age: Duration, budget: &mut usize, found: &mut Vec<RunawayLog>) {
    if *budget == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            if depth > 1 && !entry.file_name().to_str().is_some_and(platform::is_system_entry) {
                walk_logs(&path, depth - 1, min_bytes, max_age, budget, found);
            }
            continue;
        }
        if !ft.is_file() || !watch::is_log(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let bytes = platform::allocated(&meta).max(meta.len());
        if bytes < min_bytes {
            continue;
        }
        let recent = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age <= max_age);
        if recent {
            found.push(RunawayLog { path, bytes });
        }
    }
}

/// Reads recent persisted alerts written by `pureko monitor` (`alerts.tsv`).
pub fn load_alerts(home: &Path) -> Vec<Alert> {
    let file = platform::data_dir(home).join("alerts.tsv");
    let Ok(text) = fs::read_to_string(&file) else { return Vec::new() };
    let now = now_secs();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let at: u64 = parts.next()?.parse().ok()?;
            let kind = parts.next()?.to_string();
            let message = parts.next()?.to_string();
            (now.saturating_sub(at) <= ALERT_MAX_AGE_SECS).then_some(Alert { at, kind, message })
        })
        .collect()
}

/// Runs `pureko cut <file>`: truncates an actively-written log file to 0 bytes in place.
pub fn cut_cli(home: &Path, target: &str, guard: &Guard, dry_run: bool, yes: bool, interactive: bool) -> Result<()> {
    ensure!(!target.chars().any(char::is_control), "target contains control characters");
    let path = trace::expand(target, home);
    guard.check_pick(&path).with_context(|| format!("pureko won't touch {}", target))?;

    let meta = fs::symlink_metadata(&path).with_context(|| format!("{target}: not found"))?;
    ensure!(!meta.file_type().is_symlink(), "{target}: refusing to follow a symlink");
    ensure!(meta.is_file(), "{target}: not a regular file");
    ensure!(
        watch::is_log(&path),
        "{target}: not a log file (databases, locks and ordinary files cannot be cut; use `pureko trash` instead)"
    );

    let active_by_mtime = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age <= ACTIVE_LOG_AGE);
    let active_by_open =
        !active_by_mtime && platform::open_files().is_some_and(|files| files.iter().any(|f| f.writing && !f.deleted && f.path == path));
    ensure!(
        active_by_mtime || active_by_open,
        "{target}: not being written right now (last changed over 10 minutes ago); use `pureko trash` or `pureko delete` instead"
    );

    let bytes = platform::allocated(&meta).max(meta.len());
    let shown = tilde(&path, home);
    println!("Cut active log to 0 B: {}  {shown}", human(bytes));
    println!("The program writing it keeps its handle and goes on logging; what was logged so far is lost.");

    if dry_run {
        return Ok(());
    }
    if !yes {
        if !interactive {
            println!("\nPreview only: add --yes after the user agrees.");
            return Ok(());
        }
        print!("\nCut {shown} to nothing? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            println!("Nothing cut.");
            return Ok(());
        }
    }

    let mut item = Item::new(Category::Picked, format!("cut log · {shown}"), path.clone(), Action::Logs);
    item.bytes = bytes;
    let result = clean::cut(&path);
    let error = result.as_ref().err().map(|e| format!("{e:#}"));
    History::open(home, interactive).record(&item, error.as_deref());
    match error {
        None => {
            println!("  ✓ {:>10}  {shown} (cut to 0 B)", human(bytes));
            Ok(())
        }
        Some(e) => anyhow::bail!("{shown}: {e}"),
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;
    use std::fs::File;

    #[test]
    fn finds_recent_huge_log_and_ignores_small_or_old_ones() {
        let home = TempHome::new("check-logs");
        let active = home.file(".gemini/logs/runaway.log", 16_384);
        let old = home.file(".gemini/logs/old.log", 16_384);
        let small = home.file(".gemini/logs/tiny.log", 16);
        let db = home.file(".gemini/logs/state.db", 16_384);
        let then = SystemTime::now() - Duration::from_secs(3600);
        File::options().write(true).open(&old).unwrap().set_modified(then).unwrap();

        let found = find_runaway_logs(home.path(), 8_192, ACTIVE_LOG_AGE);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, active);
        assert!(small.exists() && db.exists());
    }

    #[test]
    fn cut_cli_refuses_non_logs_and_old_logs_and_cuts_active_log() {
        let home = TempHome::new("cut-cli");
        let guard = Guard::new(home.path(), None);

        let db = home.file(".gemini/logs/state.db", 100);
        assert!(cut_cli(home.path(), &db.display().to_string(), &guard, false, true, false).is_err());

        let old = home.file(".gemini/logs/old.log", 100);
        let then = SystemTime::now() - Duration::from_secs(3600);
        File::options().write(true).open(&old).unwrap().set_modified(then).unwrap();
        assert!(cut_cli(home.path(), &old.display().to_string(), &guard, false, true, false).is_err());

        let active = home.file(".gemini/logs/live.log", 256);
        // Dry-run does not cut.
        cut_cli(home.path(), &active.display().to_string(), &guard, true, false, false).unwrap();
        assert_eq!(fs::metadata(&active).unwrap().len(), 256);

        // With --yes, truncates to 0 bytes.
        cut_cli(home.path(), &active.display().to_string(), &guard, false, true, false).unwrap();
        assert_eq!(fs::metadata(&active).unwrap().len(), 0);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn runaway_log_scan_skips_apple_tcc_folders() {
        let home = TempHome::new("check-skip-apple");
        let _music = home.file("Library/Application Support/Music/logs/huge.log", 16_384);
        let _photos = home.file("Library/Logs/PhotosSearch.aapbz/huge.log", 16_384);
        let app = home.file("Library/Application Support/Example/logs/huge.log", 16_384);

        let found = find_runaway_logs(home.path(), 8_192, ACTIVE_LOG_AGE);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, app);
    }
}
