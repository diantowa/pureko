//! Every category scans on its own thread and streams items as soon as each is sized, so the
//! screen fills in while the slow parts (a deep project walk, a `pnpm --version`) still run.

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
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock};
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
        // Skill/plugin trash and duplicate skill folders are often tens of KB, not MB.
        Category::Agents => 0,
        _ => 1_000_000,
    }
}

pub struct Ctx {
    pub home: PathBuf,
    pub roots: Vec<PathBuf>,
    pub min_idle: Duration,
    /// Unused build files older than this are candidates when trimming an active Rust `target/`.
    pub keep_builds: Duration,
    /// The system's per-user temp root (see `platform::user_dir`).
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "Linux has no per-user temp root to scan"))]
    pub user_dir: Option<PathBuf>,
    /// Executable paths of running processes; `None` if `ps` failed (then nothing is "idle").
    pub procs: Option<Vec<String>>,
    /// Apps that are gone, asked for by two scanners and worked out once (see `leftovers`).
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

/// Starts one scanner thread per category and returns the stream of what they find. Every size
/// measured in a folder that grows on its own goes to `sizes` too, small ones included: the
/// folder of logs that is 5 MB today is the one to compare with when it is 8 GB tomorrow.
pub fn start(ctx: Arc<Ctx>, categories: &[Category], sizes: &Arc<Mutex<Vec<Seen>>>) -> Receiver<Found> {
    let (tx, rx) = mpsc::channel();
    for &category in categories {
        let (ctx, tx, sizes) = (Arc::clone(&ctx), tx.clone(), Arc::clone(sizes));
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
                // A size the owning tool reported (Docker's) is kept: its files can't be read.
                let measure = !item.unknown_size && item.bytes == 0;
                if measure {
                    item.bytes = disk_usage(&item.path);
                }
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
    /// Opt-in (Tier 2/3, non-blocked) items found so far.
    pub pick_bytes: u64,
    pub pick_items: usize,
    /// Blocked items waiting on a running app or tool.
    pub waiting_bytes: u64,
    /// Something with an unknown size (the Trash without Full Disk Access) is in there.
    pub unknown: bool,
    /// Sizes measured and not handed to `growth` yet.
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

    /// Takes the sizes measured so far (see `growth`).
    pub fn sizes(&mut self) -> Vec<Seen> {
        self.sizes.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default()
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

/// How long since `path` last changed.
pub fn age(path: &Path) -> Option<Duration> {
    fs::symlink_metadata(path).and_then(|m| m.modified()).ok()?.elapsed().ok()
}

/// A folder, not a link to one.
pub fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Why `path` must wait: a running program was started from inside it (a binary an extension
/// ships, a tool's bundled runtime). When the process list can't be read, nothing is known not
/// to run.
pub fn runs_from(procs: Option<&[String]>, path: &Path) -> Option<String> {
    let Some(procs) = procs else { return Some("can't list running programs".into()) };
    let running = procs.iter().map(Path::new).find(|p| p.starts_with(path))?;
    let name = running.file_name().map_or_else(|| running.display().to_string(), |n| n.to_string_lossy().into_owned());
    Some(format!("{name} runs from here: quit it first"))
}

/// The `"key": value` pairs of a JSON text, at any depth and in order: string values without
/// their quotes, other values as written, objects and arrays as `""` (their own pairs follow).
/// Enough for the few flat facts read from tools' own files, without a JSON library.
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

/// A JSON string's text up to its closing quote, and what follows that quote.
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
