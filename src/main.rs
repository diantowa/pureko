//! pureko (プレコ, the pleco / ikan sapu-sapu): eats the junk off a macOS dev machine's disk.

mod clean;
mod guard;
mod model;
mod scan;
mod size;
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use model::{Action, Category, Item, human};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Find and remove build artifacts, package caches, app caches, system junk, browser signing
/// clones, the Trash and old installers.
///
/// With no flags: one screen that fills in while scanning; `enter`, `y` cleans.
#[derive(Parser)]
#[command(name = "pureko", version)]
struct Cli {
    /// Only show what would be cleaned; delete nothing.
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Clean every item that isn't blocked, without prompts.
    #[arg(short, long, conflicts_with = "dry_run")]
    yes: bool,

    /// Limit to these categories (comma-separated).
    #[arg(short, long, value_enum, value_delimiter = ',')]
    only: Vec<Category>,

    /// Where to look for project build artifacts (repeatable). Default: your home folder.
    #[arg(short, long = "root", value_name = "DIR")]
    roots: Vec<PathBuf>,

    /// How many items to clean at the same time. Default: number of CPU cores.
    #[arg(short, long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=64))]
    jobs: Option<u16>,

    /// Treat a project as junk only after this many idle days.
    #[arg(short, long, default_value_t = 14, value_name = "DAYS")]
    min_idle: u64,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pureko: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
    let categories = if cli.only.is_empty() { Category::ALL.to_vec() } else { cli.only.clone() };
    let roots = if cli.roots.is_empty() { vec![home.clone()] } else { cli.roots.clone() };
    let user_dir = scan::user_dir();
    let ctx = Arc::new(scan::Ctx {
        home: home.clone(),
        roots,
        min_idle: Duration::from_secs(cli.min_idle * 86_400),
        user_dir: user_dir.clone(),
        procs: scan::processes(),
    });
    let found = scan::start(ctx, &categories);

    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let chosen: Vec<Item> = if interactive && !cli.yes && !cli.dry_run {
        match ui::choose(&found, &categories, size::free_space(&home))? {
            Some(chosen) => chosen,
            None => {
                println!("Cancelled, nothing deleted.");
                return Ok(());
            }
        }
    } else {
        status_line("scanning…");
        let mut items = scan::collect(&found);
        // Without a terminal sudo can't ask for a password, so these would only fail.
        for item in items.iter_mut().filter(|i| matches!(i.action, Action::AdminEmpty)) {
            item.blocked.get_or_insert_with(|| "needs sudo: run pureko in a terminal".to_string());
        }
        clear_line();
        if items.is_empty() {
            println!("Nothing to clean. 🐟");
            return Ok(());
        }
        print_blocked(&items);
        print_preview(&items);
        if !cli.yes {
            if !cli.dry_run {
                println!("\nNot a terminal: preview only. Run `pureko --yes` to clean everything above.");
            }
            return Ok(());
        }
        items.into_iter().filter(|i| i.blocked.is_none() && i.category.preselect()).collect()
    };

    if chosen.is_empty() {
        println!("Nothing selected.");
        return Ok(());
    }
    let before = size::free_space(&home);
    let guard = guard::Guard::new(&home, user_dir.as_deref());
    let count = chosen.len();
    let jobs = cli.jobs.map_or_else(|| std::thread::available_parallelism().map_or(4, usize::from), usize::from);
    let state = Mutex::new(Live { done: 0, running: Vec::new(), asked_sudo: false });
    let failures = clean::run(&chosen, &guard, jobs, |p| {
        let Ok(mut s) = state.lock() else { return };
        match p {
            clean::Progress::Start(item) => {
                if matches!(item.action, Action::AdminEmpty) && !s.asked_sudo {
                    s.asked_sudo = true;
                    clear_line();
                    eprintln!("System crash reports belong to root: sudo may ask for your password.");
                }
                s.running.push(item.label.clone());
            }
            clean::Progress::Done(item, error) => {
                s.done += 1;
                s.running.retain(|l| *l != item.label);
                clear_line();
                match error {
                    None => println!("  ✓ {:>10}  {}", item.size(), item.label),
                    Some(e) => println!("  ✗ {:>10}  {}: {e}", item.size(), item.label),
                }
            }
        }
        let running = s.running.join(", ");
        status_line(&format!("[{}/{count}] {} running: {running}", s.done, s.running.len()));
    });
    clear_line();

    let done = count - failures;
    match (before, size::free_space(&home)) {
        (Some(b), Some(a)) => println!(
            "Cleaned {done}/{count} items. Free space {} → {} (+{}).",
            human(b),
            human(a),
            human(a.saturating_sub(b))
        ),
        _ => println!("Cleaned {done}/{count} items."),
    }
    if failures > 0 {
        anyhow::bail!("{failures} items failed");
    }
    Ok(())
}

/// What the progress line shows while cleaning.
struct Live {
    done: usize,
    running: Vec<String>,
    asked_sudo: bool,
}

fn print_preview(items: &[Item]) {
    let mut current = None;
    for item in items.iter().filter(|i| i.blocked.is_none()) {
        if current != Some(item.category) {
            current = Some(item.category);
            println!("\n{} ({})", item.category.title(), item.category.hint());
        }
        println!("{item}");
    }
    let total: u64 =
        items.iter().filter(|i| i.blocked.is_none() && i.category.preselect()).map(|i| i.bytes).sum();
    println!("\nTotal: up to {} (installers are listed, but only cleaned when picked)", human(total));
}

fn print_blocked(items: &[Item]) {
    let blocked: Vec<&Item> = items.iter().filter(|i| i.blocked.is_some()).collect();
    if blocked.is_empty() {
        return;
    }
    println!("Skipped for now:");
    for item in blocked {
        println!("  {:>10}  {} ({})", item.size(), item.label, item.blocked.as_deref().unwrap_or(""));
    }
}

/// Erases the progress line (on a terminal; elsewhere there is none).
fn clear_line() {
    if std::io::stderr().is_terminal() {
        eprint!("\r\x1b[K");
    }
}

/// Rewrites one stderr line in place. Cut to the terminal width: a wrapped line can't be
/// erased by `\r`, and leaves blank rows behind.
fn status_line(text: &str) {
    if !std::io::stderr().is_terminal() {
        return;
    }
    let width = ratatui::crossterm::terminal::size().map_or(80, |(w, _)| usize::from(w));
    let line: String = text.chars().take(width.saturating_sub(1)).collect();
    eprint!("\r\x1b[K{line}");
    let _ = std::io::stderr().flush();
}
