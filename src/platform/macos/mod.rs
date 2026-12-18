mod browser;
mod config;
mod system;
mod trash;

use super::{OpenFile, Zone};
use crate::clean::reason;
use anyhow::{Context, Result, ensure};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use config::*;
pub use system::{scan as system_junk, trash as trash_contents};
pub use trash::move_to_trash;

/// Reject root and verify ownership of HOME so a doctored HOME cannot widen the guard.
pub fn home() -> Result<PathBuf> {
    let uid = uid().context("can't tell which user this is")?;
    ensure!(uid != 0, "pureko doesn't run as root: run it as yourself, it asks for a password when it needs one");
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
    ensure!(home.is_absolute() && home != Path::new("/"), "HOME must be your home folder, not {}", home.display());
    let meta = std::fs::metadata(&home).with_context(|| format!("can't open HOME ({})", home.display()))?;
    ensure!(meta.is_dir() && meta.uid() == uid, "HOME ({}) is not a folder you own", home.display());
    Ok(home)
}

fn uid() -> Option<u32> {
    let out = Command::new("/usr/bin/id").arg("-u").stdin(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub fn data_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/pureko")
}

/// Normalised through `/private` because `/var` is a symlink; holds `T`, `C`, and `X`.
pub fn user_dir() -> Option<PathBuf> {
    let out = Command::new("/usr/bin/getconf").arg("DARWIN_USER_DIR").output().ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    let base = dir.trim().trim_end_matches('/').strip_suffix("/0")?;
    Some(if base.starts_with("/var/") { PathBuf::from(format!("/private{base}")) } else { PathBuf::from(base) })
}

pub fn processes() -> Option<Vec<String>> {
    let out = Command::new("/bin/ps").args(["-axo", "comm="]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // Sanity check: launchd is always present; an empty or filtered list can't be trusted.
    if !text.lines().any(|l| l.trim().ends_with("launchd")) {
        return None;
    }
    Some(text.lines().map(|l| l.trim().to_owned()).collect())
}

pub fn command_lines() -> Option<Vec<String>> {
    let out = Command::new("/bin/ps").args(["-axww", "-o", "args="]).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect())
}

/// `lsof` exits 1 whenever any file is unreadable, so a non-zero exit is not a failure.
pub fn open_files() -> Option<Vec<OpenFile>> {
    let out = Command::new("/usr/sbin/lsof").args(["-n", "-P", "-w", "+L", "-F", "pcfatskn"]).stdin(Stdio::null()).output().ok()?;
    let files = parse_lsof(&String::from_utf8_lossy(&out.stdout));
    (!files.is_empty()).then_some(files)
}

// lsof -F: p/c per process, then f/a/t/s/k/n per file (n last).
fn parse_lsof(text: &str) -> Vec<OpenFile> {
    let (mut pid, mut program) = (0, "");
    let (mut writing, mut regular, mut bytes, mut links) = (false, false, 0, 1);
    let mut files = Vec::new();
    for line in text.lines() {
        let mut chars = line.chars();
        let Some(field) = chars.next() else { continue };
        let value = chars.as_str();
        match field {
            'p' => pid = value.parse().unwrap_or(0),
            'c' => program = value,
            'f' => (writing, regular, bytes, links) = (false, false, 0, 1),
            'a' => writing = matches!(value, "w" | "u"),
            't' => regular = value == "REG",
            's' => bytes = value.parse().unwrap_or(0),
            'k' => links = value.parse().unwrap_or(1),
            'n' if regular => {
                files.push(OpenFile { pid, program: program.to_owned(), path: PathBuf::from(value), bytes, writing, deleted: links == 0 });
            }
            _ => {}
        }
    }
    files
}

pub fn process_cwds() -> Vec<(String, PathBuf)> {
    let Ok(out) = Command::new("/usr/sbin/lsof").args(["-n", "-P", "-w", "-d", "cwd", "-F", "cn"]).stdin(Stdio::null()).output() else {
        return Vec::new();
    };
    parse_lsof_cwds(&String::from_utf8_lossy(&out.stdout))
}

fn parse_lsof_cwds(text: &str) -> Vec<(String, PathBuf)> {
    let mut program = "";
    let mut cwds = Vec::new();
    for line in text.lines() {
        let mut chars = line.chars();
        let Some(field) = chars.next() else { continue };
        let value = chars.as_str();
        match field {
            'c' => program = value,
            'n' if !program.is_empty() && value.starts_with('/') => {
                cwds.push((program.to_owned(), PathBuf::from(value)));
            }
            _ => {}
        }
    }
    cwds
}

pub fn allocated(meta: &Metadata) -> u64 {
    meta.blocks() * 512
}

pub fn same_file(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

pub fn hard_link_id(meta: &Metadata) -> Option<(u64, u64)> {
    (!meta.is_dir() && meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

pub fn free_space(path: &Path) -> Option<u64> {
    let out = Command::new("/bin/df").arg("-k").arg(path).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kb * 1024)
}

pub fn reveal(path: &Path) {
    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).output();
}

pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    let out =
        Command::new("/usr/bin/tccutil").args(["reset", "All", bundle_id]).stdin(Stdio::null()).output().context("cannot start tccutil")?;
    ensure!(out.status.success(), "tccutil failed: {}", reason(&out.stderr));
    Ok(())
}

pub fn admin_empty(path: &Path) -> Result<()> {
    // sudo prompts on /dev/tty; find -P never follows symlinks and -delete runs depth-first.
    let out = Command::new("/usr/bin/sudo")
        .args(["/usr/bin/find", "-P"])
        .arg(path)
        .args(["-mindepth", "1", "-delete"])
        .stdin(Stdio::null())
        .output()
        .context("cannot start sudo")?;
    ensure!(out.status.success(), "sudo failed: {}", reason(&out.stderr));
    Ok(())
}

/// Bootout before deleting a LaunchAgents plist so the job stops now instead of at logout.
pub fn stop_login_item(path: &Path) {
    let agent = path.parent().and_then(Path::file_name).is_some_and(|n| n == "LaunchAgents");
    if !agent || path.extension().is_none_or(|e| e != "plist") {
        return;
    }
    let Some(uid) = uid() else { return };
    let _ = Command::new("/bin/launchctl").arg("bootout").arg(format!("gui/{uid}")).arg(path).stdin(Stdio::null()).output();
}

pub fn extra_roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/Library/Logs")]
}

pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if config::KEEP.contains(one) => Some(format!("macOS needs the ~/{one} folder itself; pick what is inside")),
        ["Library", one] => Some(format!("~/Library/{one} holds data for every app; pick what is inside")),
        _ => None,
    }
}

pub fn is_app_bundle(path: &Path) -> bool {
    path.parent() == Some(Path::new("/Applications")) && path.extension().is_some_and(|e| e == "app")
}

pub fn zone(first: &str, second: Option<&str>) -> Zone {
    match (first, second) {
        ("Library", Some("Caches" | "Logs")) | (".Trash" | ".cache" | ".npm" | "Downloads", _) => Zone::Safe,
        ("Library", _) => Zone::Risky("app data and settings: an app may lose data or stop working"),
        ("Documents" | "Desktop" | "Pictures" | "Movies" | "Music", _) => {
            Zone::Risky("your own files: be sure you have a copy somewhere else")
        }
        (dot, _) if dot.starts_with('.') => Zone::Risky("settings or an installed tool: something may stop working"),
        _ => Zone::Unknown,
    }
}

pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
}

pub fn command(program: &str) -> Command {
    Command::new(program)
}

pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

/// macOS volumes are case-insensitive by default, so `~/.SSH` matches `~/.ssh`.
pub fn fold(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{parse_lsof, parse_lsof_cwds};
    use std::path::PathBuf;

    #[test]
    fn reads_process_cwds_from_lsof() {
        let text = "p10\ncrust-analyzer\nfcwd\nn/Users/me/Spaces/raito\np11\nccargo\nfcwd\nn/Users/me/Spaces/pureko\n";
        let cwds = parse_lsof_cwds(text);
        assert_eq!(
            cwds,
            vec![
                ("rust-analyzer".into(), PathBuf::from("/Users/me/Spaces/raito")),
                ("cargo".into(), PathBuf::from("/Users/me/Spaces/pureko")),
            ]
        );
    }

    #[test]
    fn reads_open_files_from_lsof() {
        let text = "p42\ncAntigravity\nfcwd\na \ntDIR\ns96\nk3\nn/Users/me\n\
                    f12\naw\ntREG\ns5000\nk1\nn/Users/me/logs/main.log\n\
                    f13\nau\ntREG\ns900\nk0\nn/private/tmp/gone\n\
                    p7\ncHelium\nftxt\na \ntREG\ns77\nk1\nn/Applications/Helium.app/x\n";
        let files = parse_lsof(text);
        assert_eq!(files.len(), 3, "the folder is not a file");
        assert!(files[0].writing && !files[0].deleted && files[0].bytes == 5000 && files[0].pid == 42);
        assert!(files[1].writing && files[1].deleted);
        assert!(!files[2].writing && files[2].program == "Helium");
    }
}
