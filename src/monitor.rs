//! `pureko monitor`: opt-in scheduled disk checks via the OS scheduler (launchd on macOS,
//! systemd user timer on Linux). Zero memory when idle: no daemon stays running between checks.
//!
//! Each check looks for:
//!   1. Low free disk space (< `low_disk_gb`, default 10 GB)
//!   2. Fast-growing cache/log folders (>= 1 GB at >= 1 GB/day)
//!   3. Deleted files still held open by running programs (> 1 GB)
//!   4. Huge actively-written log files (>= 500 MB)
//!
//! Notifications are deduplicated per incident (`monitor-state.tsv`): pureko alerts once when an
//! incident starts and only again if it worsens 2x (or after it resolves and recurs). Active
//! alerts are also written to `alerts.tsv` so headless machines and Claude Code's `SessionStart`
//! hook see them even when no desktop notification can be shown.

use crate::config::Config;
use anyhow::Result;
use std::path::Path;

#[cfg(unix)]
use crate::check;
#[cfg(unix)]
use crate::config;
#[cfg(unix)]
use crate::growth::{self, Seen};
#[cfg(unix)]
use crate::json;
#[cfg(unix)]
use crate::model::{human, printable, tilde};
#[cfg(unix)]
use crate::platform;
#[cfg(unix)]
use crate::size::disk_usage;
#[cfg(unix)]
use crate::watch;
#[cfg(unix)]
use anyhow::Context;
#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::fmt::Write as _;
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
const GB: u64 = 1_000_000_000;
#[cfg(unix)]
const HELD_THRESHOLD: u64 = GB;
#[cfg(unix)]
const STATE_FILE: &str = "monitor-state.tsv";
#[cfg(unix)]
const ALERTS_FILE: &str = "alerts.tsv";

#[cfg(target_os = "macos")]
const LAUNCHD_LABEL: &str = "com.diantowa.pureko.monitor";

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum MonitorAction {
    /// Register the OS scheduler job (launchd on macOS, systemd user timer on Linux).
    On,
    /// Remove the OS scheduler job and clear active alerts.
    Off,
    /// Show whether monitoring is enabled, its interval, and any active alerts.
    Status,
    /// Run one check now (what the OS scheduler invokes every N minutes).
    Run,
}

pub fn run_cli(home: &Path, action: MonitorAction, cfg: &mut Config, as_json: bool) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = (home, action, cfg, as_json);
        anyhow::bail!("`pureko monitor` is not on Windows yet");
    }
    #[cfg(unix)]
    match action {
        MonitorAction::On => {
            anyhow::ensure!(!as_json, "`--json` with `pureko monitor` is only for `status`");
            enable(home, cfg)
        }
        MonitorAction::Off => {
            anyhow::ensure!(!as_json, "`--json` with `pureko monitor` is only for `status`");
            disable(home, cfg)
        }
        MonitorAction::Status => status(home, cfg, as_json),
        MonitorAction::Run => {
            anyhow::ensure!(!as_json, "`--json` with `pureko monitor` is only for `status`");
            run_once(home, cfg, true)
        }
    }
}

/// Enables the OS scheduler job and persists `monitor = true`.
#[cfg(unix)]
pub fn enable(home: &Path, cfg: &mut Config) -> Result<()> {
    let exe = std::env::current_exe().context("can't locate pureko binary")?;
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    let interval_mins = cfg.monitor_interval_mins.max(5);
    let job_path = install_scheduler(home, &exe, interval_mins)?;
    cfg.monitor = true;
    let _ = config::save(home, cfg);
    println!("Monitor enabled: checks every {interval_mins} min (0 KB RAM when idle).");
    println!("Scheduler: {}", tilde(&job_path, home));
    println!("Alerts on: free space < {} GB, fast growth (>= 1 GB/day), or deleted files held open > 1 GB.", cfg.low_disk_gb);
    println!("Turn off anytime with `pureko monitor off`.");
    Ok(())
}

/// Disables and removes the OS scheduler job, clears active alerts, and persists `monitor = false`.
#[cfg(unix)]
pub fn disable(home: &Path, cfg: &mut Config) -> Result<()> {
    remove_scheduler(home)?;
    let data = platform::data_dir(home);
    let _ = fs::remove_file(data.join(ALERTS_FILE));
    let _ = fs::remove_file(data.join(STATE_FILE));
    cfg.monitor = false;
    let _ = config::save(home, cfg);
    println!("Monitor disabled and removed from the OS scheduler.");
    Ok(())
}

#[cfg(unix)]
fn status(home: &Path, cfg: &Config, as_json: bool) -> Result<()> {
    let job_path = scheduler_path(home);
    let installed = job_path.is_file();
    let alerts = check::load_alerts(home);
    if as_json {
        let rows: Vec<String> = alerts
            .iter()
            .map(|a| format!("{{\"at\":{},\"kind\":{},\"message\":{}}}", a.at, json::string(&a.kind), json::string(&a.message)))
            .collect();
        println!(
            "{{\"enabled\":{},\"interval_mins\":{},\"low_disk_gb\":{},\"scheduler_path\":{},\"alerts\":[{}]}}",
            installed,
            cfg.monitor_interval_mins,
            cfg.low_disk_gb,
            json::string(&job_path.display().to_string()),
            rows.join(","),
        );
        return Ok(());
    }
    println!("Monitor: {}", if installed { "on (0 KB RAM when idle)" } else { "off" });
    println!("  interval:    every {} min", cfg.monitor_interval_mins);
    println!("  low disk:    < {} GB", cfg.low_disk_gb);
    println!("  scheduler:   {}", tilde(&job_path, home));
    if alerts.is_empty() {
        println!("  alerts:      none");
    } else {
        println!("  alerts:");
        for a in &alerts {
            println!("    · {}", printable(&a.message));
        }
    }
    Ok(())
}

/// An active disk incident discovered during one monitor check.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Incident {
    key: String,
    kind: &'static str,
    /// Quantity tracked for 2x worsening deduplication.
    metric: u64,
    /// True when a *lower* metric means worse (free disk space); false when *higher* is worse.
    lower_is_worse: bool,
    title: &'static str,
    message: String,
}

/// Runs one scheduled monitor check pass.
#[cfg(unix)]
pub fn run_once(home: &Path, cfg: &Config, send_os_notification: bool) -> Result<()> {
    let incidents = detect_incidents(home, cfg);
    let data = platform::data_dir(home);
    let state_path = data.join(STATE_FILE);
    let prev = load_state(&state_path);
    let now = now_secs();

    let (to_notify, next_state) = reconcile(&prev, &incidents, now);
    save_state(&data, &next_state);
    save_alerts(&data, &incidents, now);

    if send_os_notification {
        for inc in &to_notify {
            notify(inc.title, &inc.message);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn detect_incidents(home: &Path, cfg: &Config) -> Vec<Incident> {
    let mut incidents = Vec::new();

    // 1. Low disk space.
    if let Some(free) = platform::free_space(home) {
        let threshold = cfg.low_disk_gb.saturating_mul(GB);
        if free < threshold {
            incidents.push(Incident {
                key: "low_disk".into(),
                kind: "low_disk",
                metric: free,
                lower_is_worse: true,
                title: "pureko: Low disk space",
                message: format!("Only {} free (below {} GB). Run `pureko` to free space.", human(free), cfg.low_disk_gb),
            });
        }
    }

    // 2. Fast-growing folders (>= 1 GB at >= 1 GB/day) using the same `sizes.tsv` tracker.
    let seen: Vec<Seen> = watch::places(home).into_iter().map(|p| Seen::now(&p, disk_usage(&p))).collect();
    for g in growth::check(home, seen) {
        let shown = tilde(&g.path, home);
        incidents.push(Incident {
            key: format!("grow:{}", g.path.display()),
            kind: "growth",
            metric: g.bytes,
            lower_is_worse: false,
            title: "pureko: Folder growing fast",
            message: format!("{shown} grew +{} (now {}). Run `pureko watch` to see what writes it.", human(g.grew), human(g.bytes)),
        });
    }

    // 3. Deleted files still held open > 1 GB.
    if let Some(files) = platform::open_files() {
        let mut by_prog: HashMap<String, u64> = HashMap::new();
        let mut seen_paths: HashMap<PathBuf, u64> = HashMap::new();
        for f in files.into_iter().filter(|f| f.deleted) {
            if seen_paths.insert(f.path, f.bytes).is_none() {
                *by_prog.entry(f.program).or_default() += f.bytes;
            }
        }
        let total: u64 = by_prog.values().sum();
        if total >= HELD_THRESHOLD {
            let mut progs: Vec<(String, u64)> = by_prog.into_iter().collect();
            progs.sort_by_key(|b| std::cmp::Reverse(b.1));
            let top: Vec<String> = progs.into_iter().take(3).map(|(p, b)| format!("{} {}", printable(&p), human(b))).collect();
            incidents.push(Incident {
                key: "held".into(),
                kind: "held",
                metric: total,
                lower_is_worse: false,
                title: "pureko: Space held by deleted files",
                message: format!("{} held by deleted files still open ({}). Restart them to reclaim it.", human(total), top.join(", ")),
            });
        }
    }

    // 4. Single huge actively-written log file (>= 500 MB).
    let quick = check::collect(home, cfg);
    for log in quick.runaway_logs.into_iter().take(3) {
        let shown = tilde(&log.path, home);
        incidents.push(Incident {
            key: format!("log:{}", log.path.display()),
            kind: "runaway_log",
            metric: log.bytes,
            lower_is_worse: false,
            title: "pureko: Active log growing huge",
            message: format!("{shown} is {} and still being written. Cut it with `pureko cut {shown} --yes`.", human(log.bytes)),
        });
    }

    incidents
}

/// Decides which incidents should trigger a new notification (once per incident, or again if it
/// worsened 2x) and returns the updated state map (dropping resolved incidents).
#[cfg(unix)]
fn reconcile(prev: &HashMap<String, (u64, u64)>, current: &[Incident], now: u64) -> (Vec<Incident>, HashMap<String, (u64, u64)>) {
    let mut notify_list = Vec::new();
    let mut next = HashMap::new();
    for inc in current {
        let should_notify = match prev.get(&inc.key) {
            None => true,
            Some(&(_, old_metric)) => {
                if inc.lower_is_worse {
                    inc.metric <= old_metric / 2
                } else {
                    inc.metric >= old_metric.saturating_mul(2)
                }
            }
        };
        if should_notify {
            notify_list.push(inc.clone());
            next.insert(inc.key.clone(), (now, inc.metric));
        } else if let Some(&old) = prev.get(&inc.key) {
            next.insert(inc.key.clone(), old);
        }
    }
    (notify_list, next)
}

#[cfg(unix)]
fn load_state(path: &Path) -> HashMap<String, (u64, u64)> {
    let Ok(text) = fs::read_to_string(path) else { return HashMap::new() };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let at: u64 = parts.next()?.parse().ok()?;
            let metric: u64 = parts.next()?.parse().ok()?;
            let key = parts.next()?.to_string();
            Some((key, (at, metric)))
        })
        .collect()
}

#[cfg(unix)]
fn save_state(dir: &Path, state: &HashMap<String, (u64, u64)>) {
    let file = dir.join(STATE_FILE);
    if state.is_empty() {
        let _ = fs::remove_file(&file);
        return;
    }
    let mut text = String::new();
    for (key, &(at, metric)) in state {
        if key.contains(['\n', '\r']) {
            continue;
        }
        let _ = writeln!(text, "{at}\t{metric}\t{key}");
    }
    let aside = dir.join(format!("{STATE_FILE}.new"));
    if fs::create_dir_all(dir).is_ok() && fs::write(&aside, text).is_ok() {
        let _ = fs::rename(&aside, &file);
    }
}

#[cfg(unix)]
fn save_alerts(dir: &Path, incidents: &[Incident], now: u64) {
    let file = dir.join(ALERTS_FILE);
    if incidents.is_empty() {
        let _ = fs::remove_file(&file);
        return;
    }
    let mut text = String::new();
    for inc in incidents {
        let msg = inc.message.replace(['\t', '\n', '\r'], " ");
        let _ = writeln!(text, "{now}\t{}\t{msg}", inc.kind);
    }
    let aside = dir.join(format!("{ALERTS_FILE}.new"));
    if fs::create_dir_all(dir).is_ok() && fs::write(&aside, text).is_ok() {
        let _ = fs::rename(&aside, &file);
    }
}

/// Sends a best-effort desktop notification (never fails the monitor run on headless machines).
#[cfg(target_os = "macos")]
fn notify(title: &str, body: &str) {
    // Passed via argv, never spliced into AppleScript source.
    let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", script, "--", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(target_os = "linux")]
fn notify(title: &str, body: &str) {
    let desktop = ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    if !desktop {
        return;
    }
    let Some(bin) = platform::find_program("notify-send") else { return };
    let _ = Command::new(bin).args(["--", title, body]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

#[cfg(target_os = "macos")]
fn scheduler_path(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents").join(format!("{LAUNCHD_LABEL}.plist"))
}

#[cfg(target_os = "linux")]
fn scheduler_path(home: &Path) -> PathBuf {
    home.join(".config/systemd/user/pureko-monitor.timer")
}

#[cfg(target_os = "macos")]
fn render_plist(exe: &Path, interval_mins: u64) -> String {
    let exe = xml_escape(&exe.display().to_string());
    let secs = interval_mins.saturating_mul(60);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>monitor</string>
    <string>run</string>
  </array>
  <key>StartInterval</key>
  <integer>{secs}</integer>
  <key>RunAtLoad</key>
  <false/>
  <key>StandardOutPath</key>
  <string>/dev/null</string>
  <key>StandardErrorPath</key>
  <string>/dev/null</string>
</dict>
</plist>
"#
    )
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
fn install_scheduler(home: &Path, exe: &Path, interval_mins: u64) -> Result<PathBuf> {
    let plist = scheduler_path(home);
    if let Some(dir) = plist.parent() {
        fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    }
    let uid = macos_uid().context("can't determine user id for launchctl")?;
    let domain = format!("gui/{uid}");
    // Unload any previous copy cleanly before writing the new one.
    let _ = Command::new("/bin/launchctl").args(["bootout", &domain]).arg(&plist).stdin(Stdio::null()).output();
    fs::write(&plist, render_plist(exe, interval_mins)).with_context(|| format!("can't write {}", plist.display()))?;
    let out = Command::new("/bin/launchctl")
        .args(["bootstrap", &domain])
        .arg(&plist)
        .stdin(Stdio::null())
        .output()
        .context("can't run launchctl")?;
    if !out.status.success() {
        // Inside headless/non-GUI test environments launchctl bootstrap may reject gui/<uid>;
        // keep the plist written and surface a clear note only if launchctl actually failed.
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        anyhow::bail!("launchctl bootstrap failed: {err}");
    }
    Ok(plist)
}

#[cfg(target_os = "macos")]
fn remove_scheduler(home: &Path) -> Result<()> {
    let plist = scheduler_path(home);
    if let Some(uid) = macos_uid() {
        let domain = format!("gui/{uid}");
        let _ = Command::new("/bin/launchctl").args(["bootout", &domain]).arg(&plist).stdin(Stdio::null()).output();
    }
    if plist.exists() {
        fs::remove_file(&plist).with_context(|| format!("can't remove {}", plist.display()))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_uid() -> Option<u32> {
    let out = Command::new("/usr/bin/id").arg("-u").stdin(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(target_os = "linux")]
fn render_systemd(exe: &Path, interval_mins: u64) -> (String, String) {
    let exe_escaped = exe.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    let service = format!(
        "[Unit]\n\
         Description=pureko scheduled disk health check\n\n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart=\"{exe_escaped}\" monitor run\n"
    );
    let timer = format!(
        "[Unit]\n\
         Description=Run pureko disk health check every {interval_mins} minutes\n\n\
         [Timer]\n\
         OnBootSec=5min\n\
         OnUnitActiveSec={interval_mins}min\n\
         Persistent=true\n\n\
         [Install]\n\
         WantedBy=timers.target\n"
    );
    (service, timer)
}

#[cfg(target_os = "linux")]
fn install_scheduler(home: &Path, exe: &Path, interval_mins: u64) -> Result<PathBuf> {
    let timer_path = scheduler_path(home);
    let dir = timer_path.parent().context("systemd path has no parent")?;
    let service_path = dir.join("pureko-monitor.service");
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let (service, timer) = render_systemd(exe, interval_mins);
    fs::write(&service_path, service).with_context(|| format!("can't write {}", service_path.display()))?;
    fs::write(&timer_path, timer).with_context(|| format!("can't write {}", timer_path.display()))?;
    let systemctl = platform::find_program("systemctl").context("`systemctl` is required to enable the systemd user timer")?;
    let _ = Command::new(&systemctl).args(["--user", "daemon-reload"]).stdin(Stdio::null()).output();
    let out = Command::new(&systemctl)
        .args(["--user", "enable", "--now", "pureko-monitor.timer"])
        .stdin(Stdio::null())
        .output()
        .context("can't run systemctl")?;
    anyhow::ensure!(out.status.success(), "systemctl failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(timer_path)
}

#[cfg(target_os = "linux")]
fn remove_scheduler(home: &Path) -> Result<()> {
    let timer_path = scheduler_path(home);
    let service_path = timer_path.parent().map(|d| d.join("pureko-monitor.service"));
    if let Some(systemctl) = platform::find_program("systemctl") {
        let _ = Command::new(&systemctl).args(["--user", "disable", "--now", "pureko-monitor.timer"]).stdin(Stdio::null()).output();
    }
    let _ = fs::remove_file(&timer_path);
    if let Some(s) = service_path {
        let _ = fs::remove_file(s);
    }
    if let Some(systemctl) = platform::find_program("systemctl") {
        let _ = Command::new(&systemctl).args(["--user", "daemon-reload"]).stdin(Stdio::null()).output();
    }
    Ok(())
}

#[cfg(unix)]
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn inc(key: &str, metric: u64, lower_is_worse: bool) -> Incident {
        Incident { key: key.into(), kind: "test", metric, lower_is_worse, title: "t", message: "m".into() }
    }

    #[test]
    fn notifies_once_per_incident_and_again_only_on_2x_change_or_recurrence() {
        let empty = HashMap::new();
        let grow = inc("grow:/logs", 2 * GB, false);
        let low = inc("low_disk", 8 * GB, true);

        // First sighting: both notify.
        let (to_notify, state1) = reconcile(&empty, &[grow.clone(), low.clone()], 100);
        assert_eq!(to_notify.len(), 2);

        // Unchanged or modest worsening: silent.
        let grow_small = inc("grow:/logs", 3 * GB, false);
        let low_small = inc("low_disk", 6 * GB, true);
        let (to_notify2, state2) = reconcile(&state1, &[grow_small, low_small], 200);
        assert!(to_notify2.is_empty());

        // Worsened 2x: both notify again.
        let grow_2x = inc("grow:/logs", 4 * GB, false);
        let low_half = inc("low_disk", 4 * GB, true);
        let (to_notify3, state3) = reconcile(&state2, &[grow_2x, low_half], 300);
        assert_eq!(to_notify3.len(), 2);

        // Resolved: dropped from state so a future recurrence notifies cleanly.
        let (to_notify4, state4) = reconcile(&state3, &[], 400);
        assert!(to_notify4.is_empty());
        assert!(state4.is_empty());
        let (to_notify5, _) = reconcile(&state4, &[grow], 500);
        assert_eq!(to_notify5.len(), 1);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn plist_escapes_xml_and_sets_interval() {
        let xml = render_plist(Path::new("/Users/me/a&b/pureko"), 30);
        assert!(xml.contains("<string>/Users/me/a&amp;b/pureko</string>"));
        assert!(xml.contains("<integer>1800</integer>"));
        assert!(xml.contains("<string>com.diantowa.pureko.monitor</string>"));
    }
}
