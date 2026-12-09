//! Last line of defence before anything is deleted, whatever the scanners produced.

use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub struct Guard {
    roots: Vec<PathBuf>,
    protected: Vec<PathBuf>,
}

impl Guard {
    /// Deletion is only allowed below `home`, the per-user temp root and `/Library/Logs`.
    pub fn new(home: &Path, user_dir: Option<&Path>) -> Self {
        let mut roots = vec![home.to_path_buf()];
        roots.extend(user_dir.map(Path::to_path_buf));
        roots.push(PathBuf::from("/Library/Logs"));
        let protected = [".ssh", ".gnupg", ".config", ".dot", "Documents", "Desktop", "Library/Keychains", "Library/Mail"]
            .iter()
            .map(|p| home.join(p))
            .collect();
        Self { roots, protected }
    }

    /// `path` itself is about to be deleted.
    pub fn check(&self, path: &Path) -> Result<()> {
        self.check_depth(path, 2)
    }

    /// Only what is inside `path` is about to be deleted, so it may sit one level higher
    /// (`~/.Trash`, `/Library/Logs/CrashReporter`).
    pub fn check_contents(&self, path: &Path) -> Result<()> {
        self.check_depth(path, 1)
    }

    fn check_depth(&self, path: &Path, min_depth: usize) -> Result<()> {
        ensure!(path.is_absolute(), "not an absolute path");
        ensure!(!path.components().any(|c| c == Component::ParentDir), "path contains `..`");
        let root = self.roots.iter().find(|r| path.starts_with(r)).context("outside the allowed roots")?;
        let depth = path.components().count() - root.components().count();
        ensure!(depth >= min_depth, "too close to {}", root.display());
        if let Some(p) = self.protected.iter().find(|p| path.starts_with(p) || p.starts_with(path)) {
            bail!("touches protected {}", p.display());
        }
        // No symlink anywhere below the root: a swapped link must not redirect a delete.
        let mut cur = root.clone();
        for comp in path.strip_prefix(root)?.components() {
            cur.push(comp);
            let meta = fs::symlink_metadata(&cur).with_context(|| format!("cannot stat {}", cur.display()))?;
            ensure!(!meta.file_type().is_symlink(), "{} is a symlink", cur.display());
        }
        Ok(())
    }
}
