//! Package-manager download caches. Where the tool has its own clean command we use it:
//! it knows its locks, read-only files (Go) and which store entries are still referenced (pnpm).

use super::{Ctx, on_path};
use crate::model::{Action, Category, Item};
use rayon::prelude::*;
use std::process::{Command, Stdio};

struct Tool {
    program: &'static str,
    clean: &'static [&'static str],
    /// A cheap command that must succeed, so a broken shim is caught before cleaning.
    probe: &'static [&'static str],
}

struct Spec {
    label: &'static str,
    /// Relative to $HOME.
    path: &'static str,
    tool: Option<Tool>,
}

const fn tool(program: &'static str, clean: &'static [&'static str], probe: &'static [&'static str]) -> Option<Tool> {
    Some(Tool { program, clean, probe })
}

const SPECS: &[Spec] = &[
    Spec { label: "bun install cache", path: ".bun/install/cache", tool: None },
    Spec { label: "npm cache", path: ".npm/_cacache", tool: None },
    Spec { label: "pnpm store (unreferenced)", path: "Library/pnpm/store", tool: tool("pnpm", &["store", "prune"], &["--version"]) },
    Spec { label: "Yarn cache", path: "Library/Caches/Yarn", tool: None },
    Spec { label: "uv cache", path: ".cache/uv", tool: tool("uv", &["cache", "clean"], &["--version"]) },
    Spec { label: "pip cache", path: "Library/Caches/pip", tool: None },
    Spec { label: "Cargo registry cache", path: ".cargo/registry/cache", tool: None },
    Spec { label: "Cargo registry sources", path: ".cargo/registry/src", tool: None },
    Spec { label: "Cargo git checkouts", path: ".cargo/git/checkouts", tool: None },
    Spec { label: "Go module cache", path: "go/pkg/mod", tool: tool("go", &["clean", "-modcache"], &["version"]) },
    Spec { label: "Go build cache", path: "Library/Caches/go-build", tool: tool("go", &["clean", "-cache"], &["version"]) },
    Spec { label: "Homebrew downloads", path: "Library/Caches/Homebrew", tool: None },
];

/// `~/Library/Caches` children handled here, so the app scanner skips them.
pub const OWNED_LIBRARY_CACHES: &[&str] = &["Yarn", "pip", "go-build", "Homebrew"];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    // In parallel: a probe like `pnpm --version` boots Node and takes about a second.
    SPECS
        .par_iter()
        .filter_map(|spec| {
            let path = ctx.home.join(spec.path);
            if !path.is_dir() {
                return None;
            }
            let item = match &spec.tool {
                None => Item::new(Category::Cache, spec.label, path, Action::Empty),
                Some(t) => {
                    let mut item =
                        Item::new(Category::Cache, spec.label, path, Action::Run { program: t.program, args: t.clean });
                    item.approx = t.program == "pnpm";
                    item.blocked = health(t);
                    item
                }
            };
            Some(item.with_detail(format!("~/{}", spec.path)))
        })
        .collect()
}

/// `None` when the tool is usable, otherwise why it isn't.
fn health(t: &Tool) -> Option<String> {
    if !on_path(t.program) {
        return Some(format!("{} not installed", t.program));
    }
    let ok = Command::new(t.program)
        .args(t.probe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    (!ok).then(|| format!("{} is broken ({} fails)", t.program, t.probe.join(" ")))
}
