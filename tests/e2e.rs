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

fn fresh_home() -> PathBuf {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("e2e-home");
    if home.exists() {
        fs::remove_dir_all(&home).unwrap();
    }
    fs::create_dir_all(&home).unwrap();
    home.canonicalize().unwrap()
}

#[test]
fn yes_cleans_only_what_comes_back() {
    let home = fresh_home();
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
    let installer = home.join("Downloads/setup.dmg");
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
