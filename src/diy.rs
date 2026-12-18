//! Do it yourself: your folders, biggest first. Mark what you want gone, anywhere you like; at
//! the end choose whether it goes to the Trash (Recycle Bin) or is deleted for good. pureko doesn't decide
//! what is junk here: it warns when a pick looks risky and the guard refuses what the system needs.

use crate::config::Config;
use crate::guard::Guard;
use crate::model::{Action, Category, Item, human, tilde};
use crate::palette::{Outcome as PaletteOutcome, Palette, run_update_pause};
use crate::platform::{self, Zone};
use crate::setup;
use crate::size::disk_usage;
use crate::ui::{Exit, Fate, MouseGuard, TICK, draw_fate, fate_key, header, plural, spinner, table_row_at};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, SystemTime};

/// Why deleting this could hurt, in plain words; `None` when it looks harmless.
/// A warning, never a refusal: the guard alone refuses.
pub fn risk(path: &Path, meta: &Metadata, home: &Path) -> Option<&'static str> {
    let rel = path.strip_prefix(home).ok()?;
    let mut parts = rel.components().filter_map(|c| c.as_os_str().to_str());
    let first = parts.next()?;
    let second = parts.next();
    match platform::zone(first, second) {
        Zone::Safe => return None,
        Zone::Risky(why) => return Some(why),
        Zone::Unknown => {}
    }
    if meta.is_dir() && path.join(".git").exists() {
        return Some("a project with its history (.git): work not pushed anywhere is lost");
    }
    let days = SystemTime::now().duration_since(meta.modified().ok()?).ok()?.as_secs() / 86_400;
    (days < 3).then_some("changed in the last few days: it may still be in use")
}

struct Entry {
    name: String,
    path: PathBuf,
    dir: bool,
    /// `None` while a folder is still being sized.
    bytes: Option<u64>,
    risk: Option<&'static str>,
}

struct Mark {
    bytes: Option<u64>,
    risk: Option<&'static str>,
}

struct Screen<'a> {
    root: PathBuf,
    cwd: PathBuf,
    entries: Vec<Entry>,
    cursor: usize,
    /// Moved by hand in this folder: re-sorting keeps the cursor on its entry, not at the top.
    moved: bool,
    /// Marked paths, kept while you move between folders.
    marks: BTreeMap<PathBuf, Mark>,
    /// Folder sizes already known: going back up is instant.
    sizes: HashMap<PathBuf, u64>,
    sizing: HashSet<PathBuf>,
    tx: Sender<(PathBuf, u64)>,
    reviewing: bool,
    /// `q` with marks pressed once: the next `q` leaves.
    leaving: bool,
    palette: Option<Palette>,
    flash: Option<(String, bool)>,
    tick: usize,
    free: Option<u64>,
    home: PathBuf,
    guard: &'a Guard,
    back: bool,
    table_state: TableState,
    table_area: Rect,
}

impl Screen<'_> {
    fn open(&mut self, dir: PathBuf, focus: Option<&Path>) {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                let why = if e.kind() == std::io::ErrorKind::PermissionDenied {
                    "the system doesn't let pureko look inside"
                } else {
                    "can't open it"
                };
                self.flash = Some((why.to_string(), true));
                return;
            }
        };
        self.entries = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let meta = fs::symlink_metadata(&path).ok()?;
                let dir = meta.is_dir();
                let bytes = if dir { self.sizes.get(&path).copied() } else { Some(platform::allocated(&meta)) };
                Some(Entry { name: e.file_name().to_string_lossy().into_owned(), risk: risk(&path, &meta, &self.home), path, dir, bytes })
            })
            .collect();
        self.cwd = dir;
        self.moved = focus.is_some();
        self.sort(focus.map(Path::to_path_buf));
        let todo: Vec<PathBuf> =
            self.entries.iter().filter(|e| e.bytes.is_none() && !self.sizing.contains(&e.path)).map(|e| e.path.clone()).collect();
        self.sizing.extend(todo.iter().cloned());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            todo.into_par_iter().for_each_with(tx, |tx, path| {
                let bytes = disk_usage(&path);
                let _ = tx.send((path, bytes));
            });
        });
    }

    /// Biggest first; the cursor stays on the same entry.
    fn sort(&mut self, focus: Option<PathBuf>) {
        let focus = focus.or_else(|| self.entries.get(self.cursor).filter(|_| self.moved).map(|e| e.path.clone()));
        self.entries.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)).then_with(|| a.name.cmp(&b.name)));
        self.cursor = focus.and_then(|f| self.entries.iter().position(|e| e.path == f)).unwrap_or(0);
    }

    fn sized(&mut self, path: PathBuf, bytes: u64) {
        self.sizing.remove(&path);
        if let Some(mark) = self.marks.get_mut(&path) {
            mark.bytes = Some(bytes);
        }
        let here = self.entries.iter_mut().find(|e| e.path == path);
        self.sizes.insert(path, bytes);
        if let Some(entry) = here {
            entry.bytes = Some(bytes);
            self.sort(None);
        }
    }

    fn sizing_here(&self) -> bool {
        self.entries.iter().any(|e| e.bytes.is_none())
    }

    fn toggle(&mut self, advance: bool) {
        let Some(entry) = self.entries.get(self.cursor) else { return };
        if self.marks.remove(&entry.path).is_some() {
            return;
        }
        if let Err(e) = self.guard.check_pick(&entry.path) {
            self.flash = Some((format!("pureko won't touch this: {e:#}"), true));
            return;
        }
        if let Some(parent) = self.marks.keys().find(|m| entry.path.starts_with(m)) {
            self.flash = Some((format!("already going with {}", tilde(parent, &self.home)), false));
            return;
        }
        // Marking a folder covers anything marked inside it.
        let path = entry.path.clone();
        self.marks.retain(|m, _| !m.starts_with(&path));
        self.marks.insert(path, Mark { bytes: entry.bytes, risk: entry.risk });
        if let Some(risk) = entry.risk {
            self.flash = Some((format!("⚠ marked, but careful: {risk}"), true));
        }
        if advance {
            self.cursor = (self.cursor + 1).min(self.entries.len().saturating_sub(1));
        }
    }

    fn enter(&mut self) {
        let Some(entry) = self.entries.get(self.cursor) else { return };
        if entry.dir {
            let dir = entry.path.clone();
            self.open(dir, None);
        } else {
            self.flash = Some(("that is a file: space marks it".to_string(), false));
        }
    }

    fn up(&mut self) {
        if self.cwd == self.root {
            self.flash = Some(("this is where you started".to_string(), false));
            return;
        }
        if let Some(parent) = self.cwd.parent().map(Path::to_path_buf) {
            let from = self.cwd.clone();
            self.open(parent, Some(&from));
        }
    }

    fn total(&self) -> (u64, bool) {
        self.marks.values().fold((0, false), |(b, unknown), m| (b + m.bytes.unwrap_or(0), unknown || m.bytes.is_none()))
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::ScrollUp if !self.reviewing && self.palette.is_none() => {
                self.moved = true;
                self.cursor = self.cursor.saturating_sub(1);
            }
            MouseEventKind::ScrollDown if !self.reviewing && self.palette.is_none() => {
                self.moved = true;
                let last = self.entries.len().saturating_sub(1);
                self.cursor = (self.cursor + 1).min(last);
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if self.palette.is_some() {
                    self.palette = None;
                } else if self.reviewing {
                    self.reviewing = false;
                } else if self.cwd != self.root {
                    self.up();
                }
            }
            MouseEventKind::Down(MouseButton::Left) if !self.reviewing && self.palette.is_none() => {
                let Some(idx) = table_row_at(self.table_area, self.table_state.offset(), 1, self.entries.len(), mouse.column, mouse.row)
                else {
                    return;
                };
                self.leaving = false;
                self.flash = None;
                let was_selected = idx == self.cursor;
                let rel_col = mouse.column.saturating_sub(self.table_area.x);
                let is_dir = self.entries.get(idx).is_some_and(|e| e.dir);
                self.cursor = idx;
                self.moved = true;
                if rel_col < 5 {
                    self.toggle(false);
                } else if was_selected {
                    if is_dir {
                        self.enter();
                    } else {
                        self.toggle(false);
                    }
                }
            }
            _ => {}
        }
    }
}

enum DiyOut {
    Done(Fate),
    Back,
    Quit,
    RunSetup,
    RunUpdate,
}

/// `start` is where browsing begins and the highest it goes.
pub fn choose(start: &Path, home: &Path, guard: &Guard, free: Option<u64>, back: bool, cfg: &mut Config) -> Result<Exit<Vec<Item>>> {
    let (tx, rx) = mpsc::channel();
    let mut s = Screen {
        root: start.to_path_buf(),
        cwd: start.to_path_buf(),
        entries: Vec::new(),
        cursor: 0,
        moved: false,
        marks: BTreeMap::new(),
        sizes: HashMap::new(),
        sizing: HashSet::new(),
        tx,
        reviewing: false,
        leaving: false,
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
    s.open(start.to_path_buf(), None);
    let fate = loop {
        let mut terminal = ratatui::init();
        let mouse = MouseGuard::enable();
        let result = event_loop(&mut terminal, &mut s, &rx, cfg);
        drop(mouse);
        ratatui::restore();
        match result? {
            DiyOut::Done(fate) => break fate,
            DiyOut::Back => return Ok(Exit::Back),
            DiyOut::Quit => return Ok(Exit::Quit),
            DiyOut::RunSetup => {
                let _ = setup::run(home, true);
                *cfg = crate::config::load(home);
                s.flash = Some(("setup updated".to_string(), false));
            }
            DiyOut::RunUpdate => {
                run_update_pause(home);
                s.flash = Some(("returned from update".to_string(), false));
            }
        }
    };
    let action = match fate {
        Fate::Trash => Action::Trash,
        Fate::Delete => Action::RemovePicked,
    };
    let items = s
        .marks
        .into_iter()
        .map(|(path, mark)| {
            let mut item = Item::new(Category::Picked, tilde(&path, home), path, action.clone());
            // A folder marked before its size came in is sized now, for the summary.
            item.bytes = mark.bytes.unwrap_or_else(|| disk_usage(&item.path));
            item
        })
        .collect();
    Ok(Exit::Done(items))
}

fn event_loop(terminal: &mut DefaultTerminal, s: &mut Screen<'_>, rx: &Receiver<(PathBuf, u64)>, cfg: &mut Config) -> Result<DiyOut> {
    loop {
        while let Ok((path, bytes)) = rx.try_recv() {
            s.sized(path, bytes);
        }
        terminal.draw(|f| draw(f, s, cfg))?;
        let wait = if s.sizing.is_empty() { Duration::from_secs(3600) } else { TICK };
        if !event::poll(wait)? {
            s.tick = s.tick.wrapping_add(1);
            continue;
        }
        let key = match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            Event::Mouse(mouse) => {
                s.handle_mouse(mouse);
                continue;
            }
            _ => continue,
        };
        if let Some(p) = &mut s.palette {
            match p.handle(key.code, key.modifiers, &s.home, cfg) {
                PaletteOutcome::Stay => {}
                PaletteOutcome::Close(msg) => {
                    s.palette = None;
                    s.flash = msg.map(|m| (m, false));
                }
                PaletteOutcome::Rescan(msg) => {
                    s.palette = None;
                    s.sizes.clear();
                    s.sizing.clear();
                    let dir = s.cwd.clone();
                    s.open(dir, None);
                    s.free = platform::free_space(&s.home);
                    s.flash = msg.map(|m| (m, false));
                }
                PaletteOutcome::RunSetup => {
                    s.palette = None;
                    return Ok(DiyOut::RunSetup);
                }
                PaletteOutcome::RunUpdate => {
                    s.palette = None;
                    return Ok(DiyOut::RunUpdate);
                }
            }
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(DiyOut::Quit);
        }
        if s.reviewing {
            match fate_key(key.code) {
                Some(Some(fate)) => return Ok(DiyOut::Done(fate)),
                Some(None) => s.reviewing = false,
                None => {}
            }
            continue;
        }
        let leaving = std::mem::take(&mut s.leaving);
        s.flash = None;
        let last = s.entries.len().saturating_sub(1);
        let vim = cfg.keymap.is_vim();
        s.moved |= matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Char(' ') | KeyCode::Home | KeyCode::End)
            || (vim && matches!(key.code, KeyCode::Char('k' | 'j' | 'g' | 'G')));
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc if s.marks.is_empty() || leaving => return Ok(DiyOut::Back),
            KeyCode::Char('q') | KeyCode::Esc => {
                s.leaving = true;
                s.flash = Some(("press q again to leave; your marks are dropped, nothing deleted".to_string(), true));
            }
            KeyCode::Char(':') => s.palette = Some(Palette::new()),
            KeyCode::Up => s.cursor = s.cursor.saturating_sub(1),
            KeyCode::Char('k') if vim => s.cursor = s.cursor.saturating_sub(1),
            KeyCode::Down => s.cursor = (s.cursor + 1).min(last),
            KeyCode::Char('j') if vim => s.cursor = (s.cursor + 1).min(last),
            KeyCode::Home => s.cursor = 0,
            KeyCode::Char('g') if vim => s.cursor = 0,
            KeyCode::End => s.cursor = last,
            KeyCode::Char('G') if vim => s.cursor = last,
            KeyCode::Right | KeyCode::Enter => s.enter(),
            KeyCode::Char('l') if vim => s.enter(),
            KeyCode::Left | KeyCode::Backspace => s.up(),
            KeyCode::Char('h') if vim => s.up(),
            KeyCode::Char(' ') => s.toggle(true),
            KeyCode::Char('o') => {
                if let Some(e) = s.entries.get(s.cursor) {
                    platform::reveal(&e.path);
                }
            }
            KeyCode::Char('d') | KeyCode::Delete if s.marks.is_empty() => {
                s.flash = Some(("nothing marked yet: space marks a line".to_string(), false));
            }
            KeyCode::Char('d') | KeyCode::Delete => s.reviewing = true,
            _ => {}
        }
    }
}

fn draw(f: &mut Frame, s: &mut Screen<'_>, cfg: &Config) {
    let [head, path, body, info, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(2), Constraint::Fill(1), Constraint::Length(5), Constraint::Length(3)])
            .areas(f.area());
    f.render_widget(header(s.free, "  ·  Do it yourself: you decide what goes".yellow()), head);
    let here: u64 = s.entries.iter().filter_map(|e| e.bytes).sum();
    let spin = if s.sizing_here() { format!("  {} sizing", spinner(s.tick)).cyan() } else { Span::raw("") };
    f.render_widget(Line::from(vec![format!(" {}", tilde(&s.cwd, &s.home)).bold(), format!("  {}", human(here)).dark_gray(), spin]), path);

    let biggest = s.entries.iter().filter_map(|e| e.bytes).max().unwrap_or(0).max(1);
    let rows: Vec<Row> = s
        .entries
        .iter()
        .map(|e| {
            let marked = s.marks.contains_key(&e.path) || s.marks.keys().any(|m| e.path.starts_with(m));
            let mark = if marked { "●".green() } else { "○".dark_gray() };
            let warn = if e.risk.is_some() { "⚠ ".yellow() } else { "  ".into() };
            let name = if e.dir { format!("{}/", e.name).bold() } else { e.name.clone().into() };
            let (size, bar) = match e.bytes {
                Some(b) => (human(b), bar(b, biggest)),
                None => ("…".to_string(), String::new()),
            };
            Row::new(vec![
                Cell::from(Line::from(vec![mark, " ".into(), warn, name])),
                Cell::from(bar.cyan()),
                Cell::from(Line::from(size).right_aligned()),
            ])
        })
        .collect();
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(16), Constraint::Length(10)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    s.table_area = body;
    s.table_state.select(Some(s.cursor));
    f.render_stateful_widget(table, body, &mut s.table_state);

    let block = Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray());
    if let Some(e) = s.entries.get(s.cursor) {
        let mut lines = Vec::new();
        match (s.guard.check_pick(&e.path), e.risk) {
            (Err(why), _) => lines.push(Line::from(format!("pureko won't touch this: {why:#}.")).dark_gray()),
            (Ok(()), Some(risk)) => lines.push(Line::from(format!("⚠ Risky: {risk}.")).yellow()),
            (Ok(()), None) => lines.push(Line::from("Nothing here looks risky, but only you know if you still need it.").dark_gray()),
        }
        lines.push(
            Line::from(format!(
                "{}o shows it in {}",
                if e.dir { "→ opens it to see what is inside · " } else { "" },
                crate::platform::TEXT.files
            ))
            .dark_gray(),
        );
        let block = block.title(Line::from(format!(" {} ", e.name)).bold());
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), info);
    } else {
        f.render_widget(block.title(" empty folder ".dark_gray()), info);
    }

    let (bytes, unknown) = s.total();
    let n = s.marks.len();
    let status = match &s.flash {
        Some((msg, true)) => Line::from(format!(" {msg}")).yellow(),
        Some((msg, false)) => Line::from(format!(" {msg}")),
        None if n == 0 => Line::from(" Mark what you want gone with space. Nothing goes before you choose how.").dark_gray(),
        None => Line::from(vec![
            format!(" {n} marked").bold(),
            format!(" · {}{}", human(bytes), if unknown { " so far" } else { "" }).into(),
            "   d when you are done".dark_gray(),
        ]),
    };
    let keys = Line::from(vec![
        " space".bold(),
        " mark · ".dark_gray(),
        "→ ←".bold(),
        " in/out · ".dark_gray(),
        "d".bold(),
        " done · ".dark_gray(),
        "o".bold(),
        format!(" {} · ", crate::platform::TEXT.files).dark_gray(),
        ":".bold(),
        " settings · ".dark_gray(),
        "q".bold(),
        if s.back { " back".dark_gray() } else { " quit".dark_gray() },
    ]);
    f.render_widget(Paragraph::new(vec![Line::default(), status, keys]), foot);

    if s.reviewing {
        let risky = s.marks.values().filter(|m| m.risk.is_some()).count();
        let mut list: Vec<Line> = s
            .marks
            .iter()
            .take(12)
            .map(|(path, m)| {
                let size = m.bytes.map_or_else(|| "…".to_string(), human);
                let mut line = vec![format!("  {size:>10}  ").dark_gray(), tilde(path, &s.home).into()];
                if let Some(risk) = m.risk {
                    line.push(format!("  ⚠ {risk}").yellow());
                }
                Line::from(line)
            })
            .collect();
        if n > 12 {
            list.push(Line::from(format!("  and {} more", n - 12)).dark_gray());
        }
        let total = format!("{}{} in {n} {}", human(bytes), if unknown { "+" } else { "" }, plural(n, "item"));
        draw_fate(f, "Your picks", list, &total, risky);
    }
    if let Some(p) = &s.palette {
        p.draw(f, cfg);
    }
}

/// A bar as long as this entry is big next to the biggest one here.
pub(crate) fn bar(bytes: u64, biggest: u64) -> String {
    const WIDTH: u64 = 16;
    let cells = (bytes.saturating_mul(WIDTH) / biggest).clamp(u64::from(bytes > 0), WIDTH);
    "█".repeat(usize::try_from(cells).unwrap_or(0))
}
