//! pureko (プレコ, the pleco / ikan sapu-sapu): eats the junk off a dev machine's disk.

mod aside;
mod check;
mod clean;
mod config;
mod diy;
mod growth;
mod guard;
mod history;
mod hook;
mod json;
mod logo;
mod menu;
mod model;
mod monitor;
mod palette;
mod platform;
mod scan;
mod setup;
mod size;
mod skill;
#[cfg(test)]
mod testing;
mod trace;
mod ui;
mod uninstall;
mod update;
mod usage;
mod watch;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use menu::{MenuChoice, Mode};
use model::{Action, Category, Item, human};
use scan::Stream;
use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ui::Exit;

/// Frees disk space on your computer.
///
/// Run it with no options: pick what to free up from the first screen. Look around freely
/// (press ? for help); nothing is deleted until you confirm.
#[derive(Parser)]
#[command(name = "pureko", version, after_help = platform::TEXT.examples)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,

    /// Only show what would be cleaned; delete nothing.
    #[arg(short = 'n', long, global = true)]
    dry_run: bool,

    /// One JSON object per preview (dev, junk, trace), for scripts and AI agents.
    #[arg(long, conflicts_with = "yes", global = true)]
    json: bool,

    /// Clean every item that is selected by default, without prompts.
    #[arg(short, long, conflicts_with = "dry_run", global = true)]
    yes: bool,

    /// Limit to these categories (comma-separated).
    #[arg(short, long, value_enum, value_delimiter = ',', global = true)]
    only: Vec<Category>,

    /// Where to look for project build files (repeatable). Default: your home folder.
    #[arg(short, long = "root", value_name = "DIR", global = true)]
    roots: Vec<PathBuf>,

    /// How many items to clean at the same time. Default: number of CPU cores.
    #[arg(short, long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=64), global = true)]
    jobs: Option<u16>,

    /// Treat a project as left alone after this many idle days (default from config: 7).
    #[arg(short, long, value_name = "DAYS", global = true)]
    min_idle: Option<u64>,

    /// Keep unused Rust build artifacts newer than this many days when trimming active projects (default from config: 7).
    #[arg(long, value_name = "DAYS", global = true)]
    keep_builds: Option<u64>,
}

#[derive(Clone, Subcommand)]
enum Cmd {
    /// Old build files from projects you left alone.
    Dev,
    /// Caches, system and browser leftovers, the Trash or Recycle Bin, old installers.
    Junk,
    /// Remove apps and what they leave behind.
    Uninstall,
    /// Browse your folders and mark what goes yourself, at your own risk.
    Diy {
        /// Where to start. Default: your home folder.
        dir: Option<PathBuf>,
    },
    /// Everything an app, or what is left of one, keeps on this Mac (macOS only for now).
    Trace {
        /// An app name ("Zoom"), a bundle id (us.zoom.xos) or a path to an .app.
        query: String,
    },
    /// Move these to the Trash or Recycle Bin: paths, or targets from trace.
    Trash {
        #[arg(required = true, value_name = "TARGET")]
        targets: Vec<String>,
        /// Allow targets marked ⚠ (only needed with delete).
        #[arg(long)]
        risky: bool,
    },
    /// Delete these for good, no undo: paths, or targets from trace.
    Delete {
        #[arg(required = true, value_name = "TARGET")]
        targets: Vec<String>,
        /// Allow targets marked ⚠: the user agreed to lose them.
        #[arg(long)]
        risky: bool,
    },
    /// See free space, what grows and which program writes it, while it happens.
    ///
    /// For a disk that fills up by itself (an app logging every second). Offers to cut a log
    /// that keeps growing; nothing goes without a yes. Ctrl-C stops it.
    Watch {
        /// Seconds between looks.
        #[arg(long, default_value_t = 10, value_name = "SECS", value_parser = clap::value_parser!(u64).range(2..=3600))]
        every: u64,
        /// Stop after this many seconds and sum up (for scripts and AI agents).
        #[arg(long = "for", value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
        stop_after: Option<u64>,
    },
    /// Teach your AI agents (Claude Code, Codex, ...) to use pureko safely.
    Skill {
        /// Take the skill (and Claude Code hook, if installed) away again.
        #[arg(long)]
        remove: bool,
        /// Also install Claude Code's SessionStart check hook and `ask` permission guardrails.
        #[arg(long, conflicts_with_all = ["remove", "remove_hook", "save_usage"])]
        hook: bool,
        /// Remove only the Claude Code hook and `ask` guardrails, keeping SKILL.md.
        #[arg(long, conflicts_with_all = ["remove", "save_usage"])]
        remove_hook: bool,
        /// Extract & merge counts-only skill usage from local Claude/Codex logs into skill-usage.json.
        #[arg(long, conflicts_with_all = ["remove", "hook", "remove_hook"])]
        save_usage: bool,
    },
    /// Fast, low-memory disk health check (silent when normal; `--json` or `--hook`).
    Check {
        /// Output a short session reminder + any alerts for Claude Code's SessionStart hook.
        #[arg(long, conflicts_with = "json")]
        hook: bool,
    },
    /// Cut an actively-written log file to 0 bytes in place so its writer keeps going.
    Cut {
        /// Path to the active log file to truncate.
        #[arg(value_name = "FILE")]
        file: String,
    },
    /// Opt-in scheduled disk checks via the OS scheduler (0 KB RAM when idle; macOS and Linux).
    Monitor {
        /// `on`, `off`, `status` (default), or `run` (one check pass).
        #[arg(value_enum, default_value_t = monitor::MonitorAction::Status)]
        action: monitor::MonitorAction,
    },
    /// Check for a newer release, or download and install it (macOS and Linux).
    Update {
        /// Only check whether a newer version is out; download nothing.
        #[arg(long)]
        check: bool,
        /// Install a specific release (for example v0.4.0) instead of the latest.
        #[arg(long, value_name = "VERSION")]
        version: Option<String>,
    },
    /// View or change settings in ~/.config/pureko/config.toml.
    Config {
        /// `[get <key>]` or `<key> <value>` (omit to show all settings).
        args: Vec<String>,
    },
    /// Run the short guided setup (explanation level, AI agents, safety window).
    Setup,
    /// List, restore or purge sign-in data that pureko set aside (macOS and Linux).
    Restore {
        /// Item number, id, or original path from `pureko restore` (omit to list).
        target: Option<String>,
        /// Restore every set-aside item.
        #[arg(long, conflicts_with = "target")]
        all: bool,
        /// Delete set-aside items for good right now to free their disk space.
        #[arg(long, conflicts_with = "all")]
        purge: bool,
    },
}

const DEV: [Category; 1] = [Category::Dev];
const JUNK: [Category; 8] = [
    Category::Cache,
    Category::App,
    Category::System,
    Category::Browser,
    Category::Trash,
    Category::Installers,
    Category::Agents,
    Category::Leftovers,
];

/// Leftovers are of apps, which only a Mac lists so far.
fn on_this_system(of: &[Category]) -> Vec<Category> {
    of.iter().copied().filter(|c| platform::HAS_APPS || *c != Category::Leftovers).collect()
}

/// Uninstalling and tracing apps only exist on a Mac so far.
fn no_apps_yet(what: &str) -> Result<()> {
    anyhow::ensure!(platform::HAS_APPS, "`pureko {what}` is not on {} yet", platform::TEXT.os);
    Ok(())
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

/// How a screen opened from the menu ended.
enum Flow {
    /// Back to the menu.
    Back,
    /// Leave pureko, nothing done.
    Quit,
    /// Something was cleaned (or the run was non-interactive): done.
    Finished,
}

struct Env {
    cli: Cli,
    home: PathBuf,
    user_dir: Option<PathBuf>,
    ctx: Arc<scan::Ctx>,
    interactive: bool,
    cfg: config::Config,
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    if cli.json
        && !matches!(
            cli.cmd,
            None | Some(
                Cmd::Dev
                    | Cmd::Junk
                    | Cmd::Trace { .. }
                    | Cmd::Update { check: true, .. }
                    | Cmd::Config { .. }
                    | Cmd::Restore { target: None, all: false, purge: false }
                    | Cmd::Check { hook: false }
                    | Cmd::Skill { save_usage: true, .. }
                    | Cmd::Monitor { action: monitor::MonitorAction::Status }
            )
        )
    {
        anyhow::bail!(
            "--json is only for previews (pureko, dev, junk), trace, config, `restore` list, `check`, `skill --save-usage`, `monitor status`, and `update --check`"
        );
    }
    let home = platform::home()?;
    // Expire any past-due set-aside items opportunistically (no daemon; 1 stat when empty).
    aside::purge_expired(&home);

    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    match &cli.cmd {
        Some(Cmd::Skill { save_usage: true, .. }) => return usage::run_cli(&home, cli.json),
        Some(Cmd::Skill { remove, hook, remove_hook, .. }) => return skill::run(&home, *remove, *hook, *remove_hook),
        Some(Cmd::Update { check, version }) => return update::run(&home, *check, version.as_deref(), cli.json),
        Some(Cmd::Config { args }) => return config::run_cli(&home, args, cli.json),
        Some(Cmd::Setup) => return setup::run(&home, interactive),
        Some(Cmd::Check { hook }) => {
            let cfg = config::load(&home);
            return check::run(&home, &cfg, cli.json, *hook);
        }
        Some(Cmd::Cut { file }) => {
            let user_dir = platform::user_dir();
            let guard = guard::Guard::new(&home, user_dir.as_deref());
            return check::cut_cli(&home, file, &guard, cli.dry_run, cli.yes, interactive);
        }
        Some(Cmd::Monitor { action }) => {
            let mut cfg = config::load(&home);
            return monitor::run_cli(&home, *action, &mut cfg, cli.json);
        }
        Some(Cmd::Restore { target, all, purge }) => {
            let procs = if target.is_some() || *all { platform::processes() } else { None };
            return aside::run_cli(&home, target.as_deref(), *all, *purge, cli.dry_run, cli.yes, cli.json, interactive, procs.as_deref());
        }
        _ => {}
    }

    let mut cfg = config::load(&home);
    let screens = interactive && !cli.yes && !cli.dry_run && !cli.json;
    if screens && matches!(cli.cmd, None | Some(Cmd::Dev | Cmd::Junk | Cmd::Uninstall | Cmd::Diy { .. })) {
        setup::maybe_first_run(&home, &mut cfg)?;
    }

    let roots = if cli.roots.is_empty() { vec![home.clone()] } else { cli.roots.clone() };
    let user_dir = platform::user_dir();
    let min_idle = cli.min_idle.unwrap_or(cfg.idle_days);
    let keep_builds = cli.keep_builds.unwrap_or(cfg.keep_builds_days);
    let ctx = Arc::new(scan::Ctx::new(
        home.clone(),
        roots,
        Duration::from_secs(min_idle * 86_400),
        Duration::from_secs(keep_builds * 86_400),
        user_dir.clone(),
        platform::processes(),
    ));
    let mut env = Env { cli, home, user_dir, ctx, interactive, cfg };

    let flow = match env.cli.cmd.clone() {
        Some(Cmd::Dev) => env.clean(&env.categories(&DEV), None, false, None)?,
        Some(Cmd::Junk) => env.clean(&env.categories(&JUNK), None, false, None)?,
        Some(Cmd::Uninstall) => {
            no_apps_yet("uninstall")?;
            env.need_screen(screens)?;
            env.uninstall(false)?
        }
        Some(Cmd::Diy { dir }) => {
            env.need_screen(screens)?;
            let start = dir.as_ref().map_or_else(|| env.home.clone(), |d| trace::expand(&d.to_string_lossy(), &env.home));
            let start = platform::canonicalize(&start).with_context(|| format!("can't open {}", start.display()))?;
            env.diy(&start, false)?
        }
        Some(Cmd::Trace { query }) => {
            no_apps_yet("trace")?;
            let who = trace::resolve(&query, &env.home)?;
            let traces = trace::all(&who, &env.home, env.ctx.procs.as_deref());
            if env.cli.json {
                trace::print_json(&query, &who, &traces)
            } else {
                trace::print(&query, &who, &traces, &env.home)
            }
            return Ok(());
        }
        Some(Cmd::Trash { targets, risky }) => return env.remove(&targets, ui::Fate::Trash, risky),
        Some(Cmd::Delete { targets, risky }) => return env.remove(&targets, ui::Fate::Delete, risky),
        Some(Cmd::Watch { every, stop_after }) => {
            let opts = watch::Options {
                every: Duration::from_secs(every),
                stop_after: stop_after.map(Duration::from_secs),
                ask: env.interactive && !env.cli.dry_run,
                interactive: env.interactive,
            };
            return watch::run(&env.home, &env.guard(), &opts);
        }
        Some(
            Cmd::Skill { .. }
            | Cmd::Update { .. }
            | Cmd::Config { .. }
            | Cmd::Setup
            | Cmd::Restore { .. }
            | Cmd::Check { .. }
            | Cmd::Cut { .. }
            | Cmd::Monitor { .. },
        ) => return Ok(()),
        None if screens && env.cli.only.is_empty() => return env.menu(),
        None => env.clean(&env.categories(&Category::ALL), None, false, None)?,
    };
    if !matches!(flow, Flow::Finished) {
        println!("Nothing deleted.");
    }
    Ok(())
}

impl Env {
    /// `-o` narrows a screen's categories; it never adds ones from another screen.
    fn categories(&self, of: &[Category]) -> Vec<Category> {
        on_this_system(of).into_iter().filter(|c| self.cli.only.is_empty() || self.cli.only.contains(c)).collect()
    }

    fn need_screen(&self, screens: bool) -> Result<()> {
        anyhow::ensure!(screens, "this one is picked by hand: run it in a terminal, without -y or -n");
        Ok(())
    }

    fn guard(&self) -> guard::Guard {
        guard::Guard::new(&self.home, self.user_dir.as_deref())
    }

    fn free(&self) -> Option<u64> {
        platform::free_space(&self.home)
    }

    /// Re-reads running processes and config thresholds so a live TUI refresh reflects closed
    /// apps and updated `idle_days` / `keep_builds_days`.
    fn refresh_ctx(&mut self) {
        let roots = if self.cli.roots.is_empty() { vec![self.home.clone()] } else { self.cli.roots.clone() };
        let min_idle = self.cli.min_idle.unwrap_or(self.cfg.idle_days);
        let keep_builds = self.cli.keep_builds.unwrap_or(self.cfg.keep_builds_days);
        self.ctx = Arc::new(scan::Ctx::new(
            self.home.clone(),
            roots,
            Duration::from_secs(min_idle * 86_400),
            Duration::from_secs(keep_builds * 86_400),
            self.user_dir.clone(),
            platform::processes(),
        ));
    }

    /// What grew fast since the last run, from what these scans measured (see `growth`).
    fn growth(&self, streams: &mut [&mut Stream]) {
        let seen = streams.iter_mut().flat_map(|s| s.sizes()).collect();
        growth::print(&growth::check(&self.home, seen), &self.home);
    }

    /// The first screen. Both scans start right away, so their sizes are there when you look.
    fn menu(&mut self) -> Result<()> {
        let update_hint = update::UpdateHint::start(&self.home, self.cfg.check_updates);
        let mut dev = Stream::start(Arc::clone(&self.ctx), &DEV);
        let junk_categories = on_this_system(&JUNK);
        let mut junk = Stream::start(Arc::clone(&self.ctx), &junk_categories);
        let mut cursor = 0;
        let mut intro = true;
        let mut flash: Option<String> = None;
        loop {
            let free = self.free();
            let mode = match menu::pick(
                &mut dev,
                &mut junk,
                free,
                &mut cursor,
                std::mem::take(&mut intro),
                &self.home,
                &mut self.cfg,
                &update_hint,
                &mut flash,
            )? {
                Exit::Done(MenuChoice::Open(mode)) => mode,
                Exit::Done(MenuChoice::Refresh) => {
                    self.refresh_ctx();
                    dev = Stream::start(Arc::clone(&self.ctx), &DEV);
                    junk = Stream::start(Arc::clone(&self.ctx), &junk_categories);
                    continue;
                }
                Exit::Back | Exit::Quit => break,
            };
            let flow = match mode {
                Mode::Dev => self.clean(&DEV, Some(&mut dev), true, Some(&update_hint))?,
                Mode::Junk => self.clean(&junk_categories, Some(&mut junk), true, Some(&update_hint))?,
                Mode::Uninstall => self.uninstall(true)?,
                Mode::Diy => self.diy(&self.home.clone(), true)?,
            };
            match flow {
                Flow::Back => {}
                Flow::Quit => break,
                Flow::Finished => {
                    self.growth(&mut [&mut dev, &mut junk]);
                    return Ok(());
                }
            }
        }
        self.growth(&mut [&mut dev, &mut junk]);
        println!("Nothing deleted. 🐟");
        Ok(())
    }

    /// The scan-and-clean screen; without a terminal (or with -y / -n), a printed preview.
    fn clean(
        &mut self,
        categories: &[Category],
        stream: Option<&mut Stream>,
        back: bool,
        update_hint: Option<&update::UpdateHint>,
    ) -> Result<Flow> {
        let mut own;
        let stream = match stream {
            Some(s) => s,
            None => {
                own = Stream::start(Arc::clone(&self.ctx), categories);
                &mut own
            }
        };
        if self.interactive && !self.cli.yes && !self.cli.dry_run && !self.cli.json {
            let local_hint;
            let hint = match update_hint {
                Some(h) => h,
                None => {
                    local_hint = update::UpdateHint::start(&self.home, self.cfg.check_updates);
                    &local_hint
                }
            };
            loop {
                let free = self.free();
                match ui::choose(stream, categories, free, self.home.clone(), back, &mut self.cfg, hint)? {
                    Exit::Done(ui::Pick::Clean(choice)) => {
                        // Compared before cleaning: after it, what went is measured as empty.
                        let grown = growth::check(&self.home, stream.sizes());
                        let done = self.execute(choice.clean, &choice.waiting);
                        growth::print(&grown, &self.home);
                        return done.map(|()| Flow::Finished);
                    }
                    Exit::Done(ui::Pick::Refresh) => {
                        self.refresh_ctx();
                        *stream = Stream::start(Arc::clone(&self.ctx), categories);
                    }
                    Exit::Back => return Ok(Flow::Back),
                    Exit::Quit => {
                        self.growth(&mut [stream]);
                        return Ok(Flow::Quit);
                    }
                }
            }
        }

        if !self.cli.json {
            status_line("scanning…");
        }
        let mut items = stream.collect();
        let grown = growth::check(&self.home, stream.sizes());
        // Without a terminal sudo can't ask for a password, so these would only fail.
        for item in items.iter_mut().filter(|i| matches!(i.action, Action::AdminEmpty)) {
            item.blocked.get_or_insert_with(|| "needs sudo: run pureko in a terminal".to_string());
        }
        let notices = if categories.contains(&Category::Agents) { scan::agents::notices(&self.home) } else { Vec::new() };
        if self.cli.json {
            println!("{}", json::scan_preview(&items, &grown, &notices, self.free(), &self.home));
            return Ok(Flow::Finished);
        }
        clear_line();
        if items.is_empty() {
            println!("Nothing to clean. 🐟");
            print_notices(&notices);
            growth::print(&grown, &self.home);
            return Ok(Flow::Finished);
        }
        print_blocked(&items);
        print_preview(&items);
        print_notices(&notices);
        growth::print(&grown, &self.home);
        if !self.cli.yes {
            if !self.cli.dry_run {
                println!("\nNot a terminal: preview only. Run `pureko --yes` to clean everything above.");
            }
            return Ok(Flow::Finished);
        }
        let (clean, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(Item::preselected);
        let waiting: Vec<Item> = rest.into_iter().filter(|i| i.blocked.is_some()).collect();
        self.execute(clean, &waiting)?;
        Ok(Flow::Finished)
    }

    fn uninstall(&mut self, back: bool) -> Result<Flow> {
        let guard = self.guard();
        match uninstall::choose(&self.home, &guard, platform::processes(), self.free(), back, &mut self.cfg)? {
            Exit::Done(items) => self.execute(items, &[]).map(|()| Flow::Finished),
            Exit::Back => Ok(Flow::Back),
            Exit::Quit => Ok(Flow::Quit),
        }
    }

    fn diy(&mut self, start: &Path, back: bool) -> Result<Flow> {
        let guard = self.guard();
        match diy::choose(start, &self.home, &guard, self.free(), back, &mut self.cfg)? {
            Exit::Done(items) => self.execute(items, &[]).map(|()| Flow::Finished),
            Exit::Back => Ok(Flow::Back),
            Exit::Quit => Ok(Flow::Quit),
        }
    }

    /// `trash` / `delete`: the plan first; it runs with --yes, or after a yes at the prompt.
    fn remove(&self, targets: &[String], fate: ui::Fate, risky: bool) -> Result<()> {
        let guard = self.guard();
        let items = match trace::plan(targets, fate, risky, &guard, &self.home, self.ctx.procs.as_deref()) {
            Ok(items) => items,
            Err(refused) => {
                for why in &refused {
                    eprintln!("  ✗ {why}");
                }
                anyhow::bail!("nothing deleted: {} of {} targets refused", refused.len(), targets.len());
            }
        };
        let all_aside = !items.is_empty() && items.iter().all(|i| matches!(i.action, Action::SetAside));
        let verb = match fate {
            ui::Fate::Trash => format!("Move to the {}", platform::TEXT.trash),
            ui::Fate::Delete if all_aside => format!("Set aside for {} days", self.cfg.set_aside_days),
            ui::Fate::Delete => "Delete for good".to_string(),
        };
        let bytes: u64 = items.iter().map(|i| i.bytes).sum();
        println!("{verb}: {} {}, {}", items.len(), ui::plural(items.len(), "item"), human(bytes));
        for item in &items {
            let tag = if matches!(item.action, Action::SetAside) && !all_aside { "  (set aside)" } else { "" };
            println!("  {:>10}  {}{tag}", if matches!(item.action, Action::Forget(_)) { "–".to_string() } else { item.size() }, item.label);
        }
        if self.cli.dry_run {
            return Ok(());
        }
        if !self.cli.yes {
            if !self.interactive {
                println!("\nPreview only: add --yes to go ahead.");
                return Ok(());
            }
            print!("\n{verb}? [y/N] ");
            std::io::stdout().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim(), "y" | "Y" | "yes") {
                println!("Nothing deleted.");
                return Ok(());
            }
        }
        self.execute(items, &[])
    }

    /// Runs the chosen items in parallel, one line each, then the summary.
    fn execute(&self, chosen: Vec<Item>, waiting: &[Item]) -> Result<()> {
        if chosen.is_empty() {
            println!("Nothing selected, nothing deleted.");
            print_waiting(waiting);
            return Ok(());
        }
        if usage::has_agent_logs(&chosen, &self.home) {
            self.maybe_save_usage();
        }
        let before = self.free();
        let guard = self.guard();
        let count = chosen.len();
        let jobs = self.cli.jobs.map_or_else(|| std::thread::available_parallelism().map_or(4, usize::from), usize::from);
        let state = Mutex::new(Live { done: 0, running: Vec::new(), asked_sudo: false, freed: Vec::new() });
        let history = history::History::open(&self.home, self.interactive);
        let failures = clean::run(&chosen, &guard, &history, &self.home, self.cfg.set_aside_days, jobs, |p| {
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
                    if error.is_none() {
                        s.freed.push(item.path.clone());
                    }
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
        if let Ok(live) = state.into_inner() {
            growth::cleaned(&self.home, &live.freed);
        }

        let done = count - failures;
        let aside_items: Vec<&Item> = chosen.iter().filter(|i| matches!(i.action, Action::SetAside)).collect();
        if chosen.iter().all(|i| matches!(i.action, Action::Trash)) {
            let bytes: u64 = chosen.iter().map(|i| i.bytes).sum();
            let (trash, files) = (platform::TEXT.trash, platform::TEXT.files);
            println!("Moved {done}/{count} items ({}) to the {trash}.", human(bytes));
            println!("They still take space until you empty the {trash}: `pureko junk` does it, or put them back from {files}.");
        } else if !aside_items.is_empty() && aside_items.len() == chosen.len() {
            let bytes: u64 = aside_items.iter().map(|i| i.bytes).sum();
            let expiry = expiry_label(self.cfg.set_aside_days);
            println!("Set aside {done}/{count} items ({}), auto-removed {expiry}.", human(bytes));
            println!("Space frees when they expire: run `pureko restore` to put them back, or `pureko restore --purge` to free now.");
        } else {
            match (before, self.free()) {
                (Some(b), Some(a)) => {
                    println!("Cleaned {done}/{count} items. Free space {} → {} (+{}).", human(b), human(a), human(a.saturating_sub(b)))
                }
                _ => println!("Cleaned {done}/{count} items."),
            }
            // Your own files (installers) went to the Trash with the rest: not freed yet.
            let trashed: Vec<&Item> = chosen.iter().filter(|i| matches!(i.action, Action::Trash)).collect();
            if !trashed.is_empty() {
                let bytes: u64 = trashed.iter().map(|i| i.bytes).sum();
                let trash = platform::TEXT.trash;
                println!("{} of them ({}) went to the {trash}: that space comes back when you empty it.", trashed.len(), human(bytes));
            }
            if !aside_items.is_empty() {
                let bytes: u64 = aside_items.iter().map(|i| i.bytes).sum();
                let expiry = expiry_label(self.cfg.set_aside_days);
                println!(
                    "{} of them ({}) were set aside (auto-removed {expiry}): `pureko restore` puts them back.",
                    aside_items.len(),
                    human(bytes)
                );
            }
        }
        print_waiting(waiting);
        if failures > 0 {
            anyhow::bail!("{failures} items failed");
        }
        Ok(())
    }

    /// Offers to snapshot counts-only skill usage before cleaning AI-agent logs (interactive),
    /// or merges it automatically without prompting when running non-interactively / with `--yes`.
    fn maybe_save_usage(&self) {
        let dest = model::tilde(&usage::summary_path(&self.home), &self.home);
        if self.interactive && !self.cli.yes {
            print!("Save counts-only skill usage summary before cleaning agent logs ({dest})? [Y/n] ");
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            if std::io::stdin().read_line(&mut answer).is_err() {
                return;
            }
            let trimmed = answer.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !matches!(trimmed.as_str(), "y" | "yes") {
                return;
            }
        }
        if let Ok(report) = usage::save_merged(&self.home)
            && (report.new_uses > 0 || report.total_skills > 0)
        {
            println!("Saved skill usage summary ({} skills, +{} new uses) to {dest}.", report.total_skills, report.new_uses);
        }
    }
}

/// What the progress line shows while cleaning.
struct Live {
    done: usize,
    running: Vec<String>,
    asked_sudo: bool,
    /// What went without an error: measured as empty from now on (see `growth`).
    freed: Vec<PathBuf>,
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
    let (auto, picked): (Vec<&Item>, Vec<&Item>) = items.iter().filter(|i| i.blocked.is_none()).partition(|i| i.preselected());
    let sum = |v: &[&Item]| human(v.iter().map(|i| i.bytes).sum());
    match picked.is_empty() {
        true => println!("\nTotal: up to {}", sum(&auto)),
        false => println!("\nTotal: up to {}, plus {} you pick yourself (never cleaned by --yes)", sum(&auto), sum(&picked)),
    }
    if scan::dev::needs_cargo_tip(items) {
        println!("\nTip: {}", scan::dev::CARGO_TIP);
    }
}

fn print_notices(notices: &[String]) {
    if notices.is_empty() {
        return;
    }
    println!("\nNotes (not junk, nothing deleted):");
    for note in notices {
        println!("  · {note}");
    }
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

/// After cleaning: what was found but couldn't go, and what to do so it goes next time.
/// Each item's `blocked` says why, e.g. "quit Helium first" or "npm is broken: reinstall it".
fn print_waiting(waiting: &[Item]) {
    if waiting.is_empty() {
        return;
    }
    // Grouped by reason: each line is one thing to do ("quit Helium first"), with what it frees.
    let mut by_reason: BTreeMap<&str, u64> = BTreeMap::new();
    for item in waiting {
        *by_reason.entry(item.blocked.as_deref().unwrap_or("not ready")).or_default() += item.bytes;
    }
    let total: u64 = by_reason.values().sum();
    println!("\nUp to {} more can go next time:", human(total));
    for (reason, bytes) in &by_reason {
        println!("  {:>10}  {reason}", human(*bytes));
    }
    println!("Then run pureko again.");
}

/// Human expiry notice (`on 2026-12-21` on Unix, or `in N days`).
fn expiry_label(days: u64) -> String {
    #[cfg(unix)]
    {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let at = now.saturating_add(days.max(1).saturating_mul(86_400));
        format!("on {}", history::date_only(at))
    }
    #[cfg(windows)]
    {
        format!("in {days} days")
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
