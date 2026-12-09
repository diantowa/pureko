//! Carry out the chosen actions, several at once. Every path goes through the guard first.

use crate::guard::Guard;
use crate::history::History;
use crate::model::{Action, Item};
use crate::trash::move_to_trash;
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

pub enum Progress<'a> {
    Start(&'a Item),
    /// `Some(error)` when it failed.
    Done(&'a Item, Option<&'a str>),
}

/// Returns how many failed (each failure is reported through `progress`).
/// Runs up to `jobs` items at a time, biggest first, then the root-owned ones one by one at
/// the end: sudo asks for a password on the terminal and parallel prompts would garble it.
pub fn run(items: &[Item], guard: &Guard, history: &History, jobs: usize, progress: impl Fn(Progress<'_>) + Sync) -> usize {
    let (admin, user): (Vec<&Item>, Vec<&Item>) = items.iter().partition(|i| matches!(i.action, Action::AdminEmpty));
    let mut user = user;
    // Longest first: the big `node_modules` should not be the one left running alone at the end.
    user.sort_by_key(|i| std::cmp::Reverse(i.bytes));

    let one = |item: &&Item| {
        progress(Progress::Start(item));
        let result = apply(item, guard).map_err(|e| format!("{e:#}"));
        history.record(item, result.as_ref().err().map(String::as_str));
        progress(Progress::Done(item, result.as_ref().err().map(String::as_str)));
        usize::from(result.is_err())
    };
    let failures: usize = match rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build() {
        // with_max_len(1): hand out one item per task, so a free worker always takes the next one.
        Ok(pool) => pool.install(|| user.par_iter().with_max_len(1).map(one).sum()),
        Err(_) => user.iter().map(one).sum(),
    };
    failures + admin.iter().map(one).sum::<usize>()
}

fn apply(item: &Item, guard: &Guard) -> Result<()> {
    match &item.action {
        Action::Remove => {
            guard.check(&item.path)?;
            remove(&item.path)
        }
        Action::Empty => {
            guard.check_contents(&item.path)?;
            let mut first_err = None;
            for entry in fs::read_dir(&item.path)?.flatten() {
                if let Err(e) = remove(&entry.path()) {
                    first_err.get_or_insert(e);
                }
            }
            first_err.map_or(Ok(()), Err)
        }
        Action::Trash => {
            guard.check_pick(&item.path)?;
            unload(&item.path);
            move_to_trash(&item.path)
        }
        Action::RemovePicked => {
            guard.check_pick(&item.path)?;
            unload(&item.path);
            remove(&item.path)
        }
        Action::Forget(bundle_id) => {
            let out = Command::new("/usr/bin/tccutil")
                .args(["reset", "All", bundle_id])
                .stdin(Stdio::null())
                .output()
                .context("cannot start tccutil")?;
            ensure!(out.status.success(), "tccutil failed: {}", reason(&out.stderr));
            Ok(())
        }
        Action::AdminEmpty => {
            guard.check_contents(&item.path)?;
            // sudo asks on /dev/tty, so capturing the output still shows the password prompt.
            // `find` never follows symlinks (-P is the default) and -delete works depth-first.
            let out = Command::new("/usr/bin/sudo")
                .args(["/usr/bin/find", "-P"])
                .arg(&item.path)
                .args(["-mindepth", "1", "-delete"])
                .stdin(Stdio::null())
                .output()
                .context("cannot start sudo")?;
            ensure!(out.status.success(), "sudo failed: {}", reason(&out.stderr));
            Ok(())
        }
        Action::Run { program, args } => {
            // Captured, so the tool's own chatter never lands in pureko's screen.
            let out =
                Command::new(program).args(*args).stdin(Stdio::null()).output().with_context(|| format!("cannot start `{program}`"))?;
            ensure!(out.status.success(), "`{program} {}` failed: {}", args.join(" "), reason(&out.stderr));
            Ok(())
        }
    }
}

/// The most telling stderr line: the first one that says "error", else the last non-empty one.
/// (Node's last line is just "Node.js vXX", which explains nothing.)
pub fn reason(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines
        .iter()
        .find(|l| l.to_ascii_lowercase().contains("error"))
        .or(lines.last())
        .map_or_else(|| "no error output".to_string(), |l| (*l).to_string())
}

/// A login item's plist in ~/Library/LaunchAgents: stop the job first, or it keeps running
/// (and may put its app's files back) until the next logout.
fn unload(path: &Path) {
    let agent = path.parent().and_then(Path::file_name).is_some_and(|n| n == "LaunchAgents");
    if !agent || path.extension().is_none_or(|e| e != "plist") {
        return;
    }
    let Some(uid) = uid() else { return };
    // Fails harmlessly when the job isn't loaded.
    let _ = Command::new("/bin/launchctl").arg("bootout").arg(format!("gui/{uid}")).arg(path).stdin(Stdio::null()).output();
}

/// Who pureko runs as (`id -u`); `None` if that can't be told.
pub fn uid() -> Option<u32> {
    let out = Command::new("/usr/bin/id").arg("-u").stdin(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// `remove_dir_all` does not follow symlinks, so a link inside is removed, not its target.
fn remove(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
        .with_context(|| format!("cannot remove {}", path.display()))
}
