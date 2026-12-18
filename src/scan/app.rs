use super::{Ctx, is_real_dir, login, runs_from, tools};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{self, APP_CACHES, APP_DATA, APP_LOGS, ELECTRON_CACHES, HAS_APPS, OWNED_APP_CACHES};
use crate::uninstall::bundle_id;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let running = Running::now(ctx.procs.as_deref());
    let mut items = Vec::new();

    for rel in APP_CACHES {
        // Skip OS-managed caches and caches owned by the package-manager scanner.
        items.par_extend(
            subdirs(&ctx.home.join(rel))
                .into_par_iter()
                .filter(|(name, _)| !platform::is_system_entry(name) && !OWNED_APP_CACHES.contains(&name.as_str()))
                .flat_map(|(name, path)| app_cache(ctx, &running, rel, name, path)),
        );
    }

    for rel in APP_LOGS {
        let logs = ctx.home.join(rel);
        if logs.is_dir() {
            let detail = home_rel(rel);
            let why = format!("Log files apps write in {detail}.");
            items.push(Item::new(Category::App, "Logs", logs, Action::Logs).with_detail(detail).with_explain(
                "App diagnostic logs",
                why,
                "Apps start fresh logs as needed; logs written in the last 10 minutes are emptied in place so running apps keep working.",
            ));
        }
    }

    for rel in APP_DATA {
        let data = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
        for (app, app_dir) in subdirs(&ctx.home.join(rel)) {
            if platform::is_system_entry(&app) {
                continue;
            }
            let mut open: Option<Option<String>> = None;
            for cache in ELECTRON_CACHES {
                let path = app_dir.join(cache);
                if is_real_dir(&path) {
                    // Active logs are emptied in place rather than removed as a whole.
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
                    item.blocked = open.get_or_insert_with(|| running.holds(&app)).clone();
                    items.push(item);
                }
            }
        }
    }

    items.extend(tools::scan(ctx));
    items
}

fn app_cache(ctx: &Ctx, running: &Running, rel: &str, name: String, path: PathBuf) -> Vec<Item> {
    // Linux-style tools may execute bundled runtimes from ~/.cache.
    let blocked = runs_from(ctx.procs.as_deref(), &path).or_else(|| running.holds(&name));
    let profile = login::look(&path);
    if !profile.signed_in {
        let (what, why, comes_back) = describe_cache(&name, rel);
        let mut item = Item::new(Category::App, name, path, Action::Remove).with_detail(home_rel(rel)).with_explain(what, why, comes_back);
        item.blocked = blocked;
        return vec![item];
    }
    // A browser using a profile passes it on its command line (--user-data-dir=…).
    let blocked = blocked.or_else(|| browser_uses(&path));
    profile
        .caches
        .into_iter()
        .map(|cache| {
            let inside = cache.strip_prefix(&path).unwrap_or(&cache).display();
            let label = format!("{name} · {inside}");
            let what = format!("Browser cache ({inside}) inside {name}'s profile");
            let mut item = Item::new(Category::App, label, cache, Action::Remove).with_detail("sign-in kept").with_explain(
                what,
                format!("Cached web pages, scripts and shaders kept inside {name}'s browser profile."),
                "Rebuilt as pages load. Cookies, saved logins and site storage next to it are kept untouched.",
            );
            item.blocked = blocked.clone();
            item
        })
        .collect()
}

fn describe_cache(name: &str, rel: &str) -> (String, String, &'static str) {
    if name.len() > 8
        && let Some((app, suffix)) = name.split_at_checked(name.len() - 8)
        && (suffix.eq_ignore_ascii_case("-updater") || suffix.eq_ignore_ascii_case("_updater"))
    {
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

fn browser_uses(profile: &Path) -> Option<String> {
    let Some(lines) = platform::command_lines() else { return Some("can't list running programs".into()) };
    let profile = profile.to_string_lossy();
    lines.iter().any(|l| l.contains(profile.as_ref())).then(|| "a browser uses it: quit it first".to_string())
}

struct Running {
    ids: Vec<(String, String)>,
    names: Vec<(String, String)>,
}

impl Running {
    fn now(procs: Option<&[String]>) -> Self {
        let procs = procs.unwrap_or_default();
        // Helpers run from inside their parent .app bundle.
        fn app_of(p: &str) -> Option<&str> {
            p.find(".app/").and_then(|end| p.get(..end + 4))
        }
        let mut apps: Vec<&str> = if HAS_APPS { procs.iter().filter_map(|p| app_of(p)).collect() } else { Vec::new() };
        apps.sort_unstable();
        apps.dedup();
        let ids = apps.par_iter().filter_map(|&app| Some((bundle_id(Path::new(app))?.to_ascii_lowercase(), stem(app)?))).collect();
        // Show the parent app name rather than its internal binary (e.g. VS Code runs as Code).
        let mut names: Vec<(String, String)> = procs
            .iter()
            .filter_map(|p| Some((stem(p)?, app_of(p).and_then(stem))))
            .map(|(program, app)| (program.to_ascii_lowercase(), app.unwrap_or(program)))
            .chain(apps.iter().filter_map(|&a| stem(a)).map(|app| (app.to_ascii_lowercase(), app)))
            .collect();
        names.sort_unstable();
        names.dedup();
        Self { ids, names }
    }

    fn holds(&self, folder: &str) -> Option<String> {
        let under = |id: &str| {
            folder.get(..id.len()).is_some_and(|head| head.eq_ignore_ascii_case(id))
                && folder.get(id.len()..).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        let (_, app) =
            self.ids.iter().find(|(id, _)| under(id)).or_else(|| self.names.iter().find(|(name, _)| name.eq_ignore_ascii_case(folder)))?;
        Some(format!("quit {app} first"))
    }
}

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
