//! User configuration in `~/.config/pureko/config.toml` (honouring `XDG_CONFIG_HOME` on macOS
//! and Linux; `%APPDATA%\pureko\config.toml` on Windows).
//!
//! Flat TOML subset parsed and written without external crates so binary size and startup memory
//! stay tiny, while staying 100% valid TOML if a real parser is ever introduced later.

use crate::json;
use crate::model::tilde;
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// How pureko phrases explanations in the TUI, CLI and agent skill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    /// Consequence first, everyday words.
    #[default]
    Plain,
    /// Paths, sizes and mechanics.
    Technical,
    /// Both plain consequences and technical paths/reasons.
    Full,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Technical => "technical",
            Self::Full => "full",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "plain" => Some(Self::Plain),
            "technical" => Some(Self::Technical),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// Keyboard navigation style across all TUI screens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keymap {
    /// Arrow keys, Home/End, Backspace and mouse; lowercase `k` quits running apps in uninstall.
    #[default]
    Standard,
    /// Adds Vim navigation (`h`/`j`/`k`/`l`/`g`/`G`); `Shift+K` quits running apps in uninstall.
    Vim,
}

impl Keymap {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Vim => "vim",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "standard" | "default" | "arrows" => Some(Self::Standard),
            "vim" | "vi" => Some(Self::Vim),
            _ => None,
        }
    }

    pub fn is_vim(self) -> bool {
        matches!(self, Self::Vim)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub level: Level,
    pub keymap: Keymap,
    pub idle_days: u64,
    pub keep_builds_days: u64,
    pub set_aside_days: u64,
    pub low_disk_gb: u64,
    pub monitor_interval_mins: u64,
    pub monitor: bool,
    pub agent: bool,
    pub check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            level: Level::Plain,
            keymap: Keymap::Standard,
            idle_days: 7,
            keep_builds_days: 7,
            set_aside_days: 3,
            low_disk_gb: 10,
            monitor_interval_mins: 30,
            monitor: false,
            agent: false,
            check_updates: true,
        }
    }
}

/// Where `config.toml` lives on this system.
pub fn path(home: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(appdata).join("pureko").join("config.toml");
        }
        home.join(r"AppData\Roaming\pureko\config.toml")
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return xdg.join("pureko").join("config.toml");
        }
        home.join(".config").join("pureko").join("config.toml")
    }
}

/// Loads `config.toml` if present; missing or unreadable files fall back to defaults.
pub fn load(home: &Path) -> Config {
    let file = path(home);
    match fs::read_to_string(&file) {
        Ok(text) => parse(&text),
        Err(_) => Config::default(),
    }
}

/// Whether the user already has a saved config file (used to decide first-run onboarding).
pub fn exists(home: &Path) -> bool {
    path(home).is_file()
}

/// Parses a flat TOML config string; unknown keys and invalid values fall back to defaults so a
/// hand-edited file never stops pureko from running.
pub fn parse(text: &str) -> Config {
    let mut cfg = Config::default();
    for raw_line in text.lines() {
        let line = strip_comment(raw_line).trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else { continue };
        let key = key.trim();
        let val = unquote(val.trim());
        match key {
            "level" => {
                if let Some(level) = Level::parse(val) {
                    cfg.level = level;
                }
            }
            "keymap" => {
                if let Some(keymap) = Keymap::parse(val) {
                    cfg.keymap = keymap;
                }
            }
            "idle_days" => {
                if let Ok(days) = val.parse::<u64>()
                    && (1..=3650).contains(&days)
                {
                    cfg.idle_days = days;
                }
            }
            "keep_builds_days" => {
                if let Ok(days) = val.parse::<u64>()
                    && (1..=365).contains(&days)
                {
                    cfg.keep_builds_days = days;
                }
            }
            "set_aside_days" => {
                if let Ok(days) = val.parse::<u64>()
                    && (1..=30).contains(&days)
                {
                    cfg.set_aside_days = days;
                }
            }
            "low_disk_gb" => {
                if let Ok(gb) = val.parse::<u64>()
                    && (1..=500).contains(&gb)
                {
                    cfg.low_disk_gb = gb;
                }
            }
            "monitor_interval_mins" => {
                if let Ok(mins) = val.parse::<u64>()
                    && (5..=1440).contains(&mins)
                {
                    cfg.monitor_interval_mins = mins;
                }
            }
            "monitor" => {
                if let Some(b) = parse_bool(val) {
                    cfg.monitor = b;
                }
            }
            "agent" => {
                if let Some(b) = parse_bool(val) {
                    cfg.agent = b;
                }
            }
            "check_updates" => {
                if let Some(b) = parse_bool(val) {
                    cfg.check_updates = b;
                }
            }
            _ => {}
        }
    }
    cfg
}

/// Serialises `cfg` as valid, human-editable TOML.
pub fn render(cfg: &Config) -> String {
    format!(
        "# pureko configuration\n\
         # Change values here, with `pureko config <key> <value>`, or press `:` in pureko.\n\n\
         # Explanation style: \"plain\" (default), \"technical\", or \"full\"\n\
         level = \"{}\"\n\n\
         # Keyboard style: \"standard\" (default: arrows & mouse, `k` quits apps) or \"vim\" (adds h/j/k/l/g/G)\n\
         keymap = \"{}\"\n\n\
         # Days without activity before a project's build files count as idle\n\
         idle_days = {}\n\n\
         # Days to keep unused build files when trimming an active Rust target/\n\
         keep_builds_days = {}\n\n\
         # Days to keep set-aside sign-in data before removing it automatically (1-30)\n\
         set_aside_days = {}\n\n\
         # Warn when free disk space drops below this many GB (1-500)\n\
         low_disk_gb = {}\n\n\
         # Minutes between scheduled monitor checks (5-1440)\n\
         monitor_interval_mins = {}\n\n\
         # Scheduled disk monitor (managed via `pureko monitor`)\n\
         monitor = {}\n\n\
         # AI agent integration set up during `pureko setup`\n\
         agent = {}\n\n\
         # Check GitHub Releases at most once per 24h when opening the interactive TUI\n\
         check_updates = {}\n",
        cfg.level.as_str(),
        cfg.keymap.as_str(),
        cfg.idle_days,
        cfg.keep_builds_days,
        cfg.set_aside_days,
        cfg.low_disk_gb,
        cfg.monitor_interval_mins,
        cfg.monitor,
        cfg.agent,
        cfg.check_updates,
    )
}

/// Atomically writes `cfg` to `config.toml` (write-aside + rename).
pub fn save(home: &Path, cfg: &Config) -> Result<PathBuf> {
    let file = path(home);
    let dir = file.parent().context("config path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let aside = dir.join(format!(".config.toml.pureko.{}", std::process::id()));
    let _ = fs::remove_file(&aside);
    let write_res = (|| -> Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&aside)?;
        out.write_all(render(cfg).as_bytes())?;
        out.sync_all()?;
        fs::rename(&aside, &file)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&aside);
    }
    write_res.with_context(|| format!("can't write {}", file.display()))?;
    Ok(file)
}

/// Reads one key as a plain string.
pub fn get_key(cfg: &Config, key: &str) -> Result<String> {
    match key {
        "level" => Ok(cfg.level.as_str().to_string()),
        "keymap" => Ok(cfg.keymap.as_str().to_string()),
        "idle_days" => Ok(cfg.idle_days.to_string()),
        "keep_builds_days" => Ok(cfg.keep_builds_days.to_string()),
        "set_aside_days" => Ok(cfg.set_aside_days.to_string()),
        "low_disk_gb" => Ok(cfg.low_disk_gb.to_string()),
        "monitor_interval_mins" => Ok(cfg.monitor_interval_mins.to_string()),
        "monitor" => Ok(cfg.monitor.to_string()),
        "agent" => Ok(cfg.agent.to_string()),
        "check_updates" => Ok(cfg.check_updates.to_string()),
        _ => {
            bail!(
                "unknown config key `{key}` (keys: level, keymap, idle_days, keep_builds_days, set_aside_days, low_disk_gb, monitor_interval_mins, monitor, agent, check_updates)"
            )
        }
    }
}

/// Validates and updates one key on `cfg`.
pub fn set_key(cfg: &mut Config, key: &str, value: &str) -> Result<()> {
    match key {
        "level" => {
            cfg.level = Level::parse(value).with_context(|| format!("invalid level `{value}` (use: plain, technical, full)"))?;
        }
        "keymap" => {
            cfg.keymap = Keymap::parse(value).with_context(|| format!("invalid keymap `{value}` (use: standard, vim)"))?;
        }
        "idle_days" => {
            let days: u64 = value.trim().parse().with_context(|| format!("invalid idle_days `{value}` (expected 1-3650)"))?;
            ensure!((1..=3650).contains(&days), "idle_days must be between 1 and 3650");
            cfg.idle_days = days;
        }
        "keep_builds_days" => {
            let days: u64 = value.trim().parse().with_context(|| format!("invalid keep_builds_days `{value}` (expected 1-365)"))?;
            ensure!((1..=365).contains(&days), "keep_builds_days must be between 1 and 365");
            cfg.keep_builds_days = days;
        }
        "set_aside_days" => {
            let days: u64 = value.trim().parse().with_context(|| format!("invalid set_aside_days `{value}` (expected 1-30)"))?;
            ensure!((1..=30).contains(&days), "set_aside_days must be between 1 and 30");
            cfg.set_aside_days = days;
        }
        "low_disk_gb" => {
            let gb: u64 = value.trim().parse().with_context(|| format!("invalid low_disk_gb `{value}` (expected 1-500)"))?;
            ensure!((1..=500).contains(&gb), "low_disk_gb must be between 1 and 500");
            cfg.low_disk_gb = gb;
        }
        "monitor_interval_mins" => {
            let mins: u64 = value.trim().parse().with_context(|| format!("invalid monitor_interval_mins `{value}` (expected 5-1440)"))?;
            ensure!((5..=1440).contains(&mins), "monitor_interval_mins must be between 5 and 1440");
            cfg.monitor_interval_mins = mins;
        }
        "monitor" => {
            cfg.monitor = parse_bool(value).with_context(|| format!("invalid monitor `{value}` (use: true, false)"))?;
        }
        "agent" => {
            cfg.agent = parse_bool(value).with_context(|| format!("invalid agent `{value}` (use: true, false)"))?;
        }
        "check_updates" => {
            cfg.check_updates = parse_bool(value).with_context(|| format!("invalid check_updates `{value}` (use: true, false)"))?;
        }
        _ => {
            bail!(
                "unknown config key `{key}` (keys: level, keymap, idle_days, keep_builds_days, set_aside_days, low_disk_gb, monitor_interval_mins, monitor, agent, check_updates)"
            )
        }
    }
    Ok(())
}

/// Runs `pureko config [get <key> | set <key> <val> | <key> <val>]`.
pub fn run_cli(home: &Path, args: &[String], as_json: bool) -> Result<()> {
    let mut cfg = load(home);
    match args {
        [] => {
            let file = path(home);
            if as_json {
                println!(
                    "{{\"path\":{},\"exists\":{},\"level\":{},\"keymap\":{},\"idle_days\":{},\"keep_builds_days\":{},\"set_aside_days\":{},\"low_disk_gb\":{},\"monitor_interval_mins\":{},\"monitor\":{},\"agent\":{},\"check_updates\":{}}}",
                    json::string(&file.display().to_string()),
                    file.is_file(),
                    json::string(cfg.level.as_str()),
                    json::string(cfg.keymap.as_str()),
                    cfg.idle_days,
                    cfg.keep_builds_days,
                    cfg.set_aside_days,
                    cfg.low_disk_gb,
                    cfg.monitor_interval_mins,
                    cfg.monitor,
                    cfg.agent,
                    cfg.check_updates,
                );
            } else {
                println!("Config: {}{}", tilde(&file, home), if file.is_file() { "" } else { " (defaults, not saved yet)" });
                println!("  level                 = {}", cfg.level.as_str());
                println!("  keymap                = {}", cfg.keymap.as_str());
                println!("  idle_days             = {}", cfg.idle_days);
                println!("  keep_builds_days      = {}", cfg.keep_builds_days);
                println!("  set_aside_days        = {}", cfg.set_aside_days);
                println!("  low_disk_gb           = {}", cfg.low_disk_gb);
                println!("  monitor_interval_mins = {}", cfg.monitor_interval_mins);
                println!("  monitor               = {}", cfg.monitor);
                println!("  agent                 = {}", cfg.agent);
                println!("  check_updates         = {}", cfg.check_updates);
            }
            Ok(())
        }
        [verb, key] if verb == "get" => {
            let val = get_key(&cfg, key)?;
            if as_json {
                println!("{{\"key\":{},\"value\":{}}}", json::string(key), json::string(&val));
            } else {
                println!("{val}");
            }
            Ok(())
        }
        [key] => {
            let val = get_key(&cfg, key)?;
            if as_json {
                println!("{{\"key\":{},\"value\":{}}}", json::string(key), json::string(&val));
            } else {
                println!("{val}");
            }
            Ok(())
        }
        [verb, key, value] if verb == "set" => {
            set_key(&mut cfg, key, value)?;
            let file = save(home, &cfg)?;
            println!("{key} = {} (saved to {})", get_key(&cfg, key)?, tilde(&file, home));
            Ok(())
        }
        [key, value] => {
            set_key(&mut cfg, key, value)?;
            let file = save(home, &cfg)?;
            println!("{key} = {} (saved to {})", get_key(&cfg, key)?, tilde(&file, home));
            Ok(())
        }
        _ => bail!("usage: pureko config [get <key> | <key> <value>]"),
    }
}

fn strip_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..i],
            _ => {}
        }
    }
    line
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|rest| rest.strip_suffix('\'')))
        .unwrap_or(s)
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;

    #[test]
    fn round_trips_valid_toml_and_ignores_comments() {
        let input = r#"
# user settings
level = "technical" # inline comment
keymap = "vim"
idle_days = 14
set_aside_days = 5
monitor = true
agent = true
future_key = "ignored"
"#;
        let cfg = parse(input);
        assert_eq!(
            cfg,
            Config {
                level: Level::Technical,
                keymap: Keymap::Vim,
                idle_days: 14,
                keep_builds_days: 7,
                set_aside_days: 5,
                low_disk_gb: 10,
                monitor_interval_mins: 30,
                monitor: true,
                agent: true,
                check_updates: true,
            }
        );
        assert_eq!(parse(&render(&cfg)), cfg);
    }

    #[test]
    fn invalid_values_keep_defaults_and_set_key_rejects_them() {
        let cfg = parse("level = \"bogus\"\nidle_days = 0\nset_aside_days = 999\n");
        assert_eq!(cfg, Config::default());

        let mut c = Config::default();
        assert!(set_key(&mut c, "level", "full").is_ok());
        assert_eq!(c.level, Level::Full);
        assert!(set_key(&mut c, "keymap", "vim").is_ok());
        assert_eq!(c.keymap, Keymap::Vim);
        assert!(set_key(&mut c, "keymap", "emacs").is_err());
        assert!(set_key(&mut c, "level", "bogus").is_err());
        assert!(set_key(&mut c, "set_aside_days", "0").is_err());
        assert!(set_key(&mut c, "set_aside_days", "31").is_err());
        assert!(set_key(&mut c, "nope", "1").is_err());
    }

    #[test]
    fn saves_and_loads_inside_temp_home() {
        let home = TempHome::new("config-io");
        // Write directly via path inside TempHome (ignoring any XDG_CONFIG_HOME in test env).
        let file = home.path().join(".config/pureko/config.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let cfg = Config {
            level: Level::Full,
            keymap: Keymap::Vim,
            idle_days: 10,
            keep_builds_days: 14,
            set_aside_days: 2,
            low_disk_gb: 15,
            monitor_interval_mins: 60,
            monitor: false,
            agent: true,
            check_updates: false,
        };
        fs::write(&file, render(&cfg)).unwrap();
        assert_eq!(parse(&fs::read_to_string(&file).unwrap()), cfg);
    }
}
