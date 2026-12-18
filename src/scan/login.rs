//! What keeps you signed in: cookies, saved passwords and the storage a web app keeps its session
//! in. A cache folder that holds any of it is a browser profile in disguise (an agent's browser
//! keeps one in `~/.cache/chrome-devtools-mcp`), so only the caches inside it go, and the
//! sign-in stays where it is.

use super::is_real_dir;
use std::fs;
use std::path::{Path, PathBuf};

/// The names Chromium and Electron give what signs you in, file or folder.
const SIGN_IN: [&str; 6] = ["Cookies", "Login Data", "Local Storage", "IndexedDB", "Device Bound Sessions", "Web Data"];

/// What WebKit apps keep their cookies in: `<bundle id>.binarycookies`.
const COOKIE_FILE: &str = ".binarycookies";

/// Folders in a Chromium profile that hold nothing but what the browser makes again.
const PROFILE_CACHES: [&str; 12] = [
    "Cache",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GPUPersistentCache",
    "CacheStorage",
    "ScriptCache",
    "component_crx_cache",
];

/// How deep a profile sits in the folder looked at: `<tool>/chrome-profile/Default/Network/Cookies`.
const DEPTH: usize = 5;

/// What a folder holds, as far as signing in goes.
#[derive(Debug, Default)]
pub struct Profile {
    /// Something in it keeps you signed in.
    pub signed_in: bool,
    /// The cache folders in it, outermost only.
    pub caches: Vec<PathBuf>,
}

/// Looks through `dir`, a few folders deep, for what signs you in and for the caches next to it.
/// Never goes into a cache (nothing to find there) or into an app bundle (a browser that a test
/// tool downloaded holds thousands of folders and no profile).
pub fn look(dir: &Path) -> Profile {
    let mut profile = Profile::default();
    walk(dir, DEPTH, &mut profile);
    profile
}

/// Whether anything in `dir` keeps someone signed in.
pub fn signed_in(dir: &Path) -> bool {
    look(dir).signed_in
}

/// Whether `path` itself is a sign-in file/folder (e.g. `Cookies`, `IndexedDB`, `*.binarycookies`)
/// or a directory holding one.
pub fn is_or_has_sign_in(path: &Path) -> bool {
    if path.file_name().is_some_and(|n| is_sign_in(&n.to_string_lossy())) {
        return true;
    }
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) && signed_in(path)
}

fn walk(dir: &Path, depth: usize, profile: &mut Profile) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_sign_in(&name) {
            profile.signed_in = true;
            continue;
        }
        let path = entry.path();
        // `file_type` doesn't follow links: a link to a folder is not walked into.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if PROFILE_CACHES.contains(&name.as_ref()) && is_real_dir(&path) {
            profile.caches.push(path);
        } else if depth > 1 && !name.ends_with(".app") && !name.ends_with(".framework") {
            walk(&path, depth - 1, profile);
        }
    }
}

fn is_sign_in(name: &str) -> bool {
    // `Login Data For Account`, `Web Data-journal`: the same store.
    SIGN_IN.iter().any(|s| name.starts_with(s)) || name.ends_with(COOKIE_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempHome;

    #[test]
    fn a_profile_keeps_its_sign_in_and_loses_its_caches() {
        let home = TempHome::new("login-profile");
        let tool = home.dir(".cache/chrome-devtools-mcp");
        home.file(".cache/chrome-devtools-mcp/chrome-profile/Default/Cookies", 10);
        home.file(".cache/chrome-devtools-mcp/chrome-profile/Default/Cache/Cache_Data/data_0", 10);
        home.file(".cache/chrome-devtools-mcp/chrome-profile/Default/Code Cache/js/index", 10);
        home.file(".cache/chrome-devtools-mcp/chrome-profile/GrShaderCache/data_0", 10);
        home.file(".cache/chrome-devtools-mcp/chrome-profile/Default/Preferences", 10);
        let profile = look(&tool);
        assert!(profile.signed_in);
        let mut caches: Vec<String> =
            profile.caches.iter().map(|p| p.strip_prefix(&tool).unwrap().to_string_lossy().replace('\\', "/")).collect();
        caches.sort();
        assert_eq!(caches, ["chrome-profile/Default/Cache", "chrome-profile/Default/Code Cache", "chrome-profile/GrShaderCache"]);
    }

    #[test]
    fn sign_in_is_found_however_it_is_kept() {
        let home = TempHome::new("login-kinds");
        home.file("network/a/Default/Network/Cookies", 1);
        home.file("webkit/com.example.app.binarycookies", 1);
        home.file("account/Default/Login Data For Account", 1);
        home.dir("storage/Default/IndexedDB/https_example.com_0.indexeddb.leveldb");
        home.file("plain/Cache/data_0", 1);
        home.file("plain/blob", 1);
        for signed in ["network", "webkit", "account", "storage"] {
            assert!(signed_in(&home.path().join(signed)), "{signed}");
        }
        assert!(!signed_in(&home.path().join("plain")));
    }

    #[test]
    fn bundles_and_deep_folders_are_not_searched() {
        let home = TempHome::new("login-depth");
        home.file("tool/Chromium.app/Contents/Default/Cookies", 1);
        home.file("tool/a/b/c/d/e/Cookies", 1);
        assert!(!signed_in(&home.path().join("tool")));
    }
}
