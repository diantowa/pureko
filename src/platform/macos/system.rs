//! What CleanMyMac calls "system junk", which on a modern Mac is mostly user-level: stale temp
//! files, Xcode leftovers, plus root-owned crash reports. Also the Trash.
//!
//! Deliberately not here: language packs inside apps (stripping them breaks the code signature)
//! and anything under `/System` (sealed, read-only).

use crate::model::{Action, Category, Item};
use crate::scan::{Ctx, age, children, is_real_dir};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

/// A temp entry untouched this long is no longer in use by whoever made it.
const TEMP_MIN_AGE: Duration = Duration::from_secs(86_400);

/// Relative to $HOME; rebuilt or re-downloaded by Xcode.
const XCODE: &[(&str, &str)] = &[
    ("Xcode DerivedData", "Library/Developer/Xcode/DerivedData"),
    ("Xcode device support", "Library/Developer/Xcode/iOS DeviceSupport"),
    ("Simulator caches", "Library/Developer/CoreSimulator/Caches"),
];

/// Root-owned, emptied through `sudo`.
const ADMIN: &[(&str, &str)] =
    &[("System crash reports", "/Library/Logs/CrashReporter"), ("System diagnostic reports", "/Library/Logs/DiagnosticReports")];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();

    if let Some(temp) = ctx.user_dir.as_ref().map(|d| d.join("T")) {
        for (name, path) in children(&temp) {
            // Apple's daemons keep sandboxed state here; they are TCC-protected anyway.
            if name.starts_with("com.apple.") || name == "TemporaryItems" {
                continue;
            }
            let Some(age) = age(&path).filter(|a| *a >= TEMP_MIN_AGE) else { continue };
            let item = Item::new(Category::System, format!("temp · {name}"), path, Action::Remove);
            items.push(item.with_detail(format!("{}d old", age.as_secs() / 86_400)));
        }
    }

    for (label, rel) in XCODE {
        let path = ctx.home.join(rel);
        if is_real_dir(&path) {
            items.push(Item::new(Category::System, *label, path, Action::Empty).with_detail(crate::model::home_rel(rel)));
        }
    }

    for (label, abs) in ADMIN {
        let path = PathBuf::from(abs);
        if is_real_dir(&path) {
            items.push(Item::new(Category::System, *label, path, Action::AdminEmpty).with_detail("asks for your password"));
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
        // No Full Disk Access: the Trash can't be read, but Finder can still empty it.
        Err(_) => {
            let finder = Action::Run { program: "/usr/bin/osascript", args: &["-e", "tell application \"Finder\" to empty trash"] };
            let mut item = Item::new(Category::Trash, "Trash", path, finder).with_detail("size unknown: no Full Disk Access");
            item.unknown_size = true;
            vec![item]
        }
    }
}
