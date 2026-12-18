//! Stale temp files, crash dumps, Windows error reports, graphics shader caches, Windows' own
//! download caches and old app versions (Squirrel, Scoop), all in your own folders. Also the
//! Recycle Bin.
//!
//! Left alone: thumbnail and icon caches and WebCache, which Explorer and Windows keep open.
//!
//! Deliberately not here: anything under `C:\Windows` (WinSxS, the update cache, Prefetch). They
//! need an administrator, and Windows cleans them itself through Disk Cleanup.

use crate::model::{Action, Category, Item};
use crate::scan::{Ctx, age, children, is_real_dir};
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

/// A temp entry untouched this long is no longer in use by whoever made it.
const TEMP_MIN_AGE: Duration = Duration::from_secs(86_400);

/// Relative to home; emptied, the folder itself stays.
const LEFTOVERS: &[(&str, &str)] = &[
    ("Crash dumps", r"AppData\Local\CrashDumps"),
    ("Windows error reports", r"AppData\Local\Microsoft\Windows\WER\ReportArchive"),
    ("Windows error reports (queued)", r"AppData\Local\Microsoft\Windows\WER\ReportQueue"),
    ("DirectX shader cache", r"AppData\Local\D3DSCache"),
    ("NVIDIA shader cache", r"AppData\Local\NVIDIA\DXCache"),
    ("NVIDIA OpenGL cache", r"AppData\Local\NVIDIA\GLCache"),
    ("AMD shader cache", r"AppData\Local\AMD\DxCache"),
    ("AMD DirectX 12 cache", r"AppData\Local\AMD\DxcCache"),
    ("Internet cache (WinINet)", r"AppData\Local\Microsoft\Windows\INetCache"),
    ("Certificate download cache", r"AppData\LocalLow\Microsoft\CryptnetUrlCache"),
    ("Remote Desktop bitmap cache", r"AppData\Local\Microsoft\Terminal Server Client\Cache"),
    ("Squirrel installer leftovers", r"AppData\Local\SquirrelTemp"),
];

/// An old app version untouched this long is not the one running.
const OLD_VERSION_MIN_AGE: Duration = Duration::from_secs(7 * 86_400);

pub fn scan(ctx: &Ctx) -> Vec<Item> {
    let mut items = Vec::new();

    if let Some(temp) = &ctx.user_dir {
        for (name, path) in children(temp) {
            let Some(age) = age(&path).filter(|a| *a >= TEMP_MIN_AGE) else { continue };
            let days = age.as_secs() / 86_400;
            let item = Item::new(Category::System, format!("temp · {name}"), path, Action::Remove)
                .with_detail(format!("{days}d old"))
                .with_explain(
                    format!("Stale temporary file or folder ({name})"),
                    format!("Left in your temp folder and untouched for {days} days."),
                    "Recreated automatically if a program ever needs it again.",
                );
            items.push(item);
        }
    }

    for (label, rel) in LEFTOVERS {
        let path = ctx.home.join(rel);
        if is_real_dir(&path) {
            items.push(Item::new(Category::System, *label, path, Action::Empty).with_detail(format!(r"~\{rel}")).with_explain(
                *label,
                "System or driver temporary files, crash reports or compiled shader caches.",
                "Recreated automatically by Windows or your drivers when needed.",
            ));
        }
    }
    squirrel_old_versions(ctx, &mut items);
    scoop_old_versions(ctx, &mut items);
    items
}

/// Apps installed with Squirrel (Discord, Slack, GitHub Desktop, ...) keep each update in its own
/// `app-<version>` folder next to `Update.exe`, and often leave the old ones behind. The newest
/// stays.
fn squirrel_old_versions(ctx: &Ctx, items: &mut Vec<Item>) {
    for (app, dir) in children(&ctx.home.join(r"AppData\Local")) {
        if !dir.join("Update.exe").is_file() {
            continue;
        }
        let mut versions: Vec<_> = children(&dir)
            .into_iter()
            .filter(|(name, path)| name.starts_with("app-") && is_real_dir(path))
            .filter_map(|(name, path)| Some((age(&path)?, name, path)))
            .collect();
        // Newest first; it stays.
        versions.sort();
        for (age, name, path) in versions.into_iter().skip(1) {
            if age >= OLD_VERSION_MIN_AGE {
                let item = Item::new(Category::System, format!("old version · {app} {name}"), path, Action::Remove)
                    .with_detail(format!(r"~\AppData\Local\{app}"))
                    .with_explain(
                        format!("Old Squirrel version of {app} ({name})"),
                        format!("Left behind after {app} updated itself; the newest version stays."),
                        "Not needed; your current app version is untouched.",
                    );
                items.push(item);
            }
        }
    }
}

/// Scoop keeps every version it installed; `current` links to the one in use. The others are what
/// `scoop cleanup` removes.
fn scoop_old_versions(ctx: &Ctx, items: &mut Vec<Item>) {
    for (app, dir) in children(&ctx.home.join(r"scoop\apps")) {
        let Ok(current) = fs::read_link(dir.join("current")) else { continue };
        let Some(in_use) = current.file_name() else { continue };
        // `children` leaves out links, so `current` itself is not listed.
        for (version, path) in children(&dir) {
            if OsStr::new(&version) != in_use && is_real_dir(&path) {
                let item = Item::new(Category::System, format!("old version · {app} {version}"), path, Action::Remove)
                    .with_detail(format!(r"~\scoop\apps\{app}"))
                    .with_explain(
                        format!("Old Scoop version of {app} ({version})"),
                        format!("Left behind after Scoop updated {app}; the active `current` version stays."),
                        "Not needed; your active version is untouched.",
                    );
                items.push(item);
            }
        }
    }
}

/// The Recycle Bin of every drive, emptied by Windows itself. Only the system drive's is sized:
/// the others can't be read without walking every drive.
pub fn recycle_bin(_ctx: &Ctx) -> Vec<Item> {
    if !trash::os_limited::list().is_ok_and(|items| !items.is_empty()) {
        return Vec::new();
    }
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let path = PathBuf::from(format!(r"{drive}\$Recycle.Bin"));
    let empty = Action::Run {
        program: "powershell",
        args: &["-NoProfile", "-NonInteractive", "-Command", "Clear-RecycleBin -Force -ErrorAction Stop"],
    };
    vec![Item::new(Category::Trash, "Recycle Bin", path, empty).with_detail("every drive").with_explain(
        "Files in the Recycle Bin",
        "Items you already deleted and sent to the Recycle Bin across your drives.",
        "Gone for good once emptied (cannot be undone).",
    )]
}
