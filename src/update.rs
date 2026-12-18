//! `pureko update`: checks GitHub Releases for a newer version and, on macOS and Linux,
//! downloads, verifies (sha256 + `gh attestation` when signed in), atomically replaces the
//! installed binary and refreshes any installed agent skill.
//!
//! Network access happens only when the user explicitly runs `pureko update`. No Rust HTTP/TLS
//! dependencies are pulled in: the system's `curl`, `tar` and `shasum`/`sha256sum` do the work,
//! called directly by path with argument lists, never through a shell.

#[cfg(unix)]
use crate::json;
#[cfg(unix)]
use crate::model::tilde;
#[cfg(any(unix, test))]
use anyhow::Context;
#[cfg(unix)]
use anyhow::ensure;
use anyhow::{Result, bail};
use std::fs;
use std::path::Path;

#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
const REPO: &str = "diantowa/pureko";
#[cfg(unix)]
const CURRENT: &str = env!("CARGO_PKG_VERSION");
#[cfg(unix)]
const CACHE_FILE: &str = "update-check.tsv";
#[cfg(unix)]
const CHECK_INTERVAL_SECS: u64 = 86_400;

/// Non-blocking 24-hour cached update check for the interactive TUI header.
///
/// If a check already ran in the last 24 hours, returns immediately from disk with zero network
/// activity. Otherwise spawns a lightweight background thread (`curl --max-time 3`) that updates
/// the cache and exposes the newer tag if one exists.
pub struct UpdateHint {
    #[cfg(unix)]
    latest: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl UpdateHint {
    /// Starts (or reads cached) update check when `enabled` is true; otherwise inert.
    pub fn start(home: &Path, enabled: bool) -> Self {
        #[cfg(windows)]
        {
            let _ = (home, enabled);
            Self {}
        }
        #[cfg(unix)]
        {
            let latest = std::sync::Arc::new(std::sync::Mutex::new(None));
            if !enabled {
                return Self { latest };
            }
            let current = parse_version(CURRENT);
            let cache_path = crate::platform::data_dir(home).join(CACHE_FILE);
            let now = now_secs();
            if let Some((checked_at, tag)) = read_cache(&cache_path)
                && now.saturating_sub(checked_at) < CHECK_INTERVAL_SECS
            {
                if is_newer(&tag, current)
                    && let Ok(mut slot) = latest.lock()
                {
                    *slot = Some(tag);
                }
                return Self { latest };
            }
            let slot = std::sync::Arc::clone(&latest);
            std::thread::spawn(move || {
                if let Ok(tag) = latest_tag_timeout(3) {
                    write_cache(&cache_path, now, &tag);
                    if is_newer(&tag, current)
                        && let Ok(mut guard) = slot.lock()
                    {
                        *guard = Some(tag);
                    }
                }
            });
            Self { latest }
        }
    }

    /// Returns `Some("v0.4.0")` if a newer release is known.
    pub fn available(&self) -> Option<String> {
        #[cfg(windows)]
        {
            None
        }
        #[cfg(unix)]
        {
            self.latest.lock().ok().and_then(|g| g.clone())
        }
    }
}

#[cfg(unix)]
fn is_newer(tag: &str, current: Option<(u64, u64, u64)>) -> bool {
    matches!((parse_version(tag), current), (Some(t), Some(c)) if t > c)
}

#[cfg(unix)]
fn read_cache(path: &Path) -> Option<(u64, String)> {
    let text = fs::read_to_string(path).ok()?;
    let (at, tag) = text.trim().split_once('\t')?;
    let at: u64 = at.parse().ok()?;
    let tag = normalize_tag(tag).ok()?;
    Some((at, tag))
}

#[cfg(unix)]
fn write_cache(path: &Path, at: u64, tag: &str) {
    let Some(dir) = path.parent() else { return };
    let aside = dir.join(format!("{CACHE_FILE}.new"));
    if fs::create_dir_all(dir).is_ok() && fs::write(&aside, format!("{at}\t{tag}\n")).is_ok() {
        let _ = fs::rename(&aside, path);
    }
}

#[cfg(unix)]
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How `pureko` was installed, when a package manager or dev build owns the binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Managed {
    name: &'static str,
    hint: &'static str,
}

/// Runs `pureko update`.
pub fn run(home: &Path, check: bool, requested: Option<&str>, as_json: bool) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = (home, check, requested, as_json);
        let exe = std::env::current_exe().ok();
        let managed = exe.as_deref().and_then(detect_manager);
        if let Some(m) = managed {
            bail!("pureko is managed by {}: {}", m.name, m.hint);
        }
        bail!("`pureko update` is not on Windows yet: run `irm https://pureko.diantowa.com/install.ps1 | iex` in PowerShell");
    }

    #[cfg(unix)]
    run_unix(home, check, requested, as_json)
}

#[cfg(unix)]
fn run_unix(home: &Path, check: bool, requested: Option<&str>, as_json: bool) -> Result<()> {
    let exe = std::env::current_exe().context("can't locate the running pureko binary")?;
    let managed = detect_manager(&exe);
    let current = parse_version(CURRENT).context("invalid built-in version")?;

    let target_tag = match requested {
        Some(v) => normalize_tag(v)?,
        None => latest_tag()?,
    };
    let target = parse_version(&target_tag).with_context(|| format!("not a release version: {target_tag}"))?;
    let update_available = target > current;

    if check {
        if as_json {
            println!(
                "{{\"current\":{},\"latest\":{},\"update_available\":{},\"managed_by\":{},\"install_path\":{}}}",
                json::string(CURRENT),
                json::string(target_tag.trim_start_matches('v')),
                update_available,
                json::opt_string(managed.map(|m| m.name)),
                json::string(&exe.display().to_string()),
            );
            return Ok(());
        }
        if update_available {
            println!("Update available: v{CURRENT} → {target_tag}");
            match managed {
                Some(m) => println!("Managed by {}: {}", m.name, m.hint),
                None => println!("Run `pureko update` to install it."),
            }
        } else if target == current {
            println!("pureko v{CURRENT} is already up to date.");
        } else {
            println!("pureko v{CURRENT} is ahead of the latest release ({target_tag}).");
        }
        return Ok(());
    }

    ensure!(!as_json, "`--json` with `pureko update` is only for `--check`");

    if let Some(m) = managed {
        bail!("pureko at {} is managed by {}: {}", tilde(&exe, home), m.name, m.hint);
    }

    if requested.is_none() {
        if target == current {
            println!("pureko v{CURRENT} is already up to date.");
            return Ok(());
        }
        if target < current {
            println!("pureko v{CURRENT} is ahead of the latest release ({target_tag}). Pass --version {target_tag} to switch anyway.");
            return Ok(());
        }
    }

    let install_path = resolve_install_path(&exe, home)?;
    let asset = asset_name(&target_tag)?;
    let url = format!("https://github.com/{REPO}/releases/download/{target_tag}/{asset}");
    let sum_url = format!("{url}.sha256");

    let tmp = TempDir::create()?;
    let archive_path = tmp.path.join(&asset);
    let sum_path = tmp.path.join(format!("{asset}.sha256"));

    println!("Downloading pureko {target_tag}…");
    fetch_to(&url, &archive_path).with_context(|| format!("can't download {url}"))?;
    fetch_to(&sum_url, &sum_path).with_context(|| format!("can't download {sum_url}"))?;

    let sum_text = fs::read_to_string(&sum_path).context("can't read downloaded checksum file")?;
    let expected = parse_checksum(&sum_text, &asset).context("invalid checksum file")?;
    let actual = sha256_file(&archive_path)?;
    ensure!(actual.eq_ignore_ascii_case(&expected), "checksum doesn't match: not installing");

    let mut checked = "checksum";
    if verify_attestation(&archive_path)? {
        checked = "checksum and signed build provenance";
    }

    let extracted = extract_binary(&archive_path, &tmp.path)?;
    verify_binary(&extracted)?;
    replace_binary(&extracted, &install_path)?;

    println!("Updated pureko: v{CURRENT} → {target_tag} ({})", tilde(&install_path, home));
    println!("Checked: {checked}.");

    if has_installed_skill(home) {
        println!("\nUpdating the skill for your AI agents:");
        let status = Command::new(&install_path).arg("skill").stdin(Stdio::null()).status();
        if !status.is_ok_and(|s| s.success()) {
            println!("  (skipped: run `pureko skill` later to try again)");
        }
    }
    Ok(())
}

/// Checks whether a package manager or cargo build directory owns `exe`.
fn detect_manager(exe: &Path) -> Option<Managed> {
    let candidates = [Some(exe.to_path_buf()), fs::canonicalize(exe).ok()];
    for path in candidates.into_iter().flatten() {
        let s = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if s.contains("/.cargo/bin/") {
            return Some(Managed { name: "Cargo", hint: "run `cargo install pureko --locked`" });
        }
        if s.contains("/homebrew/") || s.contains("/linuxbrew/") || s.contains("/cellar/") {
            return Some(Managed { name: "Homebrew", hint: "run `brew upgrade pureko`" });
        }
        if s.starts_with("/nix/store/") {
            return Some(Managed { name: "Nix", hint: "update it through your Nix configuration" });
        }
        if s.contains("/scoop/apps/") || s.contains("/scoop/shims/") {
            return Some(Managed { name: "Scoop", hint: "run `scoop update pureko`" });
        }
        if s.contains("/target/debug/") || s.contains("/target/release/") || is_target_triple_build(&s) {
            return Some(Managed { name: "a source build", hint: "rebuild with `cargo build --release`, or update your installed copy" });
        }
    }
    None
}

fn is_target_triple_build(lower_slash_path: &str) -> bool {
    let parts: Vec<&str> = lower_slash_path.split('/').collect();
    parts.windows(3).any(|w| w[0] == "target" && (w[2] == "debug" || w[2] == "release"))
}

/// Parses `"0.3.0"` or `"v0.3.0"` into `(major, minor, patch)`.
#[cfg(any(unix, test))]
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let rest = text.trim().strip_prefix('v').unwrap_or(text.trim());
    let mut parts = rest.split('.');
    let major = parse_digits(parts.next()?)?;
    let minor = parse_digits(parts.next()?)?;
    let patch = parse_digits(parts.next()?)?;
    parts.next().is_none().then_some((major, minor, patch))
}

#[cfg(any(unix, test))]
fn parse_digits(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

/// Validates and normalises a user-supplied version (`0.4.0` or `v0.4.0` → `v0.4.0`).
#[cfg(any(unix, test))]
fn normalize_tag(raw: &str) -> Result<String> {
    let (major, minor, patch) = parse_version(raw).with_context(|| format!("not a release version: {raw} (expected vX.Y.Z)"))?;
    Ok(format!("v{major}.{minor}.{patch}"))
}

/// Extracts the expected 64-char SHA-256 hex digest for `asset` from a `.sha256` file.
#[cfg(any(unix, test))]
fn parse_checksum(text: &str, asset: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && file == asset {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

#[cfg(unix)]
fn asset_name(tag: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        Ok(format!("pureko-{tag}-macos.tar.gz"))
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok(format!("pureko-{tag}-linux-x64.tar.gz"))
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Ok(format!("pureko-{tag}-linux-arm64.tar.gz"))
    }
    #[cfg(not(any(target_os = "macos", all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))))]
    {
        bail!("no prebuilt release for {}-{} yet", std::env::consts::OS, std::env::consts::ARCH);
    }
}

/// Resolves the real binary path and ensures pureko only ever replaces a binary inside the user's
/// home folder (never `/usr/bin/pureko` or another user's file).
#[cfg(unix)]
fn resolve_install_path(exe: &Path, home: &Path) -> Result<PathBuf> {
    let real = fs::canonicalize(exe).with_context(|| format!("can't resolve {}", exe.display()))?;
    let real_home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    ensure!(
        real.starts_with(&real_home),
        "refusing to overwrite {} outside your home folder; reinstall into ~/.pureko/bin or use your package manager",
        real.display()
    );
    Ok(real)
}

#[cfg(unix)]
fn system_tool(name: &str) -> Result<PathBuf> {
    for dir in ["/usr/bin", "/bin", "/run/current-system/sw/bin"] {
        let path = Path::new(dir).join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    crate::platform::find_program(name).with_context(|| format!("`{name}` is required for `pureko update`"))
}

#[cfg(unix)]
fn latest_tag() -> Result<String> {
    latest_tag_timeout(15)
}

#[cfg(unix)]
fn latest_tag_timeout(secs: u64) -> Result<String> {
    let curl = system_tool("curl")?;
    let max_time = secs.to_string();
    let out = Command::new(curl)
        .args([
            "--proto",
            "=https",
            "--tlsv1.2",
            "--max-time",
            &max_time,
            "-fsSLI",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            &format!("https://github.com/{REPO}/releases/latest"),
        ])
        .stdin(Stdio::null())
        .output()
        .context("can't run curl")?;
    ensure!(out.status.success(), "can't reach GitHub releases (check your internet connection)");
    let effective = String::from_utf8_lossy(&out.stdout);
    let tag = effective.trim().rsplit('/').next().unwrap_or_default();
    normalize_tag(tag).with_context(|| format!("unexpected latest release URL: {}", effective.trim()))
}

#[cfg(unix)]
fn fetch_to(url: &str, dest: &Path) -> Result<()> {
    let curl = system_tool("curl")?;
    let out = Command::new(curl)
        .args(["--proto", "=https", "--tlsv1.2", "-fsSL", url, "-o"])
        .arg(dest)
        .stdin(Stdio::null())
        .output()
        .context("can't run curl")?;
    ensure!(out.status.success(), "download failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

#[cfg(unix)]
fn sha256_file(path: &Path) -> Result<String> {
    let out = if let Ok(bin) = system_tool("sha256sum") {
        Command::new(bin).arg(path).stdin(Stdio::null()).output().context("can't run sha256sum")?
    } else {
        let bin = system_tool("shasum")?;
        Command::new(bin).args(["-a", "256"]).arg(path).stdin(Stdio::null()).output().context("can't run shasum")?
    };
    ensure!(out.status.success(), "checksum tool failed");
    let text = String::from_utf8_lossy(&out.stdout);
    let hash = text.split_whitespace().next().unwrap_or_default();
    ensure!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "unexpected checksum output");
    Ok(hash.to_ascii_lowercase())
}

/// If the GitHub CLI (`gh`) is installed and signed in, verifies the signed build provenance
/// attestation produced by GitHub Actions; refuses to install if verification fails.
#[cfg(unix)]
fn verify_attestation(archive: &Path) -> Result<bool> {
    let Some(gh) = crate::platform::find_program("gh") else { return Ok(false) };
    let signed_in = Command::new(&gh)
        .args(["auth", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !signed_in {
        return Ok(false);
    }
    let status = Command::new(&gh)
        .args(["attestation", "verify"])
        .arg(archive)
        .args(["--repo", REPO])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("can't run gh attestation verify")?;
    ensure!(status.success(), "this download wasn't built by {REPO}'s release workflow: not installing");
    Ok(true)
}

#[cfg(unix)]
fn extract_binary(archive: &Path, dir: &Path) -> Result<PathBuf> {
    let tar = system_tool("tar")?;
    let out = Command::new(tar)
        .args(["-xzf"])
        .arg(archive)
        .args(["-C"])
        .arg(dir)
        .arg("./pureko")
        .stdin(Stdio::null())
        .output()
        .context("can't run tar")?;
    ensure!(out.status.success(), "the archive has no pureko binary in it");
    let bin = dir.join("pureko");
    let meta = fs::symlink_metadata(&bin).context("extracted binary is missing")?;
    ensure!(meta.is_file() && !meta.file_type().is_symlink(), "extracted pureko is not a regular file");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))?;
    Ok(bin)
}

#[cfg(unix)]
fn verify_binary(bin: &Path) -> Result<()> {
    let out = Command::new(bin).arg("--version").stdin(Stdio::null()).output().context("downloaded binary cannot run on this computer")?;
    ensure!(out.status.success(), "downloaded binary failed `--version`");
    let version = String::from_utf8_lossy(&out.stdout);
    ensure!(version.starts_with("pureko "), "downloaded binary is not pureko");
    Ok(())
}

/// Writes the verified binary next to `target` on the same filesystem, then swaps it in with one
/// atomic `rename`.
#[cfg(unix)]
fn replace_binary(src: &Path, target: &Path) -> Result<()> {
    let parent = target.parent().context("binary has no parent folder")?;
    let staged = parent.join(format!(".pureko.update.{}", std::process::id()));
    let _ = fs::remove_file(&staged);
    let data = fs::read(src).context("can't read extracted binary")?;
    let write_result = (|| -> Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&staged)?;
        out.write_all(&data)?;
        out.sync_all()?;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        fs::rename(&staged, target)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    write_result.with_context(|| format!("can't replace {}", target.display()))
}

#[cfg(unix)]
fn has_installed_skill(home: &Path) -> bool {
    [".claude", ".codex", ".agents"].iter().any(|folder| home.join(folder).join("skills/pureko/SKILL.md").is_file())
}

/// Private temporary directory (`0o700`), always removed on drop.
#[cfg(unix)]
struct TempDir {
    path: PathBuf,
}

#[cfg(unix)]
impl TempDir {
    fn create() -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("pureko-update-{}-{stamp}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path).context("can't create temporary folder")?;
        Ok(Self { path })
    }
}

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_semver_versions() {
        assert_eq!(parse_version("0.3.0"), Some((0, 3, 0)));
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert!(parse_version("v0.10.0") > parse_version("v0.3.0"));
        assert_eq!(parse_version("v0.3"), None);
        assert_eq!(parse_version("v0.3.0-beta"), None);
        assert_eq!(parse_version("../v0.3.0"), None);
        assert_eq!(normalize_tag("0.4.1").ok().as_deref(), Some("v0.4.1"));
        assert!(normalize_tag("v0.4.1;rm -rf /").is_err());
    }

    #[test]
    fn parses_sha256_file_strictly() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let asset = "pureko-v0.4.0-macos.tar.gz";
        assert_eq!(parse_checksum(&format!("{hash}  {asset}\n"), asset).as_deref(), Some(hash));
        assert_eq!(parse_checksum(&format!("{hash} *{asset}\n"), asset).as_deref(), Some(hash));
        assert_eq!(parse_checksum(&format!("{hash}  other.tar.gz\n"), asset), None);
        assert_eq!(parse_checksum(&format!("short  {asset}\n"), asset), None);
    }

    #[test]
    fn detects_package_managers_and_dev_builds() {
        assert_eq!(detect_manager(Path::new("/Users/me/.cargo/bin/pureko")).map(|m| m.name), Some("Cargo"));
        assert_eq!(detect_manager(Path::new("/opt/homebrew/bin/pureko")).map(|m| m.name), Some("Homebrew"));
        assert_eq!(detect_manager(Path::new("/nix/store/abc-pureko/bin/pureko")).map(|m| m.name), Some("Nix"));
        assert_eq!(detect_manager(Path::new(r"C:\Users\me\scoop\apps\pureko\current\pureko.exe")).map(|m| m.name), Some("Scoop"));
        assert_eq!(detect_manager(Path::new("/Users/me/Spaces/pureko/target/release/pureko")).map(|m| m.name), Some("a source build"));
        assert_eq!(
            detect_manager(Path::new("/Users/me/Spaces/pureko/target/aarch64-apple-darwin/release/pureko")).map(|m| m.name),
            Some("a source build")
        );
        assert_eq!(detect_manager(Path::new("/Users/me/.pureko/bin/pureko")), None);
    }

    #[test]
    #[cfg(unix)]
    fn replaces_binary_atomically_with_exec_mode() {
        let home = crate::testing::TempHome::new("update-replace");
        let installed = home.file(".pureko/bin/pureko", 4);
        let fresh = home.file("staging/pureko", 0);
        fs::write(&fresh, b"new-binary").unwrap();
        replace_binary(&fresh, &installed).unwrap();
        assert_eq!(fs::read(&installed).unwrap(), b"new-binary");
        assert_eq!(fs::metadata(&installed).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    #[cfg(unix)]
    fn update_hint_reads_fresh_cache_without_network() {
        let home = crate::testing::TempHome::new("update-cache");
        let cache = crate::platform::data_dir(home.path()).join(CACHE_FILE);
        write_cache(&cache, now_secs(), "v99.0.0");
        let hint = UpdateHint::start(home.path(), true);
        assert_eq!(hint.available().as_deref(), Some("v99.0.0"));

        let disabled = UpdateHint::start(home.path(), false);
        assert_eq!(disabled.available(), None);
    }
}
