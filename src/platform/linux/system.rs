//! Caches of sandboxed apps, which Flatpak and Snap keep inside each app's own folder instead of
//! ~/.cache. Also the Trash.
//!
//! Deliberately not here: /tmp (shared by every user, and systemd empties it), and whatever
//! belongs to root: the apt and dnf caches, the journal, old kernels and Snap revisions. Those are
//! for the package manager, which pureko never runs as root.

use super::browser;
use crate::model::{Action, Category, Item, home_rel};
use crate::scan::{Ctx, children, is_real_dir};
use std::fs;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();
    // (where the apps are, where each keeps its cache, how the screen names the kind)
    for (apps, cache, kind) in [(".var/app", "cache", "Flatpak"), ("snap", "common/.cache", "Snap")] {
        for (app, _) in children(&ctx.home.join(apps)) {
            let rel = format!("{apps}/{app}/{cache}");
            let path = ctx.home.join(&rel);
            if browser::owns(&rel) || !is_real_dir(&path) {
                continue;
            }
            items.push(
                Item::new(Category::System, format!("{kind} · {app}"), path, Action::Remove).with_detail(home_rel(&rel)).with_explain(
                    format!("{kind} app cache for {app}"),
                    format!("Disposable cache kept inside {app}'s sandboxed {kind} folder."),
                    "Rebuilt automatically the next time the app runs.",
                ),
            );
        }
    }
    // Errors of every program in an X session, written for as long as the session lasts, and
    // the copy from the session before: cut to nothing (they sit right in the home folder, where
    // nothing is deleted as a whole).
    for rel in [".xsession-errors", ".xsession-errors.old"] {
        let path = ctx.home.join(rel);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            items.push(Item::new(Category::System, "X session errors", path, Action::Logs).with_detail(home_rel(rel)).with_explain(
                "X11 desktop session error log",
                "Error output collected from graphical programs during your session.",
                "Emptied in place; new errors continue to be logged normally.",
            ));
        }
    }
    items
}

/// The Trash in your home folder. What you deleted from other drives waits in a `.Trash-<uid>`
/// folder on that drive, and is left to your file manager.
pub fn trash(ctx: &Ctx) -> Vec<Item> {
    let rel = ".local/share/Trash";
    let path = ctx.home.join(rel);
    let has_files = fs::read_dir(path.join("files")).is_ok_and(|mut e| e.next().is_some());
    if !has_files || !is_real_dir(&path) {
        return Vec::new();
    }
    vec![Item::new(Category::Trash, "Trash", path, Action::Empty).with_detail(home_rel(rel))]
}
