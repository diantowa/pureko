//! One screen: every category with its total, all selected, expandable to single items.
//! It opens before the scan is done and fills in as items are found.
//! The fast path is `enter` then `y`; `enter` during the scan confirms as soon as it ends.

use crate::config::{Config, Level};
use crate::model::{Category, Item, human, tilde};
use crate::palette::{Outcome as PaletteOutcome, Palette, run_update_pause};
use crate::scan::{Found, Stream};
use crate::setup;
use crate::update::UpdateHint;
use anyhow::Result;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::path::PathBuf;
use std::time::Duration;

pub const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
pub const TICK: Duration = Duration::from_millis(80);

/// Enables terminal mouse reporting while alive and turns it back off on drop so raw escape
/// sequences never leak into the shell on early return or error.
pub struct MouseGuard {
    enabled: bool,
}

impl MouseGuard {
    pub fn enable() -> Self {
        let enabled = execute!(std::io::stdout(), EnableMouseCapture).is_ok();
        Self { enabled }
    }
}

impl Drop for MouseGuard {
    fn drop(&mut self) {
        if self.enabled {
            let _ = execute!(std::io::stdout(), DisableMouseCapture);
        }
    }
}

/// Maps a mouse `(col, row)` inside `area` to a logical table row index.
pub fn table_row_at(area: Rect, offset: usize, row_height: u16, count: usize, col: u16, row: u16) -> Option<usize> {
    if count == 0 || row_height == 0 {
        return None;
    }
    if col < area.x || col >= area.x.saturating_add(area.width) || row < area.y || row >= area.y.saturating_add(area.height) {
        return None;
    }
    let idx = offset.saturating_add(usize::from((row - area.y) / row_height));
    (idx < count).then_some(idx)
}

/// How a screen ended.
pub enum Exit<T> {
    /// The user confirmed: do this.
    Done(T),
    /// `q` / `esc`: back to the menu (or quit, without one).
    Back,
    /// `ctrl-c`: leave pureko.
    Quit,
}

/// Where hand-picked things go, chosen at the very end.
#[derive(Clone, Copy)]
pub enum Fate {
    Trash,
    Delete,
}

/// What a key means on the "Trash or delete" box.
pub fn fate_key(code: KeyCode) -> Option<Option<Fate>> {
    match code {
        KeyCode::Char('t' | 'T') | KeyCode::Enter => Some(Some(Fate::Trash)),
        KeyCode::Char('x' | 'X') => Some(Some(Fate::Delete)),
        KeyCode::Esc | KeyCode::Char('q') => Some(None),
        _ => None,
    }
}

/// The last step of uninstall and do-it-yourself: what will go, and how.
pub fn draw_fate(f: &mut Frame, title: &str, list: Vec<Line<'static>>, total: &str, risky: usize) {
    let mut text = list;
    text.push(Line::default());
    text.push(Line::from(vec!["Total: ".dark_gray(), total.to_string().bold()]));
    if risky > 0 {
        text.push(
            Line::from(format!("⚠ {risky} of these {} risky: read the warnings above.", if risky == 1 { "is" } else { "are" })).yellow(),
        );
    }
    text.push(Line::default());
    text.push(Line::from(vec![
        "  t ".bold().black().on_cyan(),
        format!("  Move to the {}", crate::platform::TEXT.trash).bold(),
        "    you can still put it back".dark_gray(),
    ]));
    text.push(Line::from(vec![
        "  x ".bold().white().on_red(),
        "  Delete for good  ".bold(),
        "    frees the space now, no undo".dark_gray(),
    ]));
    text.push(Line::from(vec!["  esc".dark_gray(), "  keep looking".dark_gray()]));
    let height = u16::try_from(text.len() + 2).unwrap_or(u16::MAX).min(f.area().height);
    let [area] = Layout::vertical([Constraint::Length(height)]).flex(Flex::Center).areas(f.area());
    let [area] = Layout::horizontal([Constraint::Percentage(80)]).flex(Flex::Center).areas(area);
    f.render_widget(Clear, area);
    let block = Block::bordered().title(format!(" {title} ").bold()).border_style(Style::new().cyan());
    f.render_widget(Paragraph::new(text).block(block), area);
}

/// The first line of every screen.
pub fn header(free: Option<u64>, right: Span<'static>) -> Line<'static> {
    let free = free.map(|b| format!("  ·  {} free", human(b))).unwrap_or_default();
    Line::from(vec![" pureko ".bold().black().on_cyan(), " プレコ".cyan(), free.dark_gray(), right])
}

pub fn spinner(tick: usize) -> &'static str {
    SPINNER.get(tick % SPINNER.len()).copied().unwrap_or("·")
}

struct Group {
    category: Category,
    items: Vec<Item>,
    picked: Vec<bool>,
    open: bool,
    scanning: bool,
}

#[derive(PartialEq, Eq)]
enum Check {
    None,
    Some,
    All,
}

impl Group {
    fn selectable(&self) -> impl Iterator<Item = usize> + '_ {
        self.items.iter().enumerate().filter(|(_, i)| i.blocked.is_none()).map(|(n, _)| n)
    }

    fn check(&self) -> Check {
        let (on, total) = self.selectable().fold((0, 0), |(on, t), n| (on + usize::from(self.is_picked(n)), t + 1));
        match on {
            0 => Check::None,
            _ if on == total => Check::All,
            _ => Check::Some,
        }
    }

    fn is_picked(&self, n: usize) -> bool {
        self.picked.get(n).copied().unwrap_or(false)
    }

    fn set_all(&mut self, on: bool) {
        let idx: Vec<usize> = self.selectable().collect();
        for n in idx {
            if let Some(p) = self.picked.get_mut(n) {
                *p = on;
            }
        }
    }

    /// Keeps the list biggest-first while items stream in. Returns the index used.
    fn insert(&mut self, item: Item) -> usize {
        let at = self.items.partition_point(|i| i.bytes >= item.bytes);
        let on = item.preselected();
        self.items.insert(at, item);
        self.picked.insert(at, on);
        at
    }

    /// Found but blocked for now (a browser is running, a tool is broken, ...).
    fn waiting_bytes(&self) -> u64 {
        self.items.iter().filter(|i| i.blocked.is_some()).map(|i| i.bytes).sum()
    }

    /// What this category can actually free: blocked items don't count.
    fn cleanable_bytes(&self) -> u64 {
        self.items.iter().filter(|i| i.blocked.is_none()).map(|i| i.bytes).sum()
    }
}

#[derive(Clone, Copy)]
enum RowRef {
    Group(usize),
    Item(usize, usize),
}

struct App {
    groups: Vec<Group>,
    cursor: usize,
    confirming: bool,
    /// `enter` was pressed mid-scan: confirm once the scan ends.
    armed: bool,
    free: Option<u64>,
    flash: Option<String>,
    /// How long the whole scan took, once it has.
    took: Option<Duration>,
    tick: usize,
    help: bool,
    palette: Option<Palette>,
    home: PathBuf,
    /// `q` goes back to the menu rather than quitting.
    back: bool,
    table_state: TableState,
    table_area: Rect,
}

/// What a key did on the clean screen.
enum Out {
    Clean,
    Refresh,
    Back,
    Quit,
    RunSetup,
    RunUpdate,
}

impl App {
    fn scanning(&self) -> bool {
        self.groups.iter().any(|g| g.scanning)
    }

    fn receive(&mut self, found: Found, took: Option<Duration>) {
        match found {
            Found::Item(item) => {
                let Some(g) = self.groups.iter().position(|g| g.category == item.category) else { return };
                let rows_before: usize = self.groups.iter().take(g).map(|x| 1 + if x.open { x.items.len() } else { 0 }).sum();
                let Some(group) = self.groups.get_mut(g) else { return };
                let at = group.insert(*item);
                // A row appearing above the cursor would slide the selection onto another item.
                if group.open && rows_before + 1 + at <= self.cursor {
                    self.cursor += 1;
                }
            }
            Found::Done(category) => {
                if let Some(group) = self.groups.iter_mut().find(|g| g.category == category) {
                    group.scanning = false;
                }
                if !self.scanning() {
                    self.took = took;
                    if self.armed {
                        self.armed = false;
                        self.ask();
                    }
                }
            }
        }
    }

    fn ask(&mut self) {
        if self.selection().0 == 0 {
            self.flash = Some("nothing selected".to_string());
        } else {
            self.confirming = true;
        }
    }

    fn rows(&self) -> Vec<RowRef> {
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            rows.push(RowRef::Group(g));
            if group.open {
                rows.extend((0..group.items.len()).map(|n| RowRef::Item(g, n)));
            }
        }
        rows
    }

    fn current(&self) -> Option<RowRef> {
        self.rows().get(self.cursor).copied()
    }

    /// (items, bytes, any size is an upper bound, any size is unknown)
    fn selection(&self) -> (usize, u64, bool, bool) {
        let picked = self.groups.iter().flat_map(|g| g.items.iter().enumerate().filter(|(i, _)| g.is_picked(*i)).map(|(_, x)| x));
        picked.fold((0, 0, false, false), |(n, b, a, u), item| (n + 1, b + item.bytes, a || item.approx, u || item.unknown_size))
    }

    fn toggle(&mut self) {
        match self.current() {
            Some(RowRef::Group(g)) => {
                if let Some(group) = self.groups.get_mut(g) {
                    let on = group.check() != Check::All;
                    group.set_all(on);
                }
            }
            Some(RowRef::Item(g, n)) => {
                let Some(group) = self.groups.get_mut(g) else { return };
                if group.items.get(n).is_some_and(|i| i.blocked.is_some()) {
                    self.flash = Some("that one is blocked, see the reason on the right".to_string());
                } else if let Some(p) = group.picked.get_mut(n) {
                    *p = !*p;
                }
            }
            None => {}
        }
    }

    fn set_open(&mut self, open: bool) {
        let g = match self.current() {
            Some(RowRef::Group(g) | RowRef::Item(g, _)) => g,
            None => return,
        };
        if let Some(group) = self.groups.get_mut(g) {
            group.open = open && !group.items.is_empty();
        }
        // Closing from an item jumps back to its category row.
        if !open {
            self.cursor = self.rows().iter().position(|r| matches!(r, RowRef::Group(x) if *x == g)).unwrap_or(0);
        }
    }

    fn move_by(&mut self, delta: isize) {
        let last = self.rows().len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    fn handle(&mut self, code: KeyCode, mods: KeyModifiers, cfg: &mut Config) -> Option<Out> {
        if let Some(p) = &mut self.palette {
            match p.handle(code, mods, &self.home, cfg) {
                PaletteOutcome::Stay => {}
                PaletteOutcome::Close(msg) => {
                    self.palette = None;
                    self.flash = msg;
                }
                PaletteOutcome::Rescan(_) => {
                    self.palette = None;
                    return Some(Out::Refresh);
                }
                PaletteOutcome::RunSetup => {
                    self.palette = None;
                    return Some(Out::RunSetup);
                }
                PaletteOutcome::RunUpdate => {
                    self.palette = None;
                    return Some(Out::RunUpdate);
                }
            }
            return None;
        }
        if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            return Some(Out::Quit);
        }
        if self.help {
            self.help = false;
            return None;
        }
        if self.confirming {
            self.confirming = false;
            self.armed = false;
            return matches!(code, KeyCode::Char('y' | 'Y') | KeyCode::Enter).then_some(Out::Clean);
        }
        self.flash = None;
        let vim = cfg.keymap.is_vim();
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return Some(Out::Back),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('r') => return Some(Out::Refresh),
            KeyCode::Char(':') => self.palette = Some(Palette::new()),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Char('k') if vim => self.move_by(-1),
            KeyCode::Down => self.move_by(1),
            KeyCode::Char('j') if vim => self.move_by(1),
            KeyCode::Home => self.cursor = 0,
            KeyCode::Char('g') if vim => self.cursor = 0,
            KeyCode::End => self.move_by(isize::MAX),
            KeyCode::Char('G') if vim => self.move_by(isize::MAX),
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Right | KeyCode::Tab => self.set_open(true),
            KeyCode::Char('l') if vim => self.set_open(true),
            KeyCode::Left | KeyCode::BackTab => self.set_open(false),
            KeyCode::Char('h') if vim => self.set_open(false),
            KeyCode::Char('a') => {
                let on = !self.groups.iter().all(|g| g.check() == Check::All);
                self.groups.iter_mut().for_each(|g| g.set_all(on));
            }
            KeyCode::Enter if self.scanning() => {
                self.armed = true;
                self.flash = Some("finishing the scan first…".to_string());
            }
            KeyCode::Enter => self.ask(),
            _ => {}
        }
        None
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<Out> {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if !self.help && self.palette.is_none() && !self.confirming {
                    self.move_by(-1);
                }
            }
            MouseEventKind::ScrollDown => {
                if !self.help && self.palette.is_none() && !self.confirming {
                    self.move_by(1);
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if self.palette.is_some() {
                    self.palette = None;
                } else if self.help {
                    self.help = false;
                } else if self.confirming {
                    self.confirming = false;
                    self.armed = false;
                } else {
                    match self.current() {
                        Some(RowRef::Item(_, _)) => self.set_open(false),
                        Some(RowRef::Group(g)) if self.groups.get(g).is_some_and(|x| x.open) => self.set_open(false),
                        _ => return Some(Out::Back),
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.help {
                    self.help = false;
                    return None;
                }
                if self.palette.is_some() || self.confirming {
                    return None;
                }
                let rows = self.rows();
                let idx = table_row_at(self.table_area, self.table_state.offset(), 1, rows.len(), mouse.column, mouse.row)?;
                self.flash = None;
                let was_selected = idx == self.cursor;
                self.cursor = idx;
                let rel_col = mouse.column.saturating_sub(self.table_area.x);
                match rows.get(idx) {
                    Some(RowRef::Group(g)) => {
                        let open = self.groups.get(*g).is_some_and(|x| x.open);
                        if rel_col < 4 {
                            self.set_open(!open);
                        } else if rel_col < 7 {
                            self.toggle();
                        } else if was_selected {
                            self.set_open(!open);
                        }
                    }
                    Some(RowRef::Item(_, _)) if rel_col < 9 || was_selected => self.toggle(),
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }
}

pub struct Choice {
    pub clean: Vec<Item>,
    /// Found but blocked: worth a "next time" tip after cleaning.
    pub waiting: Vec<Item>,
}

pub enum Pick {
    Clean(Choice),
    Refresh,
}

/// Shows the scan as it streams in. `back`: opened from the menu, so `q` returns there and
/// whatever was found is handed back to `stream` for next time.
pub fn choose(
    stream: &mut Stream,
    categories: &[Category],
    free: Option<u64>,
    home: PathBuf,
    back: bool,
    cfg: &mut Config,
    update_hint: &UpdateHint,
) -> Result<Exit<Pick>> {
    let mut order = categories.to_vec();
    order.sort();
    order.dedup();
    // A screen with a single group opens it: there is nothing else to look at.
    let open = order.len() == 1;
    let groups =
        order.into_iter().map(|category| Group { category, items: Vec::new(), picked: Vec::new(), open, scanning: true }).collect();
    let mut app = App {
        groups,
        cursor: 0,
        confirming: false,
        armed: false,
        free,
        flash: None,
        took: None,
        tick: 0,
        help: false,
        palette: None,
        home,
        back,
        table_state: TableState::default(),
        table_area: Rect::default(),
    };

    let outcome = loop {
        let mut terminal = ratatui::init();
        let mouse = MouseGuard::enable();
        let result = event_loop(&mut terminal, &mut app, stream, cfg, update_hint);
        drop(mouse);
        ratatui::restore();
        match result? {
            Out::RunSetup => {
                let _ = setup::run(&app.home, true);
                *cfg = crate::config::load(&app.home);
                break Out::Refresh;
            }
            Out::RunUpdate => {
                run_update_pause(&app.home);
                app.flash = Some("returned from update".to_string());
            }
            other => break other,
        }
    };

    match outcome {
        Out::Clean => {}
        Out::Refresh => return Ok(Exit::Done(Pick::Refresh)),
        out => {
            let mut found = Vec::new();
            for g in app.groups {
                found.extend(g.items.into_iter().map(|i| Found::Item(Box::new(i))));
                if !g.scanning {
                    found.push(Found::Done(g.category));
                }
            }
            stream.unread(found);
            return Ok(if matches!(out, Out::Quit) { Exit::Quit } else { Exit::Back });
        }
    }
    let mut choice = Choice { clean: Vec::new(), waiting: Vec::new() };
    for g in app.groups {
        for (item, on) in g.items.into_iter().zip(g.picked) {
            if on {
                choice.clean.push(item);
            } else if item.blocked.is_some() {
                choice.waiting.push(item);
            }
        }
    }
    Ok(Exit::Done(Pick::Clean(choice)))
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    stream: &mut Stream,
    cfg: &mut Config,
    update_hint: &UpdateHint,
) -> Result<Out> {
    loop {
        while let Some(found) = stream.next() {
            app.receive(found, stream.took);
        }
        let newer = update_hint.available();
        terminal.draw(|f| draw(f, app, cfg, newer.as_deref()))?;
        // Wake up for keys, and every tick while the spinner turns.
        let wait = if app.scanning() { TICK } else { Duration::from_secs(3600) };
        if !event::poll(wait)? {
            app.tick = app.tick.wrapping_add(1);
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                if let Some(out) = app.handle(key.code, key.modifiers, cfg) {
                    return Ok(out);
                }
            }
            Event::Mouse(mouse) => {
                if let Some(out) = app.handle_mouse(mouse) {
                    return Ok(out);
                }
            }
            _ => {}
        }
    }
}

fn draw(f: &mut Frame, app: &mut App, cfg: &Config, newer: Option<&str>) {
    let [head, body, info, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1), Constraint::Length(6), Constraint::Length(3)]).areas(f.area());

    let spin = spinner(app.tick);
    let progress = match (app.took, app.scanning(), newer) {
        (_, true, _) => format!("  ·  {spin} scanning").cyan(),
        (Some(t), false, Some(tag)) => format!("  ·  scanned in {:.1}s  ·  {tag} available (:update)", t.as_secs_f64()).yellow(),
        (Some(t), false, None) => format!("  ·  scanned in {:.1}s", t.as_secs_f64()).dark_gray(),
        (None, false, Some(tag)) => format!("  ·  {tag} available (:update)").yellow(),
        (None, false, None) => "".into(),
    };
    f.render_widget(header(app.free, progress), head);

    let rows: Vec<Row> = app
        .rows()
        .into_iter()
        .filter_map(|r| match r {
            RowRef::Group(g) => app.groups.get(g).map(|g| group_row(g, spin)),
            RowRef::Item(g, n) => {
                let group = app.groups.get(g)?;
                Some(item_row(group.items.get(n)?, group.is_picked(n)))
            }
        })
        .collect();
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(30), Constraint::Length(12)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    app.table_area = body;
    app.table_state.select(Some(app.cursor));
    f.render_stateful_widget(table, body, &mut app.table_state);

    draw_info(f, app, cfg.level, info);

    let (count, bytes, approx, unknown) = app.selection();
    let frees = match (bytes, unknown) {
        (0, true) => format!("empties the {}", crate::platform::TEXT.trash),
        (_, true) => {
            format!("frees {}{} and empties the {}", if approx { "up to " } else { "" }, human(bytes), crate::platform::TEXT.trash)
        }
        _ => format!("frees {}{}", if approx { "up to " } else { "" }, human(bytes)),
    };
    let status = if app.confirming {
        Line::from(vec![
            format!(" Delete {count} {}? This {frees}. ", plural(count, "item")).bold().white().on_red(),
            "  y = yes · any other key = back".dark_gray(),
        ])
    } else if let Some(msg) = &app.flash {
        Line::from(format!(" {msg}")).yellow()
    } else if count == 0 {
        Line::from(" Nothing selected. Move to a line and press space to select it.".yellow())
    } else {
        let mut line = Line::from(vec![format!(" {count} {} selected", plural(count, "item")).bold(), format!(" · {frees}").into()]);
        // Reassure newcomers, but only where it fits: a cut sentence reads worse than none.
        let calm = "   Nothing is deleted until you press enter, then y.";
        if line.width() + calm.chars().count() <= usize::from(foot.width) {
            line.push_span(calm.dark_gray());
        }
        line
    };
    let keys = Line::from(vec![
        " enter".bold(),
        " clean · ".dark_gray(),
        "space".bold(),
        " select · ".dark_gray(),
        "→".bold(),
        " show · ".dark_gray(),
        "r".bold(),
        " refresh · ".dark_gray(),
        ":".bold(),
        " settings · ".dark_gray(),
        "?".bold(),
        " help · ".dark_gray(),
        "q".bold(),
        if app.back { " back".dark_gray() } else { " quit".dark_gray() },
    ]);
    f.render_widget(Paragraph::new(vec![Line::default(), status, keys]), foot);

    if app.help {
        draw_help(f, app.back, cfg.keymap.is_vim());
    }
    if let Some(p) = &app.palette {
        p.draw(f, cfg);
    }
}

/// Explains the highlighted line according to the configured explanation level.
fn draw_info(f: &mut Frame, app: &App, level: Level, area: Rect) {
    let block = Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray());
    let (title, lines): (String, Vec<Line>) = match app.current() {
        Some(RowRef::Group(g)) => {
            let Some(group) = app.groups.get(g) else { return };
            let mut lines = vec![Line::from(group.category.about())];
            let waiting = group.waiting_bytes();
            if !group.scanning && waiting > 0 {
                let reasons = unique_reasons(group);
                lines.push(Line::from(format!("{} more is waiting: {reasons}.", human(waiting))).yellow());
            } else if !group.scanning && group.items.is_empty() {
                lines.push(Line::from("Nothing to clean here right now.").green());
            }
            (format!(" {} ", group.category.title()), lines)
        }
        Some(RowRef::Item(g, n)) => {
            let Some(item) = app.groups.get(g).and_then(|g| g.items.get(n)) else { return };
            let mut lines = Vec::new();
            match level {
                Level::Plain => {
                    lines.push(Line::from(item.explain.what.as_ref().to_string()));
                    if let Some(loses) = item.loses() {
                        lines.push(Line::from(format!("Note: {loses}.")).yellow());
                    } else {
                        lines.push(Line::from(item.explain.comes_back.as_ref().to_string()).dark_gray());
                    }
                    if let Some(reason) = &item.blocked {
                        lines.push(Line::from(format!("Waiting: {reason}.")).yellow());
                    }
                }
                Level::Technical => {
                    lines.push(Line::from(vec!["Where: ".dark_gray(), tilde(&item.path, &app.home).into()]));
                    match &item.blocked {
                        Some(reason) => lines.push(Line::from(format!("Can't be cleaned right now: {reason}.")).yellow()),
                        None if !item.detail.is_empty() => lines.push(Line::from(vec!["Note:  ".dark_gray(), item.detail.clone().into()])),
                        None => {}
                    }
                    if item.approx {
                        lines.push(Line::from("≤ means \"at most\": part of this space is shared with other files.").dark_gray());
                    }
                    lines.push(
                        Line::from(format!("Action: {} · tier {} ({})", item.action.slug(), item.risk.tier(), item.risk.slug()))
                            .dark_gray(),
                    );
                }
                Level::Full => {
                    lines.push(Line::from(format!("{} — {}", item.explain.what, item.explain.why)));
                    lines.push(Line::from(vec!["Where: ".dark_gray(), tilde(&item.path, &app.home).into()]));
                    if let Some(loses) = item.loses() {
                        lines.push(Line::from(format!("Costs: {loses}. {}", item.explain.comes_back)).yellow());
                    } else {
                        lines.push(Line::from(item.explain.comes_back.as_ref().to_string()).dark_gray());
                    }
                    if let Some(reason) = &item.blocked {
                        lines.push(Line::from(format!("Waiting: {reason}.")).yellow());
                    }
                }
            }
            (format!(" {} ", item.label), lines)
        }
        None => (String::new(), Vec::new()),
    };
    let block = block.title(Line::from(title).bold());
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), area);
}

/// "quit Helium first, quit ego lite first"
fn unique_reasons(group: &Group) -> String {
    let mut reasons: Vec<&str> = group.items.iter().filter_map(|i| i.blocked.as_deref()).collect();
    reasons.sort_unstable();
    reasons.dedup();
    reasons.join(", ")
}

fn draw_help(f: &mut Frame, back: bool, vim: bool) {
    let text = vec![
        Line::from("How it works".bold()),
        Line::from("pureko found files that are safe to delete. The checked ones go when you press"),
        Line::from("enter, then y. Nothing happens before that."),
        Line::default(),
        Line::from("Keys".bold()),
        Line::from("  enter      clean what is selected"),
        Line::from("  space      select or unselect the line (a whole group on its title)"),
        Line::from(if vim {
            "  → / ←      show or hide the items of a group (or l / h)"
        } else {
            "  → / ←      show or hide the items of a group"
        }),
        Line::from(if vim { "  ↑ / ↓      move (or j / k)" } else { "  ↑ / ↓      move" }),
        Line::from("  a          select everything / nothing"),
        Line::from("  r          refresh scan (re-check running apps & disk)"),
        Line::from("  :          settings & commands palette (level, keymap, update…)"),
        Line::from("  mouse      scroll to move · click to select/expand · right-click back"),
        Line::from(if back { "  q / esc    back to the menu, nothing deleted" } else { "  q / esc    quit without deleting anything" }),
        Line::default(),
        Line::from("Symbols".bold()),
        Line::from(vec!["  ●".green(), "  selected      ".into(), "◐".yellow(), "  partly selected".into()]),
        Line::from(vec!["  ○".dark_gray(), "  not selected  ".into(), "✓".green(), "  nothing to clean".into()]),
        Line::from(vec!["  –".dark_gray(), "  waiting: can't be cleaned now, the bottom panel says why".into()]),
        Line::from("  ≤  at most this size (shared with other files)    ?  size unknown"),
        Line::default(),
        Line::from("press any key".dark_gray()),
    ];
    let [area] = Layout::vertical([Constraint::Length(24)]).flex(Flex::Center).areas(f.area());
    let [area] = Layout::horizontal([Constraint::Length(84)]).flex(Flex::Center).areas(area);
    f.render_widget(Clear, area);
    let block = Block::bordered().title(" pureko help ".bold()).border_style(Style::new().cyan());
    f.render_widget(Paragraph::new(text).block(block), area);
}

pub fn plural(n: usize, word: &str) -> String {
    if n == 1 { word.to_string() } else { format!("{word}s") }
}

fn mark(check: &Check) -> Span<'static> {
    match check {
        Check::All => "●".green(),
        Check::Some => "◐".yellow(),
        Check::None => "○".dark_gray(),
    }
}

fn group_row(g: &Group, spin: &'static str) -> Row<'static> {
    let arrow = if g.open { "▾" } else { "▸" };
    let blocked = g.items.iter().filter(|i| i.blocked.is_some()).count();
    let n = g.items.len();
    let mut count = format!("{n} {}", plural(n, "item"));
    if blocked > 0 {
        count = if blocked == n { format!("{count}, all waiting") } else { format!("{count}, {blocked} waiting") };
    }
    let (mark, count) = match (g.scanning, g.items.is_empty()) {
        (true, _) => (spin.cyan(), format!("{count} · scanning").cyan()),
        (false, true) => ("✓".green(), "nothing to clean".green()),
        (false, false) => (mark(&g.check()), count.dark_gray()),
    };
    let approx = if g.items.iter().any(|i| i.approx && i.blocked.is_none()) { "≤" } else { "" };
    let size = if g.items.is_empty() {
        String::new()
    } else if g.items.iter().all(|i| i.unknown_size) {
        "?".to_string()
    } else if g.cleanable_bytes() == 0 {
        // Everything is waiting: show what is waiting rather than a bare "0 B".
        format!("≤{}", human(g.waiting_bytes()))
    } else {
        format!("{approx}{}", human(g.cleanable_bytes()))
    };
    let done_and_idle = !g.scanning && blocked == g.items.len();
    let style = if done_and_idle { Style::new().add_modifier(Modifier::DIM) } else { Style::new() };
    Row::new(vec![
        Cell::from(Line::from(vec![
            format!("{arrow} ").into(),
            mark,
            format!(" {}", g.category.title()).bold(),
            format!("  {}", g.category.hint()).dark_gray(),
        ])),
        Cell::from(count),
        Cell::from(Line::from(size).bold().right_aligned()),
    ])
    .style(style)
}

fn item_row(item: &Item, picked: bool) -> Row<'static> {
    let (check, style) = match (&item.blocked, picked) {
        (Some(_), _) => ("–".dark_gray(), Style::new().add_modifier(Modifier::DIM)),
        (None, true) => ("●".green(), Style::new()),
        (None, false) => ("○".dark_gray(), Style::new()),
    };
    let note = if item.blocked.is_some() { item.note().yellow() } else { item.note().dark_gray() };
    Row::new(vec![
        Cell::from(Line::from(vec!["    ".into(), check, format!(" {}", item.label).into()])),
        Cell::from(note),
        Cell::from(Line::from(item.size()).right_aligned()),
    ])
    .style(style)
}

#[cfg(test)]
mod tests {
    use super::table_row_at;
    use ratatui::layout::Rect;

    #[test]
    fn maps_mouse_coordinates_with_offset_and_row_height() {
        let area = Rect::new(0, 2, 80, 10);
        assert_eq!(table_row_at(area, 0, 1, 5, 10, 1), None);
        assert_eq!(table_row_at(area, 0, 1, 5, 10, 2), Some(0));
        assert_eq!(table_row_at(area, 3, 1, 10, 10, 4), Some(5));
        assert_eq!(table_row_at(area, 0, 1, 2, 10, 5), None);
        // Menu rows have height 2.
        assert_eq!(table_row_at(area, 0, 2, 4, 10, 2), Some(0));
        assert_eq!(table_row_at(area, 0, 2, 4, 10, 3), Some(0));
        assert_eq!(table_row_at(area, 0, 2, 4, 10, 4), Some(1));
        assert_eq!(table_row_at(area, 0, 2, 4, 10, 10), None);
    }
}
