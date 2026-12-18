//! `pureko skill`: puts the agent skill, built into this binary, where AI agents look for it, so
//! the skill always matches the commands of the pureko that installed it.

use crate::hook::{self, HookOutcome};
use crate::model::tilde;
use anyhow::{Context, Result, bail};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

const SKILL: &str = include_str!("../skills/pureko/SKILL.md");

/// Agents that read `~/<folder>/skills/<name>/SKILL.md`. The folder existing is how we know the
/// agent is installed: pureko never creates an agent's own folder.
const AGENTS: [(&str, &str); 3] = [("Claude Code", ".claude"), ("Codex", ".codex"), ("Shared agent skills", ".agents")];

/// Names of AI agents whose home folders exist on this machine.
pub fn detected_agents(home: &Path) -> Vec<&'static str> {
    AGENTS.iter().filter(|(_, folder)| home.join(folder).is_dir()).map(|(name, _)| *name).collect()
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Installed,
    Updated,
    Current,
    Linked,
    Removed,
    Absent,
}

pub fn run(home: &Path, remove: bool, with_hook: bool, remove_hook: bool) -> Result<()> {
    if remove_hook {
        let shown = tilde(&home.join(".claude/settings.json"), home);
        match hook::remove_claude(home)? {
            HookOutcome::Removed => println!("  ✓ Claude Code hook     {shown}  removed"),
            HookOutcome::Absent | HookOutcome::NoClaude => println!("  · Claude Code hook     {shown}  not there"),
            _ => {}
        }
        return Ok(());
    }

    let mut found = false;
    for (agent, folder) in AGENTS {
        if !home.join(folder).is_dir() {
            continue;
        }
        found = true;
        let place = home.join(folder).join("skills").join("pureko");
        let shown = tilde(&place, home);
        let outcome = if remove { take(&place) } else { put(&place) }.with_context(|| format!("{agent}: {shown}"))?;
        let (mark, note) = match outcome {
            Outcome::Installed => ("✓", ""),
            Outcome::Updated => ("✓", "  updated"),
            Outcome::Current => ("·", "  already up to date"),
            Outcome::Linked => ("·", "  a link you made, left as is"),
            Outcome::Removed => ("✓", "  removed"),
            Outcome::Absent => ("·", "  not there"),
        };
        println!("  {mark} {agent:<20} {shown}{note}");
    }
    if remove {
        let shown = tilde(&home.join(".claude/settings.json"), home);
        if hook::remove_claude(home)? == HookOutcome::Removed {
            println!("  ✓ {:<20} {shown}  hook removed", "Claude Code hook");
        }
    } else if with_hook {
        let shown = tilde(&home.join(".claude/settings.json"), home);
        match hook::install_claude(home)? {
            HookOutcome::Installed => println!("  ✓ {:<20} {shown}  SessionStart hook + ask guardrails", "Claude Code hook"),
            HookOutcome::Current => println!("  · {:<20} {shown}  already up to date", "Claude Code hook"),
            HookOutcome::NoClaude => println!("  · {:<20} ~/.claude not found, skipped", "Claude Code hook"),
            _ => {}
        }
    }
    if !found {
        println!("No AI agent found (~/.claude, ~/.codex or ~/.agents): nothing to set up.");
    } else if !remove {
        println!("\nAgents read it next time they start: it teaches them to preview, show you the list and ask first.");
        if !with_hook && home.join(".claude").is_dir() {
            println!("Optional: run `pureko skill --hook` to also add Claude Code's SessionStart check & `ask` guardrails.");
        }
    }
    Ok(())
}

fn put(place: &Path) -> Result<Outcome> {
    let fresh = match fs::symlink_metadata(place) {
        Ok(meta) if meta.file_type().is_symlink() => return Ok(Outcome::Linked),
        Ok(meta) if !meta.is_dir() => bail!("is a file, not a folder"),
        Ok(_) => false,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(place)?;
            true
        }
        Err(e) => return Err(e.into()),
    };
    let file = place.join("SKILL.md");
    if !fresh && fs::read_to_string(&file).is_ok_and(|text| text == SKILL) {
        return Ok(Outcome::Current);
    }
    // Written beside it and renamed over it: a rename replaces a link at SKILL.md instead of
    // writing through it, and `create_new` refuses a link planted at the temporary name.
    let temporary = place.join(".SKILL.md.pureko");
    let _ = fs::remove_file(&temporary);
    let mut out = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    out.write_all(SKILL.as_bytes())?;
    out.sync_all()?;
    fs::rename(&temporary, &file)?;
    Ok(if fresh { Outcome::Installed } else { Outcome::Updated })
}

/// Removes only a SKILL.md that is pureko's, and the folder once it is empty.
fn take(place: &Path) -> Result<Outcome> {
    match fs::symlink_metadata(place) {
        Ok(meta) if meta.file_type().is_symlink() => return Ok(Outcome::Linked),
        Ok(meta) if !meta.is_dir() => return Ok(Outcome::Absent),
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Outcome::Absent),
        Err(e) => return Err(e.into()),
    }
    let file = place.join("SKILL.md");
    let ours = fs::symlink_metadata(&file).is_ok_and(|m| m.is_file())
        && fs::read_to_string(&file)
            .is_ok_and(|text| text.starts_with("---\nname: pureko\n") || text.starts_with("---\r\nname: pureko\r\n"));
    if !ours {
        return Ok(Outcome::Absent);
    }
    fs::remove_file(&file)?;
    let _ = fs::remove_dir(place);
    Ok(Outcome::Removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;

    #[test]
    fn installs_updates_and_removes_only_its_own() {
        let home = TempHome::new("skill");
        let place = home.dir(".claude").join("skills/pureko");
        assert_eq!(put(&place).unwrap(), Outcome::Installed);
        assert_eq!(fs::read_to_string(place.join("SKILL.md")).unwrap(), SKILL);
        assert_eq!(put(&place).unwrap(), Outcome::Current);
        fs::write(place.join("SKILL.md"), "old").unwrap();
        assert_eq!(put(&place).unwrap(), Outcome::Updated);
        assert_eq!(take(&place).unwrap(), Outcome::Removed);
        assert!(!place.exists());
        assert_eq!(take(&place).unwrap(), Outcome::Absent);
    }

    #[test]
    #[cfg(unix)]
    fn links_are_left_alone_and_never_written_through() {
        let home = TempHome::new("skill-link");
        let mine = home.file("dotfiles/pureko/SKILL.md", 3);
        let linked = home.dir(".claude/skills").join("pureko");
        std::os::unix::fs::symlink(mine.parent().unwrap(), &linked).unwrap();
        assert_eq!(put(&linked).unwrap(), Outcome::Linked);
        assert_eq!(take(&linked).unwrap(), Outcome::Linked);

        // A link planted at SKILL.md inside a real folder is replaced, not written through.
        let place = home.dir(".codex/skills/pureko");
        std::os::unix::fs::symlink(&mine, place.join("SKILL.md")).unwrap();
        assert_eq!(put(&place).unwrap(), Outcome::Updated);
        assert_eq!(fs::read(&mine).unwrap(), b"xxx");
        assert!(!fs::symlink_metadata(place.join("SKILL.md")).unwrap().file_type().is_symlink());
    }

    #[test]
    fn a_stranger_named_skill_is_not_removed() {
        let home = TempHome::new("skill-stranger");
        let file = home.file(".agents/skills/pureko/SKILL.md", 10);
        assert_eq!(take(file.parent().unwrap()).unwrap(), Outcome::Absent);
        assert!(file.exists());
    }
}
