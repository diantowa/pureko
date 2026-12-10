//! Everything that depends on the operating system, behind one set of names: where things live,
//! how to list processes, read free space, move to the Trash, and which folders are off limits.
//! The rest of pureko asks here and never checks which system it runs on.
//!
//! Each system gets its own module, picked at compile time, so a build carries only its own
//! system's code and dependencies. Linux borrows the macOS module for now (it builds and its
//! tests run there).

#[cfg(unix)]
mod macos;
#[cfg(unix)]
pub use macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(unix, windows)))]
compile_error!("pureko runs on macOS and Windows");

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
