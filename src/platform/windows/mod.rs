mod browser;
mod config;
mod system;

use super::{OpenFile, Zone};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::borrow::Cow;
use std::fs::Metadata;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use config::*;
pub use system::{recycle_bin as trash_contents, scan as system_junk};

/// Reject elevated shells and system profiles so USERPROFILE cannot widen the guard.
pub fn home() -> Result<PathBuf> {
    ensure!(
        !elevated().context("can't tell whether this terminal runs as administrator")?,
        "pureko doesn't run as administrator: run it from a normal terminal"
    );
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).context("USERPROFILE is not set")?;
    ensure!(home.is_absolute() && home.components().count() > 2, "USERPROFILE must be your home folder, not {}", home.display());
    ensure!(!fold(&home).starts_with(fold(&system_root())), "USERPROFILE ({}) is a system profile", home.display());
    let meta = std::fs::symlink_metadata(&home).with_context(|| format!("can't open USERPROFILE ({})", home.display()))?;
    ensure!(meta.is_dir(), "USERPROFILE ({}) is not a folder", home.display());
    Ok(home)
}

// S-1-16-12288 = High Mandatory Level (elevated), S-1-16-16384 = System.
fn elevated() -> Option<bool> {
    let out = Command::new(system32("whoami.exe")).arg("/groups").stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.contains("S-1-16-12288") || text.contains("S-1-16-16384"))
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

fn system32(program: &str) -> PathBuf {
    system_root().join("System32").join(program)
}

pub fn data_dir(home: &Path) -> PathBuf {
    home.join(r"AppData\Local\pureko")
}

/// Only accept `%TEMP%` when nested under `USERPROFILE` so a doctored `TEMP` can't widen the guard.
pub fn user_dir() -> Option<PathBuf> {
    let temp = std::env::temp_dir();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    let inside = fold(&temp).starts_with(fold(&home)) && temp.components().count() > home.components().count();
    inside.then_some(temp)
}

pub fn processes() -> Option<Vec<String>> {
    let out = Command::new(system32("tasklist.exe")).args(["/fo", "csv", "/nh"]).stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    // `"chrome.exe","1234","Console","1","120,000 K"`
    let procs: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split('"').next().map(str::to_owned))
        .collect();
    (!procs.is_empty()).then_some(procs)
}

pub fn command_lines() -> Option<Vec<String>> {
    let out = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_Process | ForEach-Object CommandLine"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect())
}

/// Listing open handles on Windows requires a kernel driver or unsafe Restart Manager APIs.
pub fn open_files() -> Option<Vec<OpenFile>> {
    None
}

/// Reading another process's cwd requires unsafe APIs; callers fall back to `processes()`.
pub fn process_cwds() -> Vec<(String, PathBuf)> {
    Vec::new()
}

pub fn allocated(meta: &Metadata) -> u64 {
    meta.len()
}

/// File-index checks need unsafe APIs; symlink creation requires admin or Developer Mode.
pub fn same_file(_a: &Metadata, _b: &Metadata) -> bool {
    true
}

pub fn hard_link_id(_meta: &Metadata) -> Option<(u64, u64)> {
    None
}

pub fn free_space(path: &Path) -> Option<u64> {
    let root = path.ancestors().last()?.to_string_lossy().replace('\'', "''");
    let script = format!("[System.IO.DriveInfo]::new('{root}').AvailableFreeSpace");
    let out = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub fn reveal(path: &Path) {
    // Explorer requires `/select,"C:\a b"` verbatim; Windows paths cannot contain quotes.
    let _ = Command::new(system_root().join("explorer.exe")).raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    bail!("{bundle_id}: there are no app permissions to forget on Windows")
}

pub fn admin_empty(path: &Path) -> Result<()> {
    bail!("{}: needs an administrator, which pureko never runs as", path.display())
}

pub fn stop_login_item(_path: &Path) {}

pub fn move_to_trash(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "not an absolute path");
    trash::delete(path).map_err(|e| anyhow!("could not move it to the Recycle Bin: {e}"))
}

/// Windows paths are case-insensitive and may carry `\\?\` or `\\?\UNC\` verbatim prefixes.
pub fn fold(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let normalized = if raw.contains('/') { Cow::Owned(raw.replace('/', "\\")) } else { raw };
    if let Some(rest) = normalized.strip_prefix(r"\\?\UNC\") {
        let mut out = String::with_capacity(2 + rest.len());
        out.push_str(r"\\");
        for ch in rest.chars() {
            out.extend(ch.to_lowercase());
        }
        PathBuf::from(out)
    } else {
        PathBuf::from(strip_verbatim(&normalized).to_lowercase())
    }
}

fn strip_verbatim(text: &str) -> &str {
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => text,
    }
}

/// Strip `\\?\` from `fs::canonicalize` so results stay comparable with `USERPROFILE`.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    let real = path.canonicalize()?;
    let text = real.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(strip_verbatim(&text)),
    })
}

/// Skip bare names when searching `PATH`: npm puts a POSIX shell script next to the `.cmd` shim.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: Vec<String> = if Path::new(program).extension().is_some() {
        vec![program.to_string()]
    } else {
        [".exe", ".com", ".cmd", ".bat"].iter().map(|ext| format!("{program}{ext}")).collect()
    };
    std::env::split_paths(&path).find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}

pub fn command(program: &str) -> Command {
    find_program(program).map_or_else(|| Command::new(program), Command::new)
}

pub fn extra_roots() -> Vec<PathBuf> {
    Vec::new()
}

fn is(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if config::KEEP.iter().any(|k| is(k, one)) => Some(format!(r"Windows needs the ~\{one} folder itself; pick what is inside")),
        [app, one] if is(app, "AppData") => Some(format!(r"~\AppData\{one} holds data for every app; pick what is inside")),
        [app, local, one] if is(app, "AppData") && is(local, "Local") && config::SHARED_LOCAL.iter().any(|s| is(s, one)) => {
            Some(format!(r"~\AppData\Local\{one} holds data for every app; pick what is inside"))
        }
        _ => None,
    }
}

pub fn is_app_bundle(_path: &Path) -> bool {
    false
}

pub fn zone(first: &str, _second: Option<&str>) -> Zone {
    if is(first, "downloads") || is(first, ".cache") || is(first, ".npm") {
        Zone::Safe
    } else if is(first, "appdata") {
        Zone::Risky("app data and settings: an app may lose data or stop working")
    } else if ["documents", "desktop", "pictures", "videos", "music"].iter().any(|s| is(first, s))
        || first.get(..8).is_some_and(|p| is(p, "onedrive"))
    {
        Zone::Risky("your own files: be sure you have a copy somewhere else")
    } else if first.starts_with('.') {
        Zone::Risky("settings or an installed tool: something may stop working")
    } else {
        Zone::Unknown
    }
}
