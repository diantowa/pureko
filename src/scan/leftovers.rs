//! Uninstalled macOS app leftovers (`platform::HAS_APPS`).
//! Requires positive bundle-id evidence in app-only ~/Library dirs not claimed by any installed,
//! nested, or running app—because CLI tools, helpers, and macOS itself keep unowned Library folders.

use super::{Ctx, login};
use crate::model::{Action, Category, Item, Risk, SIGNED_OUT_ON_REINSTALL};
use crate::platform::HAS_APPS;
use crate::trace::{Who, library};
use crate::uninstall::bundle_id;
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EVIDENCE: [&str; 5] = ["Preferences", "Saved Application State", "Containers", "HTTPStorages", "WebKit"];
const SUFFIXES: [&str; 3] = [".plist", ".savedState", ".binarycookies"];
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

type Extra = &'static [(&'static str, &'static str)];

// Extra home dirs must be editor-only (e.g. ~/.cursor also holds cursor-agent state, so only extensions).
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

const GENERIC: [&str; 12] =
    ["app", "application", "desktop", "mac", "macos", "osx", "client", "browser", "helper", "agent", "service", "chat"];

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

pub struct Gone {
    mine: Who,
    roots: Vec<String>,
}

impl Ctx {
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
            let entry = path.file_name().map_or(Cow::Borrowed(""), OsStr::to_string_lossy);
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
    items.par_iter_mut().filter(|item| login::signed_in(&item.path)).for_each(|item| item.risk = Risk::Costs(SIGNED_OUT_ON_REINSTALL));
    items
}

pub fn kept_by_gone(ctx: &Ctx, path: &Path) -> bool {
    let Ok(rel_path) = path.strip_prefix(&ctx.home) else { return false };
    let Some((id, ..)) = KNOWN.iter().find(|(_, _, extra)| extra.iter().any(|(rel, _)| Path::new(rel) == rel_path)) else {
        return false;
    };
    let Some(gone) = ctx.gone() else { return false };
    gone.roots.iter().any(|root| root.eq_ignore_ascii_case(id))
}

fn find_gone(ctx: &Ctx) -> Option<Gone> {
    // Fail closed without process list or Spotlight: otherwise "gone" can't be told from "installed elsewhere".
    let (true, Some(procs)) = (HAS_APPS, ctx.procs.as_deref()) else { return None };
    let installed = installed(&ctx.home, procs)?;
    let mine = Who::gone(installed.ids, installed.names);

    let mut gone: Vec<String> = Vec::new();
    for dir in EVIDENCE {
        let Ok(entries) = fs::read_dir(ctx.home.join("Library").join(dir)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let id = SUFFIXES.iter().find_map(|s| name.strip_suffix(s)).unwrap_or(&name);
            if is_bundle_id(id)
                && !LIBRARIES.iter().any(|l| id.get(..l.len()).is_some_and(|head| head.eq_ignore_ascii_case(l)))
                && !mine.owns(id)
                && !claims(&mine.ids, id)
            {
                gone.push(id.to_string());
            }
        }
    }
    gone.sort_by(|a, b| a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase())));
    gone.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    // Fold child/helper ids (com.foo.app.helper) into their parent (which always sorts earlier).
    let mut roots: Vec<String> = Vec::new();
    for id in gone {
        if !roots.iter().any(|parent| is_under(&id, parent)) {
            roots.push(id);
        }
    }
    Some(Gone { mine, roots })
}

struct Installed {
    ids: Vec<String>,
    names: Vec<String>,
}

// Returns None when Spotlight returns nothing (a working macOS install always indexes system apps).
fn installed(home: &Path, procs: &[String]) -> Option<Installed> {
    let out = Command::new("/usr/bin/mdfind")
        .args(["-attr", "kMDItemCFBundleIdentifier", "kMDItemContentType == \"com.apple.application-bundle\""])
        .output()
        .ok()?;
    // mdfind reports `(null)` for directories merely named `.app`.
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
                bundles.extend(children(&path).into_iter().filter(|p| is_bundle(p)));
            }
        }
    }
    bundles.extend(procs.iter().filter_map(|c| c.find(".app/").map(|end| PathBuf::from(&c[..end + 4]))));
    let seen: HashSet<&Path> = found.iter().map(|(p, _)| p.as_path()).collect();
    bundles.retain(|b| !seen.contains(b.as_path()));
    // /System apps only contain macOS-owned helpers.
    let nested: Vec<PathBuf> = found
        .iter()
        .map(|(p, _)| p)
        .chain(bundles.iter())
        .filter(|p| !p.starts_with("/System"))
        .flat_map(|app| NESTED.iter().flat_map(|dir| children(&app.join(dir))))
        .filter(|p| is_bundle(p))
        .collect();
    bundles.extend(nested);
    bundles.sort();
    bundles.dedup();
    found.par_extend(bundles.into_par_iter().map(|b| {
        let id = bundle_id(&b);
        (b, id)
    }));

    let mut ids = Vec::with_capacity(found.len());
    let mut names = Vec::with_capacity(found.len());
    for (p, id) in found {
        let Some(id) = id else { continue };
        ids.push(id.to_ascii_lowercase());
        if let Some(stem) = p.file_stem() {
            names.push(stem.to_string_lossy().into_owned());
        }
    }
    ids.sort_unstable();
    ids.dedup();
    // Claim KNOWN app folder names (e.g. VS Code's `Code`) while those apps are installed.
    names.extend(KNOWN.iter().filter(|(id, ..)| ids.iter().any(|i| i.eq_ignore_ascii_case(id))).map(|(_, name, _)| (*name).to_string()));
    names.sort_unstable();
    names.dedup();
    Some(Installed { ids, names })
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).map(|e| e.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn is_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|e| matches!(e.to_str(), Some("app" | "appex" | "xpc" | "systemextension")))
}

fn is_bundle_id(s: &str) -> bool {
    let mut parts = s.split('.');
    let Some(first) = parts.next() else { return false };
    if first.is_empty() || first.len() > 6 || !first.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut count = 1usize;
    for part in parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return false;
        }
        count += 1;
    }
    count >= 3
}

fn is_under(id: &str, parent: &str) -> bool {
    id.get(..parent.len()).is_some_and(|head| head.eq_ignore_ascii_case(parent)) && id.as_bytes().get(parent.len()) == Some(&b'.')
}

fn claims(installed: &[String], id: &str) -> bool {
    installed.iter().any(|i| is_under(i, id))
}

fn describe(id: &str, mine: &Who) -> (String, Vec<String>, Extra) {
    if let Some((_, name, extra)) = KNOWN.iter().find(|(k, ..)| k.eq_ignore_ascii_case(id)) {
        return ((*name).to_string(), vec![(*name).to_string()], extra);
    }
    // Skip TLD and vendor (parts[0..2]): vendor dirs like Application Support/Google are shared.
    let mut parts = id.split('.');
    parts.next();
    parts.next();
    let name = parts.rfind(|p| !GENERIC.iter().any(|g| g.eq_ignore_ascii_case(p))).filter(|n| n.len() >= 3 && !mine.owns(n));
    match name {
        Some(n) => (n.to_string(), vec![n.to_string()], &[]),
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
