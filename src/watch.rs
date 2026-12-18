//! `pureko watch`: free space, what grows and which program writes it, while it happens. For a
//! disk that fills up by itself (a program logging every second): run it, see the place and the
//! program, and cut the log on the spot. It only looks; nothing goes without a yes.

use crate::clean;
use crate::guard::Guard;
use crate::history::History;
use crate::model::{Action, Category, Item, human, printable, tilde};
use crate::platform;
use crate::scan::{agent_log_dirs, children, is_real_dir};
use crate::size::disk_usage;
use anyhow::Result;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Growth below this in one look is a program doing its job.
const SHOWN: u64 = 1_000_000;
/// How many growing places one look lists.
const TOP: usize = 3;
/// A log that grew this much while watched is worth an offer to cut it.
const OFFER: u64 = 100_000_000;
/// Space held by deleted files worth a line when watching begins. System services always hold
/// some (half a GB on a Mac is usual), and those can't be quit.
const HELD: u64 = 1_000_000_000;
/// Held space growing this much while watched: a deleted file something still writes to.
const HELD_GROWTH: u64 = 100_000_000;
/// A drop in free space that no watched place explains, worth a line.
const UNEXPLAINED: u64 = 1_000_000_000;

pub struct Options {
    pub every: Duration,
    /// Stop after this long and sum up (for scripts and agents); `None` runs until Ctrl-C.
    pub stop_after: Option<Duration>,
    /// May ask before cutting a log: a terminal, without -n.
    pub ask: bool,
    pub interactive: bool,
}

struct Writer {
    program: String,
    pid: u32,
    bytes: u64,
}

/// One look at the disk.
#[derive(Default)]
struct Look {
    free: Option<u64>,
    /// Watched places and their size.
    sizes: HashMap<PathBuf, u64>,
    /// Files open for writing, by path.
    writers: HashMap<PathBuf, Writer>,
    /// Deleted files still open: path → (program, bytes).
    held: HashMap<PathBuf, (String, u64)>,
    /// Open files could be listed at all.
    sees_programs: bool,
}

impl Look {
    fn take(home: &Path) -> Self {
        let places = places(home);
        let (sizes, files) =
            rayon::join(|| places.par_iter().map(|p| (p.clone(), disk_usage(p))).collect::<HashMap<_, _>>(), platform::open_files);
        let mut look = Self { free: platform::free_space(home), sizes, sees_programs: files.is_some(), ..Self::default() };
        for file in files.unwrap_or_default() {
            if file.deleted {
                look.held.entry(file.path).or_insert((file.program, file.bytes));
            } else if file.writing {
                let writer = look.writers.entry(file.path).or_insert(Writer { program: file.program, pid: file.pid, bytes: 0 });
                writer.bytes = writer.bytes.max(file.bytes);
            }
        }
        look
    }

    fn held(&self) -> u64 {
        self.held.values().map(|(_, bytes)| bytes).sum()
    }
}

/// Where things grow on their own: each app's caches and logs, Electron apps' logs, AI agents'
/// logs and the temp folder. Listed again at every look, so a folder made meanwhile is seen.
pub fn places(home: &Path) -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    for rel in platform::APP_CACHES.iter().chain(platform::APP_LOGS) {
        places.extend(children(&home.join(rel)).into_iter().filter(|(name, _)| !platform::is_system_entry(name)).map(|(_, path)| path));
    }
    for rel in platform::APP_DATA {
        places.extend(
            children(&home.join(rel))
                .into_iter()
                .filter(|(name, _)| !platform::is_system_entry(name))
                .map(|(_, app)| app.join("logs"))
                .filter(|p| is_real_dir(p)),
        );
    }
    places.extend(agent_log_dirs(home).into_iter().map(|(_, path)| path));
    // Expand $TMPDIR per entry so TCC-protected Apple daemon temp folders are skipped.
    if let Some(temp) = platform::canonicalize(&std::env::temp_dir()).ok().filter(|t| is_real_dir(t)) {
        places.extend(children(&temp).into_iter().filter(|(name, _)| !platform::is_system_entry(name)).map(|(_, path)| path));
    }
    places.sort();
    places.dedup();
    places
}

/// A place (or a file outside every place) that grew in the last look.
struct Grower {
    path: PathBuf,
    grew: u64,
    /// Since watching began.
    total: u64,
    writer: Option<String>,
}

pub fn run(home: &Path, guard: &Guard, opts: &Options) -> Result<()> {
    let start = Instant::now();
    let mut prev = Look::take(home);
    let mut first: HashMap<PathBuf, u64> = HashMap::new();
    remember(&mut first, &prev);
    let mut asked: HashSet<PathBuf> = HashSet::new();
    let mut history = None;

    let until = match opts.stop_after {
        Some(limit) => format!("for {}", clock(limit)),
        None => "until Ctrl-C".to_string(),
    };
    println!("Watching {} places every {} s, {until}. Free: {}.", prev.sizes.len(), opts.every.as_secs(), free(prev.free));
    if !prev.sees_programs {
        println!("Which program writes can't be seen on {}: places only.", platform::TEXT.os);
    }
    let mut held_said = prev.held();
    if held_said >= HELD {
        print_held(&prev);
    }

    // When the last look began: a look takes a moment (lsof, sizing), and the next is due a
    // whole interval after it began, not after it ended.
    let mut looked = start;
    loop {
        let mut pause = opts.every.saturating_sub(looked.elapsed());
        if let Some(limit) = opts.stop_after {
            let left = limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            pause = pause.min(left);
        }
        std::thread::sleep(pause);
        looked = Instant::now();
        let now = Look::take(home);
        println!("{:>8}  free {}  {}", clock(looked - start), free(now.free), change(prev.free, now.free));

        let growers = growers(&first, &prev, &now);
        for g in growers.iter().take(TOP) {
            let since = if g.total > g.grew { format!(", +{} since watching began", human(g.total)) } else { String::new() };
            let who = g.writer.as_ref().map(|w| format!(" · {w}")).unwrap_or_default();
            println!("{:>8}  {:>10}  {}{who}{since}", "", format!("+{}", human(g.grew)), tilde(&g.path, home));
        }
        let explained: u64 = growers.iter().map(|g| g.grew).sum::<u64>() + now.held().saturating_sub(prev.held());
        if let (Some(before), Some(after)) = (prev.free, now.free) {
            let drop = before.saturating_sub(after);
            if drop >= UNEXPLAINED && explained < drop / 2 {
                println!("{:>8}  −{} is not in the places watched: `pureko diy` shows what takes space", "", human(drop - explained));
            }
        }
        if now.held() >= held_said + HELD_GROWTH {
            print_held(&now);
            held_said = now.held();
        }

        for (path, writer) in &now.writers {
            let grew = writer.bytes.saturating_sub(first.get(path).copied().unwrap_or(writer.bytes));
            if grew < OFFER || !is_log(path) || !asked.insert(path.clone()) {
                continue;
            }
            if offer(path, writer, grew, home, guard, opts, &mut history)? {
                first.insert(path.clone(), 0);
            }
        }
        remember(&mut first, &now);
        prev = now;
    }
    summary(&first, &prev, start.elapsed(), home);
    Ok(())
}

/// The size a place or file had when it was first seen: growth since watching began counts from it.
fn remember(first: &mut HashMap<PathBuf, u64>, look: &Look) {
    for (path, &bytes) in &look.sizes {
        first.entry(path.clone()).or_insert(bytes);
    }
    for (path, writer) in &look.writers {
        first.entry(path.clone()).or_insert(writer.bytes);
    }
}

/// What grew since the last look by `SHOWN` or more, biggest first: watched places, and files
/// open for writing outside them (a program can write anywhere).
fn growers(first: &HashMap<PathBuf, u64>, prev: &Look, now: &Look) -> Vec<Grower> {
    let since = |path: &Path, bytes: u64| bytes.saturating_sub(first.get(path).copied().unwrap_or(bytes));
    let mut out: Vec<Grower> = now
        .sizes
        .iter()
        .filter_map(|(path, &bytes)| {
            let grew = bytes.saturating_sub(*prev.sizes.get(path)?);
            (grew >= SHOWN).then(|| Grower { path: path.clone(), grew, total: since(path, bytes), writer: writer_in(path, prev, now) })
        })
        .collect();
    out.extend(now.writers.iter().filter(|(path, _)| !now.sizes.keys().any(|place| path.starts_with(place))).filter_map(
        |(path, writer)| {
            let grew = writer.bytes.saturating_sub(prev.writers.get(path)?.bytes);
            let who = format!("{} (pid {})", printable(&writer.program), writer.pid);
            (grew >= SHOWN).then(|| Grower { path: path.clone(), grew, total: since(path, writer.bytes), writer: Some(who) })
        },
    ));
    out.sort_by(|a, b| b.grew.cmp(&a.grew).then_with(|| a.path.cmp(&b.path)));
    out
}

/// The program writing inside `place`: the one whose file grew most since the last look.
fn writer_in(place: &Path, prev: &Look, now: &Look) -> Option<String> {
    let grew = |path: &Path, w: &Writer| w.bytes.saturating_sub(prev.writers.get(path).map_or(w.bytes, |p| p.bytes));
    let (path, writer) =
        now.writers.iter().filter(|(path, _)| path.starts_with(place)).max_by_key(|(path, w)| (grew(path, w), w.bytes, path.as_path()))?;
    let file = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    Some(printable(&format!("{} writes {file}", writer.program)))
}

/// A log by its name or its folder; never a database or a lock, which a program can't lose.
pub fn is_log(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_lowercase) else { return false };
    let data = [".db", "-wal", "-shm", "-journal", ".sqlite", ".sqlite3", ".ldb", ".lock", ".pid"].iter().any(|e| name.ends_with(e));
    let in_logs = path.parent().is_some_and(|p| {
        p.components().any(|c| c.as_os_str().to_str().is_some_and(|c| matches!(c.to_lowercase().as_str(), "log" | "logs")))
    });
    !data && (name.ends_with(".log") || name.contains(".log.") || in_logs)
}

/// Asks to cut a log that keeps growing (a terminal), or says how (no terminal). True if cut.
fn offer(
    path: &Path,
    writer: &Writer,
    grew: u64,
    home: &Path,
    guard: &Guard,
    opts: &Options,
    history: &mut Option<History>,
) -> Result<bool> {
    let (shown, program) = (tilde(path, home), printable(&writer.program));
    if !opts.ask {
        println!("{:>8}  {shown} grew {} while watched; {program} writes it.", "", human(grew));
        println!("{:>8}  Cut it from `pureko watch` in a terminal, or quit {program}.", "");
        return Ok(false);
    }
    print!(
        "\n{shown} grew {} while watched, and {program} keeps writing to it.\nCut it to nothing? What it logged so far is lost. [y/N] ",
        human(grew)
    );
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim(), "y" | "Y" | "yes") {
        println!("Left alone.\n");
        return Ok(false);
    }
    let mut item = Item::new(Category::Picked, format!("{program} log"), path.to_path_buf(), Action::Logs);
    item.bytes = writer.bytes;
    // Picked by you at the prompt, so the hand-pick rules: anywhere in your home but your keys.
    let result = guard.check_pick(path).and_then(|()| clean::cut(path));
    let error = result.as_ref().err().map(|e| format!("{e:#}"));
    history.get_or_insert_with(|| History::open(home, opts.interactive)).record(&item, error.as_deref());
    match error {
        None => println!("✓ Cut: {} freed. {program} goes on writing to it.\n", human(writer.bytes)),
        Some(e) => println!("✗ {e}\n"),
    }
    Ok(result.is_ok())
}

fn print_held(look: &Look) {
    let mut by: HashMap<&str, u64> = HashMap::new();
    for (program, bytes) in look.held.values() {
        *by.entry(program).or_default() += bytes;
    }
    let mut by: Vec<(&str, u64)> = by.into_iter().collect();
    by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let who: Vec<String> = by.iter().take(TOP).map(|(p, b)| format!("{} {}", printable(p), human(*b))).collect();
    println!("Held by deleted files still open: {} ({}). It comes back when they quit.", human(look.held()), who.join(", "));
}

fn summary(first: &HashMap<PathBuf, u64>, last: &Look, took: Duration, home: &Path) {
    let mut grew: Vec<(&PathBuf, u64)> = last
        .sizes
        .iter()
        .map(|(p, &b)| (p, b))
        .chain(last.writers.iter().filter(|(p, _)| !last.sizes.keys().any(|place| p.starts_with(place))).map(|(p, w)| (p, w.bytes)))
        .filter_map(|(p, b)| Some((p, b.saturating_sub(*first.get(p)?))))
        .filter(|&(_, g)| g >= SHOWN)
        .collect();
    grew.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    println!("\nWatched for {}. Free space now {}.", clock(took), free(last.free));
    if grew.is_empty() {
        println!("Nothing watched grew by {} or more.", human(SHOWN));
        return;
    }
    println!("Grew most:");
    for (path, g) in grew.iter().take(5) {
        println!("  {:>10}  {}", format!("+{}", human(*g)), tilde(path, home));
    }
}

fn free(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "?".to_string(), human)
}

/// `−120.0 MB` when free space dropped, `+1.0 GB` when it rose.
fn change(before: Option<u64>, after: Option<u64>) -> String {
    match (before, after) {
        (Some(b), Some(a)) if a < b => format!("−{}", human(b - a)),
        (Some(b), Some(a)) if a > b => format!("+{}", human(a - b)),
        _ => String::new(),
    }
}

/// `0:10`, `12:05`, `1:02:03`.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_by_its_name_or_folder() {
        assert!(is_log(Path::new("/h/Library/Application Support/Antigravity/logs/20261216T1/main.log")));
        assert!(is_log(Path::new("/h/Library/Logs/Foo/output.txt")));
        assert!(is_log(Path::new("/h/.app/server.log.1")));
        assert!(!is_log(Path::new("/h/.gemini/antigravity-cli/conversations/x.db-wal")));
        assert!(!is_log(Path::new("/h/.app/logs/state.db")));
        assert!(!is_log(Path::new("/h/Projects/notes.txt")));
    }

    fn writer(program: &str, bytes: u64) -> Writer {
        Writer { program: program.to_string(), pid: 9, bytes }
    }

    #[test]
    fn growth_is_put_on_its_place_and_its_writer() {
        let logs = PathBuf::from("/h/Library/Logs/Antigravity");
        let main = logs.join("main.log");
        let stray = PathBuf::from("/h/Downloads/dump.bin");
        let prev = Look {
            sizes: [(logs.clone(), 10_000_000)].into(),
            writers: [(main.clone(), writer("Antigravity", 9_000_000)), (stray.clone(), writer("curl", 0))].into(),
            ..Look::default()
        };
        let now = Look {
            sizes: [(logs.clone(), 60_000_000)].into(),
            writers: [(main.clone(), writer("Antigravity", 59_000_000)), (stray.clone(), writer("curl", 3_000_000))].into(),
            ..Look::default()
        };
        let first = [(logs.clone(), 0), (main, 0), (stray.clone(), 0)].into();
        let grown = growers(&first, &prev, &now);
        assert_eq!(grown.len(), 2);
        assert_eq!(grown[0].path, logs);
        assert_eq!(grown[0].grew, 50_000_000);
        assert_eq!(grown[0].total, 60_000_000);
        assert_eq!(grown[0].writer.as_deref(), Some("Antigravity writes main.log"));
        assert_eq!(grown[1].path, stray, "a file written outside every place still shows");
        assert_eq!(grown[1].writer.as_deref(), Some("curl (pid 9)"));
    }

    #[test]
    fn plain_clock_and_changes() {
        assert_eq!(clock(Duration::from_secs(70)), "1:10");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(change(Some(2_000_000_000), Some(1_880_000_000)), "−120.0 MB");
        assert_eq!(change(Some(1), Some(1)), "");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn places_skips_apple_tcc_folders() {
        let home = crate::testing::TempHome::new("watch-skip-apple");
        let music_cache = home.dir("Library/Caches/com.apple.Music");
        let amp_cache = home.dir("Library/Caches/com.apple.AMPLibraryAgent");
        let music_logs = home.dir("Library/Application Support/Music/logs");
        let app_cache = home.dir("Library/Caches/com.example.App");
        let app_logs = home.dir("Library/Application Support/Example/logs");

        let watched = places(home.path());
        assert!(!watched.contains(&music_cache));
        assert!(!watched.contains(&amp_cache));
        assert!(!watched.contains(&music_logs));
        assert!(watched.contains(&app_cache));
        assert!(watched.contains(&app_logs));
    }
}
