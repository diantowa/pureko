//! Windows: your things live in AppData, deleted files wait in the Recycle Bin, and paths
//! compare without regard to case.

mod browser;
mod system;

use super::{CacheSpec, OpenFile, Text, Zone, tool};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::fs::Metadata;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use browser::scan as browser_leftovers;
pub use system::{recycle_bin as trash_contents, scan as system_junk};

// Who and where.

/// The home folder every rule is measured from, checked first: pureko runs as you, never as an
/// administrator (an elevated delete gets past what Windows itself protects), and the profile
/// folder must be a real folder, not a drive or the system's own profile.
pub fn home() -> Result<PathBuf> {
    ensure!(
        !elevated().context("can't tell whether this terminal runs as administrator")?,
        "pureko doesn't run as administrator: run it from a normal terminal"
    );
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).context("USERPROFILE is not set")?;
    ensure!(home.is_absolute() && home.components().count() > 2, "USERPROFILE must be your home folder, not {}", home.display());
    ensure!(!fold(&home).starts_with(fold(&system_root())), "USERPROFILE ({}) is a system profile", home.display());
    let meta = std::fs::symlink_metadata(&home).with_context(|| format!("can't open USERPROFILE ({})", home.display()))?;
    ensure!(meta.is_dir(), "USERPROFILE ({}) is not a folder", home.display());
    Ok(home)
}

/// High (elevated) or System integrity level, from `whoami /groups`.
fn elevated() -> Option<bool> {
    let out = Command::new(system32("whoami.exe")).arg("/groups").stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.contains("S-1-16-12288") || text.contains("S-1-16-16384"))
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

/// The system's own programs by full path, so one earlier on PATH never answers.
fn system32(program: &str) -> PathBuf {
    system_root().join("System32").join(program)
}

/// Where pureko keeps its history. The guard refuses to delete it (see `NEVER`).
pub fn data_dir(home: &Path) -> PathBuf {
    home.join(r"AppData\Local\pureko")
}

/// %TEMP%, but only where it belongs, inside the home folder: it becomes a root the guard
/// allows deleting in, so a TEMP pointed at `C:\` must not widen that.
pub fn user_dir() -> Option<PathBuf> {
    let temp = std::env::temp_dir();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    let inside = fold(&temp).starts_with(fold(&home)) && temp.components().count() > home.components().count();
    inside.then_some(temp)
}

/// One program name per process (`chrome.exe`), from `tasklist`.
pub fn processes() -> Option<Vec<String>> {
    let out = Command::new(system32("tasklist.exe")).args(["/fo", "csv", "/nh"]).stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    // `"chrome.exe","1234","Console","1","120,000 K"`: the first field.
    let procs: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split('"').next().map(str::to_string))
        .collect();
    (!procs.is_empty()).then_some(procs)
}

/// Every process's full command line, to tell which script a runtime like `node.exe` runs;
/// `None` if PowerShell can't list them. Takes about a second, so only asked for when needed.
pub fn command_lines() -> Option<Vec<String>> {
    let out = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_Process | ForEach-Object CommandLine"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

/// Which program has which file open: Windows tells only through a kernel driver (what
/// Process Explorer installs) or the Restart Manager's unsafe API, so not here.
pub fn open_files() -> Option<Vec<OpenFile>> {
    None
}

/// Reading another process's working directory on Windows needs unsafe APIs; `dev::scan` falls
/// back to checking `cargo.exe` / `rustc.exe` / `rust-analyzer.exe` in `processes()`.
pub fn process_cwds() -> Vec<(String, PathBuf)> {
    Vec::new()
}

// Disk.

/// Bytes a file takes. Windows reports no allocated size without unsafe code, so its length.
pub fn allocated(meta: &Metadata) -> u64 {
    meta.len()
}

/// Whether two looks at a path saw the same file. Windows names a file by its index only
/// through unsafe code; making a link there takes administrator rights or developer mode, and
/// the caller has just seen a plain file, so this is taken on trust.
pub fn same_file(_a: &Metadata, _b: &Metadata) -> bool {
    true
}

/// Hard links can't be told apart without unsafe code yet: each is counted (pnpm sizes run high).
pub fn hard_link_id(_meta: &Metadata) -> Option<(u64, u64)> {
    None
}

/// Free bytes on the drive holding `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let root = path.ancestors().last()?.to_string_lossy().replace('\'', "''");
    let script = format!("[System.IO.DriveInfo]::new('{root}').AvailableFreeSpace");
    let out = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

// Actions.

/// Shows `path` in Explorer.
pub fn reveal(path: &Path) {
    // Explorer wants `/select,"C:\a b"` exactly; Windows paths can't hold a quote.
    let _ = Command::new(system_root().join("explorer.exe")).raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// macOS keeps per-app privacy permissions in a database; Windows has nothing to forget.
pub fn forget_permissions(bundle_id: &str) -> Result<()> {
    bail!("{bundle_id}: there are no app permissions to forget on Windows")
}

/// Nothing on Windows needs it: no scanner here hands out root-owned folders.
pub fn admin_empty(path: &Path) -> Result<()> {
    bail!("{}: needs an administrator, which pureko never runs as", path.display())
}

/// Startup items on Windows are shortcuts: once gone, nothing keeps running.
pub fn stop_login_item(_path: &Path) {}

/// The undoable delete: to the Recycle Bin.
pub fn move_to_trash(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "not an absolute path");
    trash::delete(path).map_err(|e| anyhow!("could not move it to the Recycle Bin: {e}"))
}

// Paths.

/// For comparing paths: Windows ignores case, and `\\?\C:\x` is `C:\x`.
pub fn fold(path: &Path) -> PathBuf {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\UNC\").map_or_else(|| strip_verbatim(&text).to_string(), |rest| format!(r"\\{rest}"));
    PathBuf::from(text.to_lowercase())
}

fn strip_verbatim(text: &str) -> &str {
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => text,
    }
}

/// The real path, links resolved, without the `\\?\` prefix that would set it apart from the
/// home folder.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    let real = path.canonicalize()?;
    let text = real.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(strip_verbatim(&text)),
    })
}

/// `program` as found on PATH: `pnpm` is `pnpm.exe` from Scoop, `pnpm.cmd` from npm. The bare
/// name is skipped: npm puts a shell script by that name next to the `.cmd`.
pub fn find_program(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: Vec<String> = if Path::new(program).extension().is_some() {
        vec![program.to_string()]
    } else {
        [".exe", ".com", ".cmd", ".bat"].iter().map(|ext| format!("{program}{ext}")).collect()
    };
    std::env::split_paths(&path).find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}

/// A command for a tool on PATH, `.cmd` shims included.
pub fn command(program: &str) -> Command {
    find_program(program).map_or_else(|| Command::new(program), Command::new)
}

// What the guard protects.

const KEYS: &str = "holds your keys and passwords";

/// Never deleted by pureko, not even by hand: keys and passwords, and pureko's own record of
/// what it removed. Relative to the home folder.
pub const NEVER: [(&str, &str); 9] = [
    (".ssh", KEYS),
    (".gnupg", KEYS),
    (r"AppData\Roaming\gnupg", KEYS),
    (r"AppData\Roaming\Microsoft\Credentials", KEYS),
    (r"AppData\Local\Microsoft\Credentials", KEYS),
    (r"AppData\Roaming\Microsoft\Protect", "holds the keys that unlock your saved passwords"),
    (r"AppData\Roaming\Microsoft\SystemCertificates", KEYS),
    (r"AppData\Local\Microsoft\Vault", KEYS),
    (r"AppData\Local\pureko", "is pureko's history of what it removed"),
];

/// Never touched by a scanner (a hand pick may still go there). Relative to the home folder.
pub const PROTECTED: [&str; 7] =
    [".config", ".dotfiles", "Documents", "Desktop", "OneDrive", r"AppData\Roaming\Microsoft", r"AppData\Local\Packages"];

/// Folders of your home that Windows itself expects: what is inside may go, never the folder.
const KEEP: [&str; 14] = [
    "AppData",
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Videos",
    "OneDrive",
    "Favorites",
    "Links",
    "Contacts",
    "Saved Games",
    "Searches",
    "3D Objects",
];

/// Folders below AppData\Local that hold every app's or Windows' own data.
const SHARED_LOCAL: [&str; 4] = ["Microsoft", "Packages", "Programs", "Temp"];

/// Where scanners may delete besides the home folder and the per-user temp root.
pub fn extra_roots() -> Vec<PathBuf> {
    Vec::new()
}

fn is(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Why a hand pick of this home-relative path is too broad to delete, if it is.
pub fn too_broad(parts: &[&str]) -> Option<String> {
    match parts {
        [one] if KEEP.iter().any(|k| is(k, one)) => Some(format!(r"Windows needs the ~\{one} folder itself; pick what is inside")),
        [app, one] if is(app, "AppData") => Some(format!(r"~\AppData\{one} holds data for every app; pick what is inside")),
        [app, local, one] if is(app, "AppData") && is(local, "Local") && SHARED_LOCAL.iter().any(|s| is(s, one)) => {
            Some(format!(r"~\AppData\Local\{one} holds data for every app; pick what is inside"))
        }
        _ => None,
    }
}

/// Installed programs can't be picked yet: uninstalling comes later on Windows.
pub fn is_app_bundle(_path: &Path) -> bool {
    false
}

/// How risky a hand pick is by its first two folders below home.
pub fn zone(first: &str, second: Option<&str>) -> Zone {
    let first = first.to_ascii_lowercase();
    let second = second.map(str::to_ascii_lowercase);
    match (first.as_str(), second.as_deref()) {
        ("downloads" | ".cache" | ".npm", _) => Zone::Safe,
        ("appdata", _) => Zone::Risky("app data and settings: an app may lose data or stop working"),
        ("documents" | "desktop" | "pictures" | "videos" | "music", _) => {
            Zone::Risky("your own files: be sure you have a copy somewhere else")
        }
        (one, _) if one.starts_with("onedrive") => Zone::Risky("your own files: be sure you have a copy somewhere else"),
        (dot, _) if dot.starts_with('.') => Zone::Risky("settings or an installed tool: something may stop working"),
        _ => Zone::Unknown,
    }
}

// Where the scanners look.

/// Package-manager download caches.
pub const CACHE_SPECS: &[CacheSpec] = &[
    CacheSpec { label: "bun install cache", path: r".bun\install\cache", tool: None },
    CacheSpec { label: "npm cache", path: r"AppData\Local\npm-cache\_cacache", tool: None },
    CacheSpec {
        label: "pnpm store (unreferenced)",
        path: r"AppData\Local\pnpm\store",
        tool: tool("pnpm", &["store", "prune"], &["--version"]),
    },
    CacheSpec { label: "Yarn cache", path: r"AppData\Local\Yarn\Cache", tool: None },
    CacheSpec { label: "uv cache", path: r"AppData\Local\uv\cache", tool: tool("uv", &["cache", "clean"], &["--version"]) },
    CacheSpec { label: "pip cache", path: r"AppData\Local\pip\cache", tool: None },
    CacheSpec { label: "Cargo registry cache", path: r".cargo\registry\cache", tool: None },
    CacheSpec { label: "Cargo registry sources", path: r".cargo\registry\src", tool: None },
    CacheSpec { label: "Cargo git checkouts", path: r".cargo\git\checkouts", tool: None },
    CacheSpec { label: "Go module cache", path: r"go\pkg\mod", tool: tool("go", &["clean", "-modcache"], &["version"]) },
    CacheSpec { label: "Go build cache", path: r"AppData\Local\go-build", tool: tool("go", &["clean", "-cache"], &["version"]) },
    CacheSpec { label: "NuGet download cache", path: r"AppData\Local\NuGet\v3-cache", tool: None },
    CacheSpec { label: "NuGet packages", path: r".nuget\packages", tool: None },
    CacheSpec { label: "Scoop downloads", path: r"scoop\cache", tool: None },
    CacheSpec { label: "mise downloads", path: r"AppData\Local\mise\downloads", tool: None },
    CacheSpec { label: "Gradle cache", path: r".gradle\caches", tool: None },
    CacheSpec { label: "Deno cache", path: r"AppData\Local\deno", tool: None },
    CacheSpec { label: "Composer cache", path: r"AppData\Local\Composer", tool: None },
    CacheSpec { label: "node-gyp headers", path: r"AppData\Local\node-gyp\Cache", tool: None },
    CacheSpec { label: "Electron downloads", path: r"AppData\Local\electron\Cache", tool: None },
    CacheSpec { label: "electron-builder downloads", path: r"AppData\Local\electron-builder\Cache", tool: None },
    CacheSpec { label: "Cypress binaries", path: r"AppData\Local\Cypress\Cache", tool: None },
    CacheSpec { label: "Playwright browsers", path: r"AppData\Local\ms-playwright", tool: None },
    CacheSpec { label: "Puppeteer browsers", path: r".cache\puppeteer", tool: None },
    CacheSpec { label: "C++ IntelliSense cache", path: r"AppData\Local\Microsoft\vscode-cpptools\ipch", tool: None },
    CacheSpec { label: "proto downloads", path: r".proto\cache", tool: None },
    CacheSpec { label: "rustup downloads", path: r".rustup\downloads", tool: None },
    CacheSpec { label: "rustup unfinished installs", path: r".rustup\tmp", tool: None },
];

/// Where `npx` keeps the packages it ran, one folder each.
pub const NPX: &str = r"AppData\Local\npm-cache\_npx";

/// Children of `APP_CACHES` that `CACHE_SPECS` handles, so the app scanner skips them.
pub const OWNED_APP_CACHES: &[&str] = &[];

/// Windows has no shared folder of per-app caches: apps keep them with their data.
pub const APP_CACHES: &[&str] = &[];
/// Nor a shared folder of logs.
pub const APP_LOGS: &[&str] = &[];
/// Relative to home: folders with one folder per app, where Electron apps keep their caches.
pub const APP_DATA: &[&str] = &[r"AppData\Roaming", r"AppData\Local"];
/// Caches of the system's own apps, which it manages itself.
pub const SYSTEM_PREFIXES: &[&str] = &["Microsoft"];

/// Home folders that hold no projects but hundreds of thousands of files.
/// `go` is the module cache: its sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["AppData", "Pictures", "Music", "Videos", "Saved Games", "go", "scoop"];

/// Installers left in Downloads.
pub const INSTALLER_EXTS: &[&str] = &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "iso"];

/// Apps can't be uninstalled or traced here yet.
pub const HAS_APPS: bool = false;

pub const TEXT: Text = Text {
    os: "Windows",
    trash: "Recycle Bin",
    files: "Explorer",
    app: "Temporary data apps keep to start faster: the cache folders of apps like VS Code, Cursor, \
          Discord or Slack in your AppData. Apps rebuild them. Quit an app before cleaning it for the \
          best result.",
    system: "Temporary files older than a day, crash dumps and error reports Windows keeps about apps \
             that crashed, and graphics shader caches. Windows and your drivers make them again when needed.",
    browser_title: "Browser caches",
    browser_hint: "pages browsers saved",
    browser: "Chrome-style browsers (Chrome, Edge, Brave, Vivaldi, ...) keep copies of the pages and code \
              they loaded; they can add up to many GB. Bookmarks, passwords and history stay. They can \
              only be cleaned while that browser is closed.",
    trash_about: "Files you already moved to the Recycle Bin, on every drive. Emptying it deletes them for \
                  good. The size shown counts the Windows drive only.",
    installers: ".exe, .msi, .msix and .iso files in Downloads. Once an app is installed its installer is no \
                 longer needed, but these are your files: pureko never selects them for you, and what you pick goes to the Recycle Bin.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko diy ~\\Videos    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows, for a minute
  pureko trash ~\\Downloads\\old-project --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers",
};
