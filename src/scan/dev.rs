//! Build artifacts of projects nobody has touched for a while.

use super::Ctx;
use crate::model::{Action, Category, Item, tilde};
use crate::platform::SKIP_IN_HOME;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// (artifact folder, file that must sit next to it for the folder to count)
const ARTIFACTS: &[(&str, &str)] = &[
    ("target", "Cargo.toml"),
    ("node_modules", "package.json"),
    (".next", "package.json"),
    (".nuxt", "package.json"),
    (".svelte-kit", "package.json"),
    (".turbo", "package.json"),
];

/// Deep enough for ~/Spaces/<group>/<client>/<repo>/apps/<app>/node_modules.
const MAX_DEPTH: usize = 8;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    ctx.roots
        .par_iter()
        .flat_map(|root| walk(root, 0, &ctx.home))
        .filter_map(|(project, artifact)| {
            let idle = idle_for(&project, &artifact)?;
            (idle >= ctx.min_idle).then(|| {
                let days = idle.as_secs() / 86_400;
                let label = tilde(&artifact, &ctx.home);
                let kind = artifact.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                let (what, why, comes_back) = describe(kind, days);
                Item::new(Category::Dev, label, artifact, Action::Remove)
                    .with_detail(format!("idle {days}d"))
                    .with_explain(what, why, comes_back)
            })
        })
        .collect()
}

/// (project dir, artifact dir) pairs; never descends into an artifact or a hidden dir.
/// Sibling folders are walked in parallel: the walk is bound by `read_dir` latency, not CPU.
fn walk(dir: &Path, depth: usize, home: &Path) -> Vec<(PathBuf, PathBuf)> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    // Symlinks report as symlinks here, not dirs, so they are skipped too.
    let subdirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    subdirs
        .into_par_iter()
        .flat_map(|(name, path)| {
            if let Some((_, marker)) = ARTIFACTS.iter().find(|(a, _)| *a == name) {
                return if dir.join(marker).is_file() { vec![(dir.to_path_buf(), path)] } else { Vec::new() };
            }
            if name.starts_with('.') || (dir == home && SKIP_IN_HOME.contains(&name.as_str())) {
                return Vec::new();
            }
            walk(&path, depth + 1, home)
        })
        .collect()
}

/// How long ago `path` was last modified. `None` if it doesn't exist or the clock is odd.
fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    SystemTime::now().duration_since(modified).ok()
}

/// How long the project has gone without real work in it.
///
/// Returning `None` means "don't know", and the artifact is then left alone.
/// Any one sign of activity is enough to call the project active, so this is the *youngest*
/// age among the signals. Unreadable signals are ignored; if none can be read, `None`.
fn idle_for(project: &Path, artifact: &Path) -> Option<Duration> {
    const SIGNALS: &[&str] = &[
        ".git/logs/HEAD", // commit, checkout, pull
        ".git/index",     // staging
        "Cargo.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
    ];
    let mut ages: Vec<Duration> = SIGNALS.iter().filter_map(|s| age(&project.join(s))).collect();
    ages.extend(age(project)); // a file created or deleted at the project root
    ages.extend(age(artifact)); // a build that added or removed top-level artifact entries
    ages.into_iter().min()
}

fn describe(artifact: &str, days: u64) -> (&'static str, String, &'static str) {
    let (what, comes_back) = match artifact {
        "target" => ("Rust build output (target/)", "Rebuilt on the next `cargo build`. Your source code is untouched."),
        "node_modules" => (
            "JavaScript dependencies (node_modules)",
            "Reinstalled on the next package install (`npm`/`pnpm`/`bun`/`yarn`). Your source code is untouched.",
        ),
        ".next" => ("Next.js build cache (.next)", "Rebuilt on the next `next dev` or `next build`. Your source code is untouched."),
        ".nuxt" => ("Nuxt build cache (.nuxt)", "Rebuilt on the next Nuxt build. Your source code is untouched."),
        ".svelte-kit" => ("SvelteKit build cache (.svelte-kit)", "Rebuilt on the next SvelteKit build. Your source code is untouched."),
        ".turbo" => ("Turborepo build cache (.turbo)", "Rebuilt on the next Turbo build. Your source code is untouched."),
        _ => ("Old project build files", "Rebuilt on the next project build. Your source code is untouched."),
    };
    let why = format!("Generated while building this project; untouched for {days} days.");
    (what, why, comes_back)
}
