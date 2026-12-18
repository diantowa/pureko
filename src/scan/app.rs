//! Per-app caches: one folder per app (`~/Library/Caches/*` on a Mac), the apps' logs, and the
//! Chromium/Electron cache folders that apps like VS Code, Cursor and Antigravity keep with
//! their data. Where each lives comes from `platform`. Plus what developer tools leave behind
//! (`tools`).

use super::{Ctx, is_real_dir, runs_from, tools};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{APP_CACHES, APP_DATA, APP_LOGS, ELECTRON_CACHES, OWNED_APP_CACHES, SYSTEM_PREFIXES};
use std::fs;
use std::path::Path;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();

    for rel in APP_CACHES {
        for (name, path) in subdirs(&ctx.home.join(rel)) {
            // The system's own caches are managed by the OS; ours are handled by the cache scanner.
            if SYSTEM_PREFIXES.iter().any(|p| name.starts_with(p)) || OWNED_APP_CACHES.contains(&name.as_str()) {
                continue;
            }
            // Tools that follow the Linux convention run from ~/.cache too (a bundled runtime).
            let blocked = runs_from(ctx.procs.as_deref(), &path);
            let mut item = Item::new(Category::App, name, path, Action::Remove).with_detail(home_rel(rel));
            item.blocked = blocked;
            items.push(item);
        }
    }

    for rel in APP_LOGS {
        let logs = ctx.home.join(rel);
        if logs.is_dir() {
            items.push(Item::new(Category::App, "Logs", logs, Action::Logs).with_detail(home_rel(rel)));
        }
    }

    for rel in APP_DATA {
        let data = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
        for (app, app_dir) in subdirs(&ctx.home.join(rel)) {
            for cache in ELECTRON_CACHES {
                let path = app_dir.join(cache);
                if is_real_dir(&path) {
                    // A running app writes its current log: emptied, never removed as a whole.
                    let action = if *cache == "logs" { Action::Logs } else { Action::Remove };
                    items.push(Item::new(Category::App, format!("{app} · {cache}"), path, action).with_detail(data));
                }
            }
        }
    }

    items.extend(tools::scan(ctx));
    items
}

fn subdirs(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect()
}
