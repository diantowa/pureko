//! One real clean, `--yes`, in a made-up home folder: what is free to go goes, and sign-ins,
//! keys, documents and installers stay.
//!
//! Only categories that stay inside HOME are run: `system` empties the real temp folders,
//! `browser` and `trash` reach the real browsers and the real Trash. PATH points at an empty
//! folder, so no tool pureko would call (docker, pnpm, go) touches this machine.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a test: a failed setup step should stop it")]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const MB: usize = 1024 * 1024;

/// A file of real bytes: sizes are measured in disk blocks, so a sparse file would count as
/// nothing and be skipped.
fn fill(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![0xA5; bytes]).unwrap();
}

/// Sets a file's or folder's modified time `days` back.
fn age(path: &Path, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * 86_400);
    File::open(path).unwrap().set_modified(then).unwrap();
}

fn fresh_home(name: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if home.exists() {
        fs::remove_dir_all(&home).unwrap();
    }
    fs::create_dir_all(&home).unwrap();
    home.canonicalize().unwrap()
}

#[test]
fn yes_cleans_only_what_comes_back() {
    let home = fresh_home("e2e-home");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();

    // Free to go.
    let npm = home.join(".npm/_cacache/content-v2/sha512/aa/blob");
    fill(&npm, 2 * MB);
    let app_cache = home.join(".cache/example-tool/blobs/one");
    fill(&app_cache, 21 * MB);
    let profile = home.join(".cache/example-mcp/chrome-profile/Default");
    let profile_cache = profile.join("Cache/Cache_Data/data_1");
    fill(&profile_cache, 21 * MB);
    let old_target = home.join("code/old/target/debug/old");
    fill(&old_target, 2 * MB);
    fs::write(home.join("code/old/Cargo.toml"), "[package]\nname = \"old\"\n").unwrap();
    age(&home.join("code/old/target"), 30);
    age(&home.join("code/old"), 30);

    // Must stay.
    let cookies = profile.join("Cookies");
    fill(&cookies, 64 * 1024);
    let new_target = home.join("code/new/target/debug/new");
    fill(&new_target, 2 * MB);
    fs::write(home.join("code/new/Cargo.toml"), "[package]\nname = \"new\"\n").unwrap();
    let notes = home.join("Documents/notes.txt");
    fill(&notes, 1024);
    let key = home.join(".ssh/id_ed25519");
    fill(&key, 400);
    let installer = home.join("Downloads/setup.iso");
    fill(&installer, 2 * MB);

    let out = Command::new(env!("CARGO_BIN_EXE_pureko"))
        .args(["--only", "dev,cache,app,installers,leftovers", "--yes"])
        .env("HOME", &home)
        .env("PATH", &no_tools)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let report = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "pureko failed:\n{report}");

    for gone in [&npm, &app_cache, &profile_cache, &old_target] {
        assert!(!gone.exists(), "{} should be cleaned:\n{report}", gone.display());
    }
    for kept in [&cookies, &new_target, &notes, &key, &installer] {
        assert!(kept.exists(), "{} should stay:\n{report}", kept.display());
    }
}

#[test]
fn json_preview_explains_every_item_and_deletes_nothing() {
    let home = fresh_home("e2e-json");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();

    let updater = home.join(".cache/wonder-client-updater/update.zip");
    fill(&updater, 21 * MB);
    let profile = home.join(".cache/example-mcp/chrome-profile/Default");
    let profile_cache = profile.join("Cache/Cache_Data/data_1");
    fill(&profile_cache, 21 * MB);
    let cookies = profile.join("Cookies");
    fill(&cookies, 64 * 1024);
    let old_target = home.join("code/old/target/debug/old");
    fill(&old_target, 2 * MB);
    fs::write(home.join("code/old/Cargo.toml"), "[package]\nname = \"old\"\n").unwrap();
    age(&home.join("code/old/target"), 30);
    age(&home.join("code/old"), 30);
    let installer = home.join("Downloads/setup.iso");
    fill(&installer, 2 * MB);

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pureko"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &no_tools)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // Full preview JSON (only HOME-scoped categories).
    let out = run(&["-n", "--json", "--only", "dev,cache,app,installers"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "json preview failed:\n{stdout}\n{stderr}");
    assert!(stdout.trim_start().starts_with("{\"schema\":1,"), "not a JSON object:\n{stdout}");
    assert!(stdout.trim_end().ends_with('}'), "truncated JSON:\n{stdout}");
    assert!(stdout.contains("\"what\":\"Downloaded update files for wonder-client\""), "updater not explained:\n{stdout}");
    assert!(stdout.contains("\"what\":\"Rust build output (target/)\""), "target not explained:\n{stdout}");
    assert!(stdout.contains("Cookies, saved logins and site storage next to it are kept untouched."), "profile not explained:\n{stdout}");
    assert!(stdout.contains("\"tier\":3,\"risk\":\"yours\",\"preselected\":false"), "installer tier missing:\n{stdout}");
    assert!(stdout.contains("\"preselected_count\":3"), "wrong preselected count:\n{stdout}");
    assert!(stdout.contains("\"pick_yourself_count\":1"), "wrong pick_yourself count:\n{stdout}");

    // `pureko dev -n --json` returns only dev items.
    let dev_out = run(&["dev", "-n", "--json"]);
    let dev_stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(dev_out.status.success(), "dev json failed:\n{dev_stdout}");
    assert!(dev_stdout.contains("\"category\":\"dev\""));
    assert!(!dev_stdout.contains("\"category\":\"app\""));

    // `--json --yes` and unsupported subcommands fail cleanly.
    assert!(!run(&["junk", "--json", "--yes"]).status.success());
    assert!(!run(&["trash", "~/.cache/wonder-client-updater", "--json"]).status.success());

    // Nothing was deleted.
    for path in [&updater, &profile_cache, &cookies, &old_target, &installer] {
        assert!(path.exists(), "{} should not be deleted by --json", path.display());
    }
}

#[test]
fn config_and_set_aside_restore_and_purge_work_end_to_end() {
    let home = fresh_home("e2e-stage3");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pureko"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &no_tools)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // Config defaults, set, get, and JSON output.
    let get_default = run(&["config", "get", "level"]);
    assert!(get_default.status.success());
    assert_eq!(String::from_utf8_lossy(&get_default.stdout).trim(), "plain");

    let set_tech = run(&["config", "level", "technical"]);
    assert!(set_tech.status.success());
    assert!(home.join(".config/pureko/config.toml").is_file());
    let get_tech = run(&["config", "get", "level"]);
    assert_eq!(String::from_utf8_lossy(&get_tech.stdout).trim(), "technical");

    let cfg_json = run(&["config", "--json"]);
    assert!(cfg_json.status.success());
    assert!(String::from_utf8_lossy(&cfg_json.stdout).contains("\"level\":\"technical\""));

    // Deleting a sign-in profile refuses without --risky, and sets aside with --risky --yes.
    let cookies = home.join(".cache/agent-browser/Default/Cookies");
    fill(&cookies, 64 * 1024);
    let profile = home.join(".cache/agent-browser");
    let profile_str = profile.display().to_string();

    let refused = run(&["delete", &profile_str, "--yes"]);
    assert!(!refused.status.success());
    assert!(cookies.exists(), "refused delete must leave cookies alone");

    let aside = run(&["delete", &profile_str, "--risky", "--yes"]);
    let aside_out = format!("{}{}", String::from_utf8_lossy(&aside.stdout), String::from_utf8_lossy(&aside.stderr));
    assert!(aside.status.success(), "set-aside delete failed:\n{aside_out}");
    assert!(aside_out.contains("Set aside"), "should say it was set aside:\n{aside_out}");
    assert!(!profile.exists(), "profile should be moved into set-aside vault");

    // `pureko restore --json` lists it, and `pureko restore 1` puts it back.
    let listed = run(&["restore", "--json"]);
    assert!(listed.status.success());
    let listed_out = String::from_utf8_lossy(&listed.stdout);
    assert!(listed_out.contains("\"count\":1"), "expected 1 set-aside item:\n{listed_out}");

    let restored = run(&["restore", "1"]);
    assert!(restored.status.success(), "restore failed: {}", String::from_utf8_lossy(&restored.stderr));
    assert!(cookies.exists(), "cookies should be back after restore");

    // Set aside again and immediately purge to reclaim space.
    assert!(run(&["delete", &profile_str, "--risky", "--yes"]).status.success());
    assert!(!profile.exists());
    let purged = run(&["restore", "--purge", "--yes"]);
    assert!(purged.status.success(), "purge failed: {}", String::from_utf8_lossy(&purged.stderr));
    let empty_list = run(&["restore", "--json"]);
    assert!(String::from_utf8_lossy(&empty_list.stdout).contains("\"count\":0"));
}

#[test]
fn check_cut_and_claude_hook_work_end_to_end() {
    let home = fresh_home("e2e-stage4");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/settings.json"), "{\"model\":\"claude-sonnet-4\"}\n").unwrap();

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pureko"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &no_tools)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // `pureko check --json` succeeds and emits valid JSON.
    let chk = run(&["check", "--json"]);
    assert!(chk.status.success(), "check --json failed: {}", String::from_utf8_lossy(&chk.stderr));
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(chk_out.contains("\"ok\":") && chk_out.contains("\"low_disk_gb\":10"), "unexpected check json:\n{chk_out}");

    // `pureko check --hook` prints the hygiene reminder line.
    let hook_out = run(&["check", "--hook"]);
    assert!(hook_out.status.success());
    assert!(String::from_utf8_lossy(&hook_out.stdout).contains("never write unbounded logs"));

    // `pureko skill --hook` installs SKILL.md + SessionStart hook + ask rules, and `--remove-hook` cleans it up.
    assert!(run(&["skill", "--hook"]).status.success());
    let settings = fs::read_to_string(home.join(".claude/settings.json")).unwrap();
    assert!(settings.contains("pureko check --hook") && settings.contains("Bash(pureko cut*)"));
    assert!(settings.contains("claude-sonnet-4"), "existing settings must stay");
    assert!(run(&["skill", "--remove-hook"]).status.success());
    let settings_after = fs::read_to_string(home.join(".claude/settings.json")).unwrap();
    assert!(!settings_after.contains("pureko check --hook") && settings_after.contains("claude-sonnet-4"));

    // `pureko cut` truncates an active log with --yes and refuses a database.
    let live_log = home.join(".gemini/logs/live.log");
    fill(&live_log, 4096);
    let db = home.join(".gemini/logs/data.db");
    fill(&db, 4096);
    assert!(!run(&["cut", &db.display().to_string(), "--yes"]).status.success());
    assert!(run(&["cut", &live_log.display().to_string(), "--yes"]).status.success());
    assert_eq!(fs::metadata(&live_log).unwrap().len(), 0);
}

#[test]
fn monitor_status_and_run_work_without_touching_host_scheduler() {
    let home = fresh_home("e2e-stage5");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pureko"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &no_tools)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    let st = run(&["monitor", "status", "--json"]);
    assert!(st.status.success(), "monitor status failed: {}", String::from_utf8_lossy(&st.stderr));
    let st_out = String::from_utf8_lossy(&st.stdout);
    assert!(st_out.contains("\"enabled\":false") && st_out.contains("\"interval_mins\":30"), "unexpected status:\n{st_out}");

    // `pureko monitor run` runs one pass cleanly without errors (and persists alerts if low_disk_gb is huge).
    assert!(run(&["config", "low_disk_gb", "500"]).status.success());
    let run_out = run(&["monitor", "run"]);
    assert!(run_out.status.success(), "monitor run failed: {}", String::from_utf8_lossy(&run_out.stderr));

    // When free disk < 500 GB on the test machine, `pureko check --json` surfaces the persisted alert.
    let chk = run(&["check", "--json"]);
    assert!(chk.status.success());
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(chk_out.contains("\"low_disk_gb\":500"), "unexpected check json:\n{chk_out}");
}

#[test]
fn active_rust_target_offers_smart_trim_without_preselecting_it() {
    let home = fresh_home("e2e-stage6");
    let no_tools = home.join("empty-bin");
    fs::create_dir_all(&no_tools).unwrap();

    // Active Rust project (modified today) with incremental/ + cross-compile triple + fresh dep.
    let inc = home.join("code/active/target/debug/incremental/s/chunk.bin");
    fill(&inc, 2 * MB);
    fs::write(home.join("code/active/Cargo.toml"), "[package]\nname = \"active\"\n").unwrap();
    let cross = home.join("code/active/target/aarch64-unknown-linux-musl/release/active");
    fill(&cross, 2 * MB);
    let fresh_dep = home.join("code/active/target/debug/deps/libfresh.rlib");
    fill(&fresh_dep, 2 * MB);

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pureko"))
            .args(args)
            .env("HOME", &home)
            .env("PATH", &no_tools)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    let preview = run(&["dev", "-n", "--json"]);
    let out = String::from_utf8_lossy(&preview.stdout);
    assert!(preview.status.success(), "dev json failed:\n{out}");
    assert!(out.contains("\"action\":\"trim_cargo\""), "active rust trim missing:\n{out}");
    assert!(out.contains("\"tier\":2,\"risk\":\"costs\",\"preselected\":false"), "active trim must be tier 2 / not preselected:\n{out}");

    // `--yes` must NEVER trim an active Rust project automatically.
    assert!(run(&["dev", "--yes"]).status.success());
    assert!(inc.exists() && cross.exists() && fresh_dep.exists(), "--yes must not touch active Rust project");
}
