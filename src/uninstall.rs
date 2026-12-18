//! Uninstall: pick apps; each goes with what it left in ~/Library, found by its bundle id
//! (`com.mitchellh.ghostty`), the name macOS files an app's data under.

use crate::model::{Action, Category, Item, human, tilde};
use crate::platform;
use crate::size::disk_usage;
use crate::ui::{Exit, Fate, TICK, draw_fate, fate_key, header, plural, spinner};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "macos")]
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;

struct App {
    name: String,
    path: PathBuf,
    bundle_id: String,
    bytes: u64,
    leftovers: Vec<(PathBuf, u64)>,
    /// Open right now: removing it would pull it from under a running process.
    running: bool,
}

impl App {
    fn total(&self) -> u64 {
        self.bytes + self.leftovers.iter().map(|(_, b)| b).sum::<u64>()
    }
}

enum Found {
    App(Box<App>),
    Done,
}

/// Folders of ~/Library where an app keeps things under its bundle id: (folder, suffix).
const BY_ID: [(&str, &str); 11] = [
    ("Application Support", ""),
    ("Caches", ""),
    ("Containers", ""),
    ("Application Scripts", ""),
    ("HTTPStorages", ""),
    ("HTTPStorages", ".binarycookies"),
    ("WebKit", ""),
    ("Logs", ""),
    ("Preferences", ".plist"),
    ("Saved Application State", ".savedState"),
    ("LaunchAgents", ".plist"),
];

/// Folders where apps that predate bundle ids use their plain name ("Application Support/Code").
const BY_NAME: [&str; 3] = ["Application Support", "Caches", "Logs"];

/// Does this ~/Library/Group Containers folder belong to the app being removed, and to it alone?
/// Group containers are shared between apps of one vendor: `UBF8T346G9.Office` holds data for
/// Word, Excel and PowerPoint at once, so removing it with Word would break Excel.
pub fn owns_group_container(dir: &str, bundle_id: &str) -> bool {
    // TODO(human): decide which group container names count as this app's own.
    let _ = (dir, bundle_id);
    false
}

fn leftovers(home: &Path, bundle_id: &str, name: &str) -> Vec<PathBuf> {
    let lib = home.join("Library");
    let mut paths: Vec<PathBuf> = BY_ID.iter().map(|(dir, suffix)| lib.join(dir).join(format!("{bundle_id}{suffix}"))).collect();
    paths.extend(BY_NAME.iter().map(|dir| lib.join(dir).join(name)));
    if let Ok(entries) = fs::read_dir(lib.join("Group Containers")) {
        paths.extend(entries.flatten().filter(|e| owns_group_container(&e.file_name().to_string_lossy(), bundle_id)).map(|e| e.path()));
    }
    // Real files only: a symlink here would point the delete somewhere else.
    paths.retain(|p| fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()));
    paths.sort();
    paths.dedup();
    paths
}

/// An app's bundle id, from its Info.plist: read as text when it is XML (nearly always), through
/// `plutil` when it is binary or written in a way the quick read doesn't follow.
pub fn bundle_id(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    if let Ok(text) = fs::read_to_string(&plist)
        && let Some(id) = xml_bundle_id(&text)
    {
        return Some(id.to_string());
    }
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    let id = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !id.is_empty()).then_some(id)
}

/// `<key>CFBundleIdentifier</key> <string>com.foo.app</string>`. Anything but a plain id (an
/// entity, a comment, a variable left unexpanded) is left to `plutil`.
fn xml_bundle_id(text: &str) -> Option<&str> {
    let (_, after) = text.split_once("<key>CFBundleIdentifier</key>")?;
    let (id, _) = after.trim_start().strip_prefix("<string>")?.split_once("</string>")?;
    let id = id.trim();
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    plain.then_some(id)
}

/// Apps in /Applications and ~/Applications, Apple's own left out (macOS needs them).
fn start(home: PathBuf, procs: Option<Vec<String>>) -> Receiver<Found> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bundles = Vec::new();
        for dir in [PathBuf::from("/Applications"), home.join("Applications")] {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            bundles.extend(entries.flatten().map(|e| e.path()).filter(|p| {
                p.extension().is_some_and(|e| e == "app")
                    && fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
            }));
        }
        bundles.into_par_iter().for_each_with(tx.clone(), |tx, path| {
            let Some(id) = bundle_id(&path) else { return };
            if id.starts_with("com.apple.") {
                return;
            }
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let inside = format!("{}/", path.display());
            let running = procs.as_ref().is_some_and(|p| p.iter().any(|c| c.starts_with(&inside)));
            let leftovers = leftovers(&home, &id, &name)
                .into_iter()
                .map(|p| {
                    let bytes = disk_usage(&p);
                    (p, bytes)
                })
                .collect();
            let app = App { bytes: disk_usage(&path), name, path, bundle_id: id, leftovers, running };
            let _ = tx.send(Found::App(Box::new(app)));
        });
        let _ = tx.send(Found::Done);
    });
    rx
}

struct Screen {
    apps: Vec<App>,
    picked: Vec<bool>,
    cursor: usize,
    scanning: bool,
    /// Moved by hand: from then on the cursor follows its app as bigger ones arrive above it.
    moved: bool,
    reviewing: bool,
    /// App index awaiting explicit confirmation before quitting/killing its running process.
    quitting: Option<usize>,
    flash: Option<String>,
    tick: usize,
    free: Option<u64>,
    home: PathBuf,
    back: bool,
}

impl Screen {
    fn insert(&mut self, app: App) {
        let at = self.apps.partition_point(|a| a.total() >= app.total());
        if self.moved && at <= self.cursor && !self.apps.is_empty() {
            self.cursor += 1;
        }
        self.apps.insert(at, app);
        self.picked.insert(at, false);
    }

    fn selection(&self) -> (usize, u64) {
        self.apps.iter().zip(&self.picked).filter(|(_, on)| **on).fold((0, 0), |(n, b), (a, _)| (n + 1, b + a.total()))
    }

    fn toggle(&mut self) {
        let Some(app) = self.apps.get(self.cursor) else { return };
        if app.running {
            self.flash = Some(format!("{} is open: press K to quit it (asks first), or quit it and press r", app.name));
        } else if let Some(p) = self.picked.get_mut(self.cursor) {
            *p = !*p;
            self.cursor = (self.cursor + 1).min(self.apps.len().saturating_sub(1));
        }
    }

    fn refresh_running(&mut self) {
        let procs = platform::processes();
        for (app, picked) in self.apps.iter_mut().zip(&mut self.picked) {
            let inside = format!("{}/", app.path.display());
            app.running = procs.as_ref().is_some_and(|p| p.iter().any(|c| c.starts_with(&inside)));
            if app.running {
                *picked = false;
            }
        }
        self.free = platform::free_space(&self.home);
    }
}

/// `Exit::Done` carries what to delete, already set to the Trash or to delete for good.
pub fn choose(home: &Path, procs: Option<Vec<String>>, free: Option<u64>, back: bool) -> Result<Exit<Vec<Item>>> {
    let rx = start(home.to_path_buf(), procs);
    let mut s = Screen {
        apps: Vec::new(),
        picked: Vec::new(),
        cursor: 0,
        scanning: true,
        moved: false,
        reviewing: false,
        quitting: None,
        flash: None,
        tick: 0,
        free,
        home: home.to_path_buf(),
        back,
    };
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut s, &rx);
    ratatui::restore();
    let fate = match result? {
        Exit::Done(fate) => fate,
        Exit::Back => return Ok(Exit::Back),
        Exit::Quit => return Ok(Exit::Quit),
    };
    let action = match fate {
        Fate::Trash => Action::Trash,
        Fate::Delete => Action::RemovePicked,
    };
    // Two copies of one app share its Library folders: those go only when every copy does.
    let kept: Vec<String> = s.apps.iter().zip(&s.picked).filter(|(_, on)| !**on).map(|(a, _)| a.bundle_id.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for (mut app, _) in s.apps.into_iter().zip(s.picked).filter(|(_, on)| *on) {
        if kept.contains(&app.bundle_id) {
            app.leftovers.clear();
        }
        app.leftovers.retain(|(path, _)| seen.insert(path.clone()));
        let mut bundle = Item::new(Category::Apps, format!("{}.app", app.name), app.path, action.clone());
        bundle.bytes = app.bytes;
        items.push(bundle);
        for (path, bytes) in app.leftovers {
            let kind = path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut item = Item::new(Category::Apps, format!("{} · {kind}", app.name), path, action.clone());
            item.bytes = bytes;
            items.push(item);
        }
    }
    Ok(Exit::Done(items))
}

fn event_loop(terminal: &mut DefaultTerminal, s: &mut Screen, rx: &Receiver<Found>) -> Result<Exit<Fate>> {
    loop {
        while let Ok(found) = rx.try_recv() {
            match found {
                Found::App(app) => s.insert(*app),
                Found::Done => s.scanning = false,
            }
        }
        terminal.draw(|f| draw(f, s))?;
        let wait = if s.scanning { TICK } else { Duration::from_secs(3600) };
        if !event::poll(wait)? {
            s.tick = s.tick.wrapping_add(1);
            continue;
        }
        let Event::Key(key) = event::read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(Exit::Quit);
        }
        if s.reviewing {
            match fate_key(key.code) {
                Some(Some(fate)) => return Ok(Exit::Done(fate)),
                Some(None) => s.reviewing = false,
                None => {}
            }
            continue;
        }
        if let Some(idx) = s.quitting.take() {
            let force = matches!(key.code, KeyCode::Char('F'));
            let confirmed = force || matches!(key.code, KeyCode::Char('y' | 'Y'));
            if confirmed && let Some(app) = s.apps.get(idx) {
                let (name, path, id) = (app.name.clone(), app.path.clone(), app.bundle_id.clone());
                let stopped = stop_app(&path, &id, force);
                s.refresh_running();
                let still_open = s.apps.get(idx).is_some_and(|a| a.running);
                s.flash = Some(match (stopped, still_open, force) {
                    (_, false, _) => format!("Stopped {name} — press space to select it."),
                    (true, true, false) => format!("{name} is still running — press K then F to force kill."),
                    (_, true, true) => format!("Couldn't stop {name} (may be a system/root helper; quit it manually)."),
                    (false, true, false) => format!("Couldn't quit {name} — press K then F to force kill."),
                });
            } else {
                s.flash = Some("Cancelled.".to_string());
            }
            continue;
        }
        s.flash = None;
        let last = s.apps.len().saturating_sub(1);
        s.moved |=
            matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Char('k' | 'j' | 'g' | 'G' | ' ') | KeyCode::Home | KeyCode::End);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(Exit::Back),
            KeyCode::Up | KeyCode::Char('k') => s.cursor = s.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => s.cursor = (s.cursor + 1).min(last),
            KeyCode::Home | KeyCode::Char('g') => s.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => s.cursor = last,
            KeyCode::Char(' ') => s.toggle(),
            KeyCode::Char('K') => {
                if let Some(app) = s.apps.get(s.cursor) {
                    if app.running {
                        s.quitting = Some(s.cursor);
                    } else {
                        s.flash = Some(format!("{} is not running.", app.name));
                    }
                }
            }
            KeyCode::Char('r') => {
                s.refresh_running();
                s.flash = Some("Refreshed running apps.".to_string());
            }
            KeyCode::Enter if s.selection().0 == 0 => s.flash = Some("nothing selected: press space on an app first".to_string()),
            KeyCode::Enter => s.reviewing = true,
            _ => {}
        }
    }
}

fn draw(f: &mut Frame, s: &Screen) {
    let [head, body, info, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1), Constraint::Length(7), Constraint::Length(3)]).areas(f.area());
    let progress = if s.scanning {
        format!("  ·  {} looking at your apps", spinner(s.tick)).cyan()
    } else {
        format!("  ·  Uninstall · {} {}", s.apps.len(), plural(s.apps.len(), "app")).dark_gray()
    };
    f.render_widget(header(s.free, progress), head);

    let rows: Vec<Row> = s
        .apps
        .iter()
        .zip(&s.picked)
        .map(|(app, on)| {
            let (mark, note, style) = match (app.running, on) {
                (true, _) => ("–".dark_gray(), "open: quit it first".yellow(), Style::new().add_modifier(Modifier::DIM)),
                (false, true) => ("●".green(), leftover_note(app).dark_gray(), Style::new()),
                (false, false) => ("○".dark_gray(), leftover_note(app).dark_gray(), Style::new()),
            };
            let twin = s.apps.iter().filter(|a| a.name == app.name).count() > 1;
            let place = if twin { format!("  {}", tilde(app.path.parent().unwrap_or(&app.path), &s.home)).dark_gray() } else { "".into() };
            Row::new(vec![
                Cell::from(Line::from(vec![mark, format!(" {}", app.name).into(), place])),
                Cell::from(note),
                Cell::from(Line::from(human(app.total())).right_aligned()),
            ])
            .style(style)
        })
        .collect();
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(26), Constraint::Length(10)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    let mut state = TableState::default().with_selected(Some(s.cursor));
    f.render_stateful_widget(table, body, &mut state);

    let block = Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray());
    if let Some(app) = s.apps.get(s.cursor) {
        let mut lines =
            vec![Line::from(vec!["App:   ".dark_gray(), tilde(&app.path, &s.home).into(), format!("  {}", human(app.bytes)).dark_gray()])];
        if app.running {
            lines.push(Line::from("It is open right now. Press K to quit it (asks first), or quit it yourself and press r.").yellow());
        }
        if app.leftovers.is_empty() {
            lines.push(Line::from("Leaves nothing behind in your Library.").dark_gray());
        }
        for (path, bytes) in app.leftovers.iter().take(4) {
            lines.push(Line::from(vec!["Also:  ".dark_gray(), tilde(path, &s.home).into(), format!("  {}", human(*bytes)).dark_gray()]));
        }
        if app.leftovers.len() > 4 {
            lines.push(Line::from(format!("       and {} more", app.leftovers.len() - 4)).dark_gray());
        }
        let block = block.title(Line::from(format!(" {} · {} ", app.name, app.bundle_id)).bold());
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), info);
    } else {
        f.render_widget(block, info);
    }

    let (count, bytes) = s.selection();
    let status = if let Some(idx) = s.quitting
        && let Some(app) = s.apps.get(idx)
    {
        Line::from(vec![
            format!(" Quit {}? Unsaved work may be lost. ", app.name).bold().white().on_red(),
            "  y = quit · F = force kill · other = cancel".dark_gray(),
        ])
    } else if let Some(msg) = &s.flash {
        Line::from(format!(" {msg}")).yellow()
    } else if count == 0 {
        Line::from(" Select apps with space, then press enter. Nothing goes before you choose how.").dark_gray()
    } else {
        Line::from(vec![format!(" {count} {} selected", plural(count, "app")).bold(), format!(" · {}", human(bytes)).into()])
    };
    let keys = Line::from(vec![
        " space".bold(),
        " select · ".dark_gray(),
        "K".bold(),
        " quit app · ".dark_gray(),
        "r".bold(),
        " refresh · ".dark_gray(),
        "enter".bold(),
        " remove · ".dark_gray(),
        "q".bold(),
        if s.back { " back".dark_gray() } else { " quit".dark_gray() },
    ]);
    f.render_widget(Paragraph::new(vec![Line::default(), status, keys]), foot);

    if s.reviewing {
        let picked: Vec<&App> = s.apps.iter().zip(&s.picked).filter(|(_, on)| **on).map(|(a, _)| a).collect();
        let list = picked
            .iter()
            .take(12)
            .map(|a| {
                Line::from(vec![
                    format!("  {:>10}  ", human(a.total())).dark_gray(),
                    a.name.clone().bold(),
                    format!("  {}", leftover_note(a)).dark_gray(),
                ])
            })
            .collect();
        draw_fate(f, &format!("Remove {} {}", picked.len(), plural(picked.len(), "app")), list, &human(bytes), 0);
    }
}

fn leftover_note(app: &App) -> String {
    match app.leftovers.len() {
        0 => "no leftovers".to_string(),
        n => format!("+ {n} {} in Library", plural(n, "leftover")),
    }
}

/// Quits (gracefully, or force-kills when `force` is true) ONLY processes running from inside
/// `app_path` (macOS). Never signals pureko itself.
fn stop_app(app_path: &Path, bundle_id: &str, force: bool) -> bool {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app_path, bundle_id, force);
        false
    }
    #[cfg(target_os = "macos")]
    {
        let inside = format!("{}/", app_path.display());
        if !force {
            // Ask macOS gracefully first via AppleScript (bundle_id passed as argv, never spliced).
            let script = "on run argv\ntell application id (item 1 of argv) to quit\nend run";
            let _ = Command::new("/usr/bin/osascript")
                .args(["-e", script, "--", bundle_id])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if wait_until_stopped(&inside, Duration::from_millis(1200)) {
                return true;
            }
        }
        let pids = pids_inside(&inside);
        if pids.is_empty() {
            return true;
        }
        let signal = if force { "-KILL" } else { "-TERM" };
        let mut cmd = Command::new("/bin/kill");
        cmd.arg(signal);
        for pid in &pids {
            cmd.arg(pid.to_string());
        }
        let ok = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        let stopped = wait_until_stopped(&inside, Duration::from_millis(if force { 600 } else { 900 }));
        ok || stopped
    }
}

#[cfg(target_os = "macos")]
fn wait_until_stopped(inside: &str, max_wait: Duration) -> bool {
    let deadline = Instant::now() + max_wait;
    loop {
        if pids_inside(inside).is_empty() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Returns PIDs whose executable path starts with `inside`, excluding pureko itself.
#[cfg(target_os = "macos")]
fn pids_inside(inside: &str) -> Vec<u32> {
    let Ok(out) = Command::new("/bin/ps").args(["-axo", "pid=,comm="]).stdin(Stdio::null()).output() else {
        return Vec::new();
    };
    parse_pids_inside(&String::from_utf8_lossy(&out.stdout), inside, std::process::id())
}

#[cfg(any(target_os = "macos", test))]
fn parse_pids_inside(ps_output: &str, inside: &str, my_pid: u32) -> Vec<u32> {
    ps_output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            let (pid_str, comm) = trimmed.split_once(char::is_whitespace)?;
            let pid: u32 = pid_str.parse().ok()?;
            let comm = comm.trim_start();
            (pid != my_pid && comm.starts_with(inside)).then_some(pid)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{parse_pids_inside, xml_bundle_id};

    #[test]
    fn reads_a_bundle_id_from_xml() {
        let plist = "<dict>\n\t<key>CFBundleName</key>\n\t<string>Helium</string>\n\t<key>CFBundleIdentifier</key>\n\t<string>net.imput.helium</string>\n</dict>";
        assert_eq!(xml_bundle_id(plist), Some("net.imput.helium"));
        assert_eq!(xml_bundle_id("<key>CFBundleIdentifier</key><string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>"), None);
        assert_eq!(xml_bundle_id("<key>CFBundleIdentifier</key><string>a&amp;b</string>"), None);
        assert_eq!(xml_bundle_id("bplist00"), None);
    }

    #[test]
    fn matches_only_pids_inside_app_bundle_and_never_self() {
        let ps = "  101 /Applications/Amphetamine.app/Contents/MacOS/Amphetamine\n\
                  102 /Applications/Amphetamine.app/Contents/Library/LoginItems/Helper\n\
                  103 /Applications/AmphetamineExtra.app/Contents/MacOS/AmphetamineExtra\n\
                  999 /Applications/Amphetamine.app/Contents/MacOS/self\n";
        assert_eq!(parse_pids_inside(ps, "/Applications/Amphetamine.app/", 999), vec![101, 102]);
    }
}
