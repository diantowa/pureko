//! Per-app caches: one folder per app (`~/Library/Caches/*` on a Mac), the apps' logs, and the
//! Chromium/Electron cache folders that apps like VS Code, Cursor and Antigravity keep with
//! their data. Where each lives comes from `platform`. Plus what developer tools leave behind
//! (`tools`).
//!
//! An open app's caches wait until it quits: it is writing them. A cache folder that turns out
//! to hold a browser profile loses only its caches; the sign-in in it stays (`login`).

use super::{Ctx, is_real_dir, login, runs_from, tools};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{self, APP_CACHES, APP_DATA, APP_LOGS, ELECTRON_CACHES, HAS_APPS, OWNED_APP_CACHES, SYSTEM_PREFIXES};
use crate::uninstall::bundle_id;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let running = Running::now(ctx.procs.as_deref());
    let mut items = Vec::new();

    for rel in APP_CACHES {
        // The system's own caches are managed by the OS; ours are handled by the cache scanner.
        let found: Vec<Vec<Item>> = subdirs(&ctx.home.join(rel))
            .into_par_iter()
            .filter(|(name, _)| !SYSTEM_PREFIXES.iter().any(|p| name.starts_with(p)) && !OWNED_APP_CACHES.contains(&name.as_str()))
            .map(|(name, path)| app_cache(ctx, &running, rel, name, path))
            .collect();
        items.extend(found.into_iter().flatten());
    }

    for rel in APP_LOGS {
        let logs = ctx.home.join(rel);
        if logs.is_dir() {
            items.push(Item::new(Category::App, "Logs", logs, Action::Logs).with_detail(home_rel(rel)).with_explain(
                "App diagnostic logs",
                format!("Log files apps write in {}.", home_rel(rel)),
                "Apps start fresh logs as needed; logs written in the last 10 minutes are emptied in place so running apps keep working.",
            ));
        }
    }

    for rel in APP_DATA {
        let data = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
        for (app, app_dir) in subdirs(&ctx.home.join(rel)) {
            let open = running.holds(&app);
            for cache in ELECTRON_CACHES {
                let path = app_dir.join(cache);
                if is_real_dir(&path) {
                    // A running app writes its current log: emptied, never removed as a whole.
                    let action = if *cache == "logs" { Action::Logs } else { Action::Remove };
                    let (what, why, comes_back) = if *cache == "logs" {
                        (
                            format!("Log files written by {app}"),
                            format!("Diagnostic logs kept inside {app}'s data folder."),
                            "The app starts fresh logs as needed; recent logs are emptied in place.",
                        )
                    } else {
                        (
                            format!("{cache} cache for {app}"),
                            format!("Disposable Chromium/Electron cache kept inside {app}'s data folder."),
                            "Rebuilt automatically the next time the app runs. Your app data and sign-ins are untouched.",
                        )
                    };
                    let mut item = Item::new(Category::App, format!("{app} · {cache}"), path, action)
                        .with_detail(data)
                        .with_explain(what, why, comes_back);
                    item.blocked = open.clone();
                    items.push(item);
                }
            }
        }
    }

    items.extend(tools::scan(ctx));
    items
}

/// One app's cache folder: removed as a whole, or, when a browser profile hides in it, only the
/// caches inside that profile.
fn app_cache(ctx: &Ctx, running: &Running, rel: &str, name: String, path: PathBuf) -> Vec<Item> {
    // Tools that follow the Linux convention run from ~/.cache too (a bundled runtime).
    let blocked = runs_from(ctx.procs.as_deref(), &path).or_else(|| running.holds(&name));
    let profile = login::look(&path);
    if !profile.signed_in {
        let (what, why, comes_back) = describe_cache(&name, rel);
        let mut item = Item::new(Category::App, name, path, Action::Remove).with_detail(home_rel(rel)).with_explain(what, why, comes_back);
        item.blocked = blocked;
        return vec![item];
    }
    // The browser using a profile names it on its command line (`--user-data-dir=…`).
    let blocked = blocked.or_else(|| browser_uses(&path));
    profile
        .caches
        .into_iter()
        .map(|cache| {
            let inside = cache.strip_prefix(&path).unwrap_or(&cache).display().to_string();
            let mut item =
                Item::new(Category::App, format!("{name} · {inside}"), cache, Action::Remove).with_detail("sign-in kept").with_explain(
                    format!("Browser cache ({inside}) inside {name}'s profile"),
                    format!("Cached web pages, scripts and shaders kept inside {name}'s browser profile."),
                    "Rebuilt as pages load. Cookies, saved logins and site storage next to it are kept untouched.",
                );
            item.blocked = blocked.clone();
            item
        })
        .collect()
}

fn describe_cache(name: &str, rel: &str) -> (String, String, &'static str) {
    let lower = name.to_ascii_lowercase();
    if let Some(prefix) = lower.strip_suffix("-updater").or_else(|| lower.strip_suffix("_updater")).filter(|s| !s.is_empty()) {
        let app = name.get(..prefix.len()).unwrap_or(name);
        return (
            format!("Downloaded update files for {app}"),
            format!("Staged by {app}'s auto-updater in {} while checking for or installing updates.", home_rel(rel)),
            "Downloaded again automatically the next time the app checks for updates.",
        );
    }
    (
        format!("Cache folder for {name}"),
        format!("Temporary data {name} keeps in {} to start and load faster.", home_rel(rel)),
        "Rebuilt automatically the next time the app runs.",
    )
}

/// Why a browser profile must wait: a running browser was started with it.
fn browser_uses(profile: &Path) -> Option<String> {
    let Some(lines) = platform::command_lines() else { return Some("can't list running programs".into()) };
    let profile = profile.to_string_lossy();
    lines.iter().any(|l| l.contains(profile.as_ref())).then(|| "a browser uses it: quit it first".to_string())
}

/// What runs right now, to tell whose cache is in use: bundle ids (macOS) and program names, each
/// with the name to show.
struct Running {
    ids: Vec<(String, String)>,
    names: Vec<(String, String)>,
}

impl Running {
    fn now(procs: Option<&[String]>) -> Self {
        let procs = procs.unwrap_or_default();
        // An app's helpers run from inside it: `/Applications/Helium.app/Contents/…/Helium Helper`.
        let app_of = |p: &str| p.find(".app/").and_then(|end| p.get(..end + 4)).map(str::to_string);
        let mut apps: Vec<String> = if HAS_APPS { procs.iter().filter_map(|p| app_of(p)).collect() } else { Vec::new() };
        apps.sort();
        apps.dedup();
        let ids = apps.par_iter().filter_map(|app| Some((bundle_id(Path::new(app))?.to_ascii_lowercase(), stem(app)?))).collect();
        // A program inside an app is shown by the app's name: VS Code runs as `Code`.
        let mut names: Vec<(String, String)> = procs
            .iter()
            .filter_map(|p| Some((stem(p)?, app_of(p).and_then(|a| stem(&a)))))
            .map(|(program, app)| (program.to_ascii_lowercase(), app.unwrap_or(program)))
            .chain(apps.iter().filter_map(|a| stem(a)).map(|app| (app.to_ascii_lowercase(), app)))
            .collect();
        names.sort();
        names.dedup();
        Self { ids, names }
    }

    /// Why the cache folder named `folder` must wait: the app it belongs to is open. By bundle id
    /// (`net.imput.helium`, its helpers' `net.imput.helium.helper`) or by name (`Cursor`).
    fn holds(&self, folder: &str) -> Option<String> {
        let folder = folder.to_ascii_lowercase();
        let under = |id: &str| folder.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
        let (_, app) = self.ids.iter().find(|(id, _)| under(id)).or_else(|| self.names.iter().find(|(name, _)| *name == folder))?;
        Some(format!("quit {app} first"))
    }
}

/// `/Applications/Helium.app` → `Helium`, `/usr/bin/python3` → `python3`, `Code.exe` → `Code`.
fn stem(path: &str) -> Option<String> {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty())
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_app_holds_its_caches() {
        let running = Running {
            ids: vec![("net.imput.helium".into(), "Helium".into())],
            names: vec![("cursor".into(), "Cursor".into()), ("code".into(), "Visual Studio Code".into())],
        };
        assert_eq!(running.holds("net.imput.helium").as_deref(), Some("quit Helium first"));
        assert_eq!(running.holds("net.imput.helium.helper").as_deref(), Some("quit Helium first"));
        assert_eq!(running.holds("Code").as_deref(), Some("quit Visual Studio Code first"));
        assert!(running.holds("net.imput.heliumx").is_none());
        assert!(running.holds("com.spotify.client").is_none());
    }

    #[test]
    fn a_program_is_known_by_its_app() {
        let procs = vec!["/Applications/Cursor.app/Contents/MacOS/Cursor".to_string(), "/usr/bin/spotify".to_string()];
        let running = Running::now(Some(&procs));
        assert_eq!(running.holds("spotify").as_deref(), Some("quit spotify first"));
        assert_eq!(running.holds("Cursor").as_deref(), Some("quit Cursor first"));
    }
}
