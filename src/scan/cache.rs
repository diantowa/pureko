use super::{Ctx, children, is_real_dir, json_pairs};
use crate::model::{Action, Category, Item, home_rel};
use crate::platform::{self, CACHE_SPECS, NPX, Tool};
use rayon::prelude::*;
use std::fs;
use std::path::Path;
use std::process::Stdio;

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    // Run in parallel: pnpm probe boots Node (~1s) and Docker queries the daemon.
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

fn npx(ctx: &Ctx) -> Vec<Item> {
    let packages: Vec<_> = children(&ctx.home.join(NPX)).into_iter().filter(|(_, path)| is_real_dir(path)).collect();
    if packages.is_empty() {
        return Vec::new();
    }
    let running = platform::command_lines();
    let detail = home_rel(NPX);
    packages
        .into_iter()
        .map(|(hash, path)| {
            let (package, version) = fs::read_to_string(path.join("package.json"))
                .ok()
                .and_then(|json| package(&json))
                .unwrap_or_else(|| (hash.clone(), String::new()));
            let version = version.trim_end();
            let label = if version.is_empty() { format!("npx · {package}") } else { format!("npx · {package} {version}") };
            let mut item = Item::new(Category::Cache, label, path, Action::Remove).with_detail(detail.clone()).with_explain(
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

fn package(json: &str) -> Option<(String, String)> {
    let pairs = json_pairs(json);
    let at = pairs.iter().position(|(key, _)| *key == "dependencies")?;
    pairs.get(at + 1).map(|(name, version)| ((*name).to_string(), (*version).to_string()))
}

// Node renames its process to the bin name (hiding the npx folder), so match hash, bin name, or package arg.
fn runs(line: &str, hash: &str, package: &str) -> bool {
    if line.contains(hash) {
        return true;
    }
    let bin = package.rsplit('/').next().unwrap_or(package);
    let mut words = line.split_whitespace();
    let Some(program) = words.next() else { return false };
    Path::new(program).file_name().is_some_and(|name| name == bin)
        || unversioned(program) == package
        || words.any(|word| unversioned(word) == package)
}

fn unversioned(word: &str) -> &str {
    let from = usize::from(word.starts_with('@'));
    match word.get(from..).and_then(|rest| rest.find('@')) {
        Some(at) => word.get(..from + at).unwrap_or(word),
        None => word,
    }
}

// Docker's build cache lives inside its VM disk image on macOS/Windows; images/containers/volumes stay untouched.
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

fn docker_size(text: &str) -> Option<u64> {
    let token = text.split_whitespace().next()?;
    let (number, unit) = token.split_at(token.find(|c: char| c.is_ascii_alphabetic())?);
    let scale = if unit.eq_ignore_ascii_case("B") {
        1e0
    } else if unit.eq_ignore_ascii_case("KB") {
        1e3
    } else if unit.eq_ignore_ascii_case("MB") {
        1e6
    } else if unit.eq_ignore_ascii_case("GB") {
        1e9
    } else if unit.eq_ignore_ascii_case("TB") {
        1e12
    } else {
        return None;
    };
    Some((number.parse::<f64>().ok()? * scale) as u64)
}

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
        assert!(runs("npm exec chrome-devtools-mcp@latest --headless", hash, mcp));
        assert!(runs("chrome-devtools-mcp", hash, mcp));
        assert!(runs("node /Users/me/.npm/_npx/4a1f0c2d9e8b7a65/node_modules/.bin/x", hash, mcp));
        assert!(runs("npx -y @agentclientprotocol/codex-acp@2.2.2", hash, "@agentclientprotocol/codex-acp"));
        assert!(runs("/usr/local/bin/codex-acp --stdio", hash, "@agentclientprotocol/codex-acp"));
        assert!(!runs("rg pattern /Users/me/.claude/skills", hash, "skills"));
        assert!(!runs("chrome-devtools-mcp-extra", hash, mcp));
    }
}
