//! Every category scans on its own thread and streams items as soon as each is sized, so the
//! screen fills in while the slow parts (a deep project walk, a `pnpm --version`) still run.

mod app;
mod cache;
mod dev;
mod installers;

use crate::model::{Category, Item};
use crate::platform;
use crate::size::disk_usage;
use rayon::prelude::*;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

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
    /// The system's per-user temp root (see `platform::user_dir`).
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
                Category::System => platform::system_junk(&ctx),
                Category::Browser => platform::browser_leftovers(&ctx),
                Category::Trash => platform::trash_contents(&ctx),
                Category::Installers => installers::scan(&ctx),
                Category::Apps | Category::Picked => Vec::new(),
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

/// A running scan that can be read a bit at a time: the menu adds up what it finds while you
/// choose, the screen you open takes over everything read so far, and going back hands it
/// back. So a scan runs once per session, however often you switch screens.
pub struct Stream {
    rx: Receiver<Found>,
    /// Read from `rx` (or handed back by a screen) but not taken yet.
    read: VecDeque<Found>,
    /// Categories still scanning.
    left: usize,
    started: Instant,
    pub took: Option<Duration>,
    /// What is selected by default so far: the menu's preview.
    pub bytes: u64,
    pub items: usize,
    /// Something with an unknown size (the Trash without Full Disk Access) is in there.
    pub unknown: bool,
}

impl Stream {
    pub fn start(ctx: Arc<Ctx>, categories: &[Category]) -> Self {
        let mut categories = categories.to_vec();
        categories.sort();
        categories.dedup();
        Self {
            rx: start(ctx, &categories),
            read: VecDeque::new(),
            left: categories.len(),
            started: Instant::now(),
            took: None,
            bytes: 0,
            items: 0,
            unknown: false,
        }
    }

    pub fn done(&self) -> bool {
        self.left == 0
    }

    /// Reads whatever has arrived, without waiting.
    pub fn poll(&mut self) {
        while let Ok(found) = self.rx.try_recv() {
            self.note(&found);
            self.read.push_back(found);
        }
    }

    /// The next finding, if one is ready.
    pub fn next(&mut self) -> Option<Found> {
        if let Some(found) = self.read.pop_front() {
            return Some(found);
        }
        let found = self.rx.try_recv().ok()?;
        self.note(&found);
        Some(found)
    }

    /// Gives back what a screen took, in order (already counted in the totals).
    pub fn unread(&mut self, found: Vec<Found>) {
        for f in found.into_iter().rev() {
            self.read.push_front(f);
        }
    }

    /// Waits for every scanner; items come back by category, biggest first.
    pub fn collect(&mut self) -> Vec<Item> {
        let mut all: Vec<Found> = self.read.drain(..).collect();
        all.extend(self.rx.iter());
        let mut items: Vec<Item> = all
            .into_iter()
            .filter_map(|f| match f {
                Found::Item(item) => Some(*item),
                Found::Done(_) => None,
            })
            .collect();
        items.sort_by(|a, b| a.category.cmp(&b.category).then(b.bytes.cmp(&a.bytes)));
        items
    }

    fn note(&mut self, found: &Found) {
        match found {
            Found::Item(item) if item.blocked.is_none() && item.category.preselect() => {
                self.items += 1;
                self.bytes += item.bytes;
                self.unknown |= item.unknown_size;
            }
            Found::Item(_) => {}
            Found::Done(_) => {
                self.left = self.left.saturating_sub(1);
                if self.left == 0 {
                    self.took = Some(self.started.elapsed());
                }
            }
        }
    }
}

/// Is `program` on PATH?
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join(program).is_file()))
}

/// Direct children, symlinks excluded (`file_type` does not follow them).
pub fn children(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect()
}

/// How long since `path` last changed.
pub fn age(path: &Path) -> Option<Duration> {
    fs::symlink_metadata(path).and_then(|m| m.modified()).ok()?.elapsed().ok()
}

/// A folder, not a link to one.
pub fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
