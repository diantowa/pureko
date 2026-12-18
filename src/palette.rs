//! The `:` command and settings palette overlay shared by the menu and clean screens.
//!
//! Typing filters the list; you can pick an entry with ↑/↓ + Enter or type any `<key> <value>`
//! directly (for example `:idle_days 21`).

use crate::config::{self, Config, Level};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Flex, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use std::path::Path;

pub enum Outcome {
    /// Keep the palette open.
    Stay,
    /// Close the palette, optionally showing a short flash message.
    Close(Option<String>),
    /// Leave the screen briefly to run `pureko setup`, then reload config.
    RunSetup,
}

#[derive(Clone, Copy)]
struct Entry {
    cmd: &'static str,
    desc: &'static str,
    action: Action,
}

#[derive(Clone, Copy)]
enum Action {
    Set(&'static str, &'static str),
    Monitor(bool),
    Setup,
}

const ENTRIES: &[Entry] = &[
    Entry { cmd: "level plain", desc: "everyday words, consequence first", action: Action::Set("level", "plain") },
    Entry { cmd: "level technical", desc: "paths, sizes and mechanics", action: Action::Set("level", "technical") },
    Entry { cmd: "level full", desc: "plain consequences plus paths and why", action: Action::Set("level", "full") },
    Entry { cmd: "idle_days 7", desc: "projects idle 7+ days count as old", action: Action::Set("idle_days", "7") },
    Entry { cmd: "idle_days 14", desc: "projects idle 14+ days count as old", action: Action::Set("idle_days", "14") },
    Entry { cmd: "idle_days 30", desc: "projects idle 30+ days count as old", action: Action::Set("idle_days", "30") },
    Entry { cmd: "set_aside_days 1", desc: "keep set-aside sign-ins for 1 day", action: Action::Set("set_aside_days", "1") },
    Entry { cmd: "set_aside_days 3", desc: "keep set-aside sign-ins for 3 days", action: Action::Set("set_aside_days", "3") },
    Entry { cmd: "set_aside_days 7", desc: "keep set-aside sign-ins for 7 days", action: Action::Set("set_aside_days", "7") },
    Entry { cmd: "monitor on", desc: "enable 30m scheduled disk checks (0 KB idle)", action: Action::Monitor(true) },
    Entry { cmd: "monitor off", desc: "disable scheduled disk checks", action: Action::Monitor(false) },
    Entry { cmd: "setup", desc: "run guided setup again", action: Action::Setup },
];

#[derive(Default)]
pub struct Palette {
    query: String,
    cursor: usize,
}

impl Palette {
    pub fn new() -> Self {
        Self::default()
    }

    fn filtered(&self) -> Vec<Entry> {
        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return ENTRIES.to_vec();
        }
        ENTRIES.iter().copied().filter(|e| e.cmd.to_ascii_lowercase().contains(&q) || e.desc.to_ascii_lowercase().contains(&q)).collect()
    }

    pub fn handle(&mut self, code: KeyCode, mods: KeyModifiers, home: &Path, cfg: &mut Config) -> Outcome {
        if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            return Outcome::Close(None);
        }
        match code {
            KeyCode::Esc => Outcome::Close(None),
            KeyCode::Up => {
                self.cursor = self.cursor.saturating_sub(1);
                Outcome::Stay
            }
            KeyCode::Down | KeyCode::Tab => {
                let len = self.filtered().len();
                if len > 0 {
                    self.cursor = (self.cursor + 1).min(len - 1);
                }
                Outcome::Stay
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.cursor = 0;
                Outcome::Stay
            }
            KeyCode::Char(c) if !mods.contains(KeyModifiers::CONTROL) => {
                self.query.push(c);
                self.cursor = 0;
                Outcome::Stay
            }
            KeyCode::Enter => self.apply(home, cfg),
            _ => Outcome::Stay,
        }
    }

    fn apply(&self, home: &Path, cfg: &mut Config) -> Outcome {
        let trimmed = self.query.trim();
        let matches = self.filtered();
        if let Some(entry) = matches.get(self.cursor) {
            return match entry.action {
                Action::Setup => Outcome::RunSetup,
                Action::Monitor(on) => apply_monitor(home, cfg, on),
                Action::Set(k, v) => apply_setting(home, cfg, k, v),
            };
        }
        // Allow free-form `:key value` input (e.g. `:idle_days 21`).
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        match parts.as_slice() {
            ["setup"] => Outcome::RunSetup,
            [key, value] => apply_setting(home, cfg, key, value),
            _ => Outcome::Close(Some(format!("unknown command `:{trimmed}`"))),
        }
    }

    pub fn draw(&self, f: &mut Frame, cfg: &Config) {
        let matches = self.filtered();
        let mut lines = vec![
            Line::from(vec![":".cyan().bold(), self.query.clone().bold(), "▌".cyan()]),
            Line::from("type to filter, or `<key> <value>` · enter apply · esc close".dark_gray()),
            Line::default(),
        ];
        if matches.is_empty() {
            lines.push(Line::from("  No preset matches — press Enter to run as `<key> <value>`.").dark_gray());
        } else {
            for (i, entry) in matches.iter().enumerate() {
                let active = is_active(entry.action, cfg);
                let marker = if active { " ✓" } else { "" };
                let text = format!("  {:<18} {}{marker}", entry.cmd, entry.desc);
                let line = if i == self.cursor {
                    Line::from(format!("› {}", text.trim_start())).bold().bg(Color::DarkGray)
                } else if active {
                    Line::from(text).green()
                } else {
                    Line::from(text)
                };
                lines.push(line);
            }
        }
        let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX).min(f.area().height);
        let [area] = Layout::vertical([Constraint::Length(height)]).flex(Flex::Center).areas(f.area());
        let [area] = Layout::horizontal([Constraint::Length(72u16.min(f.area().width))]).flex(Flex::Center).areas(area);
        f.render_widget(Clear, area);
        let block = Block::bordered().title(" settings & commands ".bold()).border_style(Style::new().cyan());
        f.render_widget(Paragraph::new(lines).block(block), area);
    }
}

fn apply_setting(home: &Path, cfg: &mut Config, key: &str, value: &str) -> Outcome {
    match config::set_key(cfg, key, value) {
        Ok(()) => match config::save(home, cfg) {
            Ok(_) => Outcome::Close(Some(format!("{key} = {value} (saved)"))),
            Err(e) => Outcome::Close(Some(format!("saved failed: {e:#}"))),
        },
        Err(e) => Outcome::Close(Some(format!("{e:#}"))),
    }
}

fn apply_monitor(home: &Path, cfg: &mut Config, on: bool) -> Outcome {
    #[cfg(windows)]
    {
        let _ = (home, cfg, on);
        Outcome::Close(Some("monitor is not on Windows yet".to_string()))
    }
    #[cfg(unix)]
    {
        let res = if on { crate::monitor::enable(home, cfg) } else { crate::monitor::disable(home, cfg) };
        match res {
            Ok(()) => Outcome::Close(Some(if on { "monitor = on".into() } else { "monitor = off".into() })),
            Err(e) => Outcome::Close(Some(format!("monitor: {e:#}"))),
        }
    }
}

fn is_active(action: Action, cfg: &Config) -> bool {
    match action {
        Action::Set("level", "plain") => cfg.level == Level::Plain,
        Action::Set("level", "technical") => cfg.level == Level::Technical,
        Action::Set("level", "full") => cfg.level == Level::Full,
        Action::Set("idle_days", v) => v.parse::<u64>().ok() == Some(cfg.idle_days),
        Action::Set("set_aside_days", v) => v.parse::<u64>().ok() == Some(cfg.set_aside_days),
        Action::Monitor(on) => cfg.monitor == on,
        _ => false,
    }
}
