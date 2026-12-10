//! Per-app caches: one folder per app (`~/Library/Caches/*` on a Mac), the apps' logs, and the
//! Chromium/Electron cache folders that apps like VS Code, Cursor and Antigravity keep with
//! their data. Where each lives comes from `platform`.

use super::{Ctx, is_real_dir};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{APP_CACHES, APP_DATA, APP_LOGS, OWNED_APP_CACHES, SYSTEM_PREFIX};
use std::fs;
use std::path::Path;

/// Folder names Electron/Chromium use for disposable data.
const ELECTRON_CACHES: &[&str] = &[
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

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();

    for rel in APP_CACHES {
        for (name, path) in subdirs(&ctx.home.join(rel)) {
            // The system's own caches are managed by the OS; ours are handled by the cache scanner.
            if name.starts_with(SYSTEM_PREFIX) || OWNED_APP_CACHES.contains(&name.as_str()) {
                continue;
            }
            items.push(Item::new(Category::App, name, path, Action::Remove).with_detail(home_rel(rel)));
        }
    }

    for rel in APP_LOGS {
        let logs = ctx.home.join(rel);
        if logs.is_dir() {
            items.push(Item::new(Category::App, "Logs", logs, Action::Empty).with_detail(home_rel(rel)));
        }
    }

    for rel in APP_DATA {
        let data = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
        for (app, app_dir) in subdirs(&ctx.home.join(rel)) {
            for cache in ELECTRON_CACHES {
                let path = app_dir.join(cache);
                if is_real_dir(&path) {
                    items.push(Item::new(Category::App, format!("{app} · {cache}"), path, Action::Remove).with_detail(data));
                }
            }
        }
    }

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
