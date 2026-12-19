# Changelog

## 0.3.4

- macOS: `monitor`, `watch`, `check` and the app scan no longer look inside Apple-owned or
  TCC-protected folders (`com.apple.*`, Music, Photos, iTunes, `$TMPDIR` media daemons), so the
  background monitor stops triggering Apple Music / media library privacy prompts.
- Internal cleanup: per-OS platform configs (`src/platform/{macos,linux,windows}/config.rs`) and
  fewer allocations in the scanner.

## 0.3.3

- AI-agent skill & plugin hygiene (`Category::Agents`, `--only agents`, included in `pureko junk`):
  - Prunes old cached Claude Code plugin versions under `~/.claude/plugins/cache`, trusting
    `~/.claude/plugins/installed_plugins.json` (`installPath`) rather than mtime and skipping when
    the manifest is absent or unreadable (Tier 1).
  - Empties leftover `~/.claude/skills/.trash` and `~/.claude/plugins/.trash` folders (Tier 1).
  - Detects duplicate real-directory skill copies existing in both `~/.claude/skills/<name>` and
    `~/.agents/skills/<name>`, listing both copies as Tier 3 (Trash, never preselected, never
    picking a winner) with a content diff summary and lock provenance (`npx skills add <source> -s
    <name>` or `"No record of where this came from; once removed, it's gone."`).
  - Reports stale `~/.agents/.skill-lock.json` entries and unmanaged manual skills as non-junk
    advisories (`notices` in `-n --json` and CLI notes), and guards manual skills in `pureko delete`
    with `--risky` + 3-day set-aside on Unix.
- Counts-only AI-agent skill usage preservation (`skill-usage.json` in `platform::data_dir`):
  - Extracts and idempotently merges Claude Code and Codex skill invocations (names, counts,
    session/project counts, last-used date, and agents — never prompt text, file contents, or
    message bodies).
  - Offered before cleaning agent logs interactively (and auto-merged on `--yes`), or runnable
    anytime with `pureko skill --save-usage [--json]`.

## 0.3.2

- Configurable `keymap` setting (`standard` default, `vim` opt-in) in `config.toml`, `pureko setup`
  onboarding, `:` settings palette (`:keymap standard` / `:keymap vim`), and `pureko config keymap`:
  - `standard` (default): arrow keys & mouse across all screens; lowercase `k` (or `K`) quits
    running apps in `pureko uninstall` without conflicting with Vim `k` (Up).
  - `vim` (opt-in): enables `h`/`j`/`k`/`l`/`g`/`G` navigation everywhere; `Shift+K` quits running
    apps in `pureko uninstall`.
- Pressing `space` (or clicking the checkbox) on a running app in `pureko uninstall` now directly
  opens the confirmed `Quit <App>?` prompt (`y` graceful quit, `F` force kill, any other key
  cancels) instead of only flashing a hint.
- Added the `:` settings & commands palette to `pureko uninstall` and `pureko diy` as well (with
  scrollable palette rendering on short terminals).

## 0.3.1

- TUI refresh (`r` / `:refresh`): re-scans running processes, free disk space and config thresholds
  live from the start menu, clean screen and uninstall screen (and auto-rescans when `idle_days` or
  `keep_builds_days` is changed in `:`).
- Start menu now shows opt-in and waiting totals (e.g. `1.9 GB opt-in`) instead of `✓ nothing to
  clean` when only Tier 2/3 or blocked items are present.
- Confirmed quit/force-kill in `pureko uninstall` (macOS): press `K` on a running app, confirm (`y`
  for graceful quit, `F` to force-kill processes inside that `.app` bundle only, any other key to
  cancel), and the row refreshes immediately so you can select and uninstall it without leaving
  pureko.
- 24-hour cached update hint in the interactive TUI header (`vX.Y.Z available (:update)`), plus
  `:update` and `:check_updates on|off` in the `:` palette (`check_updates = true` in config; never
  runs in scripts, `--yes`, `--json`, `check` or `monitor`).
- Full app breakdown & folder drill-down in `pureko uninstall`: press `enter` (when nothing is
  selected) or `→` on any app to inspect its bundle and every Library leftover biggest-first (no
  more truncated `and N more`), drill into large folders (like `~/Library/Application Support/Claude`)
  with live background sizing, reveal items in Finder (`o`), mark individual subfolders with `space`,
  and press `d` / `Delete` (or `enter` when items are selected) to open the Trash/Delete prompt.
- Mouse support across all TUI screens (menu, clean, uninstall, do-it-yourself): scroll wheel to
  move, click to focus or click checkbox/double-click to toggle & drill in, right-click to go back
  (with RAII mouse-capture cleanup so terminals are always restored cleanly).

## 0.3.0

- Active Rust `target/` smart trimming (`pureko dev`):
  - Projects where `cargo` or `rustc` is running right now are blocked (detected via process
    working directory on macOS/Linux, process list on Windows).
  - Active Rust projects (open in `rust-analyzer` or touched within `idle_days`, default 7) offer
    an opt-in smart trim (`trim_cargo`, Tier 2, never taken by `--yes`) that removes
    `incremental/`, cross-compile target triples (`target/<triple>`), and `release`/`doc`/`package`
    or `deps`/`build` entries untouched for `keep_builds_days` (default 7, `--keep-builds`),
    keeping recent compiled dependencies intact.
  - When a Rust `target/` exceeds 2 GB, pureko prints a one-time Cargo config tip (with its
    debugger trade-off) without ever editing `Cargo.toml` or `~/.cargo/config.toml`.
- `pureko monitor` (`on`, `off`, `status [--json]`, `run`) on macOS and Linux: opt-in early-warning
  disk checks registered with the OS scheduler (`launchd` LaunchAgent on macOS, `systemd --user`
  timer on Linux — 0 KB RAM resident when idle). Checks every 30 min (`monitor_interval_mins`) for
  low disk space (`< low_disk_gb`, default 10 GB), fast-growing folders, deleted files held open
  > 1 GB, and huge active logs; notifies once per incident (and again only if 2× worse) via OS
  notifications and persists alerts for headless terminals and Claude Code's `SessionStart` hook.
- `pureko check` (`--json`, `--hook`), `pureko skill --hook`, and `pureko cut <file> --yes`:
  - `pureko check` runs sequentially without rayon or `lsof` (under 5 MB RSS and 200 ms), stays
    silent when everything is normal, and flags low free disk space, huge actively-written logs or
    pending monitor alerts.
  - `pureko skill --hook` (opt-in) adds a Claude Code `SessionStart` hook (`pureko check --hook`)
    plus `permissions.ask` confirmation guardrails for destructive pureko commands to
    `~/.claude/settings.json` while preserving all existing settings.
  - `pureko cut <file> --yes` truncates a single actively-written log file to 0 bytes in place
    (guarded to active log files only, TOCTOU-checked, logged in `history.log`).
- Config, onboarding and `:` settings palette: settings live in `~/.config/pureko/config.toml`
  (`level` = `plain`/`technical`/`full`, `idle_days` = 7, `set_aside_days` = 3, `monitor`,
  `agent`), editable via `pureko config`, `pureko setup` (also shown once on first interactive
  launch), or pressing `:` in the TUI.
- 3-day set-aside vault & `pureko restore` (macOS and Linux): deleting sign-in data of an
  installed app or active tool with `pureko delete --risky` moves it into a private `0700` vault
  inside pureko's data directory by instant `rename` instead of deleting it outright. Past-due
  items expire automatically on the next `pureko` run (no daemon); `pureko restore` lists and
  restores them (safely swapping aside any fresh folder the app created), and
  `pureko restore --purge` frees the space immediately.
- `pureko update` (macOS and Linux): checks GitHub Releases (`--check`, `--check --json`),
  downloads the release archive over HTTPS, verifies its sha256 checksum (plus signed build
  provenance via `gh attestation verify` when signed in), atomically replaces the installed binary
  inside your home folder and refreshes any installed agent skill. Refuses to overwrite binaries
  managed by Cargo, Homebrew, Nix, Scoop or a local `target/` build, and never checks the network
  in the background.
- `--json` on scan previews (`pureko -n --json`, `pureko dev -n --json`, `pureko junk -n --json`):
  outputs one JSON object with totals, fast-growth anomalies (`grown`), and per-item explanations
  (`what`, `why`, `comes_back`, `tier`, `risk`, `loses`, `blocked`, `preselected`) so scripts and
  AI agents do not have to guess what a folder name means. The built-in agent skill now reads
  `--json` and explains findings in plain language grouped by risk tier.
- Sign-ins are safe. A cache folder that holds a browser profile (the Chrome an agent drives
  through `chrome-devtools-mcp`, an Electron app) used to go whole, cookies and saved logins
  included; now only its cache subfolders go. Leftovers that hold a sign-in say you will have to
  sign in again if you reinstall.
- Only what comes back by itself is preselected, and `--yes` takes nothing else. Installers you
  pick go to the Trash (Recycle Bin on Windows) instead of being deleted.
- The cache folder of an app that is open waits until it quits (Helium's 2 GB
  `net.imput.helium`, for one), like the browser caches already did.
- The extensions of an editor you deleted are listed once, under leftovers, not twice.
- An end-to-end test runs a real `--yes` clean in a made-up home folder on every CI run and checks
  that sign-ins, keys, documents and installers are still there.
- `pureko watch`: free space, the folders that grow and, on macOS and Linux, which program writes
  to them, every 10 seconds (`--every`) until Ctrl-C or for `--for` seconds. A log that grows by
  100 MB while you watch can be cut to nothing from the terminal. Space held by deleted files a
  program still has open is reported too.
- Every scan remembers how big each app cache, log and temp folder was (`sizes.tsv`, next to
  `history.log`, kept for 30 days) and says which grew by a gigabyte or more, at a gigabyte a day
  or faster, since the last scan. Download caches are left out: an upgrade fills them by design.
- Logs written in the last 10 minutes are cut to nothing instead of deleted, so the program
  writing them gives the space back now and goes on logging.
- New on every system: proto and rustup downloads, the packages `npx` ran (one at a time, and
  never while an agent runs one as an MCP server), Docker's build cache (`docker builder prune`;
  images, containers and volumes stay), editor extensions a newer version replaced, old builds of
  an editor's remote server, and the logs of AI agents in `~/.gemini` and `~/.codex`.
- macOS: `~/.cache`, where command-line tools that follow the Linux convention keep theirs.
  Model downloads (`huggingface`, `torch`) and rclone's pending uploads stay.
- Linux: `~/.xsession-errors`.
- Leftovers of deleted apps (macOS): `pureko junk --only leftovers` lists what apps you already
  removed still keep in `~/Library`, found by bundle id and only when that app is nowhere on the
  Mac (not in Applications, not anywhere Spotlight looks, not running). For Cursor, VS Code and
  Windsurf it also finds their old `extensions` folder. Never selected for you.
- Linux: package-manager caches, `~/.cache`, the cache folders of Electron apps in `~/.config`,
  Flatpak and Snap app caches, browser caches (Chrome, Chromium, Brave, Edge, Vivaldi, Opera,
  Firefox, Zen, also as Snap or Flatpak), the Trash and old `.deb`/`.rpm` installers. Keyrings,
  KWallet, `~/.password-store` and `~/.pki` are never touched. Uninstall and `trace` stay macOS
  only for now.
- Releases now carry static Linux builds for x64 and ARM64, and the install script picks the
  right one: `curl -fsSL https://pureko.diantowa.com/install | sh`.
- Windows: the same caches, temp files, crash reports, shader caches, browser caches (Chrome,
  Edge, Brave, Vivaldi, Firefox and more), old Squirrel and Scoop app versions, the Recycle Bin
  and old installers, all in your own folders and without an administrator. Uninstall and
  `trace` stay macOS only for now.
- A Windows installer: `irm https://pureko.diantowa.com/install.ps1 | iex` checks the download
  the same way, puts pureko in `~\.pureko\bin` and adds that to your user PATH.
- Scoop: `scoop bucket add pureko https://github.com/diantowa/pureko`, then
  `scoop install pureko`.
- Releases now carry Windows builds for x64 and ARM64.
- An installer: `curl -fsSL https://pureko.diantowa.com/install | sh` downloads the latest
  release, checks its sha256 (and its build provenance when the GitHub CLI is signed in), puts
  pureko in `~/.pureko/bin`, adds that to your PATH once and sets up the agent skill.
- `pureko skill` puts the agent skill, built into the binary, in `~/.claude/skills`,
  `~/.codex/skills` and `~/.agents/skills` for the agents you have; a skill folder you linked
  yourself is left alone. `pureko skill --remove` takes it away.

## 0.2.0

- A start menu: Dev junk, Caches, Uninstall and Do it yourself, each also a command
  (`pureko dev`, `junk`, `uninstall`, `diy`).
- Uninstall: apps with everything they keep in `~/Library`, login items stopped first; open apps
  wait.
- Do it yourself: browse your folders biggest first, mark what goes, with a ⚠ and the reason on
  anything risky; at the end choose the Trash or delete for good.
- `pureko trace <app>`: everything an app, or what is left of one, keeps on this Mac, as text or
  `--json`. `pureko trash` and `pureko delete` take its targets, all or nothing.
- Safety: refuses to run as root or with a `HOME` you don't own; permissions go only with their
  app; a history of everything removed, which pureko won't delete; control characters in file
  names are neutralised.
- An agent skill (`skills/pureko/SKILL.md`) for the agent commands.
- CI with `cargo deny`, and release binaries with signed build provenance.

## 0.1.0

- First release: one screen of categories (build artifacts, caches, app caches, system junk,
  browser clones, the Trash, installers), cleaned in parallel behind a path guard.
