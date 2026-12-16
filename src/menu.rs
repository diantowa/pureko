//! The first screen: the ways in. The two scans start before it opens, so their sizes fill in
//! while you read, and the screen you pick shows them at once.

use crate::logo;
use crate::model::human;
use crate::platform::{HAS_APPS, TEXT};
use crate::scan::Stream;
use crate::ui::{Exit, TICK, header, spinner};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dev,
    Junk,
    Uninstall,
    Diy,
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
pub fn pick(dev: &mut Stream, junk: &mut Stream, free: Option<u64>, cursor: &mut usize, intro: bool) -> Result<Exit<Mode>> {
    let entries = entries();
    let mut terminal = ratatui::init();
    let result = play_intro(&mut terminal, dev, junk, intro)
        .and_then(|go_on| if go_on { event_loop(&mut terminal, &entries, dev, junk, free, cursor) } else { Ok(Exit::Quit) });
    ratatui::restore();
    result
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
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            return Ok(!(key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)));
        }
    }
    Ok(true)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    entries: &[Entry],
    dev: &mut Stream,
    junk: &mut Stream,
    free: Option<u64>,
    cursor: &mut usize,
) -> Result<Exit<Mode>> {
    let mut tick = 0usize;
    loop {
        dev.poll();
        junk.poll();
        terminal.draw(|f| draw(f, entries, dev, junk, free, *cursor, tick))?;
        let wait = if dev.done() && junk.done() { Duration::from_secs(3600) } else { TICK };
        if !event::poll(wait)? {
            tick = tick.wrapping_add(1);
            continue;
        }
        let Event::Key(key) = event::read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let last = entries.len().saturating_sub(1);
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Ok(Exit::Quit),
            KeyCode::Char('q') | KeyCode::Esc => return Ok(Exit::Quit),
            KeyCode::Up | KeyCode::Char('k') => *cursor = cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => *cursor = (*cursor + 1).min(last),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some(e) = entries.get(*cursor) {
                    return Ok(Exit::Done(e.mode));
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                let n = c as usize - '1' as usize;
                if let Some(e) = entries.get(n) {
                    *cursor = n;
                    return Ok(Exit::Done(e.mode));
                }
            }
            _ => {}
        }
    }
}

/// The right column: what a scan has found so far.
fn found(stream: &Stream, spin: &'static str) -> Line<'static> {
    let size = human(stream.bytes);
    let trash = if stream.unknown { " + Trash" } else { "" };
    match (stream.done(), stream.items) {
        (false, 0) => Line::from(format!("{spin} looking")).cyan(),
        (false, _) => Line::from(format!("{spin} {size}{trash}")).cyan(),
        (true, 0) => Line::from("✓ nothing to clean").green(),
        (true, _) => Line::from(format!("{size}{trash}")).bold(),
    }
}

fn draw(f: &mut Frame, entries: &[Entry], dev: &Stream, junk: &Stream, free: Option<u64>, cursor: usize, tick: usize) {
    let [head, intro, body, info, foot] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Length(u16::try_from(entries.len() * 2).unwrap_or(u16::MAX)),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(f.area());
    f.render_widget(header(free, Span::raw("")), head);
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
    let mut state = TableState::default().with_selected(Some(cursor));
    f.render_stateful_widget(table, body, &mut state);

    if let Some(e) = entries.get(cursor) {
        let block =
            Block::new().borders(Borders::TOP).border_style(Style::new().dark_gray()).title(Line::from(format!(" {} ", e.title)).bold());
        f.render_widget(Paragraph::new(e.about.as_str()).wrap(Wrap { trim: true }).block(block), info);
    }

    let keys = Line::from(vec![
        " enter".bold(),
        " open · ".dark_gray(),
        "↑ ↓".bold(),
        " move · ".dark_gray(),
        format!("1-{}", entries.len()).bold(),
        " jump · ".dark_gray(),
        "q".bold(),
        " quit".dark_gray(),
    ]);
    f.render_widget(Paragraph::new(vec![Line::default(), keys]), foot);
}
