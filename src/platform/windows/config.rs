use crate::platform::{CacheSpec, Text};

const KEYS: &str = "holds your keys and passwords";

pub const NEVER: [(&str, &str); 9] = [
    (".ssh", KEYS),
    (".gnupg", KEYS),
    (r"AppData\Roaming\gnupg", KEYS),
    (r"AppData\Roaming\Microsoft\Credentials", KEYS),
    (r"AppData\Local\Microsoft\Credentials", KEYS),
    (r"AppData\Roaming\Microsoft\Protect", "holds the keys that unlock your saved passwords"),
    (r"AppData\Roaming\Microsoft\SystemCertificates", KEYS),
    (r"AppData\Local\Microsoft\Vault", KEYS),
    (r"AppData\Local\pureko", "is pureko's history of what it removed"),
];

pub const PROTECTED: [&str; 7] =
    [".config", ".dotfiles", "Documents", "Desktop", "OneDrive", r"AppData\Roaming\Microsoft", r"AppData\Local\Packages"];

pub(super) const KEEP: [&str; 14] = [
    "AppData",
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Videos",
    "OneDrive",
    "Favorites",
    "Links",
    "Contacts",
    "Saved Games",
    "Searches",
    "3D Objects",
];

pub(super) const SHARED_LOCAL: [&str; 4] = ["Microsoft", "Packages", "Programs", "Temp"];

pub const CACHE_SPECS: &[CacheSpec] = &[
    CacheSpec::new("bun install cache", r".bun\install\cache"),
    CacheSpec::new("npm cache", r"AppData\Local\npm-cache\_cacache"),
    CacheSpec::with_tool("pnpm store (unreferenced)", r"AppData\Local\pnpm\store", "pnpm", &["store", "prune"], &["--version"]),
    CacheSpec::new("Yarn cache", r"AppData\Local\Yarn\Cache"),
    CacheSpec::with_tool("uv cache", r"AppData\Local\uv\cache", "uv", &["cache", "clean"], &["--version"]),
    CacheSpec::new("pip cache", r"AppData\Local\pip\cache"),
    CacheSpec::new("Cargo registry cache", r".cargo\registry\cache"),
    CacheSpec::new("Cargo registry sources", r".cargo\registry\src"),
    CacheSpec::new("Cargo git checkouts", r".cargo\git\checkouts"),
    CacheSpec::with_tool("Go module cache", r"go\pkg\mod", "go", &["clean", "-modcache"], &["version"]),
    CacheSpec::with_tool("Go build cache", r"AppData\Local\go-build", "go", &["clean", "-cache"], &["version"]),
    CacheSpec::new("NuGet download cache", r"AppData\Local\NuGet\v3-cache"),
    CacheSpec::new("NuGet packages", r".nuget\packages"),
    CacheSpec::new("Scoop downloads", r"scoop\cache"),
    CacheSpec::new("mise downloads", r"AppData\Local\mise\downloads"),
    CacheSpec::new("Gradle cache", r".gradle\caches"),
    CacheSpec::new("Deno cache", r"AppData\Local\deno"),
    CacheSpec::new("Composer cache", r"AppData\Local\Composer"),
    CacheSpec::new("node-gyp headers", r"AppData\Local\node-gyp\Cache"),
    CacheSpec::new("Electron downloads", r"AppData\Local\electron\Cache"),
    CacheSpec::new("electron-builder downloads", r"AppData\Local\electron-builder\Cache"),
    CacheSpec::new("Cypress binaries", r"AppData\Local\Cypress\Cache"),
    CacheSpec::new("Playwright browsers", r"AppData\Local\ms-playwright"),
    CacheSpec::new("Puppeteer browsers", r".cache\puppeteer"),
    CacheSpec::new("C++ IntelliSense cache", r"AppData\Local\Microsoft\vscode-cpptools\ipch"),
    CacheSpec::new("proto downloads", r".proto\cache"),
    CacheSpec::new("rustup downloads", r".rustup\downloads"),
    CacheSpec::new("rustup unfinished installs", r".rustup\tmp"),
];

pub const NPX: &str = r"AppData\Local\npm-cache\_npx";

pub const OWNED_APP_CACHES: &[&str] = &[];

pub const APP_CACHES: &[&str] = &[];
pub const APP_LOGS: &[&str] = &[];
pub const APP_DATA: &[&str] = &[r"AppData\Roaming", r"AppData\Local"];
pub const SYSTEM_PREFIXES: &[&str] = &["Microsoft"];
pub const SYSTEM_ENTRIES: &[&str] = &[];

// `go` is the module cache whose sources ship their own package.json files.
pub const SKIP_IN_HOME: &[&str] = &["AppData", "Pictures", "Music", "Videos", "Saved Games", "go", "scoop"];

pub const INSTALLER_EXTS: &[&str] = &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "iso"];

pub const HAS_APPS: bool = false;

pub const TEXT: Text = Text {
    os: "Windows",
    trash: "Recycle Bin",
    files: "Explorer",
    app: "Temporary data apps keep to start faster: the cache folders of apps like VS Code, Cursor, \
          Discord or Slack in your AppData. Apps rebuild them. Quit an app before cleaning it for the \
          best result.",
    system: "Temporary files older than a day, crash dumps and error reports Windows keeps about apps \
             that crashed, and graphics shader caches. Windows and your drivers make them again when needed.",
    browser_title: "Browser caches",
    browser_hint: "pages browsers saved",
    browser: "Chrome-style browsers (Chrome, Edge, Brave, Vivaldi, ...) keep copies of the pages and code \
              they loaded; they can add up to many GB. Bookmarks, passwords and history stay. They can \
              only be cleaned while that browser is closed.",
    trash_about: "Files you already moved to the Recycle Bin, on every drive. Emptying it deletes them for \
                  good. The size shown counts the Windows drive only.",
    installers: ".exe, .msi, .msix and .iso files in Downloads. Once an app is installed its installer is no \
                 longer needed, but these are your files: pureko never selects them for you, and what you pick goes to the Recycle Bin.",
    examples: "\
Examples:
  pureko                 start here: pick what to free up
  pureko dev -n          list old build files, delete nothing
  pureko junk -y -j 4    clean caches and leftovers, 4 at a time, no questions
  pureko diy ~\\Videos    browse a folder and pick what goes yourself
  pureko watch --for 60  watch what grows, for a minute
  pureko trash ~\\Downloads\\old-project --yes
  pureko skill           set up the skill for your AI agents

Categories for -o: dev, cache, app, system, browser, trash, installers",
};
