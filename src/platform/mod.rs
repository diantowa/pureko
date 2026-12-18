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

/// Matches OS-owned / TCC-protected folder names (`com.apple.*`, Apple media/daemon folders, etc.)
/// that scanners, `watch`, `monitor`, and `check` must never probe.
pub fn is_system_entry(name: &str) -> bool {
    SYSTEM_PREFIXES.iter().any(|p| {
        if cfg!(target_os = "linux") { name.starts_with(p) } else { name.get(..p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p)) }
    }) || SYSTEM_ENTRIES.iter().any(|e| if cfg!(target_os = "linux") { name == *e } else { name.eq_ignore_ascii_case(e) })
}

#[cfg_attr(windows, allow(dead_code, reason = "Windows has no way to list them without a driver"))]
pub struct OpenFile {
    pub pid: u32,
    pub program: String,
    pub path: std::path::PathBuf,
    pub bytes: u64,
    pub writing: bool,
    /// Unlinked on disk, but space is reclaimed only when closed.
    pub deleted: bool,
}

/// Disposable Chromium/Electron subfolders under `APP_DATA/<app>/<name>`.
/// The guard exempts this exact shape even where `APP_DATA` is protected (`~/.config` on Linux).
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

pub struct CacheSpec {
    pub label: &'static str,
    pub path: &'static str,
    pub tool: Option<Tool>,
}

impl CacheSpec {
    pub const fn new(label: &'static str, path: &'static str) -> Self {
        Self { label, path, tool: None }
    }

    pub const fn with_tool(
        label: &'static str,
        path: &'static str,
        program: &'static str,
        clean: &'static [&'static str],
        probe: &'static [&'static str],
    ) -> Self {
        Self { label, path, tool: Some(Tool { program, clean, probe }) }
    }
}

/// Owns its own cleanup (locks, read-only Go modules, pnpm store references).
pub struct Tool {
    pub program: &'static str,
    pub clean: &'static [&'static str],
    /// Cheap check to catch broken shims before cleaning.
    pub probe: &'static [&'static str],
}

pub enum Zone {
    Safe,
    Risky(&'static str),
    Unknown,
}

pub struct Text {
    pub os: &'static str,
    pub trash: &'static str,
    pub files: &'static str,
    pub app: &'static str,
    pub system: &'static str,
    pub browser_title: &'static str,
    pub browser_hint: &'static str,
    pub browser: &'static str,
    pub trash_about: &'static str,
    pub installers: &'static str,
    pub examples: &'static str,
}
