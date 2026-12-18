//! What developer tools leave behind as they update: editor extensions a newer version replaced,
//! old builds of an editor's remote server, and the logs and recordings AI agents write. All in
//! the home folder, in the same places on every system.

use super::{Ctx, children, is_real_dir, json_pairs, leftovers, runs_from};
use crate::model::{Action, Category, Item, tilde};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// AI agents' folders in the home folder, and what they write that nobody reads back: looked
/// for in the folder itself and one level down (`~/.gemini/antigravity-cli/log`).
const AGENT_LOGS: [(&str, &[&str]); 2] = [(".gemini", &["log", "logs", "browser_recordings"]), (".codex", &["log"])];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let dot_dirs: Vec<(String, PathBuf)> =
        children(&ctx.home).into_iter().filter(|(name, path)| name.starts_with('.') && is_real_dir(path)).collect();
    let mut items = Vec::new();
    for (name, dir) in &dot_dirs {
        let editor = name.trim_start_matches('.');
        items.extend(old_extensions(ctx, editor, &dir.join("extensions")));
        if name.ends_with("-server") {
            items.extend(old_servers(ctx, editor, &dir.join("bin")));
            items.extend(old_servers(ctx, editor, &dir.join("cli").join("servers")));
        }
    }
    items.extend(agent_logs(ctx));
    items
}

/// Editors built on VS Code keep extensions in `~/.<editor>/extensions` (their remote servers in
/// `~/.<editor>-server/extensions`), list the ones in use in `extensions.json`, and name the ones
/// a newer version replaced in `.obsolete`, to delete at their next start. A folder named there
/// and no longer listed is one the editor itself gave up on; it waits while a program runs from
/// it (an extension's own binary keeps running until the editor reloads).
fn old_extensions(ctx: &Ctx, editor: &str, dir: &Path) -> Vec<Item> {
    let (Ok(listed), Ok(obsolete)) = (fs::read_to_string(dir.join("extensions.json")), fs::read_to_string(dir.join(".obsolete"))) else {
        return Vec::new();
    };
    // `relativeLocation` since 2022; older editors only write the full `path`.
    let in_use: Vec<&str> = json_pairs(&listed)
        .into_iter()
        .filter_map(|(key, value)| match key {
            "relativeLocation" => Some(value),
            "path" => value.rsplit('/').next(),
            _ => None,
        })
        .collect();
    let old: Vec<Item> = json_pairs(&obsolete)
        .into_iter()
        .filter(|(folder, value)| *value == "true" && !in_use.contains(folder) && is_plain_name(folder))
        .map(|(folder, _)| dir.join(folder))
        .filter(|path| is_real_dir(path))
        .map(|path| {
            let folder = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = extension_name(&folder);
            let mut item = Item::new(Category::App, format!("{editor} · {ext}"), path.clone(), Action::Remove)
                .with_detail("old version, replaced")
                .with_explain(
                    format!("Replaced {editor} extension ({ext})"),
                    format!("Marked obsolete by {editor} after a newer version was installed."),
                    "Not needed; the newer version is already installed.",
                );
            item.blocked = runs_from(ctx.procs.as_deref(), &path);
            item
        })
        .collect();
    // The editor itself is gone: all its extensions are a leftover, listed whole there. Asked
    // only now, as finding out takes a Spotlight search.
    if !old.is_empty() && leftovers::kept_by_gone(ctx, dir) {
        return Vec::new();
    }
    old
}

/// Remote editing (SSH, WSL, containers) installs a server build per editor version and never
/// removes the old ones. The newest stays, and any a program still runs from.
fn old_servers(ctx: &Ctx, editor: &str, dir: &Path) -> Vec<Item> {
    let mut builds: Vec<(SystemTime, PathBuf)> = children(dir)
        .into_iter()
        .filter(|(_, path)| is_real_dir(path))
        .filter_map(|(_, path)| Some((fs::symlink_metadata(&path).and_then(|m| m.modified()).ok()?, path)))
        .collect();
    builds.sort();
    builds.pop();
    builds
        .into_iter()
        .map(|(_, path)| {
            let build = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let short: String = build.chars().take(20).collect();
            let mut item = Item::new(Category::App, format!("{editor} · old build {short}"), path.clone(), Action::Remove)
                .with_detail(tilde(dir, &ctx.home))
                .with_explain(
                    format!("Old {editor} remote server build"),
                    format!("Left behind after {editor} updated its remote server (SSH/WSL/container); the newest build stays."),
                    "Re-downloaded automatically if an older client ever connects.",
                );
            item.blocked = runs_from(ctx.procs.as_deref(), &path);
            item
        })
        .collect()
}

/// The logs and browser recordings AI agents keep writing, emptied as a whole. One that writes
/// every second is how an agent fills a disk in a day.
fn agent_logs(ctx: &Ctx) -> Vec<Item> {
    agent_log_dirs(&ctx.home)
        .into_iter()
        .map(|(label, path)| {
            let detail = tilde(&path, &ctx.home);
            let owner = label.split(" · ").next().unwrap_or(&label);
            let what = format!("Logs or recordings written by {owner}");
            Item::new(Category::App, label, path, Action::Logs).with_detail(detail).with_explain(
                what,
                "Diagnostic logs or browser recordings saved by an AI agent tool.",
                "Not needed; new logs are created as needed (active logs are emptied in place).",
            )
        })
        .collect()
}

/// Every folder of agent logs there is, with a label: `antigravity-cli · log`.
pub fn agent_log_dirs(home: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for (agent, names) in AGENT_LOGS {
        let root = home.join(agent);
        let mut dirs = vec![root.clone()];
        dirs.extend(children(&root).into_iter().filter(|(_, path)| is_real_dir(path)).map(|(_, path)| path));
        for dir in dirs {
            let owner = dir.file_name().map(|n| n.to_string_lossy().trim_start_matches('.').to_string()).unwrap_or_default();
            for name in names {
                let path = dir.join(name);
                if is_real_dir(&path) {
                    found.push((format!("{owner} · {}", name.replace('_', " ")), path));
                }
            }
        }
    }
    found
}

/// `anthropic.claude-code-2.1.216-darwin-arm64` → `anthropic.claude-code 2.1.216`: the
/// extension and its version, without the platform it was built for.
fn extension_name(folder: &str) -> String {
    let at = folder.char_indices().find(|&(i, c)| c == '-' && folder[i + 1..].starts_with(|d: char| d.is_ascii_digit()));
    match at {
        Some((i, _)) => {
            let version = folder[i + 1..].split('-').next().unwrap_or_default();
            format!("{} {version}", &folder[..i])
        }
        None => folder.to_string(),
    }
}

/// One folder name, nothing that climbs out of the folder it is joined to.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_an_extension_without_its_platform() {
        assert_eq!(extension_name("anthropic.claude-code-2.1.216-darwin-arm64"), "anthropic.claude-code 2.1.216");
        assert_eq!(extension_name("saoudrizwan.claude-dev-4.1.27-universal"), "saoudrizwan.claude-dev 4.1.27");
        assert_eq!(extension_name("golang.go-0.58.0"), "golang.go 0.58.0");
        assert_eq!(extension_name("no-version"), "no-version");
    }

    #[test]
    fn an_obsolete_name_stays_in_its_folder() {
        assert!(is_plain_name("anthropic.claude-code-2.1.216-darwin-arm64"));
        assert!(!is_plain_name(".."));
        assert!(!is_plain_name("../../Documents"));
        assert!(!is_plain_name(r"..\Documents"));
        assert!(!is_plain_name("C:"));
        assert!(!is_plain_name(""));
    }
}
