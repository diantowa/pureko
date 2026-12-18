//! Browsers on Linux keep their caches apart from the profile: in ~/.cache for a normal install,
//! inside the sandbox for a Snap (Firefox on Ubuntu) or a Flatpak. Each such folder is cache
//! through and through, so it goes whole. Bookmarks, passwords and history live in ~/.config or
//! ~/.mozilla and stay.

use crate::model::{Action, Category, Item, home_rel};
use crate::scan::{Ctx, is_real_dir};
use std::path::Path;

/// (name, the file names of its program, its cache folders relative to home)
const BROWSERS: &[(&str, &[&str], &[&str])] = &[
    ("Chrome", &["chrome"], &[".cache/google-chrome", ".var/app/com.google.Chrome/cache"]),
    ("Chrome Beta", &["chrome"], &[".cache/google-chrome-beta"]),
    ("Chrome Dev", &["chrome"], &[".cache/google-chrome-unstable"]),
    (
        "Chromium",
        &["chromium", "chromium-browser", "chrome"],
        &[".cache/chromium", "snap/chromium/common/.cache", ".var/app/org.chromium.Chromium/cache"],
    ),
    ("Brave", &["brave"], &[".cache/BraveSoftware", ".var/app/com.brave.Browser/cache"]),
    (
        "Edge",
        &["msedge"],
        &[".cache/microsoft-edge", ".cache/microsoft-edge-beta", ".cache/microsoft-edge-dev", ".var/app/com.microsoft.Edge/cache"],
    ),
    ("Vivaldi", &["vivaldi-bin"], &[".cache/vivaldi", ".var/app/com.vivaldi.Vivaldi/cache"]),
    ("Opera", &["opera"], &[".cache/opera"]),
    (
        "Firefox",
        &["firefox", "firefox-bin", "firefox-esr"],
        &[".cache/mozilla", "snap/firefox/common/.cache", ".var/app/org.mozilla.firefox/cache"],
    ),
    ("Zen", &["zen", "zen-bin"], &[".cache/zen", ".var/app/app.zen_browser.zen/cache"]),
];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();
    for (name, programs, folders) in BROWSERS {
        let blocked = match &ctx.procs {
            None => Some("can't list processes".to_string()),
            Some(procs) => procs.iter().any(|p| runs(p, programs)).then(|| format!("close {name} first")),
        };
        for rel in *folders {
            let path = ctx.home.join(rel);
            if !is_real_dir(&path) {
                continue;
            }
            let label = match rel.split('/').next() {
                Some("snap") => format!("{name} (Snap)"),
                Some(".var") => format!("{name} (Flatpak)"),
                _ => (*name).to_string(),
            };
            let mut item = Item::new(Category::Browser, label.clone(), path, Action::Remove).with_detail(home_rel(rel)).with_explain(
                format!("Browser disk cache for {label}"),
                "Saved web pages, images and compiled scripts kept to load sites faster.",
                "Rebuilt as you browse. Bookmarks, passwords, cookies and history stay untouched.",
            );
            item.blocked.clone_from(&blocked);
            items.push(item);
        }
    }
    items
}

/// The browser scanner cleans this sandboxed app's cache (`.var/app/<id>/cache`,
/// `snap/<name>/common/.cache`), so the system scanner leaves it alone.
pub fn owns(rel: &str) -> bool {
    BROWSERS.iter().flat_map(|(_, _, folders)| folders.iter()).any(|f| *f == rel)
}

/// Is this process (a path, or just a name) one of the browser's programs?
fn runs(process: &str, programs: &[&str]) -> bool {
    Path::new(process).file_name().and_then(|n| n.to_str()).is_some_and(|n| programs.contains(&n))
}

#[cfg(test)]
mod tests {
    use super::{BROWSERS, runs};
    use crate::platform::OWNED_APP_CACHES;

    #[test]
    fn knows_a_browser_by_its_path_or_short_name() {
        assert!(runs("/opt/google/chrome/chrome", &["chrome"]));
        assert!(runs("firefox-bin", &["firefox", "firefox-bin"]));
        assert!(!runs("/usr/bin/chromedriver", &["chrome"]));
    }

    #[test]
    fn the_app_scanner_never_takes_a_browser_cache() {
        // Two scanners handing out the same folder would clean it twice, once without waiting
        // for the browser to close.
        for (name, _, folders) in BROWSERS {
            for rel in folders.iter().filter_map(|f| f.strip_prefix(".cache/")) {
                assert!(OWNED_APP_CACHES.contains(&rel), "{name}: add {rel} to OWNED_APP_CACHES");
            }
        }
    }
}
