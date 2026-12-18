//! Everything that depends on the operating system, behind one set of names: where things live,
//! how to list processes, read free space, move to the Trash, and which folders are off limits.
//! The rest of pureko asks here and never checks which system it runs on.
//!
//! Each system gets its own module, picked at compile time, so a build carries only its own
//! system's code and dependencies.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
compile_error!("pureko runs on macOS, Linux and Windows");

/// A regular file a running program has open (see `open_files`).
#[cfg_attr(windows, allow(dead_code, reason = "Windows has no way to list them without a driver"))]
pub struct OpenFile {
    pub pid: u32,
    pub program: String,
    pub path: std::path::PathBuf,
    pub bytes: u64,
    /// Open for writing (a log being written), not only for reading.
    pub writing: bool,
    /// Deleted, but still open: its space comes back only when the program closes it.
    pub deleted: bool,
}

/// Folder names Chromium and Electron use for disposable data, inside an app's data folder
/// (`APP_DATA/<app>/<name>`). The guard lets a scanner delete exactly that shape even where the
/// app's data folder is otherwise protected (~/.config on Linux).
pub const ELECTRON_CACHES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "CachedData",
    "CachedExtensionVSIXs",
    "CachedProfilesData",
    "logs",
];

/// A package manager's download cache, by its place in the home folder.
pub struct CacheSpec {
    pub label: &'static str,
    /// Relative to the home folder.
    pub path: &'static str,
    pub tool: Option<Tool>,
}

/// A tool that cleans its own cache: it knows its locks, read-only files (Go) and which store
/// entries are still referenced (pnpm).
pub struct Tool {
    pub program: &'static str,
    pub clean: &'static [&'static str],
    /// A cheap command that must succeed, so a broken shim is caught before cleaning.
    pub probe: &'static [&'static str],
}

pub const fn tool(program: &'static str, clean: &'static [&'static str], probe: &'static [&'static str]) -> Option<Tool> {
    Some(Tool { program, clean, probe })
}

/// How risky a hand-picked path is by where it sits in the home folder.
pub enum Zone {
    /// Junk by nature: caches, the Trash, downloads.
    Safe,
    /// Worth a warning, in plain words.
    Risky(&'static str),
    /// The place says nothing; judge the path itself (a project, recently changed).
    Unknown,
}

/// The words this system uses, and what each scan means on it, for the screens.
pub struct Text {
    /// "macOS".
    pub os: &'static str,
    /// Where deleted files wait: "Trash".
    pub trash: &'static str,
    /// What shows a file: "Finder".
    pub files: &'static str,
    pub app: &'static str,
    pub system: &'static str,
    pub browser_title: &'static str,
    pub browser_hint: &'static str,
    pub browser: &'static str,
    pub trash_about: &'static str,
    pub installers: &'static str,
    /// `pureko --help`'s examples.
    pub examples: &'static str,
}
