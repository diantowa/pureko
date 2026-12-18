pub mod agents;
mod app;
mod cache;
pub mod dev;
mod installers;
mod leftovers;
pub mod login;
mod tools;

pub use tools::agent_log_dirs;

use crate::growth::{self, Seen};
use crate::model::{Category, Item};
use crate::platform;
use crate::size::disk_usage;
use rayon::prelude::*;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub enum Found {
    Item(Box<Item>),
    Done(Category),
}

fn min_bytes(category: Category) -> u64 {
    match category {
        // Dozens of small per-app caches would bury the ones that matter.
        Category::App => 20_000_000,
        // Skill/plugin trash and duplicate skill folders are often tens of KB, not MB.
        Category::Agents => 0,
        _ => 1_000_000,
    }
}

pub struct Ctx {
    pub home: PathBuf,
    pub roots: Vec<PathBuf>,
    pub min_idle: Duration,
    pub keep_builds: Duration,
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "Linux has no per-user temp root to scan"))]
    pub user_dir: Option<PathBuf>,
    /// `None` if `ps` failed, in which case running-process checks fail closed.
    pub procs: Option<Vec<String>>,
    gone: OnceLock<Option<leftovers::Gone>>,
}

impl Ctx {
    pub fn new(
        home: PathBuf,
        roots: Vec<PathBuf>,
        min_idle: Duration,
        keep_builds: Duration,
        user_dir: Option<PathBuf>,
        procs: Option<Vec<String>>,
    ) -> Self {
        Self { home, roots, min_idle, keep_builds, user_dir, procs, gone: OnceLock::new() }
    }
}

pub fn start(ctx: Arc<Ctx>, categories: &[Category], sizes: &Arc<Mutex<Vec<Seen>>>) -> Receiver<Found> {
    let (tx, rx) = mpsc::channel();
    if let Some((&last, rest)) = categories.split_last() {
        for &category in rest {
            spawn_category(Arc::clone(&ctx), tx.clone(), Arc::clone(sizes), category);
        }
        spawn_category(ctx, tx, Arc::clone(sizes), last);
    }
    rx
}

fn spawn_category(ctx: Arc<Ctx>, tx: Sender<Found>, sizes: Arc<Mutex<Vec<Seen>>>, category: Category) {
    std::thread::spawn(move || {
        let candidates = match category {
            Category::Dev => dev::scan(&ctx),
            Category::Cache => cache::scan(&ctx),
            Category::App => app::scan(&ctx),
            Category::System => platform::system_junk(&ctx),
            Category::Browser => platform::browser_leftovers(&ctx),
            Category::Trash => platform::trash_contents(&ctx),
            Category::Installers => installers::scan(&ctx),
            Category::Agents => agents::scan(&ctx),
            Category::Leftovers => leftovers::scan(&ctx),
            Category::Apps | Category::Picked => Vec::new(),
        };
        candidates.into_par_iter().for_each_with(tx.clone(), |tx, mut item| {
            // Keep tool-reported sizes (e.g. Docker): their underlying files cannot be read directly.
            let measure = !item.unknown_size && item.bytes == 0;
            if measure {
                item.bytes = disk_usage(&item.path);
            }
            // Record tracked sizes before the min_bytes filter so small folders have a baseline for growth detection.
            if growth::tracked(category)
                && !item.unknown_size
                && let Ok(mut sizes) = sizes.lock()
            {
                sizes.push(Seen::now(&item.path, item.bytes));
            }
            if measure && item.bytes < min_bytes(category) {
                return;
            }
            let _ = tx.send(Found::Item(Box::new(item)));
        });
        let _ = tx.send(Found::Done(category));
    });
}

pub struct Stream {
    rx: Receiver<Found>,
    read: VecDeque<Found>,
    left: usize,
    started: Instant,
    pub took: Option<Duration>,
    pub bytes: u64,
    pub items: usize,
    pub pick_bytes: u64,
    pub pick_items: usize,
    pub waiting_bytes: u64,
    pub unknown: bool,
    sizes: Arc<Mutex<Vec<Seen>>>,
}

impl Stream {
    pub fn start(ctx: Arc<Ctx>, categories: &[Category]) -> Self {
        let mut categories = categories.to_vec();
        categories.sort();
        categories.dedup();
        let sizes = Arc::default();
        Self {
            rx: start(ctx, &categories, &sizes),
            read: VecDeque::new(),
            left: categories.len(),
            started: Instant::now(),
            took: None,
            bytes: 0,
            items: 0,
            pick_bytes: 0,
            pick_items: 0,
            waiting_bytes: 0,
            unknown: false,
            sizes,
        }
    }

    pub fn sizes(&mut self) -> Vec<Seen> {
        self.sizes.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default()
    }

    pub fn done(&self) -> bool {
        self.left == 0
    }

    pub fn poll(&mut self) {
        while let Ok(found) = self.rx.try_recv() {
            self.note(&found);
            self.read.push_back(found);
        }
    }

    pub fn next(&mut self) -> Option<Found> {
        if let Some(found) = self.read.pop_front() {
            return Some(found);
        }
        let found = self.rx.try_recv().ok()?;
        self.note(&found);
        Some(found)
    }

    pub fn unread(&mut self, found: Vec<Found>) {
        for f in found.into_iter().rev() {
            self.read.push_front(f);
        }
    }

    pub fn collect(&mut self) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .read
            .drain(..)
            .chain(self.rx.iter())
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
            Found::Item(item) if item.preselected() => {
                self.items += 1;
                self.bytes += item.bytes;
                self.unknown |= item.unknown_size;
            }
            Found::Item(item) if item.blocked.is_some() => {
                self.waiting_bytes = self.waiting_bytes.saturating_add(item.bytes);
            }
            Found::Item(item) => {
                self.pick_items += 1;
                self.pick_bytes = self.pick_bytes.saturating_add(item.bytes);
                self.unknown |= item.unknown_size;
            }
            Found::Done(_) => {
                self.left = self.left.saturating_sub(1);
                if self.left == 0 {
                    self.took = Some(self.started.elapsed());
                }
            }
        }
    }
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

pub fn age(path: &Path) -> Option<Duration> {
    fs::symlink_metadata(path).and_then(|m| m.modified()).ok()?.elapsed().ok()
}

pub fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Fails closed when `procs` is `None` so nothing is deleted if running processes cannot be listed.
pub fn runs_from(procs: Option<&[String]>, path: &Path) -> Option<String> {
    let Some(procs) = procs else { return Some("can't list running programs".into()) };
    let running = procs.iter().map(Path::new).find(|p| p.starts_with(path))?;
    let name = running.file_name().map_or_else(|| running.to_string_lossy(), OsStr::to_string_lossy);
    Some(format!("{name} runs from here: quit it first"))
}

/// Flattened `"key": value` pairs across all JSON depths (objects/arrays yield `""`, followed by their entries).
pub fn json_pairs(text: &str) -> Vec<(&str, &str)> {
    let mut pairs = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('"') {
        let Some((key, tail)) = string_at(after) else { break };
        rest = tail;
        let Some(value) = tail.trim_start().strip_prefix(':').map(str::trim_start) else { continue };
        if let Some(quoted) = value.strip_prefix('"') {
            let Some((text, tail)) = string_at(quoted) else { break };
            pairs.push((key, text));
            rest = tail;
        } else if value.starts_with(['{', '[']) {
            pairs.push((key, ""));
            rest = value;
        } else {
            let end = value.find([',', '}', ']']).unwrap_or(value.len());
            let (literal, tail) = value.split_at(end);
            pairs.push((key, literal.trim_end()));
            rest = tail;
        }
    }
    pairs
}

fn string_at(s: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return Some((s.get(..i)?, s.get(i + 1..)?)),
            _ => escaped = false,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_flat_facts_from_json() {
        let obsolete = r#"{"a.b-1.0.0":true, "c.d-2.0.0" : false}"#;
        assert_eq!(json_pairs(obsolete), vec![("a.b-1.0.0", "true"), ("c.d-2.0.0", "false")]);
        let npx = r#"{"dependencies": {"chrome-devtools-mcp": "^1.16.0"}, "_npx": {"packages": ["x@latest"]}}"#;
        assert_eq!(json_pairs(npx), vec![("dependencies", ""), ("chrome-devtools-mcp", "^1.16.0"), ("_npx", ""), ("packages", "")]);
        assert_eq!(json_pairs(r#"{"say": "a \"quoted\" word", "n": 3}"#), vec![("say", r#"a \"quoted\" word"#), ("n", "3")]);
        assert!(json_pairs(r#"{"broken": "no end"#).is_empty());
    }

    #[test]
    fn a_program_running_from_a_folder_holds_it() {
        let procs = vec!["/Users/me/.vscode/extensions/anthropic.claude-code-2.1.0/resources/claude".to_string()];
        let ext = Path::new("/Users/me/.vscode/extensions");
        assert!(runs_from(Some(&procs), &ext.join("anthropic.claude-code-2.1.0")).is_some());
        assert!(runs_from(Some(&procs), &ext.join("anthropic.claude-code-2.0.0")).is_none());
        assert!(runs_from(None, ext).is_some(), "an unreadable process list holds everything");
    }
}
