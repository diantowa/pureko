//! The undoable delete: move to the Trash, for what the user picked by hand.

use crate::clean::reason;
use anyhow::{Context, Result, ensure};
use std::path::Path;
use std::process::{Command, Stdio};

/// Apple's `trash` (macOS 15+), called by absolute path so a `trash` earlier on PATH never gets
/// the request; else Finder through AppleScript, the path passed as an argument and never
/// spliced into the script. Finder also asks for a password when an app belongs to root.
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
    // `trash` can't ask for a password; Finder can (an app installed by a .pkg belongs to root).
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
