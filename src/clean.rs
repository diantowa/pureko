//! Carry out the chosen actions, several at once. Every path goes through the guard first.

use crate::aside;
use crate::guard::Guard;
use crate::history::History;
use crate::model::{Action, Item};
use crate::platform::{self, move_to_trash};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// A log changed this recently is taken to be open in the program writing it.
const STILL_WRITTEN: Duration = Duration::from_secs(600);

pub enum Progress<'a> {
    Start(&'a Item),
    /// `Some(error)` when it failed.
    Done(&'a Item, Option<&'a str>),
}

/// Returns how many failed (each failure is reported through `progress`).
/// Runs up to `jobs` items at a time, biggest first, then the root-owned ones one by one at
/// the end: sudo asks for a password on the terminal and parallel prompts would garble it.
pub fn run(
    items: &[Item],
    guard: &Guard,
    history: &History,
    home: &Path,
    set_aside_days: u64,
    jobs: usize,
    progress: impl Fn(Progress<'_>) + Sync,
) -> usize {
    let (admin, user): (Vec<&Item>, Vec<&Item>) = items.iter().partition(|i| matches!(i.action, Action::AdminEmpty));
    let mut user = user;
    // Longest first: the big `node_modules` should not be the one left running alone at the end.
    user.sort_by_key(|i| std::cmp::Reverse(i.bytes));

    let one = |item: &&Item| {
        progress(Progress::Start(item));
        let result = apply(item, guard, home, set_aside_days).map_err(|e| format!("{e:#}"));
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

fn apply(item: &Item, guard: &Guard, home: &Path, set_aside_days: u64) -> Result<()> {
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
        Action::Logs => {
            guard.check_contents(&item.path)?;
            empty_logs(&item.path)
        }
        Action::Trash => {
            guard.check_pick(&item.path)?;
            platform::stop_login_item(&item.path);
            move_to_trash(&item.path)
        }
        Action::RemovePicked => {
            guard.check_pick(&item.path)?;
            platform::stop_login_item(&item.path);
            remove(&item.path)
        }
        Action::SetAside => {
            guard.check_pick(&item.path)?;
            platform::stop_login_item(&item.path);
            aside::set_aside(home, &item.path, &item.label, item.bytes, set_aside_days).map(|_| ())
        }
        Action::TrimCargo { keep_days } => {
            guard.check(&item.path)?;
            let keep = Duration::from_secs(keep_days.saturating_mul(86_400));
            let entries = crate::scan::dev::stale_cargo_entries(&item.path, keep);
            let mut first_err = None;
            for entry in entries {
                if let Err(e) = guard.check(&entry).and_then(|()| remove(&entry)) {
                    first_err.get_or_insert(e);
                }
            }
            first_err.map_or(Ok(()), Err)
        }
        Action::Forget(bundle_id) => platform::forget_permissions(bundle_id),
        Action::AdminEmpty => {
            guard.check_contents(&item.path)?;
            platform::admin_empty(&item.path)
        }
        Action::Run { program, args } => {
            // Captured, so the tool's own chatter never lands in pureko's screen.
            let out = platform::command(program)
                .args(*args)
                .stdin(Stdio::null())
                .output()
                .with_context(|| format!("cannot start `{program}`"))?;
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

/// Old logs are deleted, ones still being written are cut to nothing, folders inside are emptied
/// the same way (and removed once empty). Links are removed, never followed.
fn empty_logs(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path)?.is_file() {
        return cut(path);
    }
    let mut first_err = None;
    for entry in fs::read_dir(path)?.flatten() {
        let path = entry.path();
        let result = match entry.file_type() {
            Ok(t) if t.is_dir() => empty_logs(&path).map(|()| {
                // Fails while something in it was only cut: then the folder stays.
                let _ = fs::remove_dir(&path);
            }),
            Ok(t) if t.is_file() && still_written(&path) => cut(&path),
            _ => remove(&path),
        };
        if let Err(e) = result {
            first_err.get_or_insert(e);
        }
    }
    first_err.map_or(Ok(()), Err)
}

fn still_written(path: &Path) -> bool {
    fs::symlink_metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < STILL_WRITTEN)
}

/// Cuts a file to nothing, where it is: the program writing it keeps its handle and goes on, at
/// the new end if it appends (loggers do), else at its old offset, after a hole that takes no
/// disk space. Either way the space comes back now, not when the program quits. Checked to be the very file that was looked at, so a link swapped in meanwhile
/// can't redirect the cut.
pub fn cut(path: &Path) -> Result<()> {
    let before = fs::symlink_metadata(path)?;
    anyhow::ensure!(before.is_file(), "{} is not a plain file", path.display());
    let file = OpenOptions::new().write(true).open(path).with_context(|| format!("cannot open {}", path.display()))?;
    anyhow::ensure!(platform::same_file(&before, &file.metadata()?), "{} changed while being cut", path.display());
    file.set_len(0).with_context(|| format!("cannot cut {}", path.display()))
}

/// `remove_dir_all` does not follow symlinks, so a link inside is removed, not its target.
fn remove(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
        .with_context(|| format!("cannot remove {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;
    use std::fs::File;
    use std::time::SystemTime;

    fn age(path: &Path, secs: u64) {
        let then = SystemTime::now() - Duration::from_secs(secs);
        File::options().write(true).open(path).unwrap().set_modified(then).unwrap();
    }

    #[test]
    fn a_log_still_written_is_cut_an_old_one_deleted() {
        let home = TempHome::new("logs");
        let old = home.file("logs/old.log", 100);
        let now = home.file("logs/now.log", 100);
        let nested = home.file("logs/20261216/window1/renderer.log", 100);
        age(&old, 3600);
        age(&nested, 3600);
        empty_logs(&home.path().join("logs")).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::metadata(&now).unwrap().len(), 0, "kept where its writer has it open");
        assert!(!home.path().join("logs/20261216").exists(), "an emptied folder goes");
        assert!(home.path().join("logs").is_dir(), "the folder itself stays");
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_removed_never_followed() {
        let home = TempHome::new("logs-link");
        let target = home.file("Documents/notes.txt", 100);
        home.dir("logs");
        std::os::unix::fs::symlink(&target, home.path().join("logs/now.log")).unwrap();
        empty_logs(&home.path().join("logs")).unwrap();
        assert_eq!(fs::metadata(&target).unwrap().len(), 100);
        assert!(cut(&home.path().join("logs")).is_err(), "a folder is not cut");
        std::os::unix::fs::symlink(&target, home.path().join("link.log")).unwrap();
        assert!(cut(&home.path().join("link.log")).is_err());
        assert_eq!(fs::metadata(&target).unwrap().len(), 100);
    }

    #[test]
    fn trim_cargo_removes_stale_and_keeps_recent_deps() {
        let home = TempHome::new("clean-trim-cargo");
        let guard = Guard::new(home.path(), None);
        let history = History::open(home.path(), false);

        let target = home.dir("code/app/target");
        let inc = home.file("code/app/target/debug/incremental/s/a.bin", 128);
        let cross = home.file("code/app/target/x86_64-pc-windows-msvc/debug/app.exe", 128);
        let old_dep = home.file("code/app/target/debug/deps/libold.rlib", 128);
        let fresh_dep = home.file("code/app/target/debug/deps/libfresh.rlib", 128);
        age(&old_dep, 14 * 86_400);

        let item = Item::new(crate::model::Category::Dev, "~/code/app/target (trim)", target, Action::TrimCargo { keep_days: 7 });
        let failures = run(&[item], &guard, &history, home.path(), 3, 1, |_| {});
        assert_eq!(failures, 0);
        assert!(!inc.exists(), "incremental should be removed");
        assert!(!cross.exists(), "cross-compile triple should be removed");
        assert!(!old_dep.exists(), "old dep should be removed");
        assert!(fresh_dep.exists(), "recent compiled dep must stay");
    }
}
