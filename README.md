# pureko

プレコ, the pleco: the fish that eats the junk off the glass of your tank.

`pureko` is a disk cleaner for the terminal, for macOS, Linux and Windows. It finds the build output of
projects you left alone, the caches your tools, apps and browsers pile up, old installers and
leftover app versions, and on a Mac whole apps with everything they leave behind. You look first;
nothing is deleted until you say so.

```
 pureko  プレコ  ·  46.0 GB free

 What do you want to free up?

› 1 Dev junk          old build files from projects you left alone                       2.4 GB

  2 Caches            app, system and browser leftovers, the Trash                 1.9 GB + Trash

  3 Uninstall         remove apps and what they leave behind

  4 Do it yourself    browse your folders, mark what goes · your call

 Dev junk ────────────────────────────────────────────────────────────────────────────────────────
Compiled output inside projects nobody touched for 14 days: target, node_modules, .next and friends.
Your code stays; the next build makes these again. Safe, so it is all selected.

 enter open · ↑ ↓ move · 1-4 jump · q quit
```

Website: https://pureko.diantowa.com · [Changelog](CHANGELOG.md) · [Security](SECURITY.md)

- [Supported systems](#supported-systems)
- [Install](#install)
- [Using it](#using-it)
- [What it cleans](#what-it-cleans)
- [Commands and options](#commands-and-options)
- [For scripts and AI agents](#for-scripts-and-ai-agents)
- [Safety](#safety)
- [Files pureko keeps](#files-pureko-keeps)
- [Development](#development)

## Supported systems

| | macOS | Linux | Windows |
|---|---|---|---|
| Builds | Apple silicon, Intel | x64, ARM64 (static, any distribution) | x64, ARM64 |
| Dev junk, Caches, Do it yourself | ✓ | ✓ | ✓ |
| Uninstall, `trace` | ✓ | not yet | not yet |
| `watch` | ✓ | ✓ | without which program writes |
| Deleted files go to | the Trash | the Trash (`~/.local/share/Trash`) | the Recycle Bin |

Inside WSL, pureko is a Linux program and cleans the Linux side; run the Windows build for the
Windows side.

## Install

### macOS and Linux

```sh
curl -fsSL https://pureko.diantowa.com/install | sh
```

### Windows

In PowerShell, as yourself (not as administrator):

```powershell
irm https://pureko.diantowa.com/install.ps1 | iex
```

Or with [Scoop](https://scoop.sh):

```powershell
scoop bucket add pureko https://github.com/diantowa/pureko
scoop install pureko
```

### What the installer does

Both scripts do the same thing, and tell you each thing they changed:

1. Download the latest [release](https://github.com/diantowa/pureko/releases) for your system.
2. Check its sha256. If the GitHub CLI (`gh`) is signed in, also check that GitHub Actions built
   it from this repository; if that check fails, nothing is installed.
3. Put `pureko` in `~/.pureko/bin` (`~\.pureko\bin` on Windows).
4. Add that folder to your PATH once: in your shell's startup file on macOS and Linux (two lines
   marked `# pureko`), in your user PATH on Windows (no administrator needed).
5. Run `pureko skill`, which sets up the skill for your AI agents.

```
pureko v0.3.0 was installed to ~/.pureko/bin/pureko
Checked: checksum and signed build provenance.

Added "~/.pureko/bin" to $PATH in "~/.zshrc"

Setting up the skill for your AI agents:
  ✓ Claude Code          ~/.claude/skills/pureko
  ✓ Codex                ~/.codex/skills/pureko

To get started, run:

  exec zsh
  pureko
```

Read [the script](https://pureko.diantowa.com/install) or
[the PowerShell one](https://pureko.diantowa.com/install.ps1) before you run it; both are short.
These environment variables change what they do:

| Variable | Effect |
|---|---|
| `PUREKO_VERSION=v0.3.0` | install that release instead of the latest |
| `PUREKO_INSTALL=<dir>` | install to `<dir>/bin` instead of `~/.pureko/bin` |
| `PUREKO_NO_MODIFY_PATH=1` | leave your PATH alone, only say what to add |
| `PUREKO_NO_SKILL=1` | don't set up the agent skill |

On Windows, set them first: `$env:PUREKO_NO_SKILL = 1; irm https://pureko.diantowa.com/install.ps1 | iex`.

### With Cargo

With Rust ([rustup.rs](https://rustup.rs), 1.88 or newer), on any of them:

```sh
cargo install pureko     # cargo's bin folder is already on your PATH
pureko skill             # the skill for your AI agents
```

### Check a download by hand

```sh
gh attestation verify pureko-v0.3.0-macos.tar.gz --repo diantowa/pureko
gh attestation verify pureko-v0.3.0-linux-x64.tar.gz --repo diantowa/pureko
gh attestation verify pureko-v0.3.0-windows-x64.zip --repo diantowa/pureko
```

### Update

On macOS and Linux (installer builds):

```sh
pureko update --check    # see whether a newer release is out; downloads nothing
pureko update            # download, verify sha256 (+ provenance with gh), replace binary & refresh skill
```

If pureko was installed through a package manager, `pureko update` tells you its command instead
(`cargo install pureko --locked`, `brew upgrade pureko`, `scoop update pureko`). On Windows, run
`scoop update pureko` or the PowerShell install script again. Opening the interactive TUI also checks
for a newer release tag at most once every 24 hours (cached locally; turn off with
`pureko config check_updates false`, and never runs in CLI/script/`check`/`monitor` commands).

### Remove

First `pureko skill --remove`, which takes the agent skill away. Then:

| Installed with | Remove with |
|---|---|
| the macOS or Linux script | `rm -rf ~/.pureko`, then delete the two lines marked `# pureko` from your shell's startup file |
| the Windows script | `Remove-Item -Recurse ~\.pureko`, then take `~\.pureko\bin` out of your user PATH (Settings › System › About › Advanced system settings › Environment Variables) |
| Scoop | `scoop uninstall pureko` |
| Cargo | `cargo uninstall pureko` |

## Using it

Run `pureko` and pick one, or name it: `pureko dev`, `pureko junk`, `pureko uninstall`,
`pureko diy`.

| | What you get | Risk |
|---|---|---|
| **Dev junk** | `target/`, `node_modules`, `.next`, `.svelte-kit` and friends, only in projects idle for 14 days (`--min-idle`) | none: the next build makes them again |
| **Caches** | package-manager caches, app and browser caches, temp files and crash reports, the Trash or Recycle Bin, installers in Downloads, on a Mac what deleted apps left behind | none: tools fetch or rebuild them (installers and leftovers are listed, never preselected) |
| **Uninstall** (macOS) | every app in `/Applications` and `~/Applications`, each with what it keeps in `~/Library` | you pick the apps |
| **Do it yourself** | your folders, biggest first, sizes filling in as you browse | yours: anything risky is marked ⚠ with the reason |

The first two come preselected with what is safe: `enter`, then `y`. In the last two you mark
things yourself, and at the end you choose where they go:

```
┌ Remove 1 app ────────────────────────────────────────────────────────┐
│      2.1 GB  Paperboat  + 3 leftovers in Library                     │
│                                                                      │
│Total: 2.1 GB                                                         │
│                                                                      │
│  t   Move to the Trash    you can still put it back                  │
│  x   Delete for good      frees the space now, no undo               │
│  esc  keep looking                                                   │
└──────────────────────────────────────────────────────────────────────┘
```

| Key | Does |
|---|---|
| `enter` | open, or go ahead with what is selected |
| `space` | select or mark the line you are on |
| `↑` `↓` | move |
| `→` `←` | open a category or folder, go back up |
| `1`-`4` | jump to an entry of the start menu |
| `o` | show it in Finder, your file manager or Explorer (Do it yourself) |
| `d` | review what you marked (Do it yourself) |
| `?` | every key and symbol |
| `q`, `esc` | back, or quit without deleting |

Lines marked "waiting" can't go yet (a browser is still open, a tool is broken). The panel at the
bottom says why and what to do, and pureko repeats it when it is done.

Sizes marked `≤` are upper bounds: part of that space is shared with other files (APFS clones,
hard links). The real result is the `Free space A → B` line printed at the end.

### When the disk fills up by itself

A program gone wrong can write gigabytes of logs in a day. pureko looks out for that in two ways.

**Every scan** remembers how big each app cache, log and temp folder was, and tells you when one
grew by a gigabyte or more, at a gigabyte a day or faster, since the last scan (download caches
are left out: `brew upgrade` adds gigabytes in a minute, and that is you, not a runaway):

```
Grew fast since the last run:
  +1.5 GB in 6 h  ~/Library/Caches/wonder-client-updater (now 1.6 GB)
Not you? Something keeps writing there: `pureko watch` shows what, while it happens.
```

**`pureko watch`** looks every 10 seconds (`--every`) at free space and at the places programs
write to: app caches and logs, AI agents' logs, the temp folder. It keeps going until Ctrl-C, or
for `--for` seconds. Each look prints free space and what grew most. On a Mac and on Linux it also
shows which program has the file open for writing:

```
Watching 214 places every 10 s, until Ctrl-C. Free: 46.0 GB.
    0:10  free 45.9 GB  −52.0 MB
            +50.0 MB  ~/Library/Logs/Antigravity · Antigravity writes main.log
    0:20  free 45.9 GB  −51.0 MB
            +50.0 MB  ~/Library/Logs/Antigravity · Antigravity writes main.log, +100.0 MB since watching began
```

When a log grows by 100 MB while you watch, pureko offers to cut it to nothing. The program keeps
its file open and goes on writing. Space held by files that were deleted while a program still has
them open is reported too: it comes back only when that program quits.

## What it cleans

Pick some categories with `--only`, for example `pureko junk --only cache,trash`.

| Category | macOS | Linux | Windows | How it comes back |
|---|---|---|---|---|
| `dev` | `target/` next to a `Cargo.toml` (full clean when idle, or opt-in smart trim of `incremental/`, cross-compile triples and stale builds for active Rust projects); `node_modules`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo` next to a `package.json`, in projects idle for `--min-idle` days | the same | the same | next build or install |
| `cache` | bun, npm, pnpm, Yarn, uv, pip, Cargo, Go, Homebrew, proto and rustup downloads; the packages `npx` ran; Docker's build cache | bun, npm, pnpm, Yarn, uv, pip, Cargo, Go, Homebrew, NuGet, mise, proto, rustup, Gradle, Deno, Composer, node-gyp, Electron, electron-builder, Cypress, Playwright, Puppeteer; `npx`; Docker's build cache | bun, npm, pnpm, Yarn, uv, pip, Cargo, Go, NuGet, Scoop, mise, proto, rustup, Gradle, Deno, Composer, node-gyp, Electron, electron-builder, Cypress, Playwright, Puppeteer, C++ IntelliSense; `npx`; Docker's build cache | downloaded again when needed |
| `app` | `~/Library/Caches/*` (not Apple's), `~/.cache/*`, `~/Library/Logs`, Electron cache folders; editor extensions a newer version replaced and old remote server builds (VS Code, Cursor, Windsurf, ...); AI agents' logs (`~/.gemini`, `~/.codex`) | `~/.cache/*`, Electron cache folders in `~/.config` (VS Code, Cursor, Discord, Slack, ...); old extensions and server builds; agents' logs | Electron cache folders in `AppData` (VS Code, Cursor, Discord, Slack, ...); old extensions and server builds; agents' logs | the app rebuilds them |
| `system` | temp files untouched for a day, Xcode DerivedData and simulator caches, system crash reports | the caches of Flatpak and Snap apps, `~/.xsession-errors` | temp files untouched for a day, crash dumps, Windows error reports, DirectX, NVIDIA and AMD shader caches, the WinINet and certificate caches, the Remote Desktop cache, old Squirrel app versions (Discord, Slack, ...) and old Scoop app versions | rebuilt, or not needed |
| `browser` | old `code_sign_clone` copies Chromium browsers leave after updates | caches of Chrome, Chromium, Brave, Edge, Vivaldi, Opera, Firefox and Zen, also as Snap or Flatpak; only while that browser is closed | caches of Chrome, Edge, Brave, Vivaldi, Helium and other Chromium browsers, and of Firefox; only while that browser is closed | rebuilt as you browse |
| `trash` | `~/.Trash` (through Finder if the terminal has no Full Disk Access) | `~/.local/share/Trash` | the Recycle Bin of every drive | gone |
| `installers` | `.dmg`, `.pkg`, `.iso`, `.xip` in `~/Downloads` | `.deb`, `.rpm`, `.run`, `.iso`, `.flatpakref` in `~/Downloads` | `.exe`, `.msi`, `.msix`, `.appx`, `.iso` in `~\Downloads` | download again |
| `leftovers` | what apps you deleted keep in `~/Library` (settings, caches, data, containers) and, for a few editors, their extensions in your home folder | not yet | not yet | gone: reinstalling starts fresh |

Tools that own a cache clean it themselves (`pnpm store prune`, `uv cache clean`, `go clean`,
`docker builder prune`), so their locks are respected. Docker's images, containers and volumes are
left alone: they can hold work. An `npx` package, an old extension or a server build that a program
still runs from waits until it stops, and so does the cache folder of an app that is open
(`~/Library/Caches/net.imput.helium` while Helium runs).

What comes back by itself is preselected; nothing else is, and `--yes` never takes it:

- Installers are your files: what you pick goes to the Trash (Recycle Bin on Windows), not straight
  out.
- Leftovers cost you the settings of an app you might install again, and the list says so. One that
  holds a sign-in (cookies, saved logins, local storage) says you will have to sign in again.
- A cache folder with a browser profile inside (an agent's Chrome, an Electron app) is never taken
  whole: only its cache subfolders go, and the cookies and logins next to them stay.
- The extensions folder of an editor you deleted shows up once, under leftovers, not again as old
  extensions.

Logs a program wrote to in the last 10 minutes are cut to nothing rather than deleted: the program
keeps its file open, the space comes back now, and it goes on logging. Older logs are deleted.

A leftover is found by the app's bundle id (`com.todesktop.230313mzl4w4u92` for Cursor) in
`~/Library/Preferences`, `Saved Application State`, `Containers`, `HTTPStorages` or `WebKit`, and
only when no app with that id, or with an id under it, is on the Mac: not in either Applications
folder, not anywhere Spotlight looks, not running. If Spotlight is off, nothing is listed. Folders
shared by every app of a vendor (`Application Support/Google`) are never listed, only folders
named after the app itself. Keep the leftovers of an app you will install again: what you saved
in it is there.

Not cleaned on purpose:

- macOS: language packs inside apps (stripping them breaks the code signature) and anything in
  `/System`.
- Linux: `/tmp`, which other users share and which your system empties itself; the package
  manager's caches (apt, dnf, pacman), the journal, old kernels and old Snap revisions, which all
  need root and have their own commands (`apt clean`, `journalctl --vacuum-size`, ...).
- Windows: anything under `C:\Windows` (WinSxS, the update cache, Prefetch), which needs an
  administrator and which Windows cleans itself through Disk Cleanup; the thumbnail and icon
  caches and WebCache, which Windows keeps open.
- Anywhere: AI models that take hours to download again (`huggingface`, `torch` in a cache
  folder), rclone's uploads still on their way, Docker's images, containers and volumes, and
  anything you made, unless you mark it yourself.

## Commands and options

| Command | Does |
|---|---|
| `pureko` | the start menu |
| `pureko dev` | Dev junk |
| `pureko junk` | Caches: everything but Dev junk |
| `pureko uninstall` | Uninstall (macOS) |
| `pureko diy [DIR]` | Do it yourself, starting in `DIR` (default: your home folder) |
| `pureko watch [--every SECS] [--for SECS]` | free space, what grows and which program writes it, while it happens |
| `pureko trace <app> [--json]` | everything an app keeps on this Mac, read only (macOS) |
| `pureko trash <target>... [--yes]` | move to the Trash or Recycle Bin, undoable |
| `pureko delete <target>... [--yes] [--risky]` | delete for good |
| `pureko skill [--hook \| --remove-hook \| --remove]` | set up, or take away, the skill and optional Claude Code SessionStart hook |
| `pureko check [--json \| --hook]` | fast, low-memory disk health check (silent when normal) |
| `pureko cut <file> [--yes]` | cut an actively-written log file to 0 bytes in place |
| `pureko monitor [on \| off \| status \| run]` | opt-in 30m scheduled disk checks (0 KB RAM when idle; macOS and Linux) |
| `pureko update [--check] [--version vX.Y.Z]` | check for or install a newer release (macOS and Linux) |
| `pureko config [get <key> \| <key> <value>]` | view or change settings in `~/.config/pureko/config.toml` |
| `pureko setup` | run the short guided setup (explanation level, AI agents, safety window) |
| `pureko restore [TARGET \| --all \| --purge]` | list, restore or purge sign-in data pureko set aside (macOS and Linux) |

| Option | Does |
|---|---|
| `-n`, `--dry-run` | list what would go, delete nothing |
| `--json` | one JSON object per preview (`pureko`, `dev`, `junk`, `trace`), with per-item explanations and risk tiers |
| `-y`, `--yes` | no questions: clean what is selected by default |
| `-o`, `--only <CAT,...>` | only these [categories](#what-it-cleans) |
| `-r`, `--root <DIR>` | look for projects only here (repeatable; default: your home folder) |
| `-m`, `--min-idle <DAYS>` | a project counts as idle after this many days (default from config: 7) |
| `--keep-builds <DAYS>` | keep unused Rust build files newer than this many days when trimming active projects (default: 7) |
| `-j`, `--jobs <N>` | clean N items at a time (default: CPU cores) |

```sh
pureko junk -n              # what Caches would free, deleting nothing
pureko junk -n --json       # the same as JSON: what each item is, why it is there, its risk tier
pureko junk -y -j 4         # clean caches and leftovers, 4 at a time, no questions
pureko dev --root ~/src     # look for projects only in ~/src
pureko dev --min-idle 30    # only projects idle for 30 days
```

`pureko --help` lists the examples for your system.

## For scripts and AI agents

Scan previews support `--json`, so scripts and AI agents get structured per-item facts (`what`,
`why`, `comes_back`, `tier`, `risk`, `loses`, `blocked`, plus any fast-growing folders in `grown`)
instead of guessing what a folder name means:

```sh
pureko dev -n --json              # idle project build files, read only
pureko junk -n --json             # caches, logs, leftovers, installers, read only
pureko trace paperboat            # everything Paperboat keeps on this Mac, read only
pureko trace paperboat --json     # the same, for a program to read
pureko trash <target>...          # move to the Trash or Recycle Bin, undoable
pureko delete <target>...         # delete for good
```

`trace` (macOS) takes an app name, a bundle id (`app.paperboat`) or an `.app` path, and still
works once the app is gone: that is how leftovers are found. It lists the app, its folders in
`~/Library` (also inside a vendor's folder, like `Application Support/Google/Chrome`), its login
items, crash reports and privacy permissions (as `tcc:<bundle id>`), plus what needs your password
(installer receipts, `/Library`) as "left to you".

```
paperboat  (app.paperboat)  ·  5 found  ·  2.1 GB pureko can remove

      1.6 GB  app              /Applications/Paperboat.app
    488.2 MB  app data         ~/Library/Application Support/Paperboat  ⚠ what you made or saved in the app (chats, projects, accounts) lives here
     38.0 MB  cache            ~/Library/Caches/app.paperboat
     12.0 KB  settings         ~/Library/Preferences/app.paperboat.plist
           –  permissions      tcc:app.paperboat

Left to you:
           –  install receipt  receipt:app.paperboat.pkg
              needs your password: sudo pkgutil --forget app.paperboat.pkg

Remove with `pureko trash <target>...` (undoable) or `pureko delete <target>...` (no undo).
```

`trash` and `delete` take paths on every system, and `trace` targets on a Mac. They print the plan
and ask. Without a terminal they only preview, unless you add `--yes`. They are all or nothing: if
one target is refused, nothing happens and every refusal is printed, so an app is never half
removed. `delete` refuses ⚠ items (what you made or saved in an app) unless you add `--risky`.

`pureko watch --for 60` works without a screen too: it watches for a minute, prints what grew and
which program writes it, and ends with a summary. Without a terminal it never cuts anything; it
says which log to cut from a terminal, or which program to quit.

### The agent skill

The skill ([`skills/pureko/SKILL.md`](skills/pureko/SKILL.md), also built into the binary) teaches
AI coding agents to preview with `--json` first, translate findings into plain language grouped by
risk tier, prefer the Trash and ask before anything risky. `pureko skill` puts it where Claude Code
(`~/.claude/skills`), Codex (`~/.codex/skills`) and agents reading `~/.agents/skills` look for it,
for the ones you have; the installers run it for you. A skill folder you linked there yourself is
left as it is.

For Claude Code, `pureko skill --hook` (opt-in) also adds a fast `SessionStart` hook
(`pureko check --hook`) and `permissions.ask` guardrails for destructive `pureko` commands
(`delete`, `trash`, `cut`, `--yes`), preserving every existing setting in `~/.claude/settings.json`.
`pureko skill --remove-hook` takes only the hook back out.

## Safety

A tool that deletes files is only worth having if it can't be turned against you: by a typo, by a
script, or by an agent that read the wrong web page. So:

- **One gate.** Every delete, from every screen and command, passes the same check right before it
  happens. The path must be absolute, without `..`, inside your home folder (or the per-user temp
  folder, or on a Mac `/Library/Logs` for crash reports), with no symlink or junction anywhere on
  the way, so a swapped link can't redirect it. On a Mac and on Windows, paths compare without
  regard to case, so `~\.SSH` is still `~\.ssh`; on Linux they don't, because there they are two
  different folders.
- **Never**: your home folder, or the folders your system expects in it (`~/Library`,
  `~/Documents`, `~/.config`, `~/.local/share`, `~\AppData`, `~\Downloads`, ...) themselves; your
  keys and passwords (`~/.ssh`, `~/.gnupg`, `~/Library/Keychains`; on Linux also
  `~/.password-store`, `~/.pki` and the GNOME and KDE keyrings; on Windows also Credentials,
  Protect, Vault and SystemCertificates in `AppData`); anything in `/System` or `C:\Windows`. The
  scanners also stay out of `Documents`, `Desktop`, `.config` (apart from the cache folders of
  Electron apps), OneDrive, `~/Library/Mail` and `~\AppData\Local\Packages`.
- **Not as root or administrator.** pureko refuses to run under `sudo` or in an elevated terminal,
  and checks that your home folder is a real folder (on a Mac and on Linux, one you own; on
  Windows, not a system profile), so a doctored environment can't widen what it may touch. On a Mac the one
  thing that needs root, system crash reports, asks for your password on the terminal and is
  skipped without one.
- **Open apps are left alone**, and so are their files: an open browser's cache waits until you
  close it.
- **Permissions go only with their app** (macOS). `tcc:` targets are refused while the app is
  installed, unless the app goes in the same command, so pureko can't quietly take Full Disk
  Access away from your backup or security tool. macOS's own apps keep theirs.
- **A record of everything removed**: when, what, how big, and whether from a terminal or not (see
  [Files pureko keeps](#files-pureko-keeps)). pureko refuses to delete it.
- **File names can't fake the output.** Control characters in names are shown as `?`, so a crafted
  name can't recolour the screen or forge a line, and targets containing them are refused.
- **No telemetry, no daemon (unless you turn monitor on).** `pureko monitor on` uses your OS
  scheduler (`launchd` / `systemd --user` timer) so 0 KB of RAM stays resident when idle. Non-TUI
  commands (`--yes`, `--json`, `check`, `monitor`) make zero network calls; the interactive TUI
  checks the latest release tag at most once per 24h (opt out with `check_updates = false`).

Found a way around any of this? See [SECURITY.md](SECURITY.md).

## Files pureko keeps

| | macOS | Linux | Windows |
|---|---|---|---|
| The program (installer) | `~/.pureko/bin/pureko` | the same | `~\.pureko\bin\pureko.exe` |
| Settings | `~/.config/pureko/config.toml` | the same (`$XDG_CONFIG_HOME`) | `%APPDATA%\pureko\config.toml` |
| Set-aside sign-in vault | `~/Library/Application Support/pureko/aside/` | `~/.local/share/pureko/aside/` | not yet |
| Record of what it removed | `~/Library/Application Support/pureko/history.log` | `~/.local/share/pureko/history.log` | `~\AppData\Local\pureko\history.log` |
| Sizes from the last scans | `sizes.tsv` next to `history.log` | the same | the same |
| Agent skill | `~/.claude/skills/pureko`, `~/.codex/skills/pureko`, `~/.agents/skills/pureko` | the same | the same, under `~\` |

When the record grows large it moves to `history.1.log` next to it and a new one starts.
`sizes.tsv` holds one line per app cache, log and temp folder (when it was measured, its size, its path), so
the next scan can tell what grew fast. Folders not seen for 30 days drop out. Like everything
pureko knows, it never leaves your machine.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

CI runs these on macOS, Linux and Windows, plus `cargo deny` for advisories and licenses. Releases
are built by GitHub Actions from a `v*` tag: macOS, Linux x64 and ARM64 (static, linked with
musl), Windows x64 and Windows ARM64, each with a sha256 and signed build provenance. Publishing a release also updates the Scoop manifest in
[`bucket/pureko.json`](bucket/pureko.json).

## License

MIT
