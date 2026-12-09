//! Last line of defence before anything is deleted, whatever the scanners produced.

use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Folders of your home that macOS itself expects: what is inside may go, never the folder.
const KEEP: [&str; 10] =
    ["Library", "Applications", "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures", "Public", ".Trash"];
/// Never deleted by pureko, not even by hand: keys and passwords, and pureko's own record of
/// what it removed (a tool that erases its own tracks is a tool for covering tracks).
const NEVER: [(&str, &str); 4] = [
    (".ssh", "holds your keys and passwords"),
    (".gnupg", "holds your keys and passwords"),
    ("Library/Keychains", "holds your keys and passwords"),
    ("Library/Application Support/pureko", "is pureko's history of what it removed"),
];

pub struct Guard {
    home: PathBuf,
    roots: Vec<PathBuf>,
    protected: Vec<PathBuf>,
}

impl Guard {
    /// Deletion is only allowed below `home`, the per-user temp root and `/Library/Logs`.
    pub fn new(home: &Path, user_dir: Option<&Path>) -> Self {
        let mut roots = vec![home.to_path_buf()];
        roots.extend(user_dir.map(Path::to_path_buf));
        roots.push(PathBuf::from("/Library/Logs"));
        let protected = [".config", ".dot", ".dotfiles", "Documents", "Desktop", "Library/Mail"]
            .into_iter()
            .chain(NEVER.iter().map(|(p, _)| *p))
            .map(|p| home.join(p))
            .collect();
        Self { home: home.to_path_buf(), roots, protected }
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

    /// A path the user picked by hand (do it yourself, uninstall). Wider than `check`: the
    /// user decided, so anything in the home folder may go except what macOS and your keys
    /// depend on. Plus an app bundle straight inside /Applications.
    pub fn check_pick(&self, path: &Path) -> Result<()> {
        ensure!(path.is_absolute(), "not an absolute path");
        ensure!(!path.components().any(|c| c == Component::ParentDir), "path contains `..`");
        if path.parent() == Some(Path::new("/Applications")) && path.extension().is_some_and(|e| e == "app") {
            let meta = fs::symlink_metadata(path).with_context(|| format!("cannot stat {}", path.display()))?;
            ensure!(!meta.file_type().is_symlink(), "{} is a symlink", path.display());
            return Ok(());
        }
        let rel = path.strip_prefix(&self.home).map_err(|_| anyhow!("it is outside your home folder"))?;
        let parts: Vec<&str> = rel.components().filter_map(|c| c.as_os_str().to_str()).collect();
        match parts.as_slice() {
            [] => bail!("that is your whole home folder"),
            [one] if KEEP.contains(one) => bail!("macOS needs the ~/{one} folder itself; pick what is inside"),
            ["Library", one] => bail!("~/Library/{one} holds data for every app; pick what is inside"),
            _ => {}
        }
        if let Some((place, why)) = NEVER.iter().find(|(p, _)| rel.starts_with(p) || Path::new(p).starts_with(rel)) {
            bail!("~/{place} {why}");
        }
        self.no_symlinks(&self.home, path)
    }

    /// No symlink anywhere below `root`: a swapped link must not redirect a delete.
    fn no_symlinks(&self, root: &Path, path: &Path) -> Result<()> {
        let mut cur = root.to_path_buf();
        for comp in path.strip_prefix(root)?.components() {
            cur.push(comp);
            let meta = fs::symlink_metadata(&cur).with_context(|| format!("cannot stat {}", cur.display()))?;
            ensure!(!meta.file_type().is_symlink(), "{} is a symlink", cur.display());
        }
        Ok(())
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
        self.no_symlinks(root, path)
    }
}

#[cfg(test)]
mod tests {
    use super::Guard;
    use crate::testing::TempHome;
    use std::path::Path;

    fn refused(guard: &Guard, path: &Path) -> String {
        format!("{:#}", guard.check_pick(path).expect_err("should be refused"))
    }

    #[test]
    fn picks_inside_home_only() {
        let home = TempHome::new("guard-pick");
        let guard = Guard::new(home.path(), None);
        assert!(guard.check_pick(&home.file("Library/Caches/com.example.app/a", 1)).is_ok());
        assert!(guard.check_pick(&home.dir("Projects/old")).is_ok());
        assert!(refused(&guard, home.path()).contains("whole home"));
        assert!(refused(&guard, &home.dir("Library")).contains("macOS needs"));
        assert!(refused(&guard, &home.dir("Library/Caches")).contains("every app"));
        assert!(refused(&guard, Path::new("/etc/hosts")).contains("outside your home"));
        assert!(refused(&guard, Path::new("relative/path")).contains("absolute"));
        assert!(refused(&guard, &home.path().join("Projects/../.ssh")).contains(".."));
    }

    #[test]
    fn never_keys_or_its_own_history() {
        let home = TempHome::new("guard-never");
        let guard = Guard::new(home.path(), None);
        assert!(refused(&guard, &home.file(".ssh/id_ed25519", 1)).contains("keys"));
        assert!(refused(&guard, &home.file("Library/Keychains/login.keychain-db", 1)).contains("keys"));
        let log = home.file("Library/Application Support/pureko/history.log", 1);
        assert!(refused(&guard, &log).contains("history"));
        assert!(refused(&guard, log.parent().unwrap()).contains("history"));
        assert!(guard.check(&log).is_err());
    }

    #[test]
    fn a_symlink_never_redirects_a_delete() {
        let home = TempHome::new("guard-link");
        let guard = Guard::new(home.path(), None);
        let real = home.dir("Documents/thesis");
        let link = home.path().join("Projects");
        std::os::unix::fs::symlink(real.parent().unwrap(), &link).unwrap();
        assert!(refused(&guard, &link.join("thesis")).contains("symlink"));
    }

    #[test]
    fn scanners_stay_away_from_protected_folders() {
        let home = TempHome::new("guard-scan");
        let guard = Guard::new(home.path(), None);
        assert!(guard.check(&home.dir("src/app/node_modules")).is_ok());
        assert!(guard.check(&home.dir("src")).is_err(), "too close to home");
        assert!(guard.check(&home.dir("Documents/app/node_modules")).is_err());
        assert!(guard.check(&home.dir(".config/tool/cache")).is_err());
    }
}
