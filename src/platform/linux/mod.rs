//! Linux: caches live in ~/.cache, settings and Electron apps' data in ~/.config, deleted files
//! wait in ~/.local/share/Trash, and paths compare exactly (the disk minds case).
//!
//! Fixed places are used, never `XDG_*` variables: the guard is measured from them, so a doctored
//! environment must not be able to move what may be deleted.

mod browser;
mod system;

use super::{CacheSpec, OpenFile, Text, Zone, tool};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use system::{scan as system_junk, trash as trash_contents};

// Who and where.

/// The home folder every rule is measured from, checked first: pureko runs as you, never as
/// root, and HOME must be a real folder you own, so a doctored HOME can't widen what may be
/// deleted.
pub fn home() -> Result<PathBuf> {
    let uid = uid().context("can't tell which user this is")?;
    ensure!(uid != 0, "pureko doesn't run as root: run it as yourself");
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
    ensure!(home.is_absolute() && home != Path::new("/"), "HOME must be your home folder, not {}", home.display());
    let meta = fs::metadata(&home).with_context(|| format!("can't open HOME ({})", home.display()))?;
    ensure!(meta.is_dir() && meta.uid() == uid, "HOME ({}) is not a folder you own", home.display());
    Ok(home)
}

/// Who pureko runs as: the effective uid from `/proc`, which every Linux has (`id` is not at
/// /usr/bin on NixOS).
fn uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    // `Uid:	real	effective	saved	filesystem`
    let ids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    ids.split_whitespace().nth(1)?.parse().ok()
}

/// Where pureko keeps its history. The guard refuses to delete it (see `NEVER`).
pub fn data_dir(home: &Path) -> PathBuf {
    home.join(".local/share/pureko")
}

/// None: /tmp is shared by every user, often lives in memory, and systemd empties it by itself.
pub fn user_dir() -> Option<PathBuf> {
    None
}

/// One entry per process: the executable's path where it can be read (your own processes),
/// else its short name. From `/proc`, so nothing is started.
pub fn processes() -> Option<Vec<String>> {
    let me = std::process::id().to_string();
    let mut found_me = false;
    let mut procs = Vec::new();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().filter(|n| n.bytes().all(|b| b.is_ascii_digit())) else { continue };
        found_me |= pid == me;
        let dir = entry.path();
        let exe = fs::read_link(dir.join("exe")).ok().map(|p| {
            // A program updated while it runs (Chrome, after apt upgrades it) shows as
            // `/opt/google/chrome/chrome (deleted)`: still running, under its old name.
            let text = p.to_string_lossy().into_owned();
            text.strip_suffix(" (deleted)").map_or_else(|| text.clone(), str::to_string)
        });
        let short = || fs::read_to_string(dir.join("comm")).ok().map(|c| c.trim_end().to_string());
        procs.extend(exe.or_else(short));
    }
    // Sanity check: pureko itself is always there; if not, the list can't be trusted.
    found_me.then_some(procs)
}

/// Every process's full command line, to tell which script a runtime like `node` runs.
/// From `/proc`, like `processes`.
pub fn command_lines() -> Option<Vec<String>> {
    let lines = fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| fs::read(e.path().join("cmdline")).ok())
        .map(|raw| String::from_utf8_lossy(&raw).replace('\0', " "))
        .collect();
    Some(lines)
}

/// The regular files your programs have open, from `/proc/<pid>/fd` (other users' are not
/// readable). A deleted one still links there as `<path> (deleted)`, and its size stays readable
/// through the link; `fdinfo` says whether it is open for writing.
pub fn open_files() -> Option<Vec<OpenFile>> {
    let mut files = Vec::new();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let dir = entry.path();
        let Ok(fds) = fs::read_dir(dir.join("fd")) else { continue };
        let program = fs::read_to_string(dir.join("comm")).map(|c| c.trim().to_string()).unwrap_or_default();
        for fd in fds.flatten() {
            let Ok(target) = fs::read_link(fd.path()) else { continue };
            let Some(target) = target.to_str().filter(|t| t.starts_with('/')) else { continue };
            let (target, deleted) = target.strip_suffix(" (deleted)").map_or((target, false), |t| (t, true));
            let Ok(meta) = fs::metadata(fd.path()) else { continue };
            if !meta.is_file() {
                continue;
            }
            let flags = fs::read_to_string(dir.join("fdinfo").join(fd.file_name()))
                .ok()
                .and_then(|info| info.lines().find_map(|l| l.strip_prefix("flags:")).and_then(|f| u32::from_str_radix(f.trim(), 8).ok()));
            // O_WRONLY is 1, O_RDWR 2.
            let writing = flags.is_some_and(|f| f & 0o3 != 0);
            files.push(OpenFile { pid, program: program.clone(), path: PathBuf::from(target), bytes: meta.len(), writing, deleted });
        }
    }
    Some(files)
}

/// `(program, cwd)` of your running processes from `/proc/<pid>/{comm,cwd}`.
pub fn process_cwds() -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| {
            let dir = e.path();
            let program = fs::read_to_string(dir.join("comm")).ok()?.trim().to_string();
            let cwd = fs::read_link(dir.join("cwd")).ok()?;
            Some((program, cwd))
        })
        .collect()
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

/// Free bytes on the file system holding `path`, from `df` in POSIX format.
pub fn free_space(path: &Path) -> Option<u64> {
    let out = Command::new(system_bin("df")?).args(["-P", "-k"]).arg(path).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    available_kb(text.lines().nth(1)?).map(|kb| kb * 1024)
}

/// `Filesystem 1024-blocks Used Available Capacity Mounted-on`: the number before the
/// percentage, counted from there because a device or mount name may hold spaces.
fn available_kb(line: &str) -> Option<u64> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let capacity = fields.iter().position(|f| f.strip_suffix('%').is_some_and(|n| n.parse::<u8>().is_ok()))?;
    fields.get(capacity.checked_sub(1)?)?.parse().ok()
}

/// A system program by a fixed path, so one planted earlier on PATH never answers. NixOS keeps
/// them in /run/current-system/sw/bin.
fn system_bin(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/run/current-system/sw/bin"].iter().map(|dir| Path::new(dir).join(name)).find(|p| p.is_file())
}

// Actions.

/// Opens the folder holding `path` in the file manager. Only with a desktop: on a server
/// `xdg-open` may start a text browser inside pureko's own screen.
pub fn reveal(path: &Path) {
    let desktop = ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    let (Some(folder), Some(open), true) = (path.parent(), system_bin("xdg-open"), desktop) else { return };
    let _ = Command::new(open).arg(folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// macOS keeps per-app privacy permissions in a database; Linux has nothing to forget.
pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    bail!("{bundle_id}: there are no app permissions to forget on Linux")
}

/// Nothing on Linux needs it: no scanner here hands out root-owned folders.
pub fn admin_empty(path: &Path) -> Result<()> {
    bail!("{}: belongs to root, which pureko never runs as", path.display())
}

/// Autostart entries are .desktop files: once gone, nothing starts.
pub fn stop_login_item(_path: &Path) {}

/// The undoable delete: to the Trash, the freedesktop.org way every file manager reads.
pub fn move_to_trash(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "not an absolute path");
    trash::delete(path).map_err(|e| anyhow!("could not move it to the Trash: {e}"))
}

// Paths.

/// For comparing paths: Linux minds case, so `~/.SSH` is not `~/.ssh` and nothing is folded.
pub fn fold(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// The real path, links resolved.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize()
}

/// `program` as found on PATH.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// A command for a tool on PATH.
pub fn command(program: &str) -> Command {
    Command::new(program)
}

// What the guard protects.

const KEYS: &str = "holds your keys and passwords";

/// Never deleted by pureko, not even by hand: keys and passwords, and pureko's own record of
/// what it removed. Relative to the home folder.
pub const NEVER: [(&str, &str); 7] = [
    (".ssh", KEYS),
    (".gnupg", KEYS),
    (".password-store", KEYS),
    (".pki", "holds the certificates your browsers trust"),
    (".local/share/keyrings", KEYS),
    (".local/share/kwalletd", KEYS),
    (".local/share/pureko", "is pureko's history of what it removed"),
];

/// Never touched by a scanner (a hand pick may still go there), save the Electron cache folders
/// in ~/.config (see `ELECTRON_CACHES`). Relative to the home folder.
pub const PROTECTED: [&str; 7] = [".config", ".dot", ".dotfiles", "Documents", "Desktop", ".mozilla", ".thunderbird"];

/// Folders of your home that the desktop itself expects: what is inside may go, never the
/// folder.
const KEEP: [&str; 14] = [
    ".cache",
    ".config",
    ".local",
    ".var",
    "snap",
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Public",
    "Templates",
    "Videos",
    "bin",
];

/// Where scanners may delete besides the home folder.
pub fn extra_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// Why a hand pick of this home-relative path is too broad to delete, if it is.
pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if KEEP.contains(one) => Some(format!("your desktop expects the ~/{one} folder itself; pick what is inside")),
        [".local", one @ ("share" | "state" | "bin" | "lib")] | [".var", one @ "app"] => {
            Some(format!("~/{}/{one} holds data for every app; pick what is inside", parts[0]))
        }
        _ => None,
    }
}

/// Installed programs can't be picked yet: uninstalling comes later on Linux.
pub fn is_app_bundle(_path: &Path) -> bool {
    false
}

/// How risky a hand pick is by its first two folders below home.
pub fn zone(first: &str, second: Option<&str>) -> Zone {
    match (first, second) {
        (".cache" | ".npm" | "Downloads", _) => Zone::Safe,
        (".local", Some("share")) | (".config" | ".local" | ".var" | "snap", _) => {
            Zone::Risky("app data and settings: an app may lose data or stop working")
        }
        ("Documents" | "Desktop" | "Pictures" | "Videos" | "Music", _) => {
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
    CacheSpec {
        label: "pnpm store (unreferenced)",
        path: ".local/share/pnpm/store",
        tool: tool("pnpm", &["store", "prune"], &["--version"]),
    },
    CacheSpec { label: "Yarn cache", path: ".cache/yarn", tool: None },
    CacheSpec { label: "uv cache", path: ".cache/uv", tool: tool("uv", &["cache", "clean"], &["--version"]) },
    CacheSpec { label: "pip cache", path: ".cache/pip", tool: None },
    CacheSpec { label: "Cargo registry cache", path: ".cargo/registry/cache", tool: None },
    CacheSpec { label: "Cargo registry sources", path: ".cargo/registry/src", tool: None },
    CacheSpec { label: "Cargo git checkouts", path: ".cargo/git/checkouts", tool: None },
    CacheSpec { label: "Go module cache", path: "go/pkg/mod", tool: tool("go", &["clean", "-modcache"], &["version"]) },
    CacheSpec { label: "Go build cache", path: ".cache/go-build", tool: tool("go", &["clean", "-cache"], &["version"]) },
    CacheSpec { label: "Homebrew downloads", path: ".cache/Homebrew", tool: None },
    CacheSpec { label: "NuGet download cache", path: ".local/share/NuGet/http-cache", tool: None },
    CacheSpec { label: "NuGet packages", path: ".nuget/packages", tool: None },
    CacheSpec { label: "mise downloads", path: ".local/share/mise/downloads", tool: None },
    CacheSpec { label: "Gradle cache", path: ".gradle/caches", tool: None },
    CacheSpec { label: "Deno cache", path: ".cache/deno", tool: None },
    CacheSpec { label: "Composer cache", path: ".cache/composer", tool: None },
    CacheSpec { label: "node-gyp headers", path: ".cache/node-gyp", tool: None },
    CacheSpec { label: "Electron downloads", path: ".cache/electron", tool: None },
    CacheSpec { label: "electron-builder downloads", path: ".cache/electron-builder", tool: None },
    CacheSpec { label: "Cypress binaries", path: ".cache/Cypress", tool: None },
    CacheSpec { label: "Playwright browsers", path: ".cache/ms-playwright", tool: None },
    CacheSpec { label: "Puppeteer browsers", path: ".cache/puppeteer", tool: None },
    CacheSpec { label: "proto downloads", path: ".proto/cache", tool: None },
    CacheSpec { label: "rustup downloads", path: ".rustup/downloads", tool: None },
    CacheSpec { label: "rustup unfinished installs", path: ".rustup/tmp", tool: None },
];

/// Where `npx` keeps the packages it ran, one folder each.
pub const NPX: &str = ".npm/_npx";

/// Children of `APP_CACHES` the app scanner leaves alone: another scanner cleans them
/// (`CACHE_SPECS`, the browsers), or they are not disposable even though they sit in ~/.cache.
pub const OWNED_APP_CACHES: &[&str] = &[
    // CACHE_SPECS.
    "yarn",
    "uv",
    "pip",
    "go-build",
    "Homebrew",
    "deno",
    "composer",
    "node-gyp",
    "electron",
    "electron-builder",
    "Cypress",
    "ms-playwright",
    "puppeteer",
    // The browser scanner, which waits until each browser is closed.
    "google-chrome",
    "google-chrome-beta",
    "google-chrome-unstable",
    "chromium",
    "BraveSoftware",
    "microsoft-edge",
    "microsoft-edge-beta",
    "microsoft-edge-dev",
    "vivaldi",
    "opera",
    "mozilla",
    "zen",
    // Models that take hours to download again, rclone's uploads still on their way, and the
    // Codex app's runtime with the plugins you installed.
    "huggingface",
    "torch",
    "rclone",
    "codex-runtimes",
];

/// Relative to home: folders holding one disposable cache folder per app.
pub const APP_CACHES: &[&str] = &[".cache"];
/// Linux has no shared folder of app logs.
pub const APP_LOGS: &[&str] = &[];
/// Relative to home: folders with one folder per app, where Electron apps keep their caches.
pub const APP_DATA: &[&str] = &[".config"];
/// Linux's own caches are no different from any other app's.
pub const SYSTEM_PREFIXES: &[&str] = &[];

/// Home folders that hold no projects but hundreds of thousands of files.
/// `go` is the module cache: its sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["snap", "go", "Pictures", "Music", "Videos", "Public"];

/// Installers left in Downloads.
pub const INSTALLER_EXTS: &[&str] = &["deb", "rpm", "run", "iso", "flatpakref"];

/// Apps can't be uninstalled or traced here yet.
pub const HAS_APPS: bool = false;

pub const TEXT: Text = Text {
    os: "Linux",
    trash: "Trash",
    files: "your file manager",
    app: "Temporary data apps keep to start faster: the caches in ~/.cache, plus the cache folders \
          of editors like VS Code or Cursor in ~/.config. Apps rebuild them. Quit an app before \
          cleaning it for the best result.",
    system: "Caches of Flatpak and Snap apps, kept apart from your other caches; apps rebuild them. \
             Linux empties /tmp by itself, and what belongs to root (apt, dnf, the journal) is left \
             to your package manager.",
    browser_title: "Browser caches",
    browser_hint: "pages browsers saved",
    browser: "Chrome, Firefox and other browsers keep copies of the pages and code they loaded in \
              ~/.cache; they can add up to many GB. Bookmarks, passwords and history stay. They can \
              only be cleaned while that browser is closed.",
    trash_about: "Files you already moved to the Trash (~/.local/share/Trash). Emptying it deletes them \
                  for good.",
    installers: ".deb, .rpm, .run and .iso files in Downloads. Once an app is installed its installer is \
                 no longer needed, but these are your files: pureko never selects them for you, and what you pick goes to the Trash.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko diy ~/Videos    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows and which program writes it, for a minute
  pureko trash ~/Downloads/old-project --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers",
};

#[cfg(test)]
mod tests {
    use super::available_kb;

    #[test]
    fn reads_free_space_past_spaces_in_names() {
        assert_eq!(available_kb("/dev/nvme0n1p2  490617784 210 270000000  44% /"), Some(270_000_000));
        assert_eq!(available_kb("My Drive 100 50 42 55% /media/me/My Drive"), Some(42));
        assert_eq!(available_kb("garbage"), None);
    }
}
