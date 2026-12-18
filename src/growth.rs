//! Sizes from the last runs, kept next to history.log, so the next run can say what grew fast in
//! between: a program writing logs every second fills a disk in days, and nobody looks until it is
//! full. Only folders that grow on their own are followed (app caches, logs, temp, browser
//! copies); build files, the Trash, downloads and leftovers grow because you did something, and
//! so do download caches: `brew upgrade` adds gigabytes in a minute, and that is no runaway.

use crate::model::{Category, human, tilde};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "sizes.tsv";
/// A size older than this says nothing about today.
const KEEP_SECS: u64 = 30 * 86_400;
const GB: u64 = 1_000_000_000;
/// The most lines a report shows; the rest is the same story.
const SHOWN: usize = 5;

/// One folder's size, and when it was measured.
pub struct Seen {
    pub path: PathBuf,
    pub bytes: u64,
    pub at: u64,
}

impl Seen {
    pub fn now(path: &Path, bytes: u64) -> Self {
        Self { path: path.to_path_buf(), bytes, at: now() }
    }
}

/// A folder that grew fast since it was last measured.
pub struct Grown {
    pub path: PathBuf,
    pub bytes: u64,
    pub grew: u64,
    pub secs: u64,
}

pub fn tracked(category: Category) -> bool {
    matches!(category, Category::App | Category::System | Category::Browser)
}

/// Worth a line: grew by 1 GB or more, at 1 GB a day or faster. A cache filling up over a month,
/// or a browser cache after a day of video, stays below it; a runaway log never does.
fn is_anomaly(grew: u64, secs: u64) -> bool {
    grew >= GB && u128::from(grew) * 86_400 >= u128::from(GB) * u128::from(secs)
}

/// path → (measured at, bytes).
type Sizes = HashMap<PathBuf, (u64, u64)>;

/// Compares what this run measured with the sizes kept from earlier runs, keeps the new sizes,
/// and returns what grew fast, biggest first. Never fails: a snapshot that can't be read or
/// written only means no report.
pub fn check(home: &Path, seen: Vec<Seen>) -> Vec<Grown> {
    if seen.is_empty() {
        return Vec::new();
    }
    let file = crate::platform::data_dir(home).join(FILE);
    let mut sizes = load(&file);
    let grown = compare(&sizes, &seen);
    for s in seen {
        // A size measured before the folder was cleaned must not replace the zero cleaning left.
        if sizes.get(&s.path).is_none_or(|&(at, _)| s.at > at) {
            sizes.insert(s.path, (s.at, s.bytes));
        }
    }
    save(&file, &sizes);
    grown
}

/// After a cleanup: what went is empty now, so growing back is measured from zero.
pub fn cleaned(home: &Path, paths: &[PathBuf]) {
    let file = crate::platform::data_dir(home).join(FILE);
    let mut sizes = load(&file);
    let now = now();
    let mut changed = false;
    for path in paths {
        if let Some(entry) = sizes.get_mut(path) {
            *entry = (now, 0);
            changed = true;
        }
    }
    if changed {
        save(&file, &sizes);
    }
}

fn compare(before: &Sizes, seen: &[Seen]) -> Vec<Grown> {
    let mut grown: Vec<Grown> = seen
        .iter()
        .filter_map(|s| {
            let &(at, bytes) = before.get(&s.path)?;
            let secs = s.at.checked_sub(at).filter(|&d| d > 0)?;
            let grew = s.bytes.saturating_sub(bytes);
            is_anomaly(grew, secs).then(|| Grown { path: s.path.clone(), bytes: s.bytes, grew, secs })
        })
        .collect();
    grown.sort_by(|a, b| b.grew.cmp(&a.grew).then_with(|| a.path.cmp(&b.path)));
    grown.dedup_by(|a, b| a.path == b.path);
    grown
}

pub fn print(grown: &[Grown], home: &Path) {
    if grown.is_empty() {
        return;
    }
    println!("\nGrew fast since the last run:");
    for g in grown.iter().take(SHOWN) {
        let grew = format!("+{}", human(g.grew));
        println!("  {grew:>10}  in {:<8} {} (now {})", span(g.secs), tilde(&g.path, home), human(g.bytes));
    }
    println!("Not you? Something keeps writing there: `pureko watch` shows what, while it happens.");
}

fn span(secs: u64) -> String {
    match secs {
        s if s < 3600 => format!("{} min", (s / 60).max(1)),
        s if s < 2 * 86_400 => format!("{} h", s / 3600),
        s => format!("{} days", s / 86_400),
    }
}

/// `secs\tbytes\tpath` per line; a path may hold tabs (it is the rest of the line), never a newline.
fn load(file: &Path) -> Sizes {
    let Ok(text) = fs::read_to_string(file) else { return Sizes::new() };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let at = parts.next()?.parse().ok()?;
            let bytes = parts.next()?.parse().ok()?;
            Some((PathBuf::from(parts.next()?), (at, bytes)))
        })
        .collect()
}

fn save(file: &Path, sizes: &Sizes) {
    let now = now();
    let mut text = String::new();
    for (path, &(at, bytes)) in sizes {
        let Some(path) = path.to_str() else { continue };
        if now.saturating_sub(at) > KEEP_SECS || path.contains(['\n', '\r']) {
            continue;
        }
        let _ = writeln!(text, "{at}\t{bytes}\t{path}");
    }
    let Some(dir) = file.parent() else { return };
    // Written aside, then renamed: a run killed halfway leaves the old sizes, never half a file.
    let aside = dir.join(format!("{FILE}.new"));
    if fs::create_dir_all(dir).is_ok() && fs::write(&aside, text).is_ok() {
        let _ = fs::rename(&aside, file);
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(path: &str, bytes: u64, at: u64) -> Seen {
        Seen { path: PathBuf::from(path), bytes, at }
    }

    #[test]
    fn only_fast_big_growth_counts() {
        let day = 86_400;
        let before: Sizes = [
            (PathBuf::from("/logs"), (0, 10_000_000)),
            (PathBuf::from("/cache"), (0, 1_000_000_000)),
            (PathBuf::from("/slow"), (0, 0)),
            (PathBuf::from("/cleaned"), (day, 0)),
        ]
        .into();
        let now = [
            seen("/logs", 6 * GB, day / 4),     // +6 GB in 6 h: a runaway log
            seen("/cache", 1_400_000_000, day), // +400 MB in a day: a cache doing its job
            seen("/slow", 3 * GB, 10 * day),    // +3 GB over 10 days
            seen("/cleaned", 9 * GB, day / 2),  // measured before it was cleaned: stale
            seen("/new", 50 * GB, day),         // nothing to compare with
        ];
        let grown = compare(&before, &now);
        assert_eq!(grown.len(), 1);
        assert_eq!(grown[0].path, PathBuf::from("/logs"));
        assert_eq!(span(grown[0].secs), "6 h");
    }

    #[test]
    fn download_caches_are_not_followed() {
        assert!(!tracked(Category::Cache), "`brew upgrade` adding 3 GB is no runaway");
        assert!(tracked(Category::App) && tracked(Category::System));
    }

    #[test]
    fn sizes_survive_a_round_trip() {
        let home = crate::testing::TempHome::new("growth");
        let file = home.path().join("sizes.tsv");
        let now = now();
        let sizes: Sizes =
            [(PathBuf::from("/a\tb"), (now, 7)), (PathBuf::from("/old"), (now - KEEP_SECS - 1, 7)), (PathBuf::from("/x\ny"), (now, 7))]
                .into();
        save(&file, &sizes);
        let back = load(&file);
        assert_eq!(back.len(), 1, "too old and unwritable paths are dropped");
        assert_eq!(back.get(Path::new("/a\tb")), Some(&(now, 7)));
    }
}
