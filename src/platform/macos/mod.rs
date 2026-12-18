//! macOS: your things live in ~/Library, apps are bundles in /Applications, the Trash is
//! ~/.Trash and Finder empties it, root-owned crash reports go through `sudo`.

mod browser;
mod system;
mod trash;

use super::{CacheSpec, OpenFile, Text, Zone, tool};
use crate::clean::reason;
use anyhow::{Context, Result, ensure};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use system::{scan as system_junk, trash as trash_contents};
pub use trash::move_to_trash;

// Who and where.

/// The home folder every rule is measured from, checked first: pureko runs as you, never as
/// root (it asks for a password itself, only for root-owned crash reports), and HOME must be a
/// real folder you own, so a doctored HOME can't widen what may be deleted.
pub fn home() -> Result<PathBuf> {
    let uid = uid().context("can't tell which user this is")?;
    ensure!(uid != 0, "pureko doesn't run as root: run it as yourself, it asks for a password when it needs one");
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
    ensure!(home.is_absolute() && home != Path::new("/"), "HOME must be your home folder, not {}", home.display());
    let meta = std::fs::metadata(&home).with_context(|| format!("can't open HOME ({})", home.display()))?;
    ensure!(meta.is_dir() && meta.uid() == uid, "HOME ({}) is not a folder you own", home.display());
    Ok(home)
}

/// Who pureko runs as (`id -u`); `None` if that can't be told.
fn uid() -> Option<u32> {
    let out = Command::new("/usr/bin/id").arg("-u").stdin(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Where pureko keeps its history. The guard refuses to delete it (see `NEVER`).
pub fn data_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/pureko")
}

/// `/private/var/folders/xx/yyyy`, normalised through `/private` because `/var` is a symlink.
/// Holds `T` (temp), `C` (caches) and `X` (code-sign clones).
pub fn user_dir() -> Option<PathBuf> {
    let out = Command::new("/usr/bin/getconf").arg("DARWIN_USER_DIR").output().ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    let base = dir.trim().trim_end_matches('/').strip_suffix("/0")?;
    let base = if base.starts_with("/var/") { format!("/private{base}") } else { base.to_string() };
    Some(PathBuf::from(base))
}

/// `ps -axo comm=`: one executable path per process.
pub fn processes() -> Option<Vec<String>> {
    let out = Command::new("/bin/ps").args(["-axo", "comm="]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let procs: Vec<String> = text.lines().map(|l| l.trim().to_string()).collect();
    // Sanity check: launchd is always there; an empty or filtered list means we can't trust it.
    procs.iter().any(|p| p.ends_with("launchd")).then_some(procs)
}

/// Every process's full command line (`ps -axww -o args=`), to tell which script a runtime
/// like `node` runs; `None` if `ps` failed.
pub fn command_lines() -> Option<Vec<String>> {
    let out = Command::new("/bin/ps").args(["-axww", "-o", "args="]).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

/// The regular files your programs have open, from `lsof` (other users' need root). `None` if
/// `lsof` gave nothing; it exits 1 whenever one file couldn't be read, so that is not failure.
pub fn open_files() -> Option<Vec<OpenFile>> {
    let out = Command::new("/usr/sbin/lsof").args(["-n", "-P", "-w", "+L", "-F", "pcfatskn"]).stdin(Stdio::null()).output().ok()?;
    let files = parse_lsof(&String::from_utf8_lossy(&out.stdout));
    (!files.is_empty()).then_some(files)
}

/// `lsof -F`: one field per line, its letter first. A process (`p` pid, `c` command) is followed
/// by its files (`f` starts one; `a` access, `t` type, `s` size, `k` links, `n` name last).
fn parse_lsof(text: &str) -> Vec<OpenFile> {
    let (mut pid, mut program) = (0, String::new());
    let (mut writing, mut regular, mut bytes, mut links) = (false, false, 0, 1);
    let mut files = Vec::new();
    for line in text.lines() {
        let Some(field) = line.chars().next() else { continue };
        let value = line.get(field.len_utf8()..).unwrap_or_default();
        match field {
            'p' => pid = value.parse().unwrap_or(0),
            'c' => program = value.to_string(),
            'f' => (writing, regular, bytes, links) = (false, false, 0, 1),
            'a' => writing = matches!(value, "w" | "u"),
            't' => regular = value == "REG",
            's' => bytes = value.parse().unwrap_or(0),
            'k' => links = value.parse().unwrap_or(1),
            'n' if regular => {
                let path = PathBuf::from(value);
                files.push(OpenFile { pid, program: program.clone(), path, bytes, writing, deleted: links == 0 });
            }
            _ => {}
        }
    }
    files
}

/// `(program, cwd)` of your running processes (`lsof -d cwd`), used to see whether `cargo`,
/// `rustc` or `rust-analyzer` is working inside a project folder.
pub fn process_cwds() -> Vec<(String, PathBuf)> {
    let Ok(out) = Command::new("/usr/sbin/lsof").args(["-n", "-P", "-w", "-d", "cwd", "-F", "cn"]).stdin(Stdio::null()).output() else {
        return Vec::new();
    };
    parse_lsof_cwds(&String::from_utf8_lossy(&out.stdout))
}

fn parse_lsof_cwds(text: &str) -> Vec<(String, PathBuf)> {
    let mut program = String::new();
    let mut cwds = Vec::new();
    for line in text.lines() {
        let Some(field) = line.chars().next() else { continue };
        let value = line.get(field.len_utf8()..).unwrap_or_default();
        match field {
            'c' => program = value.to_string(),
            'n' if !program.is_empty() && value.starts_with('/') => {
                cwds.push((program.clone(), PathBuf::from(value)));
            }
            _ => {}
        }
    }
    cwds
}

// Disk.

/// Bytes a file takes on disk, the way `du` counts it.
pub fn allocated(meta: &Metadata) -> u64 {
    meta.blocks() * 512
}

/// Whether two looks at a path saw the same file (a link swapped in between would not be).
pub fn same_file(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// For a file with more than one hard link, what identifies it, so it is counted once
/// (pnpm's node_modules are mostly hard links into its store).
pub fn hard_link_id(meta: &Metadata) -> Option<(u64, u64)> {
    (!meta.is_dir() && meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

/// Free bytes on the volume holding `path`, from `df` (APFS-aware, unlike summing sizes).
pub fn free_space(path: &Path) -> Option<u64> {
    let out = Command::new("/bin/df").arg("-k").arg(path).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kb * 1024)
}

// Actions.

/// Shows `path` in Finder.
pub fn reveal(path: &Path) {
    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).output();
}

/// Forgets the privacy permissions (camera, files, ...) given to an app that is gone.
pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    let out =
        Command::new("/usr/bin/tccutil").args(["reset", "All", bundle_id]).stdin(Stdio::null()).output().context("cannot start tccutil")?;
    ensure!(out.status.success(), "tccutil failed: {}", reason(&out.stderr));
    Ok(())
}

/// Empties a root-owned folder through `sudo`. The guard has checked `path` already.
pub fn admin_empty(path: &Path) -> Result<()> {
    // sudo asks on /dev/tty, so capturing the output still shows the password prompt.
    // `find` never follows symlinks (-P is the default) and -delete works depth-first.
    let out = Command::new("/usr/bin/sudo")
        .args(["/usr/bin/find", "-P"])
        .arg(path)
        .args(["-mindepth", "1", "-delete"])
        .stdin(Stdio::null())
        .output()
        .context("cannot start sudo")?;
    ensure!(out.status.success(), "sudo failed: {}", reason(&out.stderr));
    Ok(())
}

/// A login item's plist in ~/Library/LaunchAgents: stop the job first, or it keeps running
/// (and may put its app's files back) until the next logout.
pub fn stop_login_item(path: &Path) {
    let agent = path.parent().and_then(Path::file_name).is_some_and(|n| n == "LaunchAgents");
    if !agent || path.extension().is_none_or(|e| e != "plist") {
        return;
    }
    let Some(uid) = uid() else { return };
    // Fails harmlessly when the job isn't loaded.
    let _ = Command::new("/bin/launchctl").arg("bootout").arg(format!("gui/{uid}")).arg(path).stdin(Stdio::null()).output();
}

// What the guard protects.

/// Never deleted by pureko, not even by hand: keys and passwords, and pureko's own record of
/// what it removed (a tool that erases its own tracks is a tool for covering tracks).
/// Relative to the home folder.
pub const NEVER: [(&str, &str); 4] = [
    (".ssh", "holds your keys and passwords"),
    (".gnupg", "holds your keys and passwords"),
    ("Library/Keychains", "holds your keys and passwords"),
    ("Library/Application Support/pureko", "is pureko's history of what it removed"),
];

/// Never touched by a scanner (a hand pick may still go there). Relative to the home folder.
pub const PROTECTED: [&str; 6] = [".config", ".dot", ".dotfiles", "Documents", "Desktop", "Library/Mail"];

/// Folders of your home that macOS itself expects: what is inside may go, never the folder.
const KEEP: [&str; 10] =
    ["Library", "Applications", "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures", "Public", ".Trash"];

/// Where scanners may delete besides the home folder and the per-user temp root.
pub fn extra_roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/Library/Logs")]
}

/// Why a hand pick of this home-relative path is too broad to delete, if it is.
pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if KEEP.contains(one) => Some(format!("macOS needs the ~/{one} folder itself; pick what is inside")),
        ["Library", one] => Some(format!("~/Library/{one} holds data for every app; pick what is inside")),
        _ => None,
    }
}

/// An app straight inside /Applications: the one pick allowed outside the home folder.
pub fn is_app_bundle(path: &Path) -> bool {
    path.parent() == Some(Path::new("/Applications")) && path.extension().is_some_and(|e| e == "app")
}

/// How risky a hand pick is by its first two folders below home.
pub fn zone(first: &str, second: Option<&str>) -> Zone {
    match (first, second) {
        ("Library", Some("Caches" | "Logs")) | (".Trash" | ".cache" | ".npm" | "Downloads", _) => Zone::Safe,
        ("Library", _) => Zone::Risky("app data and settings: an app may lose data or stop working"),
        ("Documents" | "Desktop" | "Pictures" | "Movies" | "Music", _) => {
            Zone::Risky("your own files: be sure you have a copy somewhere else")
        }
        (dot, _) if dot.starts_with('.') => Zone::Risky("settings or an installed tool: something may stop working"),
        _ => Zone::Unknown,
    }
}

// Where the scanners look.

/// Package-manager download caches.
pub const CACHE_SPECS: &[CacheSpec] = &[
    CacheSpec { label: "bun install cache", path: ".bun/install/cache", tool: None },
    CacheSpec { label: "npm cache", path: ".npm/_cacache", tool: None },
    CacheSpec { label: "pnpm store (unreferenced)", path: "Library/pnpm/store", tool: tool("pnpm", &["store", "prune"], &["--version"]) },
    CacheSpec { label: "Yarn cache", path: "Library/Caches/Yarn", tool: None },
    CacheSpec { label: "uv cache", path: ".cache/uv", tool: tool("uv", &["cache", "clean"], &["--version"]) },
    CacheSpec { label: "pip cache", path: "Library/Caches/pip", tool: None },
    CacheSpec { label: "Cargo registry cache", path: ".cargo/registry/cache", tool: None },
    CacheSpec { label: "Cargo registry sources", path: ".cargo/registry/src", tool: None },
    CacheSpec { label: "Cargo git checkouts", path: ".cargo/git/checkouts", tool: None },
    CacheSpec { label: "Go module cache", path: "go/pkg/mod", tool: tool("go", &["clean", "-modcache"], &["version"]) },
    CacheSpec { label: "Go build cache", path: "Library/Caches/go-build", tool: tool("go", &["clean", "-cache"], &["version"]) },
    CacheSpec { label: "Homebrew downloads", path: "Library/Caches/Homebrew", tool: None },
    CacheSpec { label: "proto downloads", path: ".proto/cache", tool: None },
    CacheSpec { label: "rustup downloads", path: ".rustup/downloads", tool: None },
    CacheSpec { label: "rustup unfinished installs", path: ".rustup/tmp", tool: None },
];

/// Where `npx` keeps the packages it ran, one folder each.
pub const NPX: &str = ".npm/_npx";

/// Children of `APP_CACHES` the app scanner leaves alone: `CACHE_SPECS` cleans them, or they
/// are not disposable even though they sit in a cache folder.
pub const OWNED_APP_CACHES: &[&str] = &[
    // CACHE_SPECS.
    "Yarn",
    "pip",
    "go-build",
    "Homebrew",
    "uv",
    // Models that take hours to download again, rclone's uploads still on their way, and the
    // Codex app's runtime with the plugins you installed.
    "huggingface",
    "torch",
    "rclone",
    "codex-runtimes",
];

/// Relative to home: folders holding one disposable cache folder per app. `~/.cache` is where
/// command-line tools that follow the Linux convention keep theirs on a Mac too.
pub const APP_CACHES: &[&str] = &["Library/Caches", ".cache"];
/// Relative to home: apps' logs, each emptied as a whole.
pub const APP_LOGS: &[&str] = &["Library/Logs"];
/// Relative to home: folders with one folder per app, where Electron apps keep their caches.
pub const APP_DATA: &[&str] = &["Library/Application Support"];
/// Caches of the system's own apps, which it manages itself.
pub const SYSTEM_PREFIXES: &[&str] = &["com.apple."];

/// Home folders that hold no projects but hundreds of thousands of files.
/// `go` is the module cache: its sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["Library", "Pictures", "Music", "Movies", "Applications", "Public", "go"];

/// Installers left in Downloads.
pub const INSTALLER_EXTS: &[&str] = &["dmg", "pkg", "iso", "xip"];

/// Apps can be uninstalled and traced here.
pub const HAS_APPS: bool = true;

pub const TEXT: Text = Text {
    os: "macOS",
    trash: "Trash",
    files: "Finder",
    app: "Temporary data apps keep to start faster: caches and logs in your Library, plus the cache \
          folders of editors like VS Code or Cursor. Apps rebuild them. Quit an app before cleaning it \
          for the best result.",
    system: "Temporary files older than a day, Xcode build data, and crash reports macOS keeps about apps \
             that crashed. Crash reports belong to the system, so macOS asks for your password once.",
    browser_title: "Browser update leftovers",
    browser_hint: "old browser copies",
    browser: "Chrome-style browsers (Chrome, Brave, Edge, Helium, ...) copy themselves after every update \
              and often forget to delete the old copies; they can add up to many GB. They can only be \
              removed while that browser is closed.",
    trash_about: "Files you already moved to the Trash. Emptying it deletes them for good. Without Full Disk \
                  Access pureko can't see the size: System Settings → Privacy & Security → Full Disk Access → \
                  add your terminal app.",
    installers: ".dmg, .pkg and .iso files in Downloads. Once an app is installed its installer is no longer \
                 needed, but these are your files: pureko never selects them for you, and what you pick goes to the Trash.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko uninstall       remove apps with their leftovers
  pureko diy ~/Movies    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows and which program writes it, for a minute
  pureko trace zoom      everything Zoom keeps on this Mac
  pureko trash ~/Library/Caches/us.zoom.xos --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers, leftovers",
};

/// `program` as found on PATH.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// A command for a tool on PATH.
pub fn command(program: &str) -> Command {
    Command::new(program)
}

/// The real path, links resolved.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

/// For comparing paths: a Mac's disk ignores case by default, so `~/.SSH` is `~/.ssh`.
pub fn fold(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{parse_lsof, parse_lsof_cwds};
    use std::path::PathBuf;

    #[test]
    fn reads_process_cwds_from_lsof() {
        let text = "p10\ncrust-analyzer\nfcwd\nn/Users/me/Spaces/raito\np11\nccargo\nfcwd\nn/Users/me/Spaces/pureko\n";
        let cwds = parse_lsof_cwds(text);
        assert_eq!(
            cwds,
            vec![
                ("rust-analyzer".into(), PathBuf::from("/Users/me/Spaces/raito")),
                ("cargo".into(), PathBuf::from("/Users/me/Spaces/pureko")),
            ]
        );
    }

    #[test]
    fn reads_open_files_from_lsof() {
        let text = "p42\ncAntigravity\nfcwd\na \ntDIR\ns96\nk3\nn/Users/me\n\
                    f12\naw\ntREG\ns5000\nk1\nn/Users/me/logs/main.log\n\
                    f13\nau\ntREG\ns900\nk0\nn/private/tmp/gone\n\
                    p7\ncHelium\nftxt\na \ntREG\ns77\nk1\nn/Applications/Helium.app/x\n";
        let files = parse_lsof(text);
        assert_eq!(files.len(), 3, "the folder is not a file");
        assert!(files[0].writing && !files[0].deleted && files[0].bytes == 5000 && files[0].pid == 42);
        assert!(files[1].writing && files[1].deleted);
        assert!(!files[2].writing && files[2].program == "Helium");
    }
}
