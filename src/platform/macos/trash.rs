use crate::clean::reason;
use anyhow::{Context, Result, ensure};
use std::path::Path;
use std::process::{Command, Stdio};

/// Uses `/usr/bin/trash` (macOS 15+) by absolute path so a PATH binary can't intercept it,
/// falling back to Finder (which passes the path as argv, never spliced into AppleScript).
pub fn move_to_trash(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "not an absolute path");
    let apple = Path::new("/usr/bin/trash");
    let out = if apple.exists() {
        Command::new(apple).arg(path).stdin(Stdio::null()).output().context("cannot start trash")?
    } else {
        finder(path)?
    };
    if out.status.success() {
        return Ok(());
    }
    // `/usr/bin/trash` can't prompt for a password; Finder can (for root-owned .pkg apps).
    if apple.exists() && finder(path)?.status.success() {
        return Ok(());
    }
    anyhow::bail!("could not move it to the Trash: {}", reason(&out.stderr))
}

fn finder(path: &Path) -> Result<std::process::Output> {
    Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "tell application \"Finder\" to delete (POSIX file (item 1 of argv))", "-e", "end run"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .context("cannot start osascript")
}
