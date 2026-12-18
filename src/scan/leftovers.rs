//! Leftovers of apps that are gone: what an app you deleted still keeps in ~/Library. macOS only
//! (`platform::HAS_APPS`).
//!
//! That no app claims a folder proves little: command-line tools, helpers and macOS itself keep
//! folders no app is named after. So a leftover needs positive evidence: a bundle id
//! (`com.vendor.app`) in a place only apps write to, that no app has anywhere Spotlight looks,
//! in the Applications folders, inside another app or among what runs right now. What else the
//! app kept is then found the way `trace` finds it, by that id and the app's name.

use super::{Ctx, login};
use crate::model::{Action, Category, Item, Risk, SIGNED_OUT_ON_REINSTALL};
use crate::platform::HAS_APPS;
use crate::trace::{Who, library};
use crate::uninstall::bundle_id;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where, in ~/Library, only an app writes under its bundle id.
const EVIDENCE: [&str; 5] = ["Preferences", "Saved Application State", "Containers", "HTTPStorages", "WebKit"];

/// What those places add to the id: `com.foo.app.plist`.
const SUFFIXES: [&str; 3] = [".plist", ".savedState", ".binarycookies"];

/// Ids of libraries many apps embed, never an app of their own.
const LIBRARIES: [&str; 8] = [
    "com.apple.",
    "org.sparkle-project.",
    "com.breakpad.",
    "com.launchdarkly.",
    "com.segment.",
    "io.sentry.",
    "com.crashlytics.",
    "com.google.keystone.",
];

/// Places in your home folder outside ~/Library, each with what it holds.
type Extra = &'static [(&'static str, &'static str)];

/// Apps whose bundle id doesn't carry the name their folders use, and what they keep in your
/// home folder outside ~/Library (only what the app alone uses: `~/.cursor` also holds the
/// state of the `cursor-agent` command, its `extensions` only the editor's).
const KNOWN: [(&str, &str, Extra); 8] = [
    ("com.todesktop.230313mzl4w4u92", "Cursor", &[(".cursor/extensions", "extensions")]),
    ("com.microsoft.VSCode", "Code", &[(".vscode/extensions", "extensions")]),
    ("com.microsoft.VSCodeInsiders", "Code - Insiders", &[(".vscode-insiders/extensions", "extensions")]),
    ("com.exafunction.windsurf", "Windsurf", &[(".windsurf/extensions", "extensions")]),
    ("dev.kdrag0n.MacVirt", "OrbStack", &[(".orbstack", "app data")]),
    ("com.google.Chrome", "Google Chrome", &[]),
    ("com.microsoft.edgemac", "Microsoft Edge", &[]),
    ("us.zoom.xos", "zoom.us", &[]),
];

/// Last parts of an id that say what kind of app it is, not which.
const GENERIC: [&str; 12] =
    ["app", "application", "desktop", "mac", "macos", "osx", "client", "browser", "helper", "agent", "service", "chat"];

/// Where an app's own helpers, extensions and services sit inside it.
const NESTED: [&str; 8] = [
    "Contents/Frameworks",
    "Contents/Helpers",
    "Contents/MacOS",
    "Contents/PlugIns",
    "Contents/XPCServices",
    "Contents/Library/LoginItems",
    "Contents/Library/LaunchServices",
    "Contents/Library/SystemExtensions",
];

/// Apps that are gone but still keep something, worked out once per scan: the leftovers scanner
/// lists what they keep, and the app scanner leaves those things to it.
pub struct Gone {
    /// Every app that is still here.
    mine: Who,
    /// The bundle ids of the apps that are gone, helpers folded into their app.
    roots: Vec<String>,
}

impl Ctx {
    /// What `Gone` found, worked out on first use. `None` where gone can't be told from
    /// elsewhere (no Spotlight, no process list), and on systems without app bundles.
    fn gone(&self) -> Option<&Gone> {
        self.gone.get_or_init(|| find_gone(self)).as_ref()
    }
}

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let Some(Gone { mine, roots }) = ctx.gone() else { return Vec::new() };
    let mut items = Vec::new();
    for id in roots {
        let (label, names, extra) = describe(id, mine);
        let who = Who::gone(vec![id.clone()], names);
        let mut places = library(&who, &ctx.home);
        places.extend(extra.iter().map(|(rel, kind)| (ctx.home.join(rel), *kind)));
        for (path, kind) in places {
            // Shared with an app that is still here, or not a real folder of its own: leave it.
            let entry = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if mine.owns(&entry) || !fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink()) {
                continue;
            }
            items.push(
                Item::new(Category::Leftovers, format!("{label} · {kind}"), path, Action::Remove).with_detail(id.clone()).with_explain(
                    format!("Leftover {kind} of uninstalled app {label}"),
                    format!("Still kept in your home folder under `{id}`, though {label} is no longer installed."),
                    "Gone if deleted; the app starts fresh if you reinstall it.",
                ),
            );
        }
    }
    // Cookies or a saved password in there: installing the app again means signing in again.
    items.par_iter_mut().filter(|item| login::signed_in(&item.path)).for_each(|item| item.risk = Risk::Costs(SIGNED_OUT_ON_REINSTALL));
    items
}

/// Whether `path` is something an app that is gone keeps outside ~/Library
/// (`~/.cursor/extensions`): listed whole with its leftovers, so nowhere else piece by piece.
pub fn kept_by_gone(ctx: &Ctx, path: &Path) -> bool {
    let Some(gone) = ctx.gone() else { return false };
    KNOWN.iter().any(|(id, _, extra)| {
        extra.iter().any(|(rel, _)| ctx.home.join(rel) == path) && gone.roots.iter().any(|root| root.eq_ignore_ascii_case(id))
    })
}

fn find_gone(ctx: &Ctx) -> Option<Gone> {
    // Without the list of what runs, or without Spotlight (which also sees apps you keep or
    // build elsewhere), "gone" can't be told from "somewhere pureko doesn't look".
    let (true, Some(procs)) = (HAS_APPS, ctx.procs.as_deref()) else { return None };
    let installed = installed(&ctx.home, procs)?;
    let mine = Who::gone(installed.ids, installed.names);

    let mut gone: Vec<String> = Vec::new();
    for dir in EVIDENCE {
        let Ok(entries) = fs::read_dir(ctx.home.join("Library").join(dir)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = SUFFIXES.iter().find_map(|s| name.strip_suffix(s)).unwrap_or(&name);
            let lower = id.to_ascii_lowercase();
            if is_bundle_id(id) && !LIBRARIES.iter().any(|l| lower.starts_with(l)) && !mine.owns(id) && !claims(&mine.ids, &lower) {
                gone.push(id.to_string());
            }
        }
    }
    gone.sort_by_key(|id| id.to_ascii_lowercase());
    gone.dedup_by_key(|id| id.to_ascii_lowercase());
    // `com.foo.app.helper` goes with `com.foo.app`.
    let roots = gone.iter().filter(|id| !gone.iter().any(|other| other != *id && is_under(id, other))).cloned().collect();
    Some(Gone { mine, roots })
}

/// What is installed: bundle ids (lowercase) and app names.
struct Installed {
    ids: Vec<String>,
    names: Vec<String>,
}

/// Every app this Mac has: what Spotlight knows (any folder, any disk, your own builds), the
/// Applications folders one level down, what runs, and the helpers inside all of those.
/// `None` when Spotlight answers nothing, which a working Mac never does (Safari is an app).
fn installed(home: &Path, procs: &[String]) -> Option<Installed> {
    let out = Command::new("/usr/bin/mdfind")
        .args(["-attr", "kMDItemCFBundleIdentifier", "kMDItemContentType == \"com.apple.application-bundle\""])
        .output()
        .ok()?;
    // `<path>   kMDItemCFBundleIdentifier = <id>`, `(null)` for a folder merely named `.app`.
    let mut found: Vec<(PathBuf, Option<String>)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.rsplit_once(" kMDItemCFBundleIdentifier = "))
        .filter(|(path, _)| !path.contains("/.Trash/"))
        .map(|(path, id)| (PathBuf::from(path.trim_end()), Some(id.trim().to_string()).filter(|i| i != "(null)")))
        .collect();
    if found.is_empty() {
        return None;
    }

    let mut bundles: Vec<PathBuf> = Vec::new();
    for dir in [PathBuf::from("/Applications"), home.join("Applications")] {
        for path in children(&dir) {
            if is_bundle(&path) {
                bundles.push(path);
            } else if path.is_dir() {
                // Utilities, Setapp, a vendor's folder, Chrome Apps.localized, Home Manager Apps.
                bundles.extend(children(&path).into_iter().filter(|p| is_bundle(p)));
            }
        }
    }
    bundles.extend(procs.iter().filter_map(|c| c.find(".app/").map(|end| PathBuf::from(&c[..end + 4]))));
    bundles.retain(|b| !found.iter().any(|(p, _)| p == b));
    // macOS's own apps hold only macOS's own helpers.
    let tops: Vec<PathBuf> =
        found.iter().map(|(p, _)| p.clone()).chain(bundles.iter().cloned()).filter(|p| !p.starts_with("/System")).collect();
    bundles.extend(tops.iter().flat_map(|app| NESTED.iter().flat_map(|dir| children(&app.join(dir)))).filter(|p| is_bundle(p)));
    bundles.sort();
    bundles.dedup();
    found.par_extend(bundles.into_par_iter().map(|b| {
        let id = bundle_id(&b);
        (b, id)
    }));

    let found: Vec<(PathBuf, String)> = found.into_iter().filter_map(|(p, id)| Some((p, id?))).collect();
    let mut ids: Vec<String> = found.iter().map(|(_, id)| id.to_ascii_lowercase()).collect();
    ids.sort();
    ids.dedup();
    let mut names: Vec<String> = found.iter().filter_map(|(p, _)| p.file_stem().map(|s| s.to_string_lossy().into_owned())).collect();
    // VS Code keeps its things as `Code`: that name is taken while it is here.
    names.extend(KNOWN.iter().filter(|(id, ..)| ids.contains(&id.to_ascii_lowercase())).map(|(_, name, _)| name.to_string()));
    names.sort();
    names.dedup();
    Some(Installed { ids, names })
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).map(|e| e.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn is_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|e| matches!(e.to_str(), Some("app" | "appex" | "xpc" | "systemextension")))
}

/// `com.vendor.app`: three or more parts, a short lowercase first one, nothing a name wouldn't
/// have (`com.segment.storage.Xa+9=` is a library's key, not an app).
fn is_bundle_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 3
        && parts[0].len() <= 6
        && parts[0].chars().all(|c| c.is_ascii_lowercase())
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// `com.foo.app.helper` is under `com.foo.app`.
fn is_under(id: &str, parent: &str) -> bool {
    let (id, parent) = (id.to_ascii_lowercase(), parent.to_ascii_lowercase());
    id.strip_prefix(&parent).is_some_and(|rest| rest.starts_with('.'))
}

/// An installed app's id lies under this one (`com.foo` for `com.foo.app`): a vendor's own
/// namespace, still in use.
fn claims(installed: &[String], id: &str) -> bool {
    installed.iter().any(|i| is_under(i, id))
}

/// The label, the names its folders may carry, and what it keeps outside ~/Library.
fn describe(id: &str, mine: &Who) -> (String, Vec<String>, Extra) {
    if let Some((_, name, extra)) = KNOWN.iter().find(|(k, ..)| k.eq_ignore_ascii_case(id)) {
        return (name.to_string(), vec![name.to_string()], extra);
    }
    let parts: Vec<&str> = id.split('.').collect();
    // The last part, or the one before it when the last is generic; never the vendor (parts[1]):
    // `Application Support/Google` is shared by every Google app.
    let name = parts
        .iter()
        .enumerate()
        .skip(2)
        .rev()
        .find(|(_, p)| !GENERIC.contains(&p.to_ascii_lowercase().as_str()))
        .map(|(_, p)| p.to_string())
        .filter(|n| n.len() >= 3 && !mine.owns(n));
    match name {
        Some(n) => (n.clone(), vec![n], &[]),
        None => (id.to_string(), Vec::new(), &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_bundle_id() {
        assert!(is_bundle_id("com.todesktop.230313mzl4w4u92"));
        assert!(is_bundle_id("dev.kdrag0n.MacVirt"));
        assert!(!is_bundle_id("md.obsidian"), "two parts could be anything");
        assert!(!is_bundle_id("Adobe Photoshop 2026 Settings"));
        assert!(!is_bundle_id("com.segment.storage.Xa+9="));
        assert!(!is_bundle_id("homebrew.mxcl.mariadb"), "a first part this long is no domain");
    }

    #[test]
    fn helpers_go_with_their_app() {
        assert!(is_under("com.foo.App.helper", "com.foo.app"));
        assert!(!is_under("com.foo.apple", "com.foo.app"));
        assert!(claims(&["com.foo.app".into()], "com.foo"));
        assert!(!claims(&["com.foo.app".into()], "com.foo.app.helper"));
    }

    #[test]
    fn a_name_is_never_generic_the_vendor_or_installed() {
        let mine = Who::gone(vec!["com.officecommun.search".into()], vec!["Search".into()]);
        assert_eq!(describe("com.jordanbaird.Ice", &mine).0, "Ice");
        assert_eq!(describe("com.acme.Notes.helper", &mine).1, vec!["Notes"], "a generic last part is skipped");
        assert!(describe("io.open-design.desktop", &mine).1.is_empty(), "the vendor may be shared");
        assert_eq!(describe("com.ardia.browser", &mine), ("com.ardia.browser".into(), Vec::new(), &[][..]));
        assert!(describe("com.other.Search", &mine).1.is_empty(), "Search belongs to an installed app");
        assert_eq!(describe("com.todesktop.230313mzl4w4u92", &mine).0, "Cursor");
    }
}
