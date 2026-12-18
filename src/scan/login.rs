use super::is_real_dir;
use std::fs;
use std::path::{Path, PathBuf};

const SIGN_IN: [&str; 6] = ["Cookies", "Login Data", "Local Storage", "IndexedDB", "Device Bound Sessions", "Web Data"];
const COOKIE_FILE: &str = ".binarycookies";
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
const DEPTH: usize = 5;

#[derive(Debug, Default)]
pub struct Profile {
    pub signed_in: bool,
    pub caches: Vec<PathBuf>,
}

pub fn look(dir: &Path) -> Profile {
    let mut profile = Profile::default();
    walk(dir, DEPTH, &mut profile, true);
    profile
}

pub fn signed_in(dir: &Path) -> bool {
    let mut profile = Profile::default();
    walk(dir, DEPTH, &mut profile, false);
    profile.signed_in
}

pub fn is_or_has_sign_in(path: &Path) -> bool {
    if path.file_name().is_some_and(|n| is_sign_in(&n.to_string_lossy())) {
        return true;
    }
    is_real_dir(path) && signed_in(path)
}

fn walk(dir: &Path, depth: usize, profile: &mut Profile, collect_caches: bool) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_sign_in(&name) {
            profile.signed_in = true;
            if !collect_caches {
                return;
            }
            continue;
        }
        // file_type() does not follow symlinks.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if PROFILE_CACHES.contains(&name.as_ref()) {
            if collect_caches {
                profile.caches.push(entry.path());
            }
        } else if depth > 1 && !name.ends_with(".app") && !name.ends_with(".framework") {
            // Skip .app/.framework bundles (downloaded browser binaries hold thousands of folders and no profile).
            walk(&entry.path(), depth - 1, profile, collect_caches);
            if !collect_caches && profile.signed_in {
                return;
            }
        }
    }
}

fn is_sign_in(name: &str) -> bool {
    // Prefix match covers variants like "Login Data For Account" and "Web Data-journal".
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
