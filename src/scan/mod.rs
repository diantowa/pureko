//! Every category scans on its own thread and streams items as soon as each is sized, so the
//! screen fills in while the slow parts (a deep project walk, a `pnpm --version`) still run.

mod app;
mod browser;
mod cache;
mod dev;
mod system;

use crate::model::{Category, Item};
use crate::size::disk_usage;
use rayon::prelude::*;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

pub enum Found {
    Item(Box<Item>),
    /// This category's scanner has finished; nothing more will come from it.
    Done(Category),
}

/// Items smaller than this are noise in a cleanup list.
fn min_bytes(category: Category) -> u64 {
    match category {
        // Dozens of small per-app caches would bury the ones that matter.
        Category::App => 20_000_000,
        _ => 1_000_000,
    }
}

pub struct Ctx {
    pub home: PathBuf,
    pub roots: Vec<PathBuf>,
    pub min_idle: Duration,
    /// `/private/var/folders/xx/yyyy`: holds `T` (temp), `C` (caches) and `X` (code-sign clones).
    pub user_dir: Option<PathBuf>,
    /// Executable paths of running processes; `None` if `ps` failed (then nothing is "idle").
    pub procs: Option<Vec<String>>,
}

/// Starts one scanner thread per category and returns the stream of what they find.
pub fn start(ctx: Arc<Ctx>, categories: &[Category]) -> Receiver<Found> {
    let (tx, rx) = mpsc::channel();
    for &category in categories {
        let (ctx, tx) = (Arc::clone(&ctx), tx.clone());
        std::thread::spawn(move || {
            let candidates = match category {
                Category::Dev => dev::scan(&ctx),
                Category::Cache => cache::scan(&ctx),
                Category::App => app::scan(&ctx),
                Category::System => system::scan(&ctx),
                Category::Browser => browser::scan(&ctx),
                Category::Trash => system::trash(&ctx),
                Category::Installers => system::installers(&ctx),
            };
            candidates.into_par_iter().for_each_with(tx.clone(), |tx, mut item| {
                if !item.unknown_size {
                    item.bytes = disk_usage(&item.path);
                    if item.bytes < min_bytes(category) {
                        return;
                    }
                }
                let _ = tx.send(Found::Item(Box::new(item)));
            });
            let _ = tx.send(Found::Done(category));
        });
    }
    rx
}

/// Waits for every scanner; items come back by category, biggest first.
pub fn collect(rx: &Receiver<Found>) -> Vec<Item> {
    let mut items: Vec<Item> = rx
        .iter()
        .filter_map(|f| match f {
            Found::Item(item) => Some(*item),
            Found::Done(_) => None,
        })
        .collect();
    items.sort_by(|a, b| a.category.cmp(&b.category).then(b.bytes.cmp(&a.bytes)));
    items
}

/// `/private/var/folders/xx/yyyy`, normalised through `/private` because `/var` is a symlink.
pub fn user_dir() -> Option<PathBuf> {
    let out = Command::new("/usr/bin/getconf").arg("DARWIN_USER_DIR").output().ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    let base = dir.trim().trim_end_matches('/').strip_suffix("/0")?;
    let base = if base.starts_with("/var/") { format!("/private{base}") } else { base.to_string() };
    Some(PathBuf::from(base))
}

/// `ps -axo comm=`: one executable path per process.
pub fn processes() -> Option<Vec<String>> {
    let out = Command::new("/bin/ps").args(["-axo", "comm="]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let procs: Vec<String> = text.lines().map(|l| l.trim().to_string()).collect();
    // Sanity check: launchd is always there; an empty or filtered list means we can't trust it.
    procs.iter().any(|p| p.ends_with("launchd")).then_some(procs)
}

/// Is `program` on PATH?
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join(program).is_file()))
}
