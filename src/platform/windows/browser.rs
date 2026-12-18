//! Chrome-style browsers keep their caches inside their profile, in AppData\Local, and Firefox
//! next to its profile; each one is rebuilt as you browse. Bookmarks, passwords and history sit next to them and stay.

use crate::model::{Action, Category, Item};
use crate::scan::{Ctx, children, is_real_dir};
use std::path::Path;

/// (name, its program, its User Data folder relative to home)
const BROWSERS: &[(&str, &str, &str)] = &[
    ("Chrome", "chrome.exe", r"AppData\Local\Google\Chrome\User Data"),
    ("Chrome Beta", "chrome.exe", r"AppData\Local\Google\Chrome Beta\User Data"),
    ("Chrome Canary", "chrome.exe", r"AppData\Local\Google\Chrome SxS\User Data"),
    ("Chromium", "chrome.exe", r"AppData\Local\Chromium\User Data"),
    ("Edge", "msedge.exe", r"AppData\Local\Microsoft\Edge\User Data"),
    ("Brave", "brave.exe", r"AppData\Local\BraveSoftware\Brave-Browser\User Data"),
    ("Vivaldi", "vivaldi.exe", r"AppData\Local\Vivaldi\User Data"),
    ("Helium", "chrome.exe", r"AppData\Local\imput\Helium\User Data"),
    ("ego lite", "ego-browser.exe", r"AppData\Local\Citro Labs\ego lite\User Data"),
];

/// Firefox keeps its caches apart from the profile, under AppData\Local.
const FIREFOX: &str = r"AppData\Local\Mozilla\Firefox\Profiles";
const FIREFOX_CACHES: &[&str] = &["cache2", "startupCache", "thumbnails"];

/// In each profile.
const PROFILE_CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache"];
/// Once per browser, next to the profiles.
const SHARED_CACHES: &[&str] = &["ShaderCache", "GrShaderCache", "GraphiteDawnCache"];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = firefox(ctx);
    for (name, program, rel) in BROWSERS {
        let data = ctx.home.join(rel);
        if !is_real_dir(&data) {
            continue;
        }
        let blocked = blocked(ctx, name, program);
        let mut add = |label: String, path: &Path| {
            if is_real_dir(path) {
                let mut item = Item::new(Category::Browser, label.clone(), path.to_path_buf(), Action::Remove).with_explain(
                    format!("Browser disk cache ({label})"),
                    "Saved web pages, images and compiled scripts kept to load sites faster.",
                    "Rebuilt as you browse. Bookmarks, passwords, cookies and history stay untouched.",
                );
                item.blocked.clone_from(&blocked);
                items.push(item);
            }
        };
        for cache in SHARED_CACHES {
            add(format!("{name} · {cache}"), &data.join(cache));
        }
        // A profile is a folder with its own Preferences file: Default, Profile 1, ...
        for (profile, dir) in children(&data) {
            if !dir.join("Preferences").is_file() {
                continue;
            }
            let who = if profile == "Default" { (*name).to_string() } else { format!("{name} ({profile})") };
            for cache in PROFILE_CACHES {
                add(format!("{who} · {cache}"), &dir.join(cache));
            }
        }
    }
    items
}

fn firefox(ctx: &Ctx) -> Vec<Item> {
    let blocked = blocked(ctx, "Firefox", "firefox.exe");
    let mut items = Vec::new();
    for (profile, dir) in children(&ctx.home.join(FIREFOX)) {
        // Folders are named `<random>.<profile name>`.
        let who = profile.split_once('.').map_or(profile.as_str(), |(_, name)| name);
        for cache in FIREFOX_CACHES {
            let path = dir.join(cache);
            if is_real_dir(&path) {
                let label = format!("Firefox ({who}) · {cache}");
                let mut item = Item::new(Category::Browser, label.clone(), path, Action::Remove).with_explain(
                    format!("Browser disk cache ({label})"),
                    "Saved web pages, images and compiled scripts kept to load sites faster.",
                    "Rebuilt as you browse. Bookmarks, passwords, cookies and history stay untouched.",
                );
                item.blocked.clone_from(&blocked);
                items.push(item);
            }
        }
    }
    items
}

/// Why a browser's caches can't be cleaned now, if they can't.
fn blocked(ctx: &Ctx, name: &str, program: &str) -> Option<String> {
    match &ctx.procs {
        None => Some("can't list processes".to_string()),
        Some(procs) => procs.iter().any(|p| runs(p, program)).then(|| format!("close {name} first")),
    }
}

/// Is this process (a path, or just a name) the browser's program?
fn runs(process: &str, program: &str) -> bool {
    Path::new(process).file_name().is_some_and(|n| n.eq_ignore_ascii_case(program))
}
