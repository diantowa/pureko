use crate::model::{Action, Category, Item};
use crate::scan::{Ctx, children, is_real_dir};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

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

const FIREFOX: &str = r"AppData\Local\Mozilla\Firefox\Profiles";
const FIREFOX_CACHES: &[&str] = &["cache2", "startupCache", "thumbnails"];
const PROFILE_CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache"];
const SHARED_CACHES: &[&str] = &["ShaderCache", "GrShaderCache", "GraphiteDawnCache"];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = firefox(ctx);
    for (name, program, rel) in BROWSERS {
        let data = ctx.home.join(rel);
        if !is_real_dir(&data) {
            continue;
        }
        let blocked = blocked(ctx, name, program);
        let mut add = |label: String, path: PathBuf| {
            if is_real_dir(&path) {
                let what = format!("Browser disk cache ({label})");
                let mut item = Item::new(Category::Browser, label, path, Action::Remove).with_explain(
                    what,
                    "Saved web pages, images and compiled scripts kept to load sites faster.",
                    "Rebuilt as you browse. Bookmarks, passwords, cookies and history stay untouched.",
                );
                item.blocked.clone_from(&blocked);
                items.push(item);
            }
        };
        for cache in SHARED_CACHES {
            add(format!("{name} · {cache}"), data.join(cache));
        }
        // Profiles have a Preferences file (Default, Profile 1, ...).
        for (profile, dir) in children(&data) {
            if !dir.join("Preferences").is_file() {
                continue;
            }
            let who = if profile == "Default" { Cow::Borrowed(*name) } else { Cow::Owned(format!("{name} ({profile})")) };
            for cache in PROFILE_CACHES {
                add(format!("{who} · {cache}"), dir.join(cache));
            }
        }
    }
    items
}

fn firefox(ctx: &Ctx) -> Vec<Item> {
    let blocked = blocked(ctx, "Firefox", "firefox.exe");
    let mut items = Vec::new();
    for (profile, dir) in children(&ctx.home.join(FIREFOX)) {
        // Profile folders are named `<random>.<name>`.
        let who = profile.split_once('.').map_or(profile.as_str(), |(_, name)| name);
        for cache in FIREFOX_CACHES {
            let path = dir.join(cache);
            if is_real_dir(&path) {
                let label = format!("Firefox ({who}) · {cache}");
                let what = format!("Browser disk cache ({label})");
                let mut item = Item::new(Category::Browser, label, path, Action::Remove).with_explain(
                    what,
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

fn blocked(ctx: &Ctx, name: &str, program: &str) -> Option<String> {
    match &ctx.procs {
        None => Some("can't list processes".to_string()),
        Some(procs) => procs.iter().any(|p| runs(p, program)).then(|| format!("close {name} first")),
    }
}

fn runs(process: &str, program: &str) -> bool {
    Path::new(process).file_name().is_some_and(|n| n.eq_ignore_ascii_case(program))
}
