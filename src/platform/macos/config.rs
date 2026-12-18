use crate::platform::{CacheSpec, Text};

const KEYS: &str = "holds your keys and passwords";

pub const NEVER: [(&str, &str); 4] = [
    (".ssh", KEYS),
    (".gnupg", KEYS),
    ("Library/Keychains", KEYS),
    ("Library/Application Support/pureko", "is pureko's history of what it removed"),
];

pub const PROTECTED: [&str; 6] = [".config", ".dot", ".dotfiles", "Documents", "Desktop", "Library/Mail"];

pub(super) const KEEP: [&str; 10] =
    ["Library", "Applications", "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures", "Public", ".Trash"];

pub const CACHE_SPECS: &[CacheSpec] = &[
    CacheSpec::new("bun install cache", ".bun/install/cache"),
    CacheSpec::new("npm cache", ".npm/_cacache"),
    CacheSpec::with_tool("pnpm store (unreferenced)", "Library/pnpm/store", "pnpm", &["store", "prune"], &["--version"]),
    CacheSpec::new("Yarn cache", "Library/Caches/Yarn"),
    CacheSpec::with_tool("uv cache", ".cache/uv", "uv", &["cache", "clean"], &["--version"]),
    CacheSpec::new("pip cache", "Library/Caches/pip"),
    CacheSpec::new("Cargo registry cache", ".cargo/registry/cache"),
    CacheSpec::new("Cargo registry sources", ".cargo/registry/src"),
    CacheSpec::new("Cargo git checkouts", ".cargo/git/checkouts"),
    CacheSpec::with_tool("Go module cache", "go/pkg/mod", "go", &["clean", "-modcache"], &["version"]),
    CacheSpec::with_tool("Go build cache", "Library/Caches/go-build", "go", &["clean", "-cache"], &["version"]),
    CacheSpec::new("Homebrew downloads", "Library/Caches/Homebrew"),
    CacheSpec::new("proto downloads", ".proto/cache"),
    CacheSpec::new("rustup downloads", ".rustup/downloads"),
    CacheSpec::new("rustup unfinished installs", ".rustup/tmp"),
];

pub const NPX: &str = ".npm/_npx";

pub const OWNED_APP_CACHES: &[&str] = &[
    // Handled by CACHE_SPECS.
    "Yarn",
    "pip",
    "go-build",
    "Homebrew",
    "uv",
    // Non-disposable despite sitting in a cache dir: multi-GB models, in-flight rclone uploads,
    // and Codex runtimes with installed plugins.
    "huggingface",
    "torch",
    "rclone",
    "codex-runtimes",
];

// Include ~/.cache for CLI tools that follow XDG conventions on macOS.
pub const APP_CACHES: &[&str] = &["Library/Caches", ".cache"];
pub const APP_LOGS: &[&str] = &["Library/Logs"];
pub const APP_DATA: &[&str] = &["Library/Application Support"];
pub const SYSTEM_PREFIXES: &[&str] = &["com.apple."];
// Apple-owned / TCC-protected folder names without a `com.apple.` prefix in Library or $TMPDIR;
// probing these from a launchd job triggers macOS privacy prompts (Apple Music, Photos, etc.).
pub const SYSTEM_ENTRIES: &[&str] = &[
    "TemporaryItems",
    "Music",
    "MobileSync",
    "CloudDocs",
    "AddressBook",
    "CallHistoryDB",
    "CallHistoryTransactions",
    "FaceTime",
    "Knowledge",
    "Mail",
    "Messages",
    "Photos",
    "PhotosSearch.aapbz",
    "TV",
    "Podcasts",
    "FamilyCircle",
    "itunescloudd",
    "mediaanalysisd-access",
    "duetexpertd",
    "AMPLibraryAgent",
    "AppleMediaServices",
    "iTunes",
    "iTunesCloud",
];

// `go` is the module cache whose sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["Library", "Pictures", "Music", "Movies", "Applications", "Public", "go"];

pub const INSTALLER_EXTS: &[&str] = &["dmg", "pkg", "iso", "xip"];

pub const HAS_APPS: bool = true;

pub const TEXT: Text = Text {
    os: "macOS",
    trash: "Trash",
    files: "Finder",
    app: "Temporary data apps keep to start faster: caches and logs in your Library, plus the cache \
          folders of editors like VS Code or Cursor. Apps rebuild them. Quit an app before cleaning it \
          for the best result.",
    system: "Temporary files older than a day, Xcode build data, and crash reports macOS keeps about apps \
             that crashed. Crash reports belong to the system, so macOS asks for your password once.",
    browser_title: "Browser update leftovers",
    browser_hint: "old browser copies",
    browser: "Chrome-style browsers (Chrome, Brave, Edge, Helium, ...) copy themselves after every update \
              and often forget to delete the old copies; they can add up to many GB. They can only be \
              removed while that browser is closed.",
    trash_about: "Files you already moved to the Trash. Emptying it deletes them for good. Without Full Disk \
                  Access pureko can't see the size: System Settings → Privacy & Security → Full Disk Access → \
                  add your terminal app.",
    installers: ".dmg, .pkg and .iso files in Downloads. Once an app is installed its installer is no longer \
                 needed, but these are your files: pureko never selects them for you, and what you pick goes to the Trash.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko uninstall       remove apps with their leftovers
  pureko diy ~/Movies    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows and which program writes it, for a minute
  pureko trace zoom      everything Zoom keeps on this Mac
  pureko trash ~/Library/Caches/us.zoom.xos --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers, leftovers",
};
