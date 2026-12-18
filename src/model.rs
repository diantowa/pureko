//! What a scan finds and what cleaning it means.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, clap::ValueEnum)]
pub enum Category {
    /// Build artifacts of idle projects (target/, node_modules, .next, ...).
    Dev,
    /// Package-manager download caches (bun, npm, pnpm, cargo, go, uv, ...).
    Cache,
    /// Caches and logs apps keep in your home folder, Electron app caches.
    App,
    /// Stale temp files, crash reports, build and shader leftovers.
    System,
    /// Browser leftovers (old update copies on a Mac, caches on Windows).
    Browser,
    /// The Trash or Recycle Bin.
    Trash,
    /// Installers left in Downloads.
    Installers,
    /// What apps you deleted still keep (macOS).
    Leftovers,
    /// An app and its leftovers (uninstall). Not a scan category.
    #[value(skip)]
    Apps,
    /// Picked by hand (do it yourself). Not a scan category.
    #[value(skip)]
    Picked,
}

impl Category {
    pub const ALL: [Self; 8] =
        [Self::Dev, Self::Cache, Self::App, Self::System, Self::Browser, Self::Trash, Self::Installers, Self::Leftovers];

    pub fn title(self) -> &'static str {
        use crate::platform::TEXT;
        match self {
            Self::Dev => "Old build files",
            Self::Cache => "Download caches",
            Self::App => "App caches",
            Self::System => "System leftovers",
            Self::Browser => TEXT.browser_title,
            Self::Trash => TEXT.trash,
            Self::Installers => "Old installers",
            Self::Leftovers => "Leftovers of deleted apps",
            Self::Apps => "Apps",
            Self::Picked => "Your picks",
        }
    }

    /// One short line next to the title.
    pub fn hint(self) -> &'static str {
        use crate::platform::TEXT;
        match self {
            Self::Dev => "from projects you left alone",
            Self::Cache => "your dev tools fetch them again",
            Self::App => "apps rebuild them",
            Self::System => "temp files, crash reports",
            Self::Browser => TEXT.browser_hint,
            Self::Trash => "files you deleted",
            Self::Installers => "you pick these",
            Self::Leftovers => "you pick these",
            Self::Apps => "with what they leave behind",
            Self::Picked => "marked by you",
        }
    }

    /// Plain words for someone who never heard of `node_modules`: what it is, is it safe,
    /// what happens after.
    pub fn about(self) -> &'static str {
        use crate::platform::TEXT;
        match self {
            Self::Dev => {
                "Folders that coding tools generate while building a project (target, node_modules, .next, ...). \
                 Only projects nobody touched for 14 days or more (--min-idle). Your code is never touched: \
                 the next build or install simply makes them again."
            }
            Self::Cache => {
                "Copies of libraries that package managers (npm, bun, pnpm, cargo, go, pip, Homebrew, Scoop, ...) keep \
                 after downloading them. Safe: they are downloaded again the next time a project needs them."
            }
            Self::App => TEXT.app,
            Self::System => TEXT.system,
            Self::Browser => TEXT.browser,
            Self::Trash => TEXT.trash_about,
            Self::Installers => TEXT.installers,
            Self::Leftovers => {
                "What apps you already deleted still keep in your Library: their settings, caches and data. Found by the \
                 app's id, and only when that app is nowhere on this Mac (not in Applications, not anywhere Spotlight \
                 looks, not running). If you plan to install one again, keep its leftovers: what you saved in it is there. \
                 Never selected for you."
            }
            Self::Apps | Self::Picked => "",
        }
    }

    /// What cleaning this category's items costs, unless a scanner says otherwise.
    fn risk(self) -> Risk {
        match self {
            Self::Installers => Risk::Yours,
            Self::Leftovers => Risk::Costs(LOST_ON_REINSTALL),
            _ => Risk::Free,
        }
    }
}

/// What a leftover of a deleted app costs: what you set up or saved in it.
pub const LOST_ON_REINSTALL: &str = "settings lost if you reinstall";
/// A leftover that holds a sign-in (cookies, saved passwords, a web app's session).
pub const SIGNED_OUT_ON_REINSTALL: &str = "sign-in lost if you reinstall";

/// What cleaning an item costs you. It decides what is selected for you: only what costs
/// nothing, and only that is cleaned by `--yes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Nothing: the app or tool makes it again by itself (caches, build files, logs), or you
    /// already threw it away (the Trash).
    Free,
    /// Nothing you made, but you pay for it: signed out, settings or history gone. Shown with
    /// what it costs, in a few words.
    Costs(&'static str),
    /// Your own files. Moved to the Trash, so they can still be put back.
    Yours,
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Delete the path (file or whole directory).
    Remove,
    /// Delete everything inside the directory, keep the directory itself.
    Empty,
    /// Empty a folder of logs, or one log file: a log written in the last minutes is still open
    /// in the program writing it, so it is cut to nothing instead of deleted (deleting would free
    /// nothing until that program quits, and it would keep writing to a file nobody can see).
    Logs,
    /// Like `Empty`, through `sudo`: the folder belongs to root.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only macOS scanners hand out root-owned folders"))]
    AdminEmpty,
    /// Picked by hand: move to the Trash, so it can still be put back.
    Trash,
    /// Picked by hand: delete for good. Checked against the wider hand-pick rules.
    RemovePicked,
    /// Forget the privacy permissions macOS keeps for this bundle id (`tccutil reset All`).
    Forget(String),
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
    pub risk: Risk,
}

impl Item {
    pub fn new(category: Category, label: impl Into<String>, path: PathBuf, action: Action) -> Self {
        Self {
            category,
            label: label.into(),
            detail: String::new(),
            path,
            bytes: 0,
            approx: false,
            unknown_size: false,
            action,
            blocked: None,
            risk: category.risk(),
        }
    }

    /// Selected when the screen opens, and cleaned by `--yes`: costs nothing and nothing stops it.
    pub fn preselected(&self) -> bool {
        self.blocked.is_none() && self.risk == Risk::Free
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

    /// What the second column shows: why it waits, else what it costs and the detail.
    pub fn note(&self) -> String {
        match (&self.blocked, self.risk) {
            (Some(why), _) => why.clone(),
            (None, Risk::Costs(cost)) if self.detail.is_empty() => cost.to_string(),
            (None, Risk::Costs(cost)) => format!("{cost} · {}", self.detail),
            (None, _) => self.detail.clone(),
        }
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

/// `/Users/yu/Spaces/x` → `~/Spaces/x` (`~\Spaces\x` on Windows), for display only.
pub fn tilde(path: &Path, home: &Path) -> String {
    printable(&match path.strip_prefix(home) {
        Ok(rest) => home_rel(&rest.to_string_lossy()),
        Err(_) => path.display().to_string(),
    })
}

/// A path relative to home, as `~/rel`.
pub fn home_rel(rel: &str) -> String {
    format!("~{}{rel}", std::path::MAIN_SEPARATOR)
}

/// A file name is anyone's to choose, escape codes included: printed raw, one could recolour the
/// screen, move the cursor or fake a line of pureko's own output. Control characters become `?`.
pub fn printable(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::{human, printable, tilde};
    use std::path::Path;

    #[test]
    fn display_is_inert() {
        assert_eq!(printable("a\u{1b}[31mb\nc\u{9b}d"), "a?[31mb?c?d");
        let home = Path::new("/home/me");
        let want = format!("~{}x?y", std::path::MAIN_SEPARATOR);
        assert_eq!(tilde(&home.join("x\ty"), home), want);
    }

    #[test]
    fn sizes_read_like_finder() {
        assert_eq!(human(999), "999 B");
        assert_eq!(human(1_500_000), "1.5 MB");
    }
}
