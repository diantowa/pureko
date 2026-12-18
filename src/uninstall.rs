//! Uninstall: pick apps; each goes with what it left in ~/Library, found by its bundle id
//! (`com.mitchellh.ghostty`), the name macOS files an app's data under.
//!
//! Press `enter` (with nothing selected) or `→` on any app to inspect its full breakdown (app
//! bundle + every Library leftover, with no truncation) and drill into large folders to see what
//! takes up the space.

use crate::config::Config;
use crate::diy::{bar, risk};
use crate::guard::Guard;
use crate::model::{Action, Category, Item, human, tilde};
use crate::palette::{Outcome as PaletteOutcome, Palette, run_update_pause};
use crate::platform;
use crate::setup;
use crate::size::disk_usage;
use crate::ui::{Exit, Fate, MouseGuard, TICK, draw_fate, fate_key, header, plural, spinner, table_row_at};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "macos")]
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, Sender};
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

    fn owns_path(&self, path: &Path) -> bool {
        path.starts_with(&self.path) || self.leftovers.iter().any(|(l, _)| path.starts_with(l))
    }
}

enum Found {
    App(Box<App>),
    Done,
}

struct DetailEntry {
    label: String,
    path: PathBuf,
    dir: bool,
    /// `None` while a drilled-down folder is still being sized.
    bytes: Option<u64>,
    kind: &'static str,
    risk: Option<&'static str>,
}

struct DetailMark {
    app_name: String,
    bytes: Option<u64>,
    risk: Option<&'static str>,
}

struct DetailView {
    app_idx: usize,
    /// Empty = app root breakdown (bundle + every Library leftover).
    /// Non-empty = stack of drilled-down folders (last element is current folder).
    stack: Vec<PathBuf>,
    entries: Vec<DetailEntry>,
    cursor: usize,
    moved: bool,
    table_state: TableState,
    table_area: Rect,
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
            let mut leftovers: Vec<(PathBuf, u64)> = leftovers(&home, &id, &name)
                .into_iter()
                .map(|p| {
                    let bytes = disk_usage(&p);
                    (p, bytes)
                })
                .collect();
            leftovers.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let app = App { bytes: disk_usage(&path), name, path, bundle_id: id, leftovers, running };
            let _ = tx.send(Found::App(Box::new(app)));
        });
        let _ = tx.send(Found::Done);
    });
    rx
}

struct Screen<'a> {
    apps: Vec<App>,
    picked: Vec<bool>,
    /// Individual files/folders marked from inside an app's breakdown view.
    detail_marks: BTreeMap<PathBuf, DetailMark>,
    cursor: usize,
    scanning: bool,
    /// Moved by hand: from then on the cursor follows its app as bigger ones arrive above it.
    moved: bool,
    /// When `Some`, inspecting one app's breakdown or drilling into its folders.
    detail: Option<DetailView>,
    /// Cached folder sizes for drilled-down directories so going back & forth is instant.
    sizes: HashMap<PathBuf, u64>,
    sizing: HashSet<PathBuf>,
    size_tx: Sender<(PathBuf, u64)>,
    reviewing: bool,
    /// App index awaiting explicit confirmation before quitting/killing its running process.
    quitting: Option<usize>,
    palette: Option<Palette>,
    flash: Option<String>,
    tick: usize,
    free: Option<u64>,
    home: PathBuf,
    guard: &'a Guard,
    back: bool,
    table_state: TableState,
    table_area: Rect,
}

impl Screen<'_> {
    fn insert(&mut self, app: App) {
        let at = self.apps.partition_point(|a| a.total() >= app.total());
        if self.moved && at <= self.cursor && !self.apps.is_empty() {
            self.cursor += 1;
        }
        if let Some(detail) = &mut self.detail
            && at <= detail.app_idx
        {
            detail.app_idx += 1;
        }
        if let Some(q) = &mut self.quitting
            && at <= *q
        {
            *q += 1;
        }
        self.apps.insert(at, app);
        self.picked.insert(at, false);
    }

    /// `(whole_apps, individual_items, total_bytes, any_unknown_size)`
    fn selection(&self) -> (usize, usize, u64, bool) {
        let (apps, app_bytes) =
            self.apps.iter().zip(&self.picked).filter(|(_, on)| **on).fold((0, 0u64), |(n, b), (a, _)| (n + 1, b + a.total()));
        let (items, item_bytes, unknown) =
            self.detail_marks.values().fold((0, 0u64, false), |(n, b, u), m| (n + 1, b + m.bytes.unwrap_or(0), u || m.bytes.is_none()));
        (apps, items, app_bytes + item_bytes, unknown)
    }

    fn has_selection(&self) -> bool {
        let (apps, items, _, _) = self.selection();
        apps + items > 0
    }

    fn app_detail_picks(&self, app: &App) -> (usize, u64) {
        self.detail_marks.iter().filter(|(p, _)| app.owns_path(p)).fold((0, 0), |(n, b), (_, m)| (n + 1, b + m.bytes.unwrap_or(0)))
    }

    fn toggle_app(&mut self, advance: bool) {
        let Some(app) = self.apps.get(self.cursor) else { return };
        if app.running {
            // Option A: trying to select a running app directly asks whether to quit it first.
            self.quitting = Some(self.cursor);
            return;
        }
        let app_path = app.path.clone();
        let leftovers: Vec<PathBuf> = app.leftovers.iter().map(|(p, _)| p.clone()).collect();
        if let Some(p) = self.picked.get_mut(self.cursor) {
            *p = !*p;
            if *p {
                // Picking the whole app absorbs any partial marks inside it so nothing is double-counted.
                self.detail_marks.retain(|path, _| !path.starts_with(&app_path) && !leftovers.iter().any(|l| path.starts_with(l)));
            }
            if advance {
                self.cursor = (self.cursor + 1).min(self.apps.len().saturating_sub(1));
            }
        }
    }

    fn open_detail(&mut self, app_idx: usize) {
        let Some(entries) = self.root_entries(app_idx) else { return };
        self.detail = Some(DetailView {
            app_idx,
            stack: Vec::new(),
            entries,
            cursor: 0,
            moved: false,
            table_state: TableState::default(),
            table_area: Rect::default(),
        });
    }

    fn root_entries(&self, app_idx: usize) -> Option<Vec<DetailEntry>> {
        let app = self.apps.get(app_idx)?;
        let mut entries = Vec::with_capacity(1 + app.leftovers.len());
        entries.push(DetailEntry {
            label: tilde(&app.path, &self.home),
            path: app.path.clone(),
            dir: true,
            bytes: Some(app.bytes),
            kind: "app",
            risk: None,
        });
        for (path, bytes) in &app.leftovers {
            let meta = fs::symlink_metadata(path).ok();
            let dir = meta.as_ref().is_some_and(fs::Metadata::is_dir);
            let item_risk = meta.as_ref().and_then(|m| risk(path, m, &self.home));
            entries.push(DetailEntry {
                label: tilde(path, &self.home),
                path: path.clone(),
                dir,
                bytes: Some(*bytes),
                kind: "Library",
                risk: item_risk,
            });
        }
        entries.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)).then_with(|| a.label.cmp(&b.label)));
        Some(entries)
    }

    fn detail_open_dir(&mut self, dir: PathBuf, focus: Option<&Path>, push_stack: bool) {
        let read = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                let why = if e.kind() == std::io::ErrorKind::PermissionDenied {
                    "the system doesn't let pureko look inside"
                } else {
                    "can't open it"
                };
                self.flash = Some(why.to_string());
                return;
            }
        };
        let mut entries: Vec<DetailEntry> = read
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let meta = fs::symlink_metadata(&path).ok()?;
                let dir = meta.is_dir();
                let bytes = if dir { self.sizes.get(&path).copied() } else { Some(platform::allocated(&meta)) };
                Some(DetailEntry {
                    label: e.file_name().to_string_lossy().into_owned(),
                    risk: risk(&path, &meta, &self.home),
                    path,
                    dir,
                    bytes,
                    kind: if dir { "folder" } else { "file" },
                })
            })
            .collect();
        entries.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)).then_with(|| a.label.cmp(&b.label)));
        let cursor = focus.and_then(|f| entries.iter().position(|e| e.path == f)).unwrap_or(0);
        let todo: Vec<PathBuf> =
            entries.iter().filter(|e| e.bytes.is_none() && !self.sizing.contains(&e.path)).map(|e| e.path.clone()).collect();
        self.sizing.extend(todo.iter().cloned());
        if !todo.is_empty() {
            let tx = self.size_tx.clone();
            std::thread::spawn(move || {
                todo.into_par_iter().for_each_with(tx, |tx, path| {
                    let bytes = disk_usage(&path);
                    let _ = tx.send((path, bytes));
                });
            });
        }
        if let Some(detail) = &mut self.detail {
            if push_stack {
                detail.stack.push(dir);
            }
            detail.entries = entries;
            detail.cursor = cursor;
            detail.moved = focus.is_some();
            detail.table_state = TableState::default();
        }
    }

    fn detail_enter(&mut self) {
        let Some(detail) = &self.detail else { return };
        let Some(entry) = detail.entries.get(detail.cursor) else { return };
        if entry.dir {
            let dir = entry.path.clone();
            self.detail_open_dir(dir, None, true);
        } else if self.has_selection() {
            self.reviewing = true;
        } else {
            self.flash = Some("that is a file: space marks it".to_string());
        }
    }

    fn detail_up(&mut self) {
        let Some(detail) = &mut self.detail else { return };
        let Some(popped) = detail.stack.pop() else {
            let app_idx = detail.app_idx;
            self.detail = None;
            self.cursor = app_idx.min(self.apps.len().saturating_sub(1));
            return;
        };
        if let Some(parent) = detail.stack.last().cloned() {
            self.detail_open_dir(parent, Some(&popped), false);
        } else {
            let app_idx = detail.app_idx;
            if let Some(entries) = self.root_entries(app_idx)
                && let Some(detail) = &mut self.detail
            {
                detail.cursor = entries.iter().position(|e| e.path == popped).unwrap_or(0);
                detail.entries = entries;
                detail.moved = true;
                detail.table_state = TableState::default();
            }
        }
    }

    fn toggle_detail(&mut self, advance: bool) {
        let Some(detail) = &self.detail else { return };
        let app_idx = detail.app_idx;
        let Some(app) = self.apps.get(app_idx) else { return };
        if app.running {
            self.quitting = Some(app_idx);
            return;
        }
        if self.picked.get(app_idx).copied().unwrap_or(false) {
            self.flash = Some(format!("Whole {} app is selected — unselect it in the app list to pick individual pieces.", app.name));
            return;
        }
        let app_name = app.name.clone();
        let Some(entry) = detail.entries.get(detail.cursor) else { return };
        let path = entry.path.clone();
        let bytes = entry.bytes;
        let item_risk = entry.risk;
        let len = detail.entries.len();

        if self.detail_marks.remove(&path).is_some() {
            return;
        }
        if let Err(e) = self.guard.check_pick(&path) {
            self.flash = Some(format!("pureko won't touch this: {e:#}"));
            return;
        }
        if let Some(parent) = self.detail_marks.keys().find(|m| path.starts_with(m)) {
            self.flash = Some(format!("already going with {}", tilde(parent, &self.home)));
            return;
        }
        self.detail_marks.retain(|m, _| !m.starts_with(&path));
        self.detail_marks.insert(path, DetailMark { app_name, bytes, risk: item_risk });
        if let Some(why) = item_risk {
            self.flash = Some(format!("⚠ marked, but careful: {why}"));
        }
        if advance && let Some(detail) = &mut self.detail {
            detail.cursor = (detail.cursor + 1).min(len.saturating_sub(1));
        }
    }

    fn sized(&mut self, path: PathBuf, bytes: u64) {
        self.sizing.remove(&path);
        if let Some(mark) = self.detail_marks.get_mut(&path) {
            mark.bytes = Some(bytes);
        }
        self.sizes.insert(path.clone(), bytes);
        if let Some(detail) = &mut self.detail
            && let Some(entry) = detail.entries.iter_mut().find(|e| e.path == path)
        {
            entry.bytes = Some(bytes);
            let focus = detail.entries.get(detail.cursor).filter(|_| detail.moved).map(|e| e.path.clone());
            detail.entries.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)).then_with(|| a.label.cmp(&b.label)));
            detail.cursor = focus.and_then(|f| detail.entries.iter().position(|e| e.path == f)).unwrap_or(0);
        }
    }

    fn active_app_idx(&self) -> Option<usize> {
        let idx = self.detail.as_ref().map_or(self.cursor, |d| d.app_idx);
        (idx < self.apps.len()).then_some(idx)
    }

    fn refresh_running(&mut self) {
        let procs = platform::processes();
        for (app, picked) in self.apps.iter_mut().zip(&mut self.picked) {
            let inside = format!("{}/", app.path.display());
            app.running = procs.as_ref().is_some_and(|p| p.iter().any(|c| c.starts_with(&inside)));
            if app.running {
                *picked = false;
                self.detail_marks.retain(|path, _| !app.owns_path(path));
            }
        }
        self.free = platform::free_space(&self.home);
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<UninstallOut> {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if self.reviewing || self.quitting.is_some() || self.palette.is_some() {
                    return None;
                }
                if let Some(detail) = &mut self.detail {
                    detail.moved = true;
                    detail.cursor = detail.cursor.saturating_sub(1);
                } else {
                    self.moved = true;
                    self.cursor = self.cursor.saturating_sub(1);
                }
            }
            MouseEventKind::ScrollDown => {
                if self.reviewing || self.quitting.is_some() || self.palette.is_some() {
                    return None;
                }
                if let Some(detail) = &mut self.detail {
                    detail.moved = true;
                    let last = detail.entries.len().saturating_sub(1);
                    detail.cursor = (detail.cursor + 1).min(last);
                } else {
                    self.moved = true;
                    let last = self.apps.len().saturating_sub(1);
                    self.cursor = (self.cursor + 1).min(last);
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if self.palette.is_some() {
                    self.palette = None;
                } else if self.reviewing {
                    self.reviewing = false;
                } else if self.quitting.is_some() {
                    self.quitting = None;
                    self.flash = Some("Cancelled.".to_string());
                } else if self.detail.is_some() {
                    self.detail_up();
                } else {
                    return Some(UninstallOut::Back);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.reviewing || self.quitting.is_some() || self.palette.is_some() {
                    return None;
                }
                self.flash = None;
                if let Some(detail) = &mut self.detail {
                    let idx =
                        table_row_at(detail.table_area, detail.table_state.offset(), 1, detail.entries.len(), mouse.column, mouse.row)?;
                    let was_selected = idx == detail.cursor;
                    let rel_col = mouse.column.saturating_sub(detail.table_area.x);
                    let is_dir = detail.entries.get(idx).is_some_and(|e| e.dir);
                    detail.cursor = idx;
                    detail.moved = true;
                    if rel_col < 5 {
                        self.toggle_detail(false);
                    } else if was_selected {
                        if is_dir {
                            self.detail_enter();
                        } else {
                            self.toggle_detail(false);
                        }
                    }
                } else {
                    let idx = table_row_at(self.table_area, self.table_state.offset(), 1, self.apps.len(), mouse.column, mouse.row)?;
                    let was_selected = idx == self.cursor;
                    let rel_col = mouse.column.saturating_sub(self.table_area.x);
                    self.cursor = idx;
                    self.moved = true;
                    if rel_col < 4 {
                        self.toggle_app(false);
                    } else if was_selected {
                        self.open_detail(idx);
                    }
                }
            }
            _ => {}
        }
        None
    }
}

enum UninstallOut {
    Done(Fate),
    Back,
    Quit,
    RunSetup,
    RunUpdate,
}

/// `Exit::Done` carries what to delete, already set to the Trash or to delete for good.
pub fn choose(
    home: &Path,
    guard: &Guard,
    procs: Option<Vec<String>>,
    free: Option<u64>,
    back: bool,
    cfg: &mut Config,
) -> Result<Exit<Vec<Item>>> {
    let rx = start(home.to_path_buf(), procs);
    let (size_tx, size_rx) = mpsc::channel();
    let mut s = Screen {
        apps: Vec::new(),
        picked: Vec::new(),
        detail_marks: BTreeMap::new(),
        cursor: 0,
        scanning: true,
        moved: false,
        detail: None,
        sizes: HashMap::new(),
        sizing: HashSet::new(),
        size_tx,
        reviewing: false,
        quitting: None,
        palette: None,
        flash: None,
        tick: 0,
        free,
        home: home.to_path_buf(),
        guard,
        back,
        table_state: TableState::default(),
        table_area: Rect::default(),
    };
    let fate = loop {
        let mut terminal = ratatui::init();
        let mouse = MouseGuard::enable();
        let result = event_loop(&mut terminal, &mut s, &rx, &size_rx, cfg);
        drop(mouse);
        ratatui::restore();
        match result? {
            UninstallOut::Done(fate) => break fate,
            UninstallOut::Back => return Ok(Exit::Back),
            UninstallOut::Quit => return Ok(Exit::Quit),
            UninstallOut::RunSetup => {
                let _ = setup::run(home, true);
                *cfg = crate::config::load(home);
                s.refresh_running();
                s.flash = Some("setup updated".to_string());
            }
            UninstallOut::RunUpdate => {
                run_update_pause(home);
                s.flash = Some("returned from update".to_string());
            }
        }
    };
    let action = match fate {
        Fate::Trash => Action::Trash,
        Fate::Delete => Action::RemovePicked,
    };
    let items = build_items(s.apps, s.picked, s.detail_marks, home, action);
    Ok(Exit::Done(items))
}

fn build_items(apps: Vec<App>, picked: Vec<bool>, detail_marks: BTreeMap<PathBuf, DetailMark>, home: &Path, action: Action) -> Vec<Item> {
    // Two copies of one app share its Library folders: those go only when every copy does.
    let kept: Vec<String> = apps.iter().zip(&picked).filter(|(_, on)| !**on).map(|(a, _)| a.bundle_id.clone()).collect();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut items = Vec::new();
    for (mut app, _) in apps.into_iter().zip(picked).filter(|(_, on)| *on) {
        if kept.contains(&app.bundle_id) {
            app.leftovers.clear();
        }
        seen.push(app.path.clone());
        let mut bundle = Item::new(Category::Apps, format!("{}.app", app.name), app.path, action.clone());
        bundle.bytes = app.bytes;
        items.push(bundle);
        for (path, bytes) in app.leftovers {
            if seen.iter().any(|s| path.starts_with(s)) {
                continue;
            }
            seen.push(path.clone());
            let kind = path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut item = Item::new(Category::Apps, format!("{} · {kind}", app.name), path, action.clone());
            item.bytes = bytes;
            items.push(item);
        }
    }
    for (path, mark) in detail_marks {
        if seen.iter().any(|s| path.starts_with(s)) {
            continue;
        }
        seen.push(path.clone());
        let bytes = mark.bytes.unwrap_or_else(|| disk_usage(&path));
        let label = format!("{} · {}", mark.app_name, tilde(&path, home));
        let mut item = Item::new(Category::Apps, label, path, action.clone());
        item.bytes = bytes;
        items.push(item);
    }
    items
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    s: &mut Screen<'_>,
    rx: &Receiver<Found>,
    size_rx: &Receiver<(PathBuf, u64)>,
    cfg: &mut Config,
) -> Result<UninstallOut> {
    loop {
        while let Ok(found) = rx.try_recv() {
            match found {
                Found::App(app) => s.insert(*app),
                Found::Done => s.scanning = false,
            }
        }
        while let Ok((path, bytes)) = size_rx.try_recv() {
            s.sized(path, bytes);
        }
        terminal.draw(|f| draw(f, s, cfg))?;
        let wait = if s.scanning || !s.sizing.is_empty() { TICK } else { Duration::from_secs(3600) };
        if !event::poll(wait)? {
            s.tick = s.tick.wrapping_add(1);
            continue;
        }
        match event::read()? {
            Event::Mouse(mouse) => {
                if let Some(out) = s.handle_mouse(mouse) {
                    return Ok(out);
                }
            }
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                if let Some(out) = handle_key(s, key.code, key.modifiers, cfg) {
                    return Ok(out);
                }
            }
            _ => {}
        }
    }
}

fn handle_key(s: &mut Screen<'_>, code: KeyCode, mods: KeyModifiers, cfg: &mut Config) -> Option<UninstallOut> {
    if let Some(p) = &mut s.palette {
        match p.handle(code, mods, &s.home, cfg) {
            PaletteOutcome::Stay => {}
            PaletteOutcome::Close(msg) => {
                s.palette = None;
                s.flash = msg;
            }
            PaletteOutcome::Rescan(msg) => {
                s.palette = None;
                s.refresh_running();
                s.flash = msg.or_else(|| Some("Refreshed running apps.".to_string()));
            }
            PaletteOutcome::RunSetup => {
                s.palette = None;
                return Some(UninstallOut::RunSetup);
            }
            PaletteOutcome::RunUpdate => {
                s.palette = None;
                return Some(UninstallOut::RunUpdate);
            }
        }
        return None;
    }
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Some(UninstallOut::Quit);
    }
    if s.reviewing {
        match fate_key(code) {
            Some(Some(fate)) => return Some(UninstallOut::Done(fate)),
            Some(None) => s.reviewing = false,
            None => {}
        }
        return None;
    }
    let vim = cfg.keymap.is_vim();
    let quit_key = if vim { "K" } else { "k" };
    if let Some(idx) = s.quitting.take() {
        let force = matches!(code, KeyCode::Char('F'));
        let confirmed = force || matches!(code, KeyCode::Char('y' | 'Y'));
        if confirmed && let Some(app) = s.apps.get(idx) {
            let (name, path, id) = (app.name.clone(), app.path.clone(), app.bundle_id.clone());
            let stopped = stop_app(&path, &id, force);
            s.refresh_running();
            let still_open = s.apps.get(idx).is_some_and(|a| a.running);
            s.flash = Some(match (stopped, still_open, force) {
                (_, false, _) => format!("Stopped {name} — press space to select it."),
                (true, true, false) => format!("{name} is still running — press {quit_key} then F to force kill."),
                (_, true, true) => format!("Couldn't stop {name} (may be a system/root helper; quit it manually)."),
                (false, true, false) => format!("Couldn't quit {name} — press {quit_key} then F to force kill."),
            });
        } else {
            s.flash = Some("Cancelled.".to_string());
        }
        return None;
    }
    s.flash = None;

    if s.detail.is_some() {
        return handle_detail_key(s, code, vim);
    }

    let last = s.apps.len().saturating_sub(1);
    s.moved |= matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::Char(' ') | KeyCode::Home | KeyCode::End)
        || (vim && matches!(code, KeyCode::Char('k' | 'j' | 'g' | 'G')));
    match code {
        KeyCode::Char('q') | KeyCode::Esc => return Some(UninstallOut::Back),
        KeyCode::Char(':') => s.palette = Some(Palette::new()),
        KeyCode::Up => s.cursor = s.cursor.saturating_sub(1),
        KeyCode::Char('k') if vim => s.cursor = s.cursor.saturating_sub(1),
        KeyCode::Down => s.cursor = (s.cursor + 1).min(last),
        KeyCode::Char('j') if vim => s.cursor = (s.cursor + 1).min(last),
        KeyCode::Home => s.cursor = 0,
        KeyCode::Char('g') if vim => s.cursor = 0,
        KeyCode::End => s.cursor = last,
        KeyCode::Char('G') if vim => s.cursor = last,
        KeyCode::Char(' ') => s.toggle_app(true),
        KeyCode::Right => {
            if s.cursor < s.apps.len() {
                s.open_detail(s.cursor);
            }
        }
        KeyCode::Char('l') if vim => {
            if s.cursor < s.apps.len() {
                s.open_detail(s.cursor);
            }
        }
        KeyCode::Char('o') => {
            if let Some(app) = s.apps.get(s.cursor) {
                platform::reveal(&app.path);
            }
        }
        KeyCode::Char('K') => request_quit(s),
        KeyCode::Char('k') if !vim => request_quit(s),
        KeyCode::Char('r') => {
            s.refresh_running();
            s.flash = Some("Refreshed running apps.".to_string());
        }
        KeyCode::Char('d') | KeyCode::Delete => {
            if s.has_selection() {
                s.reviewing = true;
            } else {
                s.flash = Some("nothing selected: press space on an app first".to_string());
            }
        }
        KeyCode::Enter if s.has_selection() => s.reviewing = true,
        KeyCode::Enter if s.cursor < s.apps.len() => s.open_detail(s.cursor),
        _ => {}
    }
    None
}

fn handle_detail_key(s: &mut Screen<'_>, code: KeyCode, vim: bool) -> Option<UninstallOut> {
    let last = s.detail.as_ref().map_or(0, |d| d.entries.len().saturating_sub(1));
    if let Some(detail) = &mut s.detail {
        detail.moved |= matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::Char(' ') | KeyCode::Home | KeyCode::End)
            || (vim && matches!(code, KeyCode::Char('k' | 'j' | 'g' | 'G')));
    }
    match code {
        KeyCode::Left | KeyCode::Backspace | KeyCode::Esc => s.detail_up(),
        KeyCode::Char('h') if vim => s.detail_up(),
        KeyCode::Char(':') => s.palette = Some(Palette::new()),
        KeyCode::Char('q') => {
            if let Some(detail) = s.detail.take() {
                s.cursor = detail.app_idx.min(s.apps.len().saturating_sub(1));
            }
        }
        KeyCode::Up => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = detail.cursor.saturating_sub(1);
            }
        }
        KeyCode::Char('k') if vim => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = detail.cursor.saturating_sub(1);
            }
        }
        KeyCode::Down => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = (detail.cursor + 1).min(last);
            }
        }
        KeyCode::Char('j') if vim => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = (detail.cursor + 1).min(last);
            }
        }
        KeyCode::Home => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = 0;
            }
        }
        KeyCode::Char('g') if vim => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = 0;
            }
        }
        KeyCode::End => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = last;
            }
        }
        KeyCode::Char('G') if vim => {
            if let Some(detail) = &mut s.detail {
                detail.cursor = last;
            }
        }
        KeyCode::Right | KeyCode::Enter => s.detail_enter(),
        KeyCode::Char('l') if vim => s.detail_enter(),
        KeyCode::Char(' ') => s.toggle_detail(true),
        KeyCode::Char('o') => {
            if let Some(path) = s.detail.as_ref().and_then(|d| d.entries.get(d.cursor)).map(|e| e.path.clone()) {
                platform::reveal(&path);
            }
        }
        KeyCode::Char('K') => request_quit(s),
        KeyCode::Char('k') if !vim => request_quit(s),
        KeyCode::Char('r') => {
            s.refresh_running();
            s.flash = Some("Refreshed running apps.".to_string());
        }
        KeyCode::Char('d') | KeyCode::Delete => {
            if s.has_selection() {
                s.reviewing = true;
            } else {
                s.flash = Some("nothing selected: press space to mark an item first".to_string());
            }
        }
        _ => {}
    }
    None
}

fn request_quit(s: &mut Screen<'_>) {
    if let Some(idx) = s.active_app_idx()
        && let Some(app) = s.apps.get(idx)
    {
        if app.running {
            s.quitting = Some(idx);
        } else {
            s.flash = Some(format!("{} is not running.", app.name));
        }
    }
}

fn draw(f: &mut Frame, s: &mut Screen<'_>, cfg: &Config) {
    let quit_key = if cfg.keymap.is_vim() { "K" } else { "k" };
    if s.detail.is_some() {
        draw_detail(f, s, quit_key);
    } else {
        draw_apps(f, s, quit_key);
    }
    if s.reviewing {
        draw_review(f, s);
    }
    if let Some(p) = &s.palette {
        p.draw(f, cfg);
    }
}

fn draw_apps(f: &mut Frame, s: &mut Screen<'_>, quit_key: &'static str) {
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
            let (partial_n, partial_b) = s.app_detail_picks(app);
            let (mark, note, style) = match (app.running, *on, partial_n > 0) {
                (true, _, _) => ("–".dark_gray(), "open: quit it first".yellow(), Style::new().add_modifier(Modifier::DIM)),
                (false, true, _) => ("●".green(), leftover_note(app).dark_gray(), Style::new()),
                (false, false, true) => ("◐".yellow(), format!("{partial_n} picked ({})", human(partial_b)).yellow(), Style::new()),
                (false, false, false) => ("○".dark_gray(), leftover_note(app).dark_gray(), Style::new()),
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
    s.table_area = body;
    s.table_state.select(Some(s.cursor));
    f.render_stateful_widget(table, body, &mut s.table_state);

    let block = Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray());
    if let Some(app) = s.apps.get(s.cursor) {
        let mut lines =
            vec![Line::from(vec!["App:   ".dark_gray(), tilde(&app.path, &s.home).into(), format!("  {}", human(app.bytes)).dark_gray()])];
        if app.running {
            lines.push(
                Line::from(format!("Open right now. Press {quit_key} or space to quit (asks first), or enter/→ to inspect files."))
                    .yellow(),
            );
        }
        if app.leftovers.is_empty() {
            lines.push(Line::from("Leaves nothing behind in your Library.").dark_gray());
        }
        let max_preview = if app.running { 3 } else { 4 };
        for (path, bytes) in app.leftovers.iter().take(max_preview) {
            lines.push(Line::from(vec!["Also:  ".dark_gray(), tilde(path, &s.home).into(), format!("  {}", human(*bytes)).dark_gray()]));
        }
        if app.leftovers.len() > max_preview {
            let more = app.leftovers.len() - max_preview;
            lines.push(Line::from(format!("       +{more} more — press enter or → to inspect everything & subfolders")).cyan());
        } else if !app.leftovers.is_empty() {
            lines.push(Line::from("       press → (or enter) to inspect folders inside").dark_gray());
        }
        let block = block.title(Line::from(format!(" {} · {} ", app.name, app.bundle_id)).bold());
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), info);
    } else {
        f.render_widget(block, info);
    }

    draw_footer(f, s, foot, false, quit_key);
}

fn draw_detail(f: &mut Frame, s: &mut Screen<'_>, quit_key: &'static str) {
    let [head, crumb, body, info, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(2), Constraint::Fill(1), Constraint::Length(5), Constraint::Length(3)])
            .areas(f.area());

    let Some(app_idx) = s.detail.as_ref().map(|d| d.app_idx) else { return };
    let Some(app) = s.apps.get(app_idx) else { return };
    let app_name = app.name.clone();
    let app_running = app.running;
    let app_total = app.total();
    let whole_picked = s.picked.get(app_idx).copied().unwrap_or(false);

    let badge = if app_running {
        format!("  ·  Uninstall · {app_name} · open ({quit_key} to quit)").yellow()
    } else {
        format!("  ·  Uninstall · {app_name} · {}", human(app_total)).cyan()
    };
    f.render_widget(header(s.free, badge), head);

    let Some(detail) = &mut s.detail else { return };
    let sizing_here = detail.entries.iter().any(|e| e.bytes.is_none());
    let spin = if sizing_here { format!("  {} sizing", spinner(s.tick)).cyan() } else { Span::raw("") };
    let here_bytes: u64 = detail.entries.iter().filter_map(|e| e.bytes).sum();
    let where_line = match detail.stack.last() {
        Some(dir) => Line::from(vec![
            format!(" {app_name} › ").dark_gray(),
            tilde(dir, &s.home).bold(),
            format!("  {}", human(here_bytes)).dark_gray(),
            spin,
        ]),
        None => Line::from(vec![
            format!(" {app_name}").bold(),
            format!("  {} items · {}", detail.entries.len(), human(app_total)).dark_gray(),
            "   enter/→ opens a folder · ← goes back".dark_gray(),
        ]),
    };
    f.render_widget(where_line, crumb);

    let biggest = detail.entries.iter().filter_map(|e| e.bytes).max().unwrap_or(0).max(1);
    let rows: Vec<Row> = detail
        .entries
        .iter()
        .map(|e| {
            let marked = whole_picked || s.detail_marks.contains_key(&e.path) || s.detail_marks.keys().any(|m| e.path.starts_with(m));
            let (mark, style) = match (app_running, marked) {
                (true, _) => ("–".dark_gray(), Style::new().add_modifier(Modifier::DIM)),
                (false, true) => ("●".green(), Style::new()),
                (false, false) => ("○".dark_gray(), Style::new()),
            };
            let warn = if e.risk.is_some() { "⚠ ".yellow() } else { "  ".into() };
            let name = if e.dir { format!("{}/", e.label).bold() } else { e.label.clone().into() };
            let (size, size_bar) = match e.bytes {
                Some(b) => (human(b), bar(b, biggest)),
                None => ("…".to_string(), String::new()),
            };
            Row::new(vec![
                Cell::from(Line::from(vec![mark, " ".into(), warn, name])),
                Cell::from(e.kind.dark_gray()),
                Cell::from(size_bar.cyan()),
                Cell::from(Line::from(size).right_aligned()),
            ])
            .style(style)
        })
        .collect();
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(8), Constraint::Length(16), Constraint::Length(10)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    detail.table_area = body;
    detail.table_state.select(Some(detail.cursor));
    f.render_stateful_widget(table, body, &mut detail.table_state);

    let block = Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray());
    if let Some(e) = detail.entries.get(detail.cursor) {
        let mut lines = vec![Line::from(vec!["Path:  ".dark_gray(), tilde(&e.path, &s.home).into()])];
        if app_running {
            lines.push(
                Line::from(format!("App is open right now. Press {quit_key} or space to quit it (asks first) before removing.")).yellow(),
            );
        } else {
            match (s.guard.check_pick(&e.path), e.risk) {
                (Err(why), _) => lines.push(Line::from(format!("Read-only here ({why:#}).")).dark_gray()),
                (Ok(()), Some(why)) => lines.push(Line::from(format!("⚠ Careful: {why}.")).yellow()),
                (Ok(()), None) => lines.push(
                    Line::from(format!(
                        "{}space marks it · o shows it in {}",
                        if e.dir { "enter/→ opens it · " } else { "" },
                        platform::TEXT.files
                    ))
                    .dark_gray(),
                ),
            }
        }
        let block = block.title(Line::from(format!(" {} ", e.label)).bold());
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), info);
    } else {
        f.render_widget(block.title(" empty folder ".dark_gray()), info);
    }

    draw_footer(f, s, foot, true, quit_key);
}

fn draw_footer(f: &mut Frame, s: &Screen<'_>, foot: Rect, in_detail: bool, quit_key: &'static str) {
    let (apps, items, bytes, unknown) = s.selection();
    let status = if let Some(idx) = s.quitting
        && let Some(app) = s.apps.get(idx)
    {
        Line::from(vec![
            format!(" Quit {}? Unsaved work may be lost. ", app.name).bold().white().on_red(),
            "  y = quit · F = force kill · other = cancel".dark_gray(),
        ])
    } else if let Some(msg) = &s.flash {
        Line::from(format!(" {msg}")).yellow()
    } else if apps + items == 0 {
        if in_detail {
            Line::from(" Enter/→ opens folders · space marks pieces · d removes.").dark_gray()
        } else {
            Line::from(" Enter = details · space = select. Nothing goes before you choose how.").dark_gray()
        }
    } else {
        let mut parts = Vec::new();
        if apps > 0 {
            parts.push(format!("{apps} {}", plural(apps, "app")));
        }
        if items > 0 {
            parts.push(format!("{items} {}", plural(items, "item")));
        }
        Line::from(vec![
            format!(" {} selected", parts.join(", ")).bold(),
            format!(" · {}{}", human(bytes), if unknown { "+" } else { "" }).into(),
            "   d to remove".dark_gray(),
        ])
    };
    let keys = if in_detail {
        Line::from(vec![
            " enter/→".bold(),
            " open · ".dark_gray(),
            "←".bold(),
            " back · ".dark_gray(),
            "space".bold(),
            " mark · ".dark_gray(),
            "d".bold(),
            " remove · ".dark_gray(),
            quit_key.bold(),
            " quit app · ".dark_gray(),
            "o".bold(),
            format!(" {} · ", platform::TEXT.files).dark_gray(),
            ":".bold(),
            " settings".dark_gray(),
        ])
    } else {
        Line::from(vec![
            " enter/→".bold(),
            if apps + items > 0 { " remove/details · ".dark_gray() } else { " details · ".dark_gray() },
            "space".bold(),
            " select · ".dark_gray(),
            "d".bold(),
            " remove · ".dark_gray(),
            quit_key.bold(),
            " quit app · ".dark_gray(),
            "r".bold(),
            " refresh · ".dark_gray(),
            ":".bold(),
            " settings · ".dark_gray(),
            "q".bold(),
            if s.back { " back".dark_gray() } else { " quit".dark_gray() },
        ])
    };
    f.render_widget(Paragraph::new(vec![Line::default(), status, keys]), foot);
}

fn draw_review(f: &mut Frame, s: &Screen<'_>) {
    let (apps, items, bytes, unknown) = s.selection();
    let mut list: Vec<Line<'static>> = Vec::new();
    for a in s.apps.iter().zip(&s.picked).filter(|(_, on)| **on).map(|(a, _)| a) {
        if list.len() >= 12 {
            break;
        }
        list.push(Line::from(vec![
            format!("  {:>10}  ", human(a.total())).dark_gray(),
            a.name.clone().bold(),
            format!("  {}", leftover_note(a)).dark_gray(),
        ]));
    }
    for (path, mark) in &s.detail_marks {
        if list.len() >= 12 {
            break;
        }
        let size = mark.bytes.map_or_else(|| "…".to_string(), human);
        let mut line = vec![format!("  {size:>10}  ").dark_gray(), tilde(path, &s.home).into()];
        if let Some(why) = mark.risk {
            line.push(format!("  ⚠ {why}").yellow());
        }
        list.push(Line::from(line));
    }
    let total_picks = apps + items;
    if total_picks > 12 {
        list.push(Line::from(format!("  and {} more", total_picks - 12)).dark_gray());
    }
    let risky = s.detail_marks.values().filter(|m| m.risk.is_some()).count();
    let title = match (apps, items) {
        (a, 0) => format!("Remove {a} {}", plural(a, "app")),
        (0, i) => format!("Remove {i} {}", plural(i, "item")),
        (a, i) => format!("Remove {a} {} and {i} {}", plural(a, "app"), plural(i, "item")),
    };
    let total = format!("{}{}", human(bytes), if unknown { "+" } else { "" });
    draw_fate(f, &title, list, &total, risky);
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
    use super::{App, DetailMark, build_items, parse_pids_inside, xml_bundle_id};
    use crate::model::Action;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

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

    #[test]
    fn build_items_merges_whole_apps_and_detail_marks_without_duplicates() {
        let home = Path::new("/Users/test");
        let app_a = App {
            name: "Claude".into(),
            path: PathBuf::from("/Applications/Claude.app"),
            bundle_id: "com.anthropic.claudefordesktop".into(),
            bytes: 700,
            leftovers: vec![(home.join("Library/Application Support/Claude"), 14_000)],
            running: false,
        };
        let app_b = App {
            name: "Zed".into(),
            path: PathBuf::from("/Applications/Zed.app"),
            bundle_id: "dev.zed.Zed".into(),
            bytes: 300,
            leftovers: vec![(home.join("Library/Application Support/Zed"), 2_000)],
            running: false,
        };
        let mut marks = BTreeMap::new();
        // Nested inside picked app_b's leftover -> should be deduplicated.
        marks.insert(
            home.join("Library/Application Support/Zed/languages"),
            DetailMark { app_name: "Zed".into(), bytes: Some(500), risk: None },
        );
        // Individual subfolder inside unpicked app_a -> should be included!
        marks.insert(
            home.join("Library/Application Support/Claude/vm_bundles"),
            DetailMark { app_name: "Claude".into(), bytes: Some(12_000), risk: None },
        );
        let items = build_items(vec![app_a, app_b], vec![false, true], marks, home, Action::Trash);
        let paths: Vec<PathBuf> = items.iter().map(|i| i.path.clone()).collect();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/Applications/Zed.app"),
                home.join("Library/Application Support/Zed"),
                home.join("Library/Application Support/Claude/vm_bundles"),
            ]
        );
    }
}
