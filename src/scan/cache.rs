//! Package-manager download caches (where each lives: `platform::CACHE_SPECS`). Where the tool
//! has its own clean command we use it: it knows its locks, read-only files (Go) and which store
//! entries are still referenced (pnpm).

use super::Ctx;
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{CACHE_SPECS, Tool};
use rayon::prelude::*;
use std::process::Stdio;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    // In parallel: a probe like `pnpm --version` boots Node and takes about a second.
    CACHE_SPECS
        .par_iter()
        .filter_map(|spec| {
            let path = ctx.home.join(spec.path);
            if !path.is_dir() {
                return None;
            }
            let item = match &spec.tool {
                None => Item::new(Category::Cache, spec.label, path, Action::Empty),
                Some(t) => {
                    let mut item = Item::new(Category::Cache, spec.label, path, Action::Run { program: t.program, args: t.clean });
                    item.approx = t.program == "pnpm";
                    item.blocked = health(t);
                    item
                }
            };
            Some(item.with_detail(home_rel(spec.path)))
        })
        .collect()
}

/// `None` when the tool is usable, otherwise why it isn't.
fn health(t: &Tool) -> Option<String> {
    if crate::platform::find_program(t.program).is_none() {
        return Some(format!("{} is not installed", t.program));
    }
    let ok = crate::platform::command(t.program)
        .args(t.probe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    (!ok).then(|| format!("{} is broken: reinstall it", t.program))
}
