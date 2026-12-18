use super::{Ctx, age, children};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{INSTALLER_EXTS, TEXT};

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let downloads = home_rel("Downloads");
    children(&ctx.home.join("Downloads"))
        .into_iter()
        .filter(|(_, path)| {
            path.extension().and_then(|e| e.to_str()).is_some_and(|e| INSTALLER_EXTS.iter().any(|ext| ext.eq_ignore_ascii_case(e)))
        })
        .map(|(name, path)| {
            let days = age(&path).map_or(0, |a| a.as_secs() / 86_400);
            let what = format!("Installer file ({name})");
            let why = format!("Left in {downloads} for {days} days after downloading an app.");
            let comes_back = format!("Moved to the {} first; download again from the vendor if needed.", TEXT.trash);
            Item::new(Category::Installers, name, path, Action::Trash)
                .with_detail(format!("{downloads} · {days}d old"))
                .with_explain(what, why, comes_back)
        })
        .collect()
}
