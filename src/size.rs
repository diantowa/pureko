//! Allocated size on disk, the way `du` counts it.

use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Allocated bytes under `path`. Symlinks are never followed and a hard-linked
/// file is counted once (pnpm's node_modules are mostly hard links into its store).
pub fn disk_usage(path: &Path) -> u64 {
    let seen = Mutex::new(HashSet::new());
    walk(path, &seen)
}

fn walk(path: &Path, seen: &Mutex<HashSet<(u64, u64)>>) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() && meta.nlink() > 1 {
        let first = seen.lock().map(|mut s| s.insert((meta.dev(), meta.ino()))).unwrap_or(true);
        if !first {
            return 0;
        }
    }
    let own = meta.blocks() * 512;
    if !meta.is_dir() {
        return own;
    }
    let Ok(entries) = fs::read_dir(path) else { return own };
    let children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    own + children.par_iter().map(|c| walk(c, seen)).sum::<u64>()
}

/// Free bytes on the volume holding `path`, from `df` (APFS-aware, unlike summing sizes).
pub fn free_space(path: &Path) -> Option<u64> {
    let out = std::process::Command::new("/bin/df").arg("-k").arg(path).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kb * 1024)
}
