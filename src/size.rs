//! Allocated size on disk, the way `du` counts it.

use crate::platform::{allocated, hard_link_id};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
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
    if let Some(id) = hard_link_id(&meta) {
        let first = seen.lock().map(|mut s| s.insert(id)).unwrap_or(true);
        if !first {
            return 0;
        }
    }
    let own = allocated(&meta);
    if !meta.is_dir() {
        return own;
    }
    let Ok(entries) = fs::read_dir(path) else { return own };
    let children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    own + children.par_iter().map(|c| walk(c, seen)).sum::<u64>()
}
