//! A throwaway home folder for tests, removed when dropped.

use std::fs;
use std::path::{Path, PathBuf};

pub struct TempHome(pub PathBuf);

impl TempHome {
    pub fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("pureko-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(crate::platform::canonicalize(&root).unwrap())
    }

    /// Creates `rel` (and its parents) as a file holding `bytes` bytes.
    pub fn file(&self, rel: &str, bytes: usize) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; bytes]).unwrap();
        path
    }

    pub fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
