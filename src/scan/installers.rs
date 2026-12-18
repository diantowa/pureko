//! Installers left in Downloads, the kinds this system uses. Your own files: they go to the
//! Trash, never straight away.

use super::{Ctx, age, children};
use crate::model::{Action, Category, Item};
use crate::platform::INSTALLER_EXTS;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    children(&ctx.home.join("Downloads"))
        .into_iter()
        .filter(|(_, path)| {
            let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            ext.is_some_and(|e| INSTALLER_EXTS.contains(&e.as_str()))
        })
        .map(|(name, path)| {
            let days = age(&path).map_or(0, |a| a.as_secs() / 86_400);
            let what = format!("Installer file ({name})");
            let why = format!("Left in {} for {days} days after downloading an app.", crate::model::home_rel("Downloads"));
            let comes_back = format!("Moved to the {} first; download again from the vendor if needed.", crate::platform::TEXT.trash);
            Item::new(Category::Installers, name, path, Action::Trash)
                .with_detail(format!("{} · {days}d old", crate::model::home_rel("Downloads")))
                .with_explain(what, why, comes_back)
        })
        .collect()
}
