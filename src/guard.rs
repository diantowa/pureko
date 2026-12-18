//! Last line of defence before anything is deleted, whatever the scanners produced. What is off
//! limits on this system comes from `platform`; the rules for applying it are the same everywhere.
//! Paths are compared folded (`platform::fold`): `~/.SSH` is still `~/.ssh` on a disk that
//! ignores case.

use crate::model::home_rel;
use crate::platform::{self, APP_DATA, ELECTRON_CACHES, NEVER, PROTECTED, fold};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub struct Guard {
    home: PathBuf,
    /// Where deleting is allowed, as given and folded.
    roots: Vec<(PathBuf, PathBuf)>,
    /// Folded: keys and pureko's own history, never deleted.
    never: Vec<PathBuf>,
    /// Folded: never touched by a scanner, save an app's Electron cache (`is_app_cache`).
    protected: Vec<PathBuf>,
    /// Folded: where apps keep one folder each (`platform::APP_DATA`).
    app_data: Vec<PathBuf>,
}

impl Guard {
    /// Deletion is only allowed below `home`, the per-user temp root and the system's few
    /// extra places (`/Library/Logs` on a Mac).
    pub fn new(home: &Path, user_dir: Option<&Path>) -> Self {
        let mut roots = vec![home.to_path_buf()];
        roots.extend(user_dir.map(Path::to_path_buf));
        roots.extend(platform::extra_roots());
        let roots = roots
            .into_iter()
            .map(|r| {
                let f = fold(&r);
                (r, f)
            })
            .collect();
        let folded = |rel: &str| fold(&home.join(rel));
        let never = NEVER.iter().map(|(p, _)| folded(p)).collect();
        let protected = PROTECTED.iter().map(|p| folded(p)).collect();
        let app_data = APP_DATA.iter().map(|p| folded(p)).collect();
        Self { home: home.to_path_buf(), roots, never, protected, app_data }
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
    /// user decided, so anything in the home folder may go except what the system and your keys
    /// depend on. Plus an installed app (a bundle straight inside /Applications on a Mac).
    pub fn check_pick(&self, path: &Path) -> Result<()> {
        ensure!(path.is_absolute(), "not an absolute path");
        ensure!(!path.components().any(|c| c == Component::ParentDir), "path contains `..`");
        if platform::is_app_bundle(path) {
            let meta = fs::symlink_metadata(path).with_context(|| format!("cannot stat {}", path.display()))?;
            ensure!(!meta.file_type().is_symlink(), "{} is a symlink", path.display());
            return Ok(());
        }
        let folded = fold(path);
        let rel = folded.strip_prefix(fold(&self.home)).map_err(|_| anyhow!("it is outside your home folder"))?;
        let skip = self.home.components().count();
        let parts: Vec<&str> = path.components().skip(skip).filter_map(|c| c.as_os_str().to_str()).collect();
        if parts.is_empty() {
            bail!("that is your whole home folder");
        }
        if let Some(why) = platform::too_broad(&parts) {
            bail!(why);
        }
        if let Some((place, why)) = NEVER.iter().find(|(p, _)| {
            let p = fold(Path::new(p));
            rel.starts_with(&p) || p.starts_with(rel)
        }) {
            bail!("{} {why}", home_rel(place));
        }
        no_symlinks(path, skip)
    }

    fn check_depth(&self, path: &Path, min_depth: usize) -> Result<()> {
        ensure!(path.is_absolute(), "not an absolute path");
        ensure!(!path.components().any(|c| c == Component::ParentDir), "path contains `..`");
        let folded = fold(path);
        let (root, _) = self.roots.iter().find(|(_, f)| folded.starts_with(f)).context("outside the allowed roots")?;
        let depth = path.components().count() - root.components().count();
        ensure!(depth >= min_depth, "too close to {}", root.display());
        let touches = |p: &&PathBuf| folded.starts_with(p) || p.starts_with(&folded);
        if let Some(p) = self.never.iter().find(touches) {
            bail!("touches protected {}", p.display());
        }
        if let Some(p) = self.protected.iter().find(touches)
            && !self.is_app_cache(path)
        {
            bail!("touches protected {}", p.display());
        }
        no_symlinks(path, root.components().count())
    }

    /// Exactly `<app data>/<app>/<Electron cache>`, like `~/.config/Code/Cache`: Electron apps
    /// keep their caches with their settings, and on Linux those sit in ~/.config, which
    /// scanners otherwise never touch. Nothing but a cache has that shape, so it may go.
    fn is_app_cache(&self, path: &Path) -> bool {
        let cache = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| ELECTRON_CACHES.contains(&n));
        let data = path.parent().and_then(Path::parent).map(fold);
        cache && data.is_some_and(|d| self.app_data.contains(&d))
    }
}

/// No symlink anywhere below the first `skip` components (the root): a swapped link must not
/// redirect a delete.
fn no_symlinks(path: &Path, skip: usize) -> Result<()> {
    let mut cur: PathBuf = path.components().take(skip).collect();
    for comp in path.components().skip(skip) {
        cur.push(comp);
        let meta = fs::symlink_metadata(&cur).with_context(|| format!("cannot stat {}", cur.display()))?;
        ensure!(!meta.file_type().is_symlink(), "{} is a symlink", cur.display());
    }
    Ok(())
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
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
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
    #[cfg(unix)]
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

    #[test]
    #[cfg(target_os = "linux")]
    fn linux_picks_mind_case() {
        let home = TempHome::new("guard-linux");
        let guard = Guard::new(home.path(), None);
        assert!(guard.check_pick(&home.file(".cache/some-app/a", 1)).is_ok());
        assert!(guard.check_pick(&home.dir("Projects/old")).is_ok());
        assert!(refused(&guard, home.path()).contains("whole home"));
        assert!(refused(&guard, &home.dir(".config")).contains("desktop expects"));
        assert!(refused(&guard, &home.dir(".local/share")).contains("every app"));
        assert!(refused(&guard, &home.file(".ssh/id_ed25519", 1)).contains("keys"));
        assert!(refused(&guard, &home.file(".local/share/keyrings/login.keyring", 1)).contains("keys"));
        // Another folder on a disk that minds case: not the keys.
        assert!(guard.check_pick(&home.file(".SSH/notes", 1)).is_ok());
        let log = home.file(".local/share/pureko/history.log", 1);
        assert!(refused(&guard, &log).contains("history"));
        assert!(guard.check(&log).is_err());
        assert!(refused(&guard, Path::new("/etc/hosts")).contains("outside your home"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn only_electron_caches_go_from_config() {
        let home = TempHome::new("guard-config");
        let guard = Guard::new(home.path(), None);
        assert!(guard.check(&home.dir(".config/Code/Cache")).is_ok());
        assert!(guard.check(&home.dir(".config/Cursor/GPUCache")).is_ok());
        assert!(guard.check(&home.dir(".config/Code/User")).is_err(), "settings stay");
        assert!(guard.check(&home.dir(".config/Code/User/Cache")).is_err(), "one level too deep");
        assert!(guard.check(&home.dir(".config/Cache")).is_err(), "not inside an app");
        assert!(guard.check_contents(&home.dir(".config/Code")).is_err());
        assert!(guard.check(&home.dir(".config/Code/cache")).is_err(), "names mind case");
    }

    #[test]
    #[cfg(windows)]
    fn windows_picks_ignore_case() {
        let home = TempHome::new("guard-win");
        let guard = Guard::new(home.path(), None);
        assert!(guard.check_pick(&home.dir(r"Projects\old")).is_ok());
        assert!(guard.check_pick(&home.file(r"AppData\Local\SomeApp\Cache\a", 1)).is_ok());
        assert!(refused(&guard, home.path()).contains("whole home"));
        assert!(refused(&guard, &home.dir("Downloads")).contains("Windows needs"));
        assert!(refused(&guard, &home.dir(r"appdata\local")).contains("every app"));
        assert!(refused(&guard, &home.dir(r"AppData\Local\Temp")).contains("every app"));
        assert!(refused(&guard, &home.file(r".SSH\id_ed25519", 1)).contains("keys"));
        assert!(refused(&guard, &home.file(r"AppData\Roaming\Microsoft\Protect\x", 1)).contains("keys"));
        let log = home.file(r"AppData\Local\pureko\history.log", 1);
        assert!(refused(&guard, &log).contains("history"));
        assert!(guard.check(&log).is_err());
        assert!(guard.check(&home.dir(r"documents\app\node_modules")).is_err());
        assert!(refused(&guard, Path::new(r"C:\Windows\System32")).contains("outside your home"));
    }
}
