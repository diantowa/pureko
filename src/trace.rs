//! For agents (and anyone at a prompt): `trace` follows everything an app, or what is left of
//! one, keeps on this Mac; `trash` and `delete` then take the targets it printed.
//!
//! A target is a path, or `tcc:<bundle id>` for the privacy permissions macOS remembers for an
//! app (camera, screen recording, files...): those live in a database, not in a file you can delete.

use crate::diy::risk;
use crate::guard::Guard;
use crate::model::{Action, Category, Item, human, printable, tilde};
use crate::size::disk_usage;
use crate::ui::Fate;
use crate::uninstall::{bundle_id, owns_group_container};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One thing found: what it is, and what `trash`/`delete` should be given to remove it.
pub struct Trace {
    pub target: String,
    pub kind: &'static str,
    pub bytes: u64,
    /// Why pureko leaves it to you (needs your password, open right now).
    pub blocked: Option<String>,
    pub risk: Option<&'static str>,
}

/// Where apps keep things in ~/Library, one level down, named by bundle id or app name.
const USER: [(&str, &str); 12] = [
    ("Application Support", "app data"),
    ("Caches", "cache"),
    ("Containers", "sandbox data"),
    ("Application Scripts", "scripts"),
    ("HTTPStorages", "web data"),
    ("WebKit", "web data"),
    ("Cookies", "cookies"),
    ("Logs", "logs"),
    ("Preferences", "settings"),
    ("Preferences/ByHost", "settings"),
    ("Saved Application State", "window state"),
    ("LaunchAgents", "starts at login"),
];

/// The same for the whole Mac: these belong to root, so they need your password.
const SYSTEM: [(&str, &str); 7] = [
    ("/Library/Application Support", "app data"),
    ("/Library/Caches", "cache"),
    ("/Library/Preferences", "settings"),
    ("/Library/LaunchAgents", "starts at login"),
    ("/Library/LaunchDaemons", "runs in background"),
    ("/Library/PrivilegedHelperTools", "admin helper"),
    ("/Library/Logs", "logs"),
];

const APPLE: &str = "macOS's own apps keep their permissions";

fn apple(id: &str) -> bool {
    id.to_ascii_lowercase().starts_with("com.apple.")
}

const SUFFIXES: [&str; 3] = [".plist", ".savedState", ".binarycookies"];

/// Who is being looked for: bundle ids and names, from the installed app or, once it is gone,
/// from the names its leftovers carry.
pub struct Who {
    pub ids: Vec<String>,
    pub names: Vec<String>,
    apps: Vec<PathBuf>,
}

impl Who {
    /// An app that is gone, known only by the bundle ids and names its leftovers carry.
    pub fn gone(ids: Vec<String>, names: Vec<String>) -> Self {
        Self { ids, names, apps: Vec::new() }
    }

    /// `com.foo.app` owns `com.foo.app`, `com.foo.app.helper` and `com.foo.app.plist`, never
    /// `com.foo.apple`; a name owns only a folder named exactly like it.
    pub fn owns(&self, entry: &str) -> bool {
        let stem = SUFFIXES.iter().find_map(|s| entry.strip_suffix(s)).unwrap_or(entry).to_ascii_lowercase();
        self.ids.iter().any(|id| {
            let id = id.to_ascii_lowercase();
            stem == id || stem.strip_prefix(&id).is_some_and(|rest| rest.starts_with('.'))
        }) || self.names.iter().any(|n| stem == n.to_ascii_lowercase())
    }
}

fn apps(home: &Path) -> Vec<PathBuf> {
    [PathBuf::from("/Applications"), home.join("Applications")]
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flat_map(|e| e.flatten().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "app") && fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()))
        .collect()
}

/// Finding is lenient, removing is strict: "zoom" finds `zoom.us.app` (`us.zoom.xos`), "code"
/// finds Visual Studio Code. Nothing is removed by being found; each target is checked again.
fn names_it(name: &str, id: &str, query: &str) -> bool {
    let q = query.to_ascii_lowercase();
    let parts = |s: &str| s.split(['.', ' ', '-', '_']).map(str::to_ascii_lowercase).collect::<Vec<_>>();
    name.eq_ignore_ascii_case(&q) || id.eq_ignore_ascii_case(&q) || parts(name).contains(&q) || parts(id).contains(&q)
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `query`: an app name ("Zoom"), a bundle id (`us.zoom.xos`) or a path to an `.app`.
pub fn resolve(query: &str, home: &Path) -> Result<Who> {
    let query = query.trim();
    ensure!(query.chars().count() >= 3, "give at least 3 letters: a shorter name matches too much");
    let as_path = expand(query, home);
    let found: Vec<(PathBuf, String)> = if as_path.extension().is_some_and(|e| e == "app") && as_path.is_dir() {
        bundle_id(&as_path).map(|id| (as_path, id)).into_iter().collect()
    } else {
        apps(home).into_par_iter().filter_map(|p| bundle_id(&p).map(|id| (p, id))).filter(|(p, id)| names_it(&stem(p), id, query)).collect()
    };
    let mut who = Who {
        ids: found.iter().map(|(_, id)| id.clone()).collect(),
        names: found.iter().map(|(p, _)| stem(p)).collect(),
        apps: found.into_iter().map(|(p, _)| p).collect(),
    };
    if who.apps.is_empty() {
        who.names.push(query.to_string());
        if query.contains('.') && !query.contains(['/', ' ']) {
            who.ids.push(query.to_string());
        }
    }
    // Leftovers often carry ids the app's own Info.plist doesn't (`us.zoom.ZoomDaemon` next to
    // `us.zoom.xos`): a reverse-DNS name with the app's name as one of its parts counts too.
    let words: Vec<String> = who.names.iter().map(|n| n.replace(' ', "").to_ascii_lowercase()).collect();
    let lib = home.join("Library");
    for dir in ["Preferences", "Containers", "Application Support", "Caches", "Saved Application State", "HTTPStorages"] {
        let Ok(entries) = fs::read_dir(lib.join(dir)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = SUFFIXES.iter().find_map(|s| name.strip_suffix(s)).unwrap_or(&name).to_string();
            let parts: Vec<String> = id.split('.').map(str::to_ascii_lowercase).collect();
            if parts.len() >= 3 && !id.starts_with("com.apple.") && parts.iter().any(|p| words.contains(p)) && !who.owns(&id) {
                who.ids.push(id);
            }
        }
    }
    who.ids.sort();
    who.ids.dedup();
    Ok(who)
}

/// Apps running right now, as `Who`s: their files are in use and must wait until they quit.
fn running(procs: Option<&[String]>) -> Vec<Who> {
    let mut apps: Vec<PathBuf> =
        procs.unwrap_or_default().iter().filter_map(|c| c.find(".app/").map(|end| PathBuf::from(&c[..end + 4]))).collect();
    apps.sort();
    apps.dedup();
    apps.into_par_iter()
        .filter_map(|app| {
            let id = bundle_id(&app)?;
            (!id.starts_with("com.apple.")).then(|| Who { ids: vec![id], names: vec![stem(&app)], apps: vec![app] })
        })
        .collect()
}

/// The running app this Library path belongs to (its own folder, or its folder inside a vendor's).
fn in_use<'a>(path: &Path, home: &Path, open: &'a [Who]) -> Option<&'a Who> {
    if !path.starts_with(home.join("Library")) {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    let vendor = path.parent().and_then(Path::file_name).map(|v| format!("{} {name}", v.to_string_lossy()));
    open.iter().find(|w| w.owns(&name) || vendor.as_deref().is_some_and(|v| w.owns(v)))
}

/// Why `path` cannot be touched right now because its owning app is open (used by `aside::restore`).
#[cfg(unix)]
pub fn path_in_use(path: &Path, home: &Path, procs: Option<&[String]>) -> Option<String> {
    let open = running(procs);
    let app = in_use(path, home, &open)?;
    Some(format!("{} is open right now: quit it first", app.names.join(", ")))
}

pub fn all(who: &Who, home: &Path, procs: Option<&[String]>) -> Vec<Trace> {
    let mut traces: Vec<Trace> = who
        .apps
        .iter()
        .map(|app| {
            let inside = format!("{}/", app.display());
            let open = procs.is_some_and(|p| p.iter().any(|c| c.starts_with(&inside)));
            let mut t = entry(app, "app", home);
            t.blocked = open.then(|| "open right now: quit it first".to_string());
            t
        })
        .collect();
    let open = running(procs);
    traces.extend(
        library(who, home)
            .par_iter()
            .map(|(p, kind)| {
                let mut t = entry(p, kind, home);
                if let Some(app) = in_use(p, home, &open) {
                    t.blocked = Some(format!("{} is open right now: quit it first", app.names.join(", ")));
                }
                t
            })
            .collect::<Vec<_>>(),
    );

    for (dir, kind) in SYSTEM {
        for path in owned_in(Path::new(dir), who) {
            let mut t = entry(&path, kind, home);
            t.blocked = Some("belongs to the system: move it to the Trash in Finder, it asks for your password".to_string());
            traces.push(t);
        }
    }
    traces.extend(receipts(who));
    traces.extend(who.ids.iter().map(|id| Trace {
        target: format!("tcc:{id}"),
        kind: "permissions",
        bytes: 0,
        blocked: apple(id).then(|| APPLE.to_string()),
        risk: None,
    }));
    traces
}

/// What `who` keeps in ~/Library, each with what kind of thing it is.
pub fn library(who: &Who, home: &Path) -> Vec<(PathBuf, &'static str)> {
    let lib = home.join("Library");
    let mut places: Vec<(PathBuf, &'static str)> = Vec::new();
    for (dir, kind) in USER {
        places.extend(owned_in(&lib.join(dir), who).into_iter().map(|p| (p, kind)));
    }
    for (dir, kind) in [("Application Support", "app data"), ("Caches", "cache"), ("Logs", "logs")] {
        places.extend(vendored(&lib.join(dir), who).into_iter().map(|p| (p, kind)));
    }
    if let Ok(entries) = fs::read_dir(lib.join("Group Containers")) {
        let shared = entries.flatten().filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            who.ids.iter().any(|id| owns_group_container(&name, id))
        });
        places.extend(shared.map(|e| (e.path(), "shared data")));
    }
    // Crash reports are named after the app: `Zoom-2026-12-01-101010.ips`.
    if let Ok(entries) = fs::read_dir(lib.join("Logs/DiagnosticReports")) {
        let reports = entries.flatten().filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            who.names.iter().any(|n| name.starts_with(&format!("{}-", n.to_ascii_lowercase())))
        });
        places.extend(reports.map(|e| (e.path(), "crash report")));
    }
    places
}

/// One level deeper, in a vendor's folder: `Application Support/Google/Chrome` belongs to
/// Google Chrome. Only the app's own folder is taken, never the vendor's: other apps share it.
fn vendored(dir: &Path, who: &Who) -> Vec<PathBuf> {
    let Ok(vendors) = fs::read_dir(dir) else { return Vec::new() };
    vendors
        .flatten()
        .filter(|v| !who.owns(&v.file_name().to_string_lossy()) && v.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|v| fs::read_dir(v.path()).ok().map(|apps| (v.file_name().to_string_lossy().into_owned(), apps)))
        .flat_map(|(vendor, apps)| {
            apps.flatten()
                .filter(|a| {
                    let name = a.file_name().to_string_lossy().into_owned();
                    who.owns(&format!("{vendor} {name}")) || who.owns(&name)
                })
                .map(|a| a.path())
                .collect::<Vec<_>>()
        })
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()))
        .collect()
}

fn owned_in(dir: &Path, who: &Who) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| who.owns(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()))
        .collect()
}

/// The warning for something that belongs to an app. Sign-in data (cookies, saved logins,
/// IndexedDB) is always warned about, even inside `~/.cache`. In ~/Library, app data folders
/// are warned about too; caches, logs and settings come back or don't matter once it is gone.
fn danger(path: &Path, meta: &fs::Metadata, home: &Path) -> Option<&'static str> {
    if crate::scan::login::is_or_has_sign_in(path) {
        return Some("holds sign-in data (cookies, saved logins or site storage): you will be signed out");
    }
    if let Some(prov) = crate::scan::agents::provenance(home, path) {
        return Some(match prov {
            crate::scan::agents::SkillProvenance::Unmanaged => "no record of where this came from; once removed, it's gone",
            crate::scan::agents::SkillProvenance::Managed => "an installed AI-agent skill (reinstallable with `npx skills add`)",
        });
    }
    match path.strip_prefix(home.join("Library")) {
        Ok(rel) => rel
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .filter(|first| matches!(*first, "Application Support" | "Containers" | "Group Containers"))
            .map(|_| "what you made or saved in the app (chats, projects, accounts) lives here"),
        Err(_) => risk(path, meta, home),
    }
}

/// Whether `path` holds sign-in data that belongs to an app or tool still present on this machine
/// (set aside for a few days instead of deleted outright). Leftovers of uninstalled apps in
/// `~/Library` are deleted directly once the user agrees with `--risky`.
fn should_set_aside(path: &Path, home: &Path) -> bool {
    #[cfg(windows)]
    {
        let _ = (path, home);
        false
    }
    #[cfg(unix)]
    {
        if matches!(crate::scan::agents::provenance(home, path), Some(crate::scan::agents::SkillProvenance::Unmanaged)) {
            return true;
        }
        if !crate::scan::login::is_or_has_sign_in(path) {
            return false;
        }
        // On macOS, a folder inside ~/Library whose app is no longer installed is a leftover:
        // deleting it directly matches user intent (no need to hold it for 3 days).
        if crate::platform::HAS_APPS && path.starts_with(home.join("Library")) {
            let installed: Vec<Who> = apps(home)
                .into_par_iter()
                .filter_map(|p| Some(Who { ids: vec![bundle_id(&p)?], names: vec![stem(&p)], apps: vec![p] }))
                .collect();
            return in_use(path, home, &installed).is_some();
        }
        true
    }
}

fn entry(path: &Path, kind: &'static str, home: &Path) -> Trace {
    let risk = fs::symlink_metadata(path).ok().and_then(|m| danger(path, &m, home));
    Trace { target: path.display().to_string(), kind, bytes: disk_usage(path), blocked: None, risk }
}

/// What the installer recorded (`pkgutil --pkgs`): harmless to keep, root's to forget.
fn receipts(who: &Who) -> Vec<Trace> {
    let Ok(out) = Command::new("/usr/sbin/pkgutil").arg("--pkgs").output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|pkg| who.owns(pkg))
        .map(|pkg| Trace {
            target: format!("receipt:{pkg}"),
            kind: "install receipt",
            bytes: 0,
            blocked: Some(format!("needs your password: sudo pkgutil --forget {pkg}")),
            risk: None,
        })
        .collect()
}

pub fn print(query: &str, who: &Who, traces: &[Trace], home: &Path) {
    if traces.iter().all(|t| t.kind == "permissions") && who.apps.is_empty() {
        println!("Nothing of {query} found on this Mac.");
        return;
    }
    let total: u64 = traces.iter().filter(|t| t.blocked.is_none()).map(|t| t.bytes).sum();
    let ids = if who.ids.is_empty() { String::new() } else { format!("  ({})", who.ids.join(", ")) };
    println!("{query}{ids}  ·  {} found  ·  {} pureko can remove\n", traces.len(), human(total));
    let shown = |t: &Trace| if t.target.starts_with('/') { tilde(Path::new(&t.target), home) } else { printable(&t.target) };
    for t in traces.iter().filter(|t| t.blocked.is_none()) {
        let size = if t.target.starts_with('/') { human(t.bytes) } else { "–".to_string() };
        let warn = t.risk.map(|r| format!("  ⚠ {r}")).unwrap_or_default();
        println!("  {size:>10}  {:<16} {}{warn}", t.kind, shown(t));
    }
    let left: Vec<&Trace> = traces.iter().filter(|t| t.blocked.is_some()).collect();
    if !left.is_empty() {
        println!("\nLeft to you:");
        for t in left {
            let size = if t.target.starts_with('/') { human(t.bytes) } else { "–".to_string() };
            println!("  {size:>10}  {:<16} {}\n              {}", t.kind, shown(t), t.blocked.as_deref().unwrap_or(""));
        }
    }
    println!("\nRemove with `pureko trash <target>...` (undoable) or `pureko delete <target>...` (no undo).");
}

pub fn print_json(query: &str, who: &Who, traces: &[Trace]) {
    let list = |v: &[String]| v.iter().map(|s| crate::json::string(s)).collect::<Vec<_>>().join(",");
    let rows: Vec<String> = traces
        .iter()
        .map(|t| {
            format!(
                "{{\"target\":{},\"kind\":{},\"bytes\":{},\"removable\":{},\"blocked\":{},\"risk\":{}}}",
                crate::json::string(&t.target),
                crate::json::string(t.kind),
                t.bytes,
                t.blocked.is_none(),
                crate::json::opt_string(t.blocked.as_deref()),
                crate::json::opt_string(t.risk)
            )
        })
        .collect();
    println!(
        "{{\"query\":{},\"bundle_ids\":[{}],\"apps\":[{}],\"found\":[{}]}}",
        crate::json::string(query),
        list(&who.ids),
        list(&who.apps.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()),
        rows.join(",")
    );
}

/// `~/x` → `/Users/you/x`; the shell doesn't expand it inside quotes, agents quote paths.
pub fn expand(target: &str, home: &Path) -> PathBuf {
    match target.strip_prefix("~/").or_else(|| target.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None if target == "~" => home.to_path_buf(),
        None => PathBuf::from(target),
    }
}

/// Turns targets into items. All or nothing: any refusal and nothing is returned, so an agent
/// never half-removes an app; it fixes the list and tries again.
pub fn plan(
    targets: &[String],
    fate: Fate,
    risky: bool,
    guard: &Guard,
    home: &Path,
    procs: Option<&[String]>,
) -> Result<Vec<Item>, Vec<String>> {
    let action = match fate {
        Fate::Trash => Action::Trash,
        Fate::Delete => Action::RemovePicked,
    };
    let mut items = Vec::new();
    let mut refused = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut forget: Vec<(&str, &str)> = Vec::new();
    let open = running(procs);
    for target in targets {
        if target.chars().any(char::is_control) {
            refused.push(format!("{}: has control characters, no real target does", printable(target)));
            continue;
        }
        if let Some(id) = target.strip_prefix("tcc:") {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
                refused.push(format!("{target}: not a bundle id"));
            } else if matches!(fate, Fate::Trash) {
                refused.push(format!("{target}: permissions can't go to the Trash; give it to `pureko delete`"));
            } else if apple(id) {
                refused.push(format!("{target}: {APPLE}"));
            } else {
                forget.push((target, id));
            }
            continue;
        }
        if let Some(pkg) = target.strip_prefix("receipt:") {
            refused.push(format!("{target}: needs your password, run it yourself: sudo pkgutil --forget {pkg}"));
            continue;
        }
        let path = expand(target, home);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => {
                refused.push(format!("{target}: not found"));
                continue;
            }
        };
        if let Err(e) = guard.check_pick(&path) {
            refused.push(format!("{target}: pureko won't touch this: {e:#}"));
            continue;
        }
        let inside = format!("{}/", path.display());
        if path.extension().is_some_and(|e| e == "app") && procs.is_some_and(|p| p.iter().any(|c| c.starts_with(&inside))) {
            refused.push(format!("{target}: open right now, quit it first"));
            continue;
        }
        if let Some(app) = in_use(&path, home, &open) {
            refused.push(format!("{target}: {} is open right now, quit it first", app.names.join(", ")));
            continue;
        }
        if let (Fate::Delete, false, Some(why)) = (fate, risky, danger(&path, &meta, home)) {
            refused.push(format!("{target}: ⚠ {why}. Use trash, or add --risky once the user agreed to lose it"));
            continue;
        }
        paths.push(path);
    }
    // Permissions are leftovers too, never a switch: they go only once their app is gone, or
    // with it in this same command. Taking them from an installed app would quietly disarm it
    // (a backup tool without Full Disk Access keeps running and backs up nothing).
    if !forget.is_empty() {
        let leaving: Vec<String> =
            paths.par_iter().filter(|p| p.extension().is_some_and(|e| e == "app")).filter_map(|p| bundle_id(p)).collect();
        let installed: Vec<String> = apps(home).into_par_iter().filter_map(|p| bundle_id(&p)).collect();
        for (target, id) in forget {
            let has = |list: &[String]| list.iter().any(|i| i.eq_ignore_ascii_case(id));
            if has(&installed) && !has(&leaving) {
                refused.push(format!("{target}: {id} is still installed; its permissions go together with the app"));
            } else {
                items.push(Item::new(
                    Category::Picked,
                    format!("permissions of {id}"),
                    PathBuf::from(target),
                    Action::Forget(id.to_string()),
                ));
            }
        }
    }
    if !refused.is_empty() {
        return Err(refused);
    }
    // Something inside a folder that also goes is already covered.
    paths.sort();
    paths.dedup();
    let mut kept: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !kept.iter().any(|k| p.starts_with(k)) {
            kept.push(p);
        }
    }
    items.extend(kept.into_iter().map(|path| {
        let item_action = match fate {
            Fate::Delete if should_set_aside(&path, home) => Action::SetAside,
            _ => action.clone(),
        };
        let mut item = Item::new(Category::Picked, tilde(&path, home), path, item_action);
        item.bytes = disk_usage(&item.path);
        item
    }));
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::{Who, names_it, plan};
    use crate::guard::Guard;
    use crate::model::Action;
    use crate::testing::TempHome;
    use crate::ui::Fate;
    use std::path::PathBuf;

    fn who(ids: &[&str], names: &[&str]) -> Who {
        Who { ids: ids.iter().map(ToString::to_string).collect(), names: names.iter().map(ToString::to_string).collect(), apps: Vec::new() }
    }

    #[test]
    fn an_id_owns_only_its_own_names() {
        let w = who(&["com.foo.app"], &["Foo"]);
        assert!(w.owns("com.foo.app"));
        assert!(w.owns("com.foo.app.helper"));
        assert!(w.owns("com.foo.app.plist"));
        assert!(w.owns("COM.FOO.APP.savedState"));
        assert!(w.owns("foo"));
        assert!(!w.owns("com.foo.apple"));
        assert!(!w.owns("com.foo"));
        assert!(!w.owns("Foobar"));
    }

    #[test]
    fn finding_is_lenient() {
        assert!(names_it("zoom.us", "us.zoom.xos", "zoom"));
        assert!(names_it("Visual Studio Code", "com.microsoft.VSCode", "code"));
        assert!(!names_it("Zoomify", "com.example.zoomify", "zoom"));
    }

    #[test]
    fn json_escapes_what_a_terminal_would_run() {
        assert_eq!(crate::json::string("a\"b\\c\nd\u{1b}[2J"), "\"a\\\"b\\\\c\\nd\\u001b[2J\"");
    }

    fn targets(list: &[String]) -> Vec<String> {
        list.to_vec()
    }

    #[test]
    fn plan_is_all_or_nothing() {
        let home = TempHome::new("plan-all");
        let guard = Guard::new(home.path(), None);
        let cache = home.file("Library/Caches/com.example.gone/data", 10);
        let list = targets(&[cache.display().to_string(), "~/.ssh/id_ed25519".into(), "receipt:com.example.gone".into()]);
        let refused = plan(&list, Fate::Trash, false, &guard, home.path(), None).err().unwrap();
        assert_eq!(refused.len(), 2);
        assert!(refused[0].contains("not found") || refused[0].contains("keys"));
        assert!(refused[1].contains("sudo pkgutil --forget"));
    }

    #[test]
    fn plan_refuses_tricks() {
        let home = TempHome::new("plan-tricks");
        let guard = Guard::new(home.path(), None);
        let refuse = |t: &str, fate| plan(&[t.to_string()], fate, false, &guard, home.path(), None).err().unwrap().join("\n");
        assert!(refuse("~/x\u{1b}[2Jy", Fate::Trash).contains("control characters"));
        assert!(refuse("tcc:com.apple.Safari", Fate::Delete).contains("macOS's own"));
        assert!(refuse("tcc:com.example.gone", Fate::Trash).contains("can't go to the Trash"));
        assert!(refuse("tcc:bad id;rm", Fate::Delete).contains("not a bundle id"));
    }

    #[test]
    fn risky_deletes_need_consent_and_nested_targets_collapse() {
        let home = TempHome::new("plan-risky");
        let guard = Guard::new(home.path(), None);
        let data = home.file("Library/Application Support/com.example.gone/db.sqlite", 10);
        let folder = data.parent().unwrap().display().to_string();
        let both = targets(&[folder.clone(), data.display().to_string()]);
        let refused = plan(&both, Fate::Delete, false, &guard, home.path(), None).err().unwrap();
        assert!(refused.iter().all(|r| r.contains("--risky")));
        let items = plan(&both, Fate::Delete, true, &guard, home.path(), None).ok().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, PathBuf::from(&folder));
        assert!(matches!(items[0].action, Action::RemovePicked));
        let trashed = plan(&both, Fate::Trash, false, &guard, home.path(), None).ok().unwrap();
        assert!(matches!(trashed[0].action, Action::Trash));
    }

    #[test]
    fn permissions_of_a_gone_app_can_go() {
        let home = TempHome::new("plan-tcc");
        let guard = Guard::new(home.path(), None);
        let items = plan(&["tcc:com.example.long-gone".to_string()], Fate::Delete, false, &guard, home.path(), None).ok().unwrap();
        assert!(matches!(&items[0].action, Action::Forget(id) if id == "com.example.long-gone"));
    }

    #[test]
    #[cfg(unix)]
    fn sign_in_target_needs_risky_and_is_set_aside() {
        let home = TempHome::new("plan-sign-in");
        let guard = Guard::new(home.path(), None);
        let cookies = home.file(".cache/agent-browser/Default/Cookies", 32);
        let profile = cookies.parent().unwrap().parent().unwrap().display().to_string();
        let refused = plan(std::slice::from_ref(&profile), Fate::Delete, false, &guard, home.path(), None).err().unwrap();
        assert!(refused[0].contains("sign-in data") && refused[0].contains("--risky"));
        let items = plan(&[profile], Fate::Delete, true, &guard, home.path(), None).ok().unwrap();
        assert!(matches!(items[0].action, Action::SetAside));
    }
}
