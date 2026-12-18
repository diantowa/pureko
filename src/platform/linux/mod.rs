//! Uses fixed home-relative paths instead of `XDG_*` env vars so a doctored environment can't widen the guard.

mod browser;
mod config;
mod system;

use super::{OpenFile, Zone};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use config::*;
pub use system::{scan as system_junk, trash as trash_contents};

/// Reject root and verify ownership of HOME so a doctored HOME cannot widen the guard.
pub fn home() -> Result<PathBuf> {
    let uid = uid().context("can't tell which user this is")?;
    ensure!(uid != 0, "pureko doesn't run as root: run it as yourself");
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
    ensure!(home.is_absolute() && home != Path::new("/"), "HOME must be your home folder, not {}", home.display());
    let meta = fs::metadata(&home).with_context(|| format!("can't open HOME ({})", home.display()))?;
    ensure!(meta.is_dir() && meta.uid() == uid, "HOME ({}) is not a folder you own", home.display());
    Ok(home)
}

// Read effective uid from `/proc` instead of `/usr/bin/id` (absent on NixOS).
fn uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    // `Uid:	real	effective	saved	filesystem`
    let ids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    ids.split_whitespace().nth(1)?.parse().ok()
}

pub fn data_dir(home: &Path) -> PathBuf {
    home.join(".local/share/pureko")
}

/// `/tmp` is shared across users and cleaned by systemd, so Linux has no per-user temp root.
pub fn user_dir() -> Option<PathBuf> {
    None
}

pub fn processes() -> Option<Vec<String>> {
    let me = std::process::id().to_string();
    let mut found_me = false;
    let mut procs = Vec::new();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().filter(|n| n.bytes().all(|b| b.is_ascii_digit())) else { continue };
        found_me |= pid == me;
        let dir = entry.path();
        let exe = fs::read_link(dir.join("exe")).ok().map(|p| {
            // Binaries updated while running appear as `<path> (deleted)`.
            let text = p.to_string_lossy();
            text.strip_suffix(" (deleted)").unwrap_or(&text).to_owned()
        });
        let short = || {
            let mut comm = fs::read_to_string(dir.join("comm")).ok()?;
            comm.truncate(comm.trim_end().len());
            Some(comm)
        };
        procs.extend(exe.or_else(short));
    }
    // Sanity check: pureko itself must be present; otherwise the list can't be trusted.
    found_me.then_some(procs)
}

pub fn command_lines() -> Option<Vec<String>> {
    let lines = fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| fs::read(e.path().join("cmdline")).ok())
        .map(|mut raw| {
            for b in &mut raw {
                if *b == 0 {
                    *b = b' ';
                }
            }
            String::from_utf8(raw).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
        })
        .collect();
    Some(lines)
}

pub fn open_files() -> Option<Vec<OpenFile>> {
    let mut files = Vec::new();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let dir = entry.path();
        let Ok(fds) = fs::read_dir(dir.join("fd")) else { continue };
        let mut program: Option<String> = None;
        for fd in fds.flatten() {
            let fd_path = fd.path();
            let Ok(target) = fs::read_link(&fd_path) else { continue };
            let Some(target) = target.to_str().filter(|t| t.starts_with('/')) else { continue };
            let (target, deleted) = target.strip_suffix(" (deleted)").map_or((target, false), |t| (t, true));
            let Ok(meta) = fs::metadata(&fd_path) else { continue };
            if !meta.is_file() {
                continue;
            }
            let flags = fs::read_to_string(dir.join("fdinfo").join(fd.file_name()))
                .ok()
                .and_then(|info| info.lines().find_map(|l| l.strip_prefix("flags:")).and_then(|f| u32::from_str_radix(f.trim(), 8).ok()));
            // O_WRONLY is 1, O_RDWR is 2.
            let writing = flags.is_some_and(|f| f & 0o3 != 0);
            let prog = program.get_or_insert_with(|| fs::read_to_string(dir.join("comm")).map(|c| c.trim().to_owned()).unwrap_or_default());
            files.push(OpenFile { pid, program: prog.clone(), path: PathBuf::from(target), bytes: meta.len(), writing, deleted });
        }
    }
    Some(files)
}

pub fn process_cwds() -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| {
            let dir = e.path();
            let cwd = fs::read_link(dir.join("cwd")).ok()?;
            let mut program = fs::read_to_string(dir.join("comm")).ok()?;
            if program.starts_with(char::is_whitespace) {
                program = program.trim().to_owned();
            } else {
                program.truncate(program.trim_end().len());
            }
            Some((program, cwd))
        })
        .collect()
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
    let out = Command::new(system_bin("df")?).args(["-P", "-k"]).arg(path).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    available_kb(text.lines().nth(1)?).map(|kb| kb * 1024)
}

// Match the capacity percentage field so spaces in device or mount names don't shift indices.
fn available_kb(line: &str) -> Option<u64> {
    let mut prev: Option<&str> = None;
    for field in line.split_whitespace() {
        if field.strip_suffix('%').is_some_and(|n| n.parse::<u8>().is_ok()) {
            return prev?.parse().ok();
        }
        prev = Some(field);
    }
    None
}

// Fixed paths prevent PATH hijacking; NixOS puts core binaries under `/run/current-system/sw/bin`.
fn system_bin(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/run/current-system/sw/bin"].iter().map(|dir| Path::new(dir).join(name)).find(|p| p.is_file())
}

/// Requires a desktop session so `xdg-open` never spawns a text browser inside pureko's TUI.
pub fn reveal(path: &Path) {
    let desktop = ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    let (Some(folder), Some(open), true) = (path.parent(), system_bin("xdg-open"), desktop) else { return };
    let _ = Command::new(open).arg(folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    bail!("{bundle_id}: there are no app permissions to forget on Linux")
}

pub fn admin_empty(path: &Path) -> Result<()> {
    bail!("{}: belongs to root, which pureko never runs as", path.display())
}

pub fn stop_login_item(_path: &Path) {}

pub fn move_to_trash(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "not an absolute path");
    trash::delete(path).map_err(|e| anyhow!("could not move it to the Trash: {e}"))
}

/// Linux filesystems are case-sensitive, so paths are compared unfolded.
pub fn fold(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
}

pub fn command(program: &str) -> Command {
    Command::new(program)
}

pub fn extra_roots() -> Vec<PathBuf> {
    Vec::new()
}

pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if config::KEEP.contains(one) => Some(format!("your desktop expects the ~/{one} folder itself; pick what is inside")),
        [".local", one @ ("share" | "state" | "bin" | "lib")] | [".var", one @ "app"] => {
            Some(format!("~/{}/{one} holds data for every app; pick what is inside", parts[0]))
        }
        _ => None,
    }
}

pub fn is_app_bundle(_path: &Path) -> bool {
    false
}

pub fn zone(first: &str, second: Option<&str>) -> Zone {
    match (first, second) {
        (".cache" | ".npm" | "Downloads", _) => Zone::Safe,
        (".local", Some("share")) | (".config" | ".local" | ".var" | "snap", _) => {
            Zone::Risky("app data and settings: an app may lose data or stop working")
        }
        ("Documents" | "Desktop" | "Pictures" | "Videos" | "Music", _) => {
            Zone::Risky("your own files: be sure you have a copy somewhere else")
        }
        (dot, _) if dot.starts_with('.') => Zone::Risky("settings or an installed tool: something may stop working"),
        _ => Zone::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::available_kb;

    #[test]
    fn reads_free_space_past_spaces_in_names() {
        assert_eq!(available_kb("/dev/nvme0n1p2  490617784 210 270000000  44% /"), Some(270_000_000));
        assert_eq!(available_kb("My Drive 100 50 42 55% /media/me/My Drive"), Some(42));
        assert_eq!(available_kb("garbage"), None);
    }
}
