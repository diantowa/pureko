//! The first screen: the ways in. The two scans start before it opens, so their sizes fill in
//! while you read, and the screen you pick shows them at once.

use crate::config::Config;
use crate::logo;
use crate::model::human;
use crate::palette::{Outcome as PaletteOutcome, Palette, run_update_pause};
use crate::platform::{HAS_APPS, TEXT};
use crate::scan::Stream;
use crate::setup;
use crate::ui::{Exit, MouseGuard, TICK, header, spinner, table_row_at};
use crate::update::UpdateHint;
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dev,
    Junk,
    Uninstall,
    Diy,
}

pub enum MenuChoice {
    Open(Mode),
    Refresh,
}

struct Entry {
    mode: Mode,
    title: &'static str,
    hint: String,
    about: String,
}

/// The ways in on this system: no Uninstall where pureko can't uninstall yet.
fn entries() -> Vec<Entry> {
    let trash = TEXT.trash;
    let all = [
        Entry {
            mode: Mode::Dev,
            title: "Dev junk",
            hint: "old build files from projects you left alone".into(),
            about: "Compiled output inside projects nobody touched for 14 days: target, node_modules, .next and \
                    friends. Your code stays; the next build makes these again. Safe, so it is all selected."
                .into(),
        },
        Entry {
            mode: Mode::Junk,
            title: "Caches",
            hint: format!("app, system and browser leftovers, the {trash}"),
            about: format!(
                "Download caches of your dev tools, app caches and logs, old temp files and crash reports, \
                 browser leftovers, the {trash} and old installers. All of it comes back by itself when \
                 needed. Installers are listed, but only go if you select them."
            ),
        },
        Entry {
            mode: Mode::Uninstall,
            title: "Uninstall",
            hint: "remove apps and what they leave behind".into(),
            about: format!(
                "Pick apps to remove. Each goes together with its settings, caches and data in your Library, \
                 so nothing is left behind. At the end you choose: to the {trash}, or deleted for good."
            ),
        },
        Entry {
            mode: Mode::Diy,
            title: "Do it yourself",
            hint: "browse your folders, mark what goes · your call".into(),
            about: format!(
                "Your folders, biggest first. Mark what you want gone: pureko warns you when a pick looks \
                 risky and refuses what {} needs, but the call is yours. At the end you choose: to the \
                 {trash}, or deleted for good.",
                TEXT.os
            ),
        },
    ];
    all.into_iter().filter(|e| HAS_APPS || e.mode != Mode::Uninstall).collect()
}

/// `cursor` survives between visits, so coming back lands where you left. `intro` plays the
/// pleco first: only on the first visit.
#[allow(clippy::too_many_arguments)]
pub fn pick(
    dev: &mut Stream,
    junk: &mut Stream,
    free: Option<u64>,
    cursor: &mut usize,
    intro: bool,
    home: &Path,
    cfg: &mut Config,
    update_hint: &UpdateHint,
    flash: &mut Option<String>,
) -> Result<Exit<MenuChoice>> {
    let entries = entries();
    let mut play = intro;
    loop {
        let mut terminal = ratatui::init();
        let mouse = MouseGuard::enable();
        let result = play_intro(&mut terminal, dev, junk, play).and_then(|go_on| {
            if go_on {
                event_loop(&mut terminal, &entries, dev, junk, free, cursor, home, cfg, update_hint, flash)
            } else {
                Ok(MenuOut::Quit)
            }
        });
        drop(mouse);
        ratatui::restore();
        play = false;
        match result? {
            MenuOut::Done(m) => return Ok(Exit::Done(MenuChoice::Open(m))),
            MenuOut::Refresh => return Ok(Exit::Done(MenuChoice::Refresh)),
            MenuOut::Quit => return Ok(Exit::Quit),
            MenuOut::RunSetup => {
                let _ = setup::run(home, true);
                *cfg = crate::config::load(home);
                *flash = Some("setup updated".to_string());
                return Ok(Exit::Done(MenuChoice::Refresh));
            }
            MenuOut::RunUpdate => {
                run_update_pause(home);
                *flash = Some("returned from update".to_string());
            }
        }
    }
}

enum MenuOut {
    Done(Mode),
    Refresh,
    Quit,
    RunSetup,
    RunUpdate,
}

/// Plays until it ends or a key is pressed; false when that key was ctrl-c.
fn play_intro(terminal: &mut DefaultTerminal, dev: &mut Stream, junk: &mut Stream, intro: bool) -> Result<bool> {
    let size = terminal.size()?;
    if !intro || !logo::fits(size.width, size.height) {
        return Ok(true);
    }
    let mut step = 0;
    while step <= logo::TICKS {
        dev.poll();
        junk.poll();
        terminal.draw(|f| logo::draw(f, step))?;
        if !event::poll(TICK)? {
            step += 1;
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                return Ok(!(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)));
            }
            Event::Mouse(m) if matches!(m.kind, MouseEventKind::Down(_)) => return Ok(true),
            _ => {}
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn event_loop(
    terminal: &mut DefaultTerminal,
    entries: &[Entry],
    dev: &mut Stream,
    junk: &mut Stream,
    free: Option<u64>,
    cursor: &mut usize,
    home: &Path,
    cfg: &mut Config,
    update_hint: &UpdateHint,
    flash: &mut Option<String>,
) -> Result<MenuOut> {
    let mut tick = 0usize;
    let mut palette: Option<Palette> = None;
    let mut table_state = TableState::default();
    let mut table_area = Rect::default();
    loop {
        dev.poll();
        junk.poll();
        let newer = update_hint.available();
        terminal.draw(|f| {
            draw(f, entries, dev, junk, free, *cursor, tick, flash.as_deref(), newer.as_deref(), &mut table_state, &mut table_area);
            if let Some(p) = &palette {
                p.draw(f, cfg);
            }
        })?;
        // Keep a light poll while scanning or while waiting for the first background update check.
        let wait = if !dev.done() || !junk.done() {
            TICK
        } else if cfg.check_updates && newer.is_none() && tick < 40 {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(3600)
        };
        if !event::poll(wait)? {
            tick = tick.wrapping_add(1);
            continue;
        }
        let key = match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            Event::Mouse(mouse) => {
                let last = entries.len().saturating_sub(1);
                match mouse.kind {
                    MouseEventKind::ScrollUp if palette.is_none() => *cursor = cursor.saturating_sub(1),
                    MouseEventKind::ScrollDown if palette.is_none() => *cursor = (*cursor + 1).min(last),
                    MouseEventKind::Down(MouseButton::Right) => {
                        if palette.is_some() {
                            palette = None;
                        } else {
                            return Ok(MenuOut::Quit);
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) if palette.is_none() => {
                        if let Some(idx) = table_row_at(table_area, table_state.offset(), 2, entries.len(), mouse.column, mouse.row) {
                            *flash = None;
                            if idx == *cursor {
                                if let Some(e) = entries.get(idx) {
                                    return Ok(MenuOut::Done(e.mode));
                                }
                            } else {
                                *cursor = idx;
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            _ => continue,
        };
        if let Some(p) = &mut palette {
            match p.handle(key.code, key.modifiers, home, cfg) {
                PaletteOutcome::Stay => {}
                PaletteOutcome::Close(msg) => {
                    palette = None;
                    *flash = msg;
                }
                PaletteOutcome::Rescan(msg) => {
                    *flash = msg;
                    return Ok(MenuOut::Refresh);
                }
                PaletteOutcome::RunSetup => return Ok(MenuOut::RunSetup),
                PaletteOutcome::RunUpdate => return Ok(MenuOut::RunUpdate),
            }
            continue;
        }
        *flash = None;
        let last = entries.len().saturating_sub(1);
        let vim = cfg.keymap.is_vim();
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Ok(MenuOut::Quit),
            KeyCode::Char('q') | KeyCode::Esc => return Ok(MenuOut::Quit),
            KeyCode::Char('r') => {
                *flash = Some("Refreshed scan.".to_string());
                return Ok(MenuOut::Refresh);
            }
            KeyCode::Char(':') => palette = Some(Palette::new()),
            KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::Char('k') if vim => *cursor = cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => *cursor = (*cursor + 1).min(last),
            KeyCode::Char('j') if vim => *cursor = (*cursor + 1).min(last),
            KeyCode::Enter | KeyCode::Right => {
                if let Some(e) = entries.get(*cursor) {
                    return Ok(MenuOut::Done(e.mode));
                }
            }
            KeyCode::Char('l') if vim => {
                if let Some(e) = entries.get(*cursor) {
                    return Ok(MenuOut::Done(e.mode));
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                let n = c as usize - '1' as usize;
                if let Some(e) = entries.get(n) {
                    *cursor = n;
                    return Ok(MenuOut::Done(e.mode));
                }
            }
            _ => {}
        }
    }
}

/// The right column: what a scan has found so far (including opt-in / waiting items so nothing
/// is falsely hidden behind "nothing to clean").
fn found(stream: &Stream, spin: &'static str) -> Line<'static> {
    let size = human(stream.bytes);
    let trash = if stream.unknown { " + Trash" } else { "" };
    match (stream.done(), stream.items) {
        (false, 0) if stream.pick_items > 0 => Line::from(format!("{spin} {} opt-in", human(stream.pick_bytes))).cyan(),
        (false, 0) => Line::from(format!("{spin} looking")).cyan(),
        (false, _) => Line::from(format!("{spin} {size}{trash}")).cyan(),
        (true, 0) if stream.pick_items > 0 => Line::from(format!("{} opt-in", human(stream.pick_bytes))).yellow(),
        (true, 0) if stream.waiting_bytes > 0 => Line::from(format!("{} waiting", human(stream.waiting_bytes))).dark_gray(),
        (true, 0) => Line::from("✓ nothing to clean").green(),
        (true, _) => Line::from(format!("{size}{trash}")).bold(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    f: &mut Frame,
    entries: &[Entry],
    dev: &Stream,
    junk: &Stream,
    free: Option<u64>,
    cursor: usize,
    tick: usize,
    flash: Option<&str>,
    newer: Option<&str>,
    table_state: &mut TableState,
    table_area: &mut Rect,
) {
    let [head, intro, body, info, foot] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Length(u16::try_from(entries.len() * 2).unwrap_or(u16::MAX)),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(f.area());
    let badge = newer.map_or_else(|| Span::raw(""), |tag| format!("  ·  {tag} available (:update)").yellow());
    f.render_widget(header(free, badge), head);
    f.render_widget(Line::from(" What do you want to free up?").bold(), intro);

    let spin = spinner(tick);
    let rows: Vec<Row> = entries
        .iter()
        .enumerate()
        .map(|(n, e)| {
            let right = match e.mode {
                Mode::Dev => found(dev, spin),
                Mode::Junk => found(junk, spin),
                Mode::Uninstall | Mode::Diy => Line::default(),
            };
            Row::new(vec![
                Cell::from(Line::from(vec![format!("{} ", n + 1).dark_gray(), e.title.to_string().bold()])),
                Cell::from(e.hint.clone().dark_gray()),
                Cell::from(right.right_aligned()),
            ])
            .height(2)
        })
        .collect();
    let table = Table::new(rows, [Constraint::Length(18), Constraint::Fill(1), Constraint::Length(20)])
        .column_spacing(2)
        .row_highlight_style(Style::new().bg(Color::DarkGray))
        .highlight_symbol("› ");
    *table_area = body;
    table_state.select(Some(cursor));
    f.render_stateful_widget(table, body, table_state);

    if let Some(e) = entries.get(cursor) {
        let block =
            Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray()).title(Line::from(format!(" {} ", e.title)).bold());
        f.render_widget(Paragraph::new(e.about.as_str()).wrap(Wrap { trim: true }).block(block), info);
    }

    let status = flash.map_or_else(Line::default, |msg| Line::from(format!(" {msg}")).yellow());
    let keys = Line::from(vec![
        " enter".bold(),
        " open · ".dark_gray(),
        "↑ ↓".bold(),
        " move · ".dark_gray(),
        format!("1-{}", entries.len()).bold(),
        " jump · ".dark_gray(),
        "r".bold(),
        " refresh · ".dark_gray(),
        ":".bold(),
        " settings · ".dark_gray(),
        "q".bold(),
        " quit".dark_gray(),
    ]);
    f.render_widget(Paragraph::new(vec![status, keys]), foot);
}
