//! Guided first-run onboarding and `pureko setup`.
//!
//! Runs automatically once when `pureko` starts in an interactive terminal without a saved
//! `config.toml`. Never runs in non-interactive mode (agents, scripts, pipes, `--yes`, `--json`).

use crate::config::{self, Config, Keymap, Level};
use crate::model::tilde;
use crate::skill;
use anyhow::Result;
use std::io::{self, Write};
use std::path::Path;

/// Runs onboarding once if no config file exists yet.
pub fn maybe_first_run(home: &Path, cfg: &mut Config) -> Result<()> {
    if config::exists(home) {
        return Ok(());
    }
    println!("Welcome to pureko 🐟 — quick setup (press Enter for defaults):\n");
    *cfg = ask_all(home, cfg)?;
    println!();
    Ok(())
}

/// Runs `pureko setup` interactively, pre-filling defaults from any existing config.
pub fn run(home: &Path, interactive: bool) -> Result<()> {
    anyhow::ensure!(interactive, "`pureko setup` needs an interactive terminal; use `pureko config <key> <value>` in scripts");
    let current = config::load(home);
    println!("pureko setup (press Enter to keep current values):\n");
    let _ = ask_all(home, &current)?;
    Ok(())
}

fn ask_all(home: &Path, current: &Config) -> Result<Config> {
    let mut cfg = current.clone();

    // 1. Explanation level.
    println!("1. How should pureko explain what it finds?");
    println!("   [1] plain      everyday words, consequence first{}", mark(cfg.level == Level::Plain));
    println!("   [2] technical  paths, sizes and mechanics{}", mark(cfg.level == Level::Technical));
    println!("   [3] full       both plain consequences and technical details{}", mark(cfg.level == Level::Full));
    let choice = prompt(&format!("   Choice [{}]: ", cfg.level.as_str()))?;
    if !choice.is_empty() {
        cfg.level = match choice.to_ascii_lowercase().as_str() {
            "1" | "plain" => Level::Plain,
            "2" | "technical" | "tech" => Level::Technical,
            "3" | "full" | "detail" | "details" => Level::Full,
            _ => {
                println!("   Keeping {}.", cfg.level.as_str());
                cfg.level
            }
        };
    }

    // 2. Keyboard style.
    println!("\n2. Keyboard style?");
    println!("   [1] standard   arrows & mouse; `k` quits running apps{}", mark(cfg.keymap == Keymap::Standard));
    println!("   [2] vim        adds h/j/k/l/g/G navigation (`Shift+K` quits apps){}", mark(cfg.keymap == Keymap::Vim));
    let key_choice = prompt(&format!("   Choice [{}]: ", cfg.keymap.as_str()))?;
    if !key_choice.is_empty() {
        cfg.keymap = match key_choice.to_ascii_lowercase().as_str() {
            "1" | "standard" | "default" | "arrows" => Keymap::Standard,
            "2" | "vim" | "vi" => Keymap::Vim,
            _ => {
                println!("   Keeping {}.", cfg.keymap.as_str());
                cfg.keymap
            }
        };
    }

    // 3. Connect AI agents (only ask if any agent folder exists).
    let agents = skill::detected_agents(home);
    if !agents.is_empty() {
        println!("\n3. Detected AI agents: {}", agents.join(", "));
        let ans = prompt("   Install/update the pureko safety skill for them? [Y/n]: ")?;
        let yes = ans.is_empty() || matches!(ans.to_ascii_lowercase().as_str(), "y" | "yes");
        if yes {
            let mut with_hook = false;
            if home.join(".claude").is_dir() {
                let hook_ans = prompt("   Also add Claude Code SessionStart disk check & `ask` guardrails? [Y/n]: ")?;
                with_hook = hook_ans.is_empty() || matches!(hook_ans.to_ascii_lowercase().as_str(), "y" | "yes");
            }
            skill::run(home, false, with_hook, false)?;
            cfg.agent = true;
        }
    }

    // 4. Set-aside safety window & optional OS-scheduled monitor (macOS & Linux).
    #[cfg(unix)]
    {
        let mut n = if agents.is_empty() { 3 } else { 4 };
        println!("\n{n}. When you remove an installed app's sign-in data, pureko sets it aside first.");
        let ans = prompt(&format!("   Days to keep before auto-removing (1-30) [{}]: ", cfg.set_aside_days))?;
        if !ans.is_empty() {
            match ans.parse::<u64>() {
                Ok(d) if (1..=30).contains(&d) => cfg.set_aside_days = d,
                _ => println!("   Keeping {} days.", cfg.set_aside_days),
            }
        }
        n += 1;
        println!("\n{n}. Early warning monitor: checks every {} min via the OS scheduler (0 KB RAM when idle).", cfg.monitor_interval_mins);
        let default_hint = if cfg.monitor { "[Y/n]" } else { "[y/N]" };
        let mon_ans = prompt(&format!("   Enable scheduled disk monitor? {default_hint}: "))?;
        let want_monitor = match mon_ans.to_ascii_lowercase().as_str() {
            "" => cfg.monitor,
            "y" | "yes" => true,
            "n" | "no" => false,
            _ => cfg.monitor,
        };
        if want_monitor && !cfg.monitor {
            if let Err(e) = crate::monitor::enable(home, &mut cfg) {
                println!("   (couldn't enable monitor: {e:#}; try `pureko monitor on` later)");
            }
        } else if !want_monitor && cfg.monitor {
            let _ = crate::monitor::disable(home, &mut cfg);
        }
    }

    let file = config::save(home, &cfg)?;
    println!("\nSaved settings to {}.", tilde(&file, home));
    println!("Change anytime with `pureko config`, `pureko setup`, or by pressing `:` in pureko.");
    Ok(cfg)
}

fn mark(active: bool) -> &'static str {
    if active { "  (default)" } else { "" }
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}
