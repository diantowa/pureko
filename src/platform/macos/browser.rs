use crate::model::{Action, Category, Item};
use crate::scan::Ctx;
use std::fs;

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
            Some(procs) => {
                let app_needle = format!("/{app}.app/");
                let clone_needle = format!("/{id}.code_sign_clone/");
                procs.iter().any(|p| p.contains(&app_needle) || p.contains(&clone_needle)).then(|| format!("quit {app} first"))
            }
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if !name.starts_with("code_sign_clone.") {
                continue;
            }
            let age = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map_or_else(|| name.into_owned(), |d| format!("{}d old", d.as_secs() / 86_400));
            // Put age in the label because the detail column holds the block reason.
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
