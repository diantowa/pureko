//! Per-app caches: `~/Library/Caches/*`, `~/Library/Logs`, and the Chromium/Electron cache
//! folders that apps like VS Code, Cursor and Antigravity keep in Application Support.

use super::Ctx;
use super::cache::OWNED_LIBRARY_CACHES;
use crate::model::{Action, Category, Item};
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
    let lib = ctx.home.join("Library");
    let mut items = Vec::new();

    for (name, path) in subdirs(&lib.join("Caches")) {
        // Apple's own caches are managed by the OS; ours are handled by the cache scanner.
        if name.starts_with("com.apple.") || OWNED_LIBRARY_CACHES.contains(&name.as_str()) {
            continue;
        }
        items.push(Item::new(Category::App, name, path, Action::Remove).with_detail("~/Library/Caches"));
    }

    let logs = lib.join("Logs");
    if logs.is_dir() {
        items.push(Item::new(Category::App, "Logs", logs, Action::Empty).with_detail("~/Library/Logs"));
    }

    for (app, app_dir) in subdirs(&lib.join("Application Support")) {
        for cache in ELECTRON_CACHES {
            let path = app_dir.join(cache);
            if is_real_dir(&path) {
                items.push(Item::new(Category::App, format!("{app} · {cache}"), path, Action::Remove).with_detail("Application Support"));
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

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
