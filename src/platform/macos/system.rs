use crate::model::{Action, Category, Item};
use crate::scan::{Ctx, age, children, is_real_dir};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const TEMP_MIN_AGE: Duration = Duration::from_secs(86_400);

const XCODE: &[(&str, &str)] = &[
    ("Xcode DerivedData", "Library/Developer/Xcode/DerivedData"),
    ("Xcode device support", "Library/Developer/Xcode/iOS DeviceSupport"),
    ("Simulator caches", "Library/Developer/CoreSimulator/Caches"),
];

const ADMIN: &[(&str, &str)] =
    &[("System crash reports", "/Library/Logs/CrashReporter"), ("System diagnostic reports", "/Library/Logs/DiagnosticReports")];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();

    if let Some(temp) = ctx.user_dir.as_ref().map(|d| d.join("T")) {
        for (name, path) in children(&temp) {
            // Apple daemons keep TCC-protected sandboxed state here.
            if name.starts_with("com.apple.") || name == "TemporaryItems" {
                continue;
            }
            let Some(age) = age(&path).filter(|a| *a >= TEMP_MIN_AGE) else { continue };
            let days = age.as_secs() / 86_400;
            let item = Item::new(Category::System, format!("temp · {name}"), path, Action::Remove)
                .with_detail(format!("{days}d old"))
                .with_explain(
                    format!("Stale temporary file or folder ({name})"),
                    format!("Left in your per-user temp folder and untouched for {days} days."),
                    "Recreated automatically if a program ever needs it again.",
                );
            items.push(item);
        }
    }

    for (label, rel) in XCODE {
        let path = ctx.home.join(rel);
        if is_real_dir(&path) {
            items.push(Item::new(Category::System, *label, path, Action::Empty).with_detail(crate::model::home_rel(rel)).with_explain(
                format!("{label} (Xcode build or simulator data)"),
                "Intermediate build indexes, device symbols or simulator caches kept by Xcode.",
                "Rebuilt or re-downloaded by Xcode the next time you build or connect a device.",
            ));
        }
    }

    for (label, abs) in ADMIN {
        let path = PathBuf::from(abs);
        if is_real_dir(&path) {
            items.push(Item::new(Category::System, *label, path, Action::AdminEmpty).with_detail("asks for your password").with_explain(
                *label,
                "Crash or diagnostic reports macOS saved after apps crashed or slowed down (root-owned).",
                "Not needed; macOS writes new ones if something crashes later.",
            ));
        }
    }
    items
}

pub fn trash(ctx: &Ctx) -> Vec<Item> {
    let path = ctx.home.join(".Trash");
    match fs::read_dir(&path) {
        Ok(mut entries) => match entries.next() {
            Some(_) => vec![Item::new(Category::Trash, "Trash", path, Action::Empty).with_detail("~/.Trash")],
            None => Vec::new(),
        },
        // Without Full Disk Access ~/.Trash can't be read, but Finder can still empty it.
        Err(_) => {
            let finder = Action::Run { program: "/usr/bin/osascript", args: &["-e", "tell application \"Finder\" to empty trash"] };
            let mut item = Item::new(Category::Trash, "Trash", path, finder).with_detail("size unknown: no Full Disk Access");
            item.unknown_size = true;
            vec![item]
        }
    }
}
