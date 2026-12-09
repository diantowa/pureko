//! What a scan finds and what cleaning it means.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, clap::ValueEnum)]
pub enum Category {
    /// Build artifacts of idle projects (target/, node_modules, .next, ...).
    Dev,
    /// Package-manager download caches (bun, npm, pnpm, cargo, go, uv, ...).
    Cache,
    /// ~/Library/Caches, ~/Library/Logs and Electron app caches.
    App,
    /// Stale temp files, Xcode leftovers, system crash reports (admin).
    System,
    /// Leftover Chromium code-signing clones under the per-user temp dir.
    Browser,
    /// ~/.Trash.
    Trash,
    /// Disk images and installer packages in ~/Downloads.
    Installers,
}

impl Category {
    pub const ALL: [Self; 7] =
        [Self::Dev, Self::Cache, Self::App, Self::System, Self::Browser, Self::Trash, Self::Installers];

    pub fn title(self) -> &'static str {
        match self {
            Self::Dev => "Dev junk",
            Self::Cache => "Package caches",
            Self::App => "App caches & logs",
            Self::System => "System junk",
            Self::Browser => "Browser signing clones",
            Self::Trash => "Trash",
            Self::Installers => "Installers",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Dev => "rebuilt on next build/install",
            Self::Cache => "re-downloaded when needed",
            Self::App => "close those apps first",
            Self::System => "temp files, Xcode, crash reports",
            Self::Browser => "left behind by browser updates",
            Self::Trash => "already thrown away",
            Self::Installers => "your downloads, not selected",
        }
    }

    /// Selected when the screen opens. Installers are the user's own files: opt in.
    pub fn preselect(self) -> bool {
        self != Self::Installers
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Delete the path (file or whole directory).
    Remove,
    /// Delete everything inside the directory, keep the directory itself.
    Empty,
    /// Like `Empty`, through `sudo`: the folder belongs to root.
    AdminEmpty,
    /// Let the owning tool clean its own cache (it knows its locks and read-only files).
    Run { program: &'static str, args: &'static [&'static str] },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub category: Category,
    pub label: String,
    /// Second column: idle time, cache location, ... (the block reason wins when blocked).
    pub detail: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Size is an upper bound (APFS clones share extents, a prune keeps referenced files).
    pub approx: bool,
    /// Size can't be read (the Trash without Full Disk Access).
    pub unknown_size: bool,
    pub action: Action,
    /// Why this item must not be cleaned right now (shown, never selected).
    pub blocked: Option<String>,
}

impl Item {
    pub fn new(category: Category, label: impl Into<String>, path: PathBuf, action: Action) -> Self {
        Self { category, label: label.into(), detail: String::new(), path, bytes: 0, approx: false, unknown_size: false, action, blocked: None }
    }

    pub fn size(&self) -> String {
        if self.unknown_size {
            return "?".to_string();
        }
        let s = human(self.bytes);
        if self.approx { format!("≤{s}") } else { s }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// What the second column shows.
    pub fn note(&self) -> &str {
        self.blocked.as_deref().unwrap_or(&self.detail)
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:>10}  {:<44} {}", self.size(), self.label, self.note())
    }
}

/// Decimal units, the same ones Finder and System Settings → Storage use.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let name = UNITS.get(unit).copied().unwrap_or("B");
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {name}") }
}

/// `/Users/yu/Spaces/x` → `~/Spaces/x`, for display only.
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
