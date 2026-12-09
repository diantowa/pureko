//! One screen: every category with its total, all selected, expandable to single items.
//! It opens before the scan is done and fills in as items are found.
//! The fast path is `enter` then `y`; `enter` during the scan confirms as soon as it ends.

use crate::model::{Category, Item, human};
use crate::scan::Found;
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState};
use ratatui::{DefaultTerminal, Frame};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const TICK: Duration = Duration::from_millis(80);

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
        let on = self.category.preselect() && item.blocked.is_none();
        self.items.insert(at, item);
        self.picked.insert(at, on);
        at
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
    flash: Option<&'static str>,
    started: Instant,
    /// How long the whole scan took, once it has.
    took: Option<Duration>,
    tick: usize,
}

impl App {
    fn scanning(&self) -> bool {
        self.groups.iter().any(|g| g.scanning)
    }

    fn receive(&mut self, found: Found) {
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
                    self.took = Some(self.started.elapsed());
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
            self.flash = Some("nothing selected");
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
                    self.flash = Some("that one is blocked, see the reason on the right");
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
            group.open = open;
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

    /// `Some(true)` clean, `Some(false)` quit, `None` keep going.
    fn handle(&mut self, code: KeyCode, mods: KeyModifiers) -> Option<bool> {
        if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            return Some(false);
        }
        if self.confirming {
            self.confirming = false;
            self.armed = false;
            return matches!(code, KeyCode::Char('y' | 'Y') | KeyCode::Enter).then_some(true);
        }
        self.flash = None;
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return Some(false),
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.move_by(isize::MAX),
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => self.set_open(true),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => self.set_open(false),
            KeyCode::Char('a') => {
                let on = !self.groups.iter().all(|g| g.check() == Check::All);
                self.groups.iter_mut().for_each(|g| g.set_all(on));
            }
            KeyCode::Enter if self.scanning() => {
                self.armed = true;
                self.flash = Some("finishing the scan first…");
            }
            KeyCode::Enter => self.ask(),
            _ => {}
        }
        None
    }
}

/// Shows the scan as it streams in. `Ok(None)` when the user quits.
pub fn choose(rx: &Receiver<Found>, categories: &[Category], free: Option<u64>) -> Result<Option<Vec<Item>>> {
    let mut order = categories.to_vec();
    order.sort();
    order.dedup();
    let groups = order
        .into_iter()
        .map(|category| Group { category, items: Vec::new(), picked: Vec::new(), open: false, scanning: true })
        .collect();
    let mut app = App {
        groups,
        cursor: 0,
        confirming: false,
        armed: false,
        free,
        flash: None,
        started: Instant::now(),
        took: None,
        tick: 0,
    };

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app, rx);
    ratatui::restore();

    if !result? {
        return Ok(None);
    }
    let chosen = app
        .groups
        .into_iter()
        .flat_map(|g| g.items.into_iter().zip(g.picked).filter_map(|(item, on)| on.then_some(item)))
        .collect();
    Ok(Some(chosen))
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, rx: &Receiver<Found>) -> Result<bool> {
    loop {
        while let Ok(found) = rx.try_recv() {
            app.receive(found);
        }
        terminal.draw(|f| draw(f, app))?;
        // Wake up for keys, and every tick while the spinner turns.
        let wait = if app.scanning() { TICK } else { Duration::from_secs(3600) };
        if !event::poll(wait)? {
            app.tick = app.tick.wrapping_add(1);
            continue;
        }
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && let Some(done) = app.handle(key.code, key.modifiers)
        {
            return Ok(done);
        }
    }
}

fn draw(f: &mut Frame, app: &App) {
    let [head, body, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1), Constraint::Length(3)]).areas(f.area());

    let free = app.free.map(|b| format!("  ·  {} free", human(b))).unwrap_or_default();
    let spin = SPINNER.get(app.tick % SPINNER.len()).copied().unwrap_or("·");
    let progress = match app.took {
        Some(t) => format!("  ·  scanned in {:.1}s", t.as_secs_f64()).dark_gray(),
        None => format!("  ·  {spin} scanning").cyan(),
    };
    f.render_widget(Line::from(vec![" pureko ".bold().black().on_cyan(), " プレコ".cyan(), free.dark_gray(), progress]), head);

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
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(34), Constraint::Length(10)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    let mut state = TableState::default().with_selected(Some(app.cursor));
    f.render_stateful_widget(table, body, &mut state);

    let (count, bytes, approx, unknown) = app.selection();
    let total = format!("{}{}{}", if approx { "up to " } else { "" }, human(bytes), if unknown { " + Trash" } else { "" });
    let status = if app.confirming {
        Line::from(vec![
            format!(" Delete {count} items, {total}? ").bold().white().on_red(),
            "  y / enter = go · any other key = back".dark_gray(),
        ])
    } else {
        let mut spans = vec![Span::from(format!(" {count} selected · {total}")).bold()];
        if let Some(msg) = app.flash {
            spans.push(format!("   {msg}").yellow());
        }
        Line::from(spans)
    };
    let keys = Line::from(
        "  space toggle · →/← open/close · a all/none · enter clean · q quit".dark_gray(),
    );
    f.render_widget(Paragraph::new(vec![Line::default(), status, keys]), foot);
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
    let mut count = format!("{n} {}", if n == 1 { "item" } else { "items" });
    if blocked > 0 {
        count.push_str(&format!(", {blocked} blocked"));
    }
    let (mark, count) = match (g.scanning, g.items.is_empty()) {
        (true, _) => (spin.cyan(), format!("{count} · scanning").cyan()),
        (false, true) => ("✓".green(), "clean".green()),
        (false, false) => (mark(&g.check()), count.dark_gray()),
    };
    let approx = if g.items.iter().any(|i| i.approx && i.blocked.is_none()) { "≤" } else { "" };
    let size = if g.items.is_empty() {
        String::new()
    } else if g.items.iter().all(|i| i.unknown_size) {
        "?".to_string()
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
    let note = if item.blocked.is_some() { item.note().to_string().yellow() } else { item.note().to_string().dark_gray() };
    Row::new(vec![
        Cell::from(Line::from(vec!["    ".into(), check, format!(" {}", item.label).into()])),
        Cell::from(note),
        Cell::from(Line::from(item.size()).right_aligned()),
    ])
    .style(style)
}
