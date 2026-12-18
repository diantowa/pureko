//! Package-manager download caches (where each lives: `platform::CACHE_SPECS`), the packages
//! `npx` ran, and Docker's build cache. Where the tool has its own clean command we use it: it
//! knows its locks, read-only files (Go) and which store entries are still referenced (pnpm).

use super::{Ctx, children, is_real_dir, json_pairs};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{self, CACHE_SPECS, NPX, Tool};
use rayon::prelude::*;
use std::fs;
use std::path::Path;
use std::process::Stdio;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    // In parallel: a probe like `pnpm --version` boots Node and takes about a second, and
    // Docker answers only as fast as its engine.
    let (mut items, (npx, docker)) = rayon::join(|| specs(ctx), || rayon::join(|| npx(ctx), || docker(ctx)));
    items.extend(npx);
    items.extend(docker);
    items
}

fn specs(ctx: &Ctx) -> Vec<Item> {
    CACHE_SPECS
        .par_iter()
        .filter_map(|spec| {
            let path = ctx.home.join(spec.path);
            if !path.is_dir() {
                return None;
            }
            let item = match &spec.tool {
                None => Item::new(Category::Cache, spec.label, path, Action::Empty),
                Some(t) => {
                    let mut item = Item::new(Category::Cache, spec.label, path, Action::Run { program: t.program, args: t.clean });
                    item.approx = t.program == "pnpm";
                    item.blocked = health(t);
                    item
                }
            };
            let (what, why, comes_back) = describe_spec(spec.label, spec.path);
            Some(item.with_detail(home_rel(spec.path)).with_explain(what, why, comes_back))
        })
        .collect()
}

/// What `npx` ran, one folder per package, fetched again on its next run. An MCP server an agent
/// starts through `npx` runs from its folder for as long as the agent does, so a folder whose
/// package runs waits (see `runs`).
fn npx(ctx: &Ctx) -> Vec<Item> {
    let packages: Vec<_> = children(&ctx.home.join(NPX)).into_iter().filter(|(_, path)| is_real_dir(path)).collect();
    if packages.is_empty() {
        return Vec::new();
    }
    let running = platform::command_lines();
    packages
        .into_iter()
        .map(|(hash, path)| {
            let (package, version) = fs::read_to_string(path.join("package.json"))
                .ok()
                .and_then(|json| package(&json))
                .unwrap_or_else(|| (hash.clone(), String::new()));
            let label = format!("npx · {package} {version}").trim_end().to_string();
            let mut item = Item::new(Category::Cache, label, path, Action::Remove).with_detail(home_rel(NPX)).with_explain(
                format!("Temporary npx package ({package})"),
                "Downloaded when you or an AI agent ran this package via npx.",
                "Re-downloaded automatically the next time npx runs it.",
            );
            item.blocked = match &running {
                None => Some("can't tell whether it runs".into()),
                Some(lines) => lines.iter().any(|l| runs(l, &hash, &package)).then(|| format!("{package} is running: stop it first")),
            };
            item
        })
        .collect()
}

/// The package an `npx` folder was made for, and the versions it asked for: the first of its
/// `dependencies` (one folder per version asked, so the same package can be there twice).
fn package(json: &str) -> Option<(String, String)> {
    let pairs = json_pairs(json);
    let at = pairs.iter().position(|(key, _)| *key == "dependencies")?;
    pairs.get(at + 1).map(|(name, version)| ((*name).to_string(), (*version).to_string()))
}

/// Whether a command line runs this `npx` folder's package: it names the folder, asks for the
/// package (`npm exec chrome-devtools-mcp@latest`), or is the package itself. Node renames its
/// process to the program's name (`chrome-devtools-mcp`), which hides the folder it runs from.
/// Both versions of a package that runs wait: which one it runs can't be told.
fn runs(line: &str, hash: &str, package: &str) -> bool {
    let bin = package.rsplit('/').next().unwrap_or(package);
    let program = line.split_whitespace().next().unwrap_or_default();
    line.contains(hash)
        || Path::new(program).file_name().is_some_and(|name| name == bin)
        || line.split_whitespace().any(|word| unversioned(word) == package)
}

/// `chrome-devtools-mcp@latest` → `chrome-devtools-mcp`; `@scope/name@1.2` → `@scope/name`.
fn unversioned(word: &str) -> &str {
    let from = usize::from(word.starts_with('@'));
    match word.get(from..).and_then(|rest| rest.find('@')) {
        Some(at) => word.get(..from + at).unwrap_or(word),
        None => word,
    }
}

/// Docker's build cache, which only Docker can see into (its files live in its own disk image
/// on a Mac and on Windows). Listed only while Docker runs, sized by Docker itself. Images,
/// containers and volumes are left alone: they can hold work.
fn docker(ctx: &Ctx) -> Option<Item> {
    platform::find_program("docker")?;
    let out = platform::command("docker")
        .args(["system", "df", "--format", "{{.Type}}\t{{.Reclaimable}}"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let bytes = String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.strip_prefix("Build Cache\t")).and_then(docker_size)?;
    let prune = Action::Run { program: "docker", args: &["builder", "prune", "--force"] };
    let mut item =
        Item::new(Category::Cache, "Docker build cache", ctx.home.join(".docker"), prune).with_detail("docker builder prune").with_explain(
            "Docker image build cache",
            "Cached build layers Docker keeps to speed up future image builds.",
            "Rebuilt on the next `docker build`. Images, containers and volumes are untouched.",
        );
    item.bytes = bytes;
    (bytes > 0).then_some(item)
}

/// `1.234GB`, `512.5kB (40%)`: Docker's sizes, in decimal units.
fn docker_size(text: &str) -> Option<u64> {
    let token = text.split_whitespace().next()?;
    let (number, unit) = token.split_at(token.find(|c: char| c.is_ascii_alphabetic())?);
    let scale = match unit.to_ascii_uppercase().as_str() {
        "B" => 1e0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((number.parse::<f64>().ok()? * scale) as u64)
}

/// `None` when the tool is usable, otherwise why it isn't.
fn health(t: &Tool) -> Option<String> {
    if platform::find_program(t.program).is_none() {
        return Some(format!("{} is not installed", t.program));
    }
    let ok = platform::command(t.program)
        .args(t.probe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    (!ok).then(|| format!("{} is broken: reinstall it", t.program))
}

fn describe_spec(label: &'static str, rel: &str) -> (String, String, &'static str) {
    if label.starts_with("pnpm store") {
        return (
            "Unreferenced packages in the pnpm store".to_string(),
            "Packages left in the shared pnpm store that no project on disk links to anymore.".to_string(),
            "Re-downloaded if a future project needs them; existing projects are untouched.",
        );
    }
    if label.contains("unfinished installs") {
        return (
            "Unfinished rustup toolchain downloads".to_string(),
            "Temporary files left behind by interrupted or completed rustup installs.".to_string(),
            "Not needed; rustup starts fresh if you install a toolchain.",
        );
    }
    if label == "Go build cache" {
        return (
            "Go compiled build cache".to_string(),
            "Compiled Go packages kept so future builds and tests finish faster.".to_string(),
            "Rebuilt automatically on the next `go build` or `go test`.",
        );
    }
    (
        format!("{label} (package-manager cache)"),
        format!("Downloaded packages or files kept in {} so repeat installs are faster.", home_rel(rel)),
        "Re-downloaded automatically the next time a project needs them.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_docker_sizes() {
        assert_eq!(docker_size("1.234GB"), Some(1_234_000_000));
        assert_eq!(docker_size("512.5kB (40%)"), Some(512_500));
        assert_eq!(docker_size("0B"), Some(0));
        assert_eq!(docker_size("lots"), None);
    }

    #[test]
    fn names_an_npx_folder_by_its_package() {
        let json = r#"{"dependencies": {"chrome-devtools-mcp": "^1.16.0"}, "_npx": {"packages": ["chrome-devtools-mcp@latest"]}}"#;
        assert_eq!(package(json), Some(("chrome-devtools-mcp".into(), "^1.16.0".into())));
        assert_eq!(package("{}"), None);
    }

    #[test]
    fn a_package_runs_under_its_own_name() {
        let hash = "4a1f0c2d9e8b7a65";
        let mcp = "chrome-devtools-mcp";
        // What `ps` showed for a running MCP server: neither line names the folder.
        assert!(runs("npm exec chrome-devtools-mcp@latest --headless", hash, mcp));
        assert!(runs("chrome-devtools-mcp", hash, mcp));
        assert!(runs("node /Users/me/.npm/_npx/4a1f0c2d9e8b7a65/node_modules/.bin/x", hash, mcp));
        assert!(runs("npx -y @agentclientprotocol/codex-acp@2.2.2", hash, "@agentclientprotocol/codex-acp"));
        assert!(runs("/usr/local/bin/codex-acp --stdio", hash, "@agentclientprotocol/codex-acp"));
        // A folder that merely shares the name is not the package running.
        assert!(!runs("rg pattern /Users/me/.claude/skills", hash, "skills"));
        assert!(!runs("chrome-devtools-mcp-extra", hash, mcp));
    }
}
