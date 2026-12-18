use crate::platform::{CacheSpec, Text};

const KEYS: &str = "holds your keys and passwords";

pub const NEVER: [(&str, &str); 7] = [
    (".ssh", KEYS),
    (".gnupg", KEYS),
    (".password-store", KEYS),
    (".pki", "holds the certificates your browsers trust"),
    (".local/share/keyrings", KEYS),
    (".local/share/kwalletd", KEYS),
    (".local/share/pureko", "is pureko's history of what it removed"),
];

// Scanners skip these except for `ELECTRON_CACHES` subfolders under `~/.config`.
pub const PROTECTED: [&str; 7] = [".config", ".dot", ".dotfiles", "Documents", "Desktop", ".mozilla", ".thunderbird"];

pub(super) const KEEP: [&str; 14] = [
    ".cache",
    ".config",
    ".local",
    ".var",
    "snap",
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Public",
    "Templates",
    "Videos",
    "bin",
];

pub const CACHE_SPECS: &[CacheSpec] = &[
    CacheSpec::new("bun install cache", ".bun/install/cache"),
    CacheSpec::new("npm cache", ".npm/_cacache"),
    CacheSpec::with_tool("pnpm store (unreferenced)", ".local/share/pnpm/store", "pnpm", &["store", "prune"], &["--version"]),
    CacheSpec::new("Yarn cache", ".cache/yarn"),
    CacheSpec::with_tool("uv cache", ".cache/uv", "uv", &["cache", "clean"], &["--version"]),
    CacheSpec::new("pip cache", ".cache/pip"),
    CacheSpec::new("Cargo registry cache", ".cargo/registry/cache"),
    CacheSpec::new("Cargo registry sources", ".cargo/registry/src"),
    CacheSpec::new("Cargo git checkouts", ".cargo/git/checkouts"),
    CacheSpec::with_tool("Go module cache", "go/pkg/mod", "go", &["clean", "-modcache"], &["version"]),
    CacheSpec::with_tool("Go build cache", ".cache/go-build", "go", &["clean", "-cache"], &["version"]),
    CacheSpec::new("Homebrew downloads", ".cache/Homebrew"),
    CacheSpec::new("NuGet download cache", ".local/share/NuGet/http-cache"),
    CacheSpec::new("NuGet packages", ".nuget/packages"),
    CacheSpec::new("mise downloads", ".local/share/mise/downloads"),
    CacheSpec::new("Gradle cache", ".gradle/caches"),
    CacheSpec::new("Deno cache", ".cache/deno"),
    CacheSpec::new("Composer cache", ".cache/composer"),
    CacheSpec::new("node-gyp headers", ".cache/node-gyp"),
    CacheSpec::new("Electron downloads", ".cache/electron"),
    CacheSpec::new("electron-builder downloads", ".cache/electron-builder"),
    CacheSpec::new("Cypress binaries", ".cache/Cypress"),
    CacheSpec::new("Playwright browsers", ".cache/ms-playwright"),
    CacheSpec::new("Puppeteer browsers", ".cache/puppeteer"),
    CacheSpec::new("proto downloads", ".proto/cache"),
    CacheSpec::new("rustup downloads", ".rustup/downloads"),
    CacheSpec::new("rustup unfinished installs", ".rustup/tmp"),
];

pub const NPX: &str = ".npm/_npx";

pub const OWNED_APP_CACHES: &[&str] = &[
    // Handled by CACHE_SPECS.
    "yarn",
    "uv",
    "pip",
    "go-build",
    "Homebrew",
    "deno",
    "composer",
    "node-gyp",
    "electron",
    "electron-builder",
    "Cypress",
    "ms-playwright",
    "puppeteer",
    // Handled by browser scanner (waits until each browser is closed).
    "google-chrome",
    "google-chrome-beta",
    "google-chrome-unstable",
    "chromium",
    "BraveSoftware",
    "microsoft-edge",
    "microsoft-edge-beta",
    "microsoft-edge-dev",
    "vivaldi",
    "opera",
    "mozilla",
    "zen",
    // Non-disposable despite sitting in ~/.cache: multi-GB models, in-flight rclone uploads,
    // and Codex runtimes with installed plugins.
    "huggingface",
    "torch",
    "rclone",
    "codex-runtimes",
];

pub const APP_CACHES: &[&str] = &[".cache"];
pub const APP_LOGS: &[&str] = &[];
pub const APP_DATA: &[&str] = &[".config"];
pub const SYSTEM_PREFIXES: &[&str] = &[];
pub const SYSTEM_ENTRIES: &[&str] = &[];

// `go` is the module cache whose sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["snap", "go", "Pictures", "Music", "Videos", "Public"];

pub const INSTALLER_EXTS: &[&str] = &["deb", "rpm", "run", "iso", "flatpakref"];

pub const HAS_APPS: bool = false;

pub const TEXT: Text = Text {
    os: "Linux",
    trash: "Trash",
    files: "your file manager",
    app: "Temporary data apps keep to start faster: the caches in ~/.cache, plus the cache folders \
          of editors like VS Code or Cursor in ~/.config. Apps rebuild them. Quit an app before \
          cleaning it for the best result.",
    system: "Caches of Flatpak and Snap apps, kept apart from your other caches; apps rebuild them. \
             Linux empties /tmp by itself, and what belongs to root (apt, dnf, the journal) is left \
             to your package manager.",
    browser_title: "Browser caches",
    browser_hint: "pages browsers saved",
    browser: "Chrome, Firefox and other browsers keep copies of the pages and code they loaded in \
              ~/.cache; they can add up to many GB. Bookmarks, passwords and history stay. They can \
              only be cleaned while that browser is closed.",
    trash_about: "Files you already moved to the Trash (~/.local/share/Trash). Emptying it deletes them \
                  for good.",
    installers: ".deb, .rpm, .run and .iso files in Downloads. Once an app is installed its installer is \
                 no longer needed, but these are your files: pureko never selects them for you, and what you pick goes to the Trash.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko diy ~/Videos    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows and which program writes it, for a minute
  pureko trash ~/Downloads/old-project --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers",
};
