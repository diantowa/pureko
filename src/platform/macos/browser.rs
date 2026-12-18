//! Chromium browsers re-sign themselves into `$DARWIN_USER_DIR/../X/<bundle-id>.code_sign_clone/`
//! on every launch after an update and often never clean up the old copies.

use crate::model::{Action, Category, Item};
use crate::scan::Ctx;
use std::fs;

/// (bundle id, app name as it appears in its executable path)
const BROWSERS: &[(&str, &str)] = &[
    ("com.google.Chrome", "Google Chrome"),
    ("com.google.Chrome.beta", "Google Chrome Beta"),
    ("com.google.Chrome.canary", "Google Chrome Canary"),
    ("org.chromium.Chromium", "Chromium"),
    ("net.imput.helium", "Helium"),
    ("com.brave.Browser", "Brave Browser"),
    ("com.microsoft.edgemac", "Microsoft Edge"),
    ("com.citrolabs.ego.lite", "ego lite"),
];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let Some(root) = ctx.user_dir.as_ref().map(|d| d.join("X")) else { return Vec::new() };
    let mut items = Vec::new();
    for (id, app) in BROWSERS {
        let dir = root.join(format!("{id}.code_sign_clone"));
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let blocked = match &ctx.procs {
            None => Some("can't list processes".to_string()),
            Some(procs) => procs
                .iter()
                .any(|p| p.contains(&format!("/{app}.app/")) || p.contains(&format!("/{id}.code_sign_clone/")))
                .then(|| format!("quit {app} first")),
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if !is_dir || !name.starts_with("code_sign_clone.") {
                continue;
            }
            let age = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map_or_else(|| name.clone(), |d| format!("{}d old", d.as_secs() / 86_400));
            // Age goes in the label: the detail column is taken by the reason when blocked.
            let mut item = Item::new(Category::Browser, format!("{app} · {age}"), entry.path(), Action::Remove).with_explain(
                format!("Old update copy of {app}"),
                "Chromium browsers leave behind code-signing copies after updates and often fail to delete them.",
                "Not needed; your current browser installation and profile are untouched.",
            );
            item.approx = true;
            item.blocked.clone_from(&blocked);
            items.push(item);
        }
    }
    items
}
