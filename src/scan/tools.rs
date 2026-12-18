use super::{Ctx, children, is_real_dir, json_pairs, leftovers, runs_from};
use crate::model::{Action, Category, Item, tilde};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const AGENT_LOGS: [(&str, &[&str]); 2] = [(".gemini", &["log", "logs", "browser_recordings"]), (".codex", &["log"])];

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();
    for (name, dir) in children(&ctx.home) {
        if !name.starts_with('.') || !is_real_dir(&dir) {
            continue;
        }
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

fn old_extensions(ctx: &Ctx, editor: &str, dir: &Path) -> Vec<Item> {
    let (Ok(listed), Ok(obsolete)) = (fs::read_to_string(dir.join("extensions.json")), fs::read_to_string(dir.join(".obsolete"))) else {
        return Vec::new();
    };
    // relativeLocation since 2022; older VS Code-based editors only write full path.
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
        .filter_map(|(folder, _)| {
            let path = dir.join(folder);
            if !is_real_dir(&path) {
                return None;
            }
            let ext = extension_name(folder);
            let blocked = runs_from(ctx.procs.as_deref(), &path);
            let mut item = Item::new(Category::App, format!("{editor} · {ext}"), path, Action::Remove)
                .with_detail("old version, replaced")
                .with_explain(
                    format!("Replaced {editor} extension ({ext})"),
                    format!("Marked obsolete by {editor} after a newer version was installed."),
                    "Not needed; the newer version is already installed.",
                );
            item.blocked = blocked;
            Some(item)
        })
        .collect();
    // Defer the Spotlight-backed leftovers check until obsolete extensions are actually found.
    if !old.is_empty() && leftovers::kept_by_gone(ctx, dir) {
        return Vec::new();
    }
    old
}

fn old_servers(ctx: &Ctx, editor: &str, dir: &Path) -> Vec<Item> {
    let mut builds: Vec<(SystemTime, String, PathBuf)> = children(dir)
        .into_iter()
        .filter_map(|(name, path)| {
            let meta = fs::symlink_metadata(&path).ok()?;
            meta.is_dir().then(|| meta.modified().ok()).flatten().map(|m| (m, name, path))
        })
        .collect();
    builds.sort();
    builds.pop();
    if builds.is_empty() {
        return Vec::new();
    }
    let detail = tilde(dir, &ctx.home);
    builds
        .into_iter()
        .map(|(_, build, path)| {
            let short: String = build.chars().take(20).collect();
            let blocked = runs_from(ctx.procs.as_deref(), &path);
            let mut item = Item::new(Category::App, format!("{editor} · old build {short}"), path, Action::Remove)
                .with_detail(detail.clone())
                .with_explain(
                    format!("Old {editor} remote server build"),
                    format!("Left behind after {editor} updated its remote server (SSH/WSL/container); the newest build stays."),
                    "Re-downloaded automatically if an older client ever connects.",
                );
            item.blocked = blocked;
            item
        })
        .collect()
}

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

pub fn agent_log_dirs(home: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut check = |owner: &str, dir: &Path, names: &[&str]| {
        for name in names {
            let path = dir.join(name);
            if is_real_dir(&path) {
                found.push((format!("{owner} · {}", name.replace('_', " ")), path));
            }
        }
    };
    for (agent, names) in AGENT_LOGS {
        let root = home.join(agent);
        check(agent.trim_start_matches('.'), &root, names);
        for (name, dir) in children(&root) {
            if is_real_dir(&dir) {
                check(name.trim_start_matches('.'), &dir, names);
            }
        }
    }
    found
}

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

// Reject path traversal or drive prefixes from untrusted .obsolete keys.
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
