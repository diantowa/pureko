use super::{Ctx, age, children, is_real_dir};
use crate::model::{Action, Category, Item, Risk, tilde};
use crate::platform::{self, SKIP_IN_HOME};
use crate::size::disk_usage;
use rayon::prelude::*;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const ARTIFACTS: &[(&str, &str)] = &[
    ("target", "Cargo.toml"),
    ("node_modules", "package.json"),
    (".next", "package.json"),
    (".nuxt", "package.json"),
    (".svelte-kit", "package.json"),
    (".turbo", "package.json"),
];

const MAX_DEPTH: usize = 8;
const MIN_TRIM_BYTES: u64 = 1_000_000;

pub const CARGO_TIP_BYTES: u64 = 2_000_000_000;
pub const CARGO_TIP: &str = "Rust target/ folders over 2 GB can be shrunk at the source in ~/.cargo/config.toml \
(pureko never edits your Cargo config): set `[profile.dev] debug = \"line-tables-only\"` or \
`[profile.dev.package.\"*\"] debug = false`. Trade-off: debuggers won't show local variable values \
in crates built without full debug info.";

const ARCH_PREFIXES: &[&str] = &[
    "x86_64",
    "aarch64",
    "arm64",
    "i686",
    "i586",
    "armv7",
    "arm",
    "wasm32",
    "wasm64",
    "riscv32",
    "riscv64",
    "powerpc64",
    "powerpc64le",
    "s390x",
    "loongarch64",
    "mips",
    "mips64",
    "sparc64",
    "thumbv6m",
    "thumbv7em",
    "thumbv7m",
    "thumbv8m",
    "nvptx64",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RustState {
    Building,
    EditorOpen,
    Quiet,
}

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let found: Vec<(PathBuf, PathBuf)> = ctx.roots.par_iter().flat_map(|root| walk(root, 0, &ctx.home)).collect();
    let cwds: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();

    found
        .into_par_iter()
        .filter_map(|(project, artifact)| {
            let idle = idle_for(&project, &artifact)?;
            let kind = artifact.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let days = idle.as_secs() / 86_400;

            if idle >= ctx.min_idle {
                // Even an idle Rust project must wait if cargo/rustc just started building.
                let building = kind == "target"
                    && rust_state(&project, cwds.get_or_init(platform::process_cwds), ctx.procs.as_deref()) == RustState::Building;
                let label = tilde(&artifact, &ctx.home);
                let (what, why, comes_back) = describe(kind, days);
                let mut item = Item::new(Category::Dev, label, artifact, Action::Remove)
                    .with_detail(format!("idle {days}d"))
                    .with_explain(what, why, comes_back);
                if building {
                    item.blocked = Some("cargo/rustc is building here: wait for it to finish".to_string());
                }
                return Some(item);
            }

            if kind != "target" {
                return None;
            }
            let procs = cwds.get_or_init(platform::process_cwds);
            let state = rust_state(&project, procs, ctx.procs.as_deref());
            active_rust_item(&project, &artifact, days, state, ctx)
        })
        .collect()
}

fn active_rust_item(project: &Path, target: &Path, days: u64, state: RustState, ctx: &Ctx) -> Option<Item> {
    let keep_days = (ctx.keep_builds.as_secs() / 86_400).max(1);
    let entries = stale_cargo_entries(target, ctx.keep_builds);
    let bytes: u64 = entries.iter().map(|p| disk_usage(p)).sum();
    if bytes < MIN_TRIM_BYTES {
        return None;
    }
    let name = project.file_name().map_or(Cow::Borrowed("project"), OsStr::to_string_lossy);
    let label = format!("{} (trim old builds)", tilde(target, &ctx.home));
    let mut item = Item::new(Category::Dev, label, target.to_path_buf(), Action::TrimCargo { keep_days });
    item.bytes = bytes;

    match state {
        RustState::Building => {
            item.blocked = Some("cargo/rustc is building here: wait for it to finish".to_string());
            item.risk = Risk::Costs("project is building right now");
            item = item.with_detail("building now").with_explain(
                format!("Old Rust build files in `{name}` (building now)"),
                "Incremental caches, cross-compile targets and stale dependency builds in target/.",
                "Wait for the active Cargo build to finish before trimming.",
            );
        }
        RustState::EditorOpen => {
            item.risk = Risk::Costs("open in editor: next build will take a little longer once");
            item = item.with_detail("open in editor · keeps recent deps").with_explain(
                format!("Old Rust build files in active project `{name}` (open in editor)"),
                format!(
                    "Project `{name}` is open in your editor. Incremental caches, cross-compile targets and build files older than {keep_days} days can be trimmed while keeping recent dependencies."
                ),
                "Your source code and recent compiled dependencies stay; the next build will take a little longer, once.",
            );
        }
        RustState::Quiet => {
            item.risk = Risk::Costs("active project: next build will take a little longer once");
            item = item.with_detail(format!("active ({days}d) · keeps recent deps")).with_explain(
                format!("Old Rust build files in active project `{name}`"),
                format!(
                    "Incremental caches, cross-compile targets and build files untouched for {keep_days}+ days inside an active Rust project."
                ),
                "Your source code and recent compiled dependencies stay; the next build will take a little longer, once.",
            );
        }
    }
    Some(item)
}

pub fn stale_cargo_entries(target: &Path, keep_builds: Duration) -> Vec<PathBuf> {
    let mut stale = Vec::new();
    for (name, path) in children(target) {
        if !is_real_dir(&path) {
            continue;
        }
        match name.as_str() {
            "debug" => collect_profile_stale(&path, keep_builds, &mut stale),
            "release" => {
                if is_older(&path, keep_builds) {
                    stale.push(path);
                } else {
                    collect_profile_stale(&path, keep_builds, &mut stale);
                }
            }
            "doc" | "package" => {
                if is_older(&path, keep_builds) {
                    stale.push(path);
                }
            }
            other if is_target_triple(other) => {
                stale.push(path);
            }
            _ => {}
        }
    }
    stale
}

fn collect_profile_stale(profile_dir: &Path, keep_builds: Duration, out: &mut Vec<PathBuf>) {
    let incremental = profile_dir.join("incremental");
    if is_real_dir(&incremental) {
        out.push(incremental);
    }
    for sub in ["deps", "build"] {
        let dir = profile_dir.join(sub);
        if !is_real_dir(&dir) {
            continue;
        }
        for (_, entry) in children(&dir) {
            if is_older(&entry, keep_builds) {
                out.push(entry);
            }
        }
    }
}

fn is_older(path: &Path, min_age: Duration) -> bool {
    age(path).is_some_and(|a| a >= min_age)
}

fn is_target_triple(name: &str) -> bool {
    let mut parts = name.split('-');
    let Some(arch) = parts.next() else { return false };
    ARCH_PREFIXES.contains(&arch) && (2..=3).contains(&parts.count())
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn rust_state(project: &Path, cwds: &[(String, PathBuf)], procs: Option<&[String]>) -> RustState {
    if !cwds.is_empty() {
        let real_project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        let mut editor = false;
        for (prog, cwd) in cwds {
            if !cwd.starts_with(project) && !cwd.starts_with(&real_project) {
                continue;
            }
            if prog.eq_ignore_ascii_case("cargo") || prog.eq_ignore_ascii_case("rustc") {
                return RustState::Building;
            }
            if starts_with_ignore_ascii_case(prog, "rust-analyzer") {
                editor = true;
            }
        }
        return if editor { RustState::EditorOpen } else { RustState::Quiet };
    }

    // Windows has no per-process cwd without unsafe; fall back to running executable names.
    #[cfg(windows)]
    if let Some(procs) = procs {
        let mut editor = false;
        for p in procs {
            let name = Path::new(p).file_name().and_then(|n| n.to_str()).unwrap_or(p);
            if name.eq_ignore_ascii_case("cargo.exe") || name.eq_ignore_ascii_case("rustc.exe") {
                return RustState::Building;
            }
            if starts_with_ignore_ascii_case(name, "rust-analyzer") {
                editor = true;
            }
        }
        if editor {
            return RustState::EditorOpen;
        }
    }
    #[cfg(not(windows))]
    let _ = procs;

    RustState::Quiet
}

pub fn needs_cargo_tip(items: &[Item]) -> bool {
    items.iter().any(|i| i.category == Category::Dev && i.path.file_name().is_some_and(|n| n == "target") && i.bytes >= CARGO_TIP_BYTES)
}

fn walk(dir: &Path, depth: usize, home: &Path) -> Vec<(PathBuf, PathBuf)> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    // file_type() does not follow symlinks, so linked directories are skipped.
    let subdirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    subdirs
        .into_par_iter()
        .flat_map(|(name, path)| {
            if let Some((_, marker)) = ARTIFACTS.iter().find(|(a, _)| *a == name) {
                return if dir.join(marker).is_file() { vec![(dir.to_path_buf(), path)] } else { Vec::new() };
            }
            if name.starts_with('.') || (dir == home && SKIP_IN_HOME.contains(&name.as_str())) {
                return Vec::new();
            }
            walk(&path, depth + 1, home)
        })
        .collect()
}

/// Youngest activity signal for `project`/`artifact`; `None` if unreadable so the artifact is left alone.
fn idle_for(project: &Path, artifact: &Path) -> Option<Duration> {
    const SIGNALS: &[&str] =
        &[".git/logs/HEAD", ".git/index", "Cargo.lock", "package-lock.json", "pnpm-lock.yaml", "yarn.lock", "bun.lock", "bun.lockb"];
    SIGNALS.iter().filter_map(|s| age(&project.join(s))).chain(age(project)).chain(age(artifact)).min()
}

fn describe(artifact: &str, days: u64) -> (&'static str, String, &'static str) {
    let (what, comes_back) = match artifact {
        "target" => ("Rust build output (target/)", "Rebuilt on the next `cargo build`. Your source code is untouched."),
        "node_modules" => (
            "JavaScript dependencies (node_modules)",
            "Reinstalled on the next package install (`npm`/`pnpm`/`bun`/`yarn`). Your source code is untouched.",
        ),
        ".next" => ("Next.js build cache (.next)", "Rebuilt on the next `next dev` or `next build`. Your source code is untouched."),
        ".nuxt" => ("Nuxt build cache (.nuxt)", "Rebuilt on the next Nuxt build. Your source code is untouched."),
        ".svelte-kit" => ("SvelteKit build cache (.svelte-kit)", "Rebuilt on the next SvelteKit build. Your source code is untouched."),
        ".turbo" => ("Turborepo build cache (.turbo)", "Rebuilt on the next Turbo build. Your source code is untouched."),
        _ => ("Old project build files", "Rebuilt on the next project build. Your source code is untouched."),
    };
    let why = format!("Generated while building this project; untouched for {days} days.");
    (what, why, comes_back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;
    use std::fs::File;
    use std::time::SystemTime;

    fn set_age_days(path: &Path, days: u64) {
        let then = SystemTime::now() - Duration::from_secs(days * 86_400);
        if path.is_dir() {
            File::open(path).unwrap().set_modified(then).unwrap();
        } else {
            File::options().write(true).open(path).unwrap().set_modified(then).unwrap();
        }
    }

    #[test]
    fn recognises_rust_target_triples_only() {
        assert!(is_target_triple("aarch64-unknown-linux-musl"));
        assert!(is_target_triple("x86_64-pc-windows-msvc"));
        assert!(is_target_triple("wasm32-unknown-unknown"));
        assert!(!is_target_triple("debug"));
        assert!(!is_target_triple("release"));
        assert!(!is_target_triple("flycheck0"));
        assert!(!is_target_triple("doc"));
    }

    #[test]
    fn stale_cargo_entries_keeps_recent_deps_and_trims_incremental_triples_and_old_deps() {
        let home = TempHome::new("dev-trim");
        let target = home.dir("proj/target");
        let inc = home.file("proj/target/debug/incremental/s/s.bin", 1024);
        let old_dep = home.file("proj/target/debug/deps/libclap-old.rlib", 1024);
        let fresh_dep = home.file("proj/target/debug/deps/libclap-new.rlib", 1024);
        let cross = home.file("proj/target/x86_64-pc-windows-msvc/debug/app.exe", 1024);
        let old_release = home.file("proj/target/release/app", 1024);
        set_age_days(&old_dep, 14);
        #[cfg(unix)]
        set_age_days(&home.path().join("proj/target/release"), 14);

        let stale = stale_cargo_entries(&target, Duration::from_secs(7 * 86_400));
        assert!(stale.contains(&inc.parent().unwrap().parent().unwrap().to_path_buf()), "incremental/ must be trimmed");
        assert!(stale.contains(&old_dep), "old dep must be trimmed");
        assert!(!stale.contains(&fresh_dep), "fresh compiled dep must stay");
        assert!(stale.contains(&cross.parent().unwrap().parent().unwrap().to_path_buf()), "cross triple must be trimmed");
        #[cfg(unix)]
        assert!(stale.contains(&old_release.parent().unwrap().to_path_buf()), "old release/ must be trimmed");
        #[cfg(windows)]
        let _ = old_release;
    }

    #[test]
    fn rust_state_distinguishes_building_editor_and_quiet() {
        let proj = PathBuf::from("/Users/me/Spaces/raito");
        let building = vec![("rust-analyzer".into(), proj.clone()), ("cargo".into(), proj.join("crates/core"))];
        assert_eq!(rust_state(&proj, &building, None), RustState::Building);

        let editor = vec![("rust-analyzer".into(), proj.clone())];
        assert_eq!(rust_state(&proj, &editor, None), RustState::EditorOpen);

        let other = vec![("cargo".into(), PathBuf::from("/Users/me/Spaces/other"))];
        assert_eq!(rust_state(&proj, &other, None), RustState::Quiet);
    }
}
