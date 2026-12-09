# pureko

プレコ, the pleco: the fish that eats the junk off the glass of your tank.

`pureko` frees disk space on a Mac. It finds the build output of projects you left alone, the
caches your tools and apps pile up, old browser copies and installers, and apps together with
everything they leave behind. You look first; nothing is deleted until you say so.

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

Website: https://pureko.diantowa.com

## Install

```sh
curl -fsSL https://pureko.diantowa.com/install | sh
```

It downloads the latest [release](https://github.com/diantowa/pureko/releases), checks its
sha256 (and, if the GitHub CLI is signed in, that GitHub built it from this source), puts
`pureko` in `~/.pureko/bin`, adds that to your PATH in your shell's startup file and sets up the
skill for your AI agents. It tells you each thing it changed:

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

[Read the script](https://pureko.diantowa.com/install) before you run it; it is short.
`PUREKO_NO_MODIFY_PATH=1` leaves your startup file alone, `PUREKO_NO_SKILL=1` skips the skill,
`PUREKO_VERSION=v0.3.0` picks a release. Run it again to update.

With Rust ([rustup.rs](https://rustup.rs), 1.88 or newer) instead:

```sh
cargo install pureko     # cargo's bin folder is already on your PATH
pureko skill             # the skill for your AI agents
```

To check a downloaded release by hand:
`gh attestation verify pureko-v0.3.0-macos.tar.gz --repo diantowa/pureko`.

To remove it: `pureko skill --remove`, then `rm -rf ~/.pureko` and delete the two lines marked
`# pureko` from your shell's startup file (or `cargo uninstall pureko`).

macOS only.

## Four ways in

Run `pureko` and pick one, or name it: `pureko dev`, `pureko junk`, `pureko uninstall`, `pureko diy`.

| | What you get | Risk |
|---|---|---|
| **Dev junk** | `target/`, `node_modules`, `.next`, `.svelte-kit` and friends, only in projects idle for 14 days (`--min-idle`) | none: the next build makes them again |
| **Caches** | package-manager caches, app caches, temp files and crash reports, old Chromium code-signing clones, the Trash, installers in Downloads | none: tools fetch or rebuild them (installers are listed, never preselected) |
| **Uninstall** | every app in `/Applications` and `~/Applications`, each with what it keeps in `~/Library` | you pick the apps |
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
| `→` `←` | open a category or folder, go back up |
| `o` | show it in Finder (Do it yourself) |
| `d` | review what you marked (Do it yourself) |
| `?` | every key and symbol |
| `q`, `esc` | back, or quit without deleting |

Lines marked "waiting" can't go yet (a browser is still open, a tool is broken). The panel at the
bottom says why and what to do, and pureko repeats it when it is done.

## For scripts and agents

Three commands work without a screen:

```sh
pureko trace paperboat            # everything Paperboat keeps on this Mac, read only
pureko trace paperboat --json     # the same, for a program to read
pureko trash <target>...          # move to the Trash, undoable
pureko delete <target>...         # delete for good
```

`trace` takes an app name, a bundle id (`app.paperboat`) or an `.app` path, and still works once
the app is gone: that is how leftovers are found. It lists the app, its folders in `~/Library`
(also inside a vendor's folder, like `Application Support/Google/Chrome`), its login items,
crash reports and privacy permissions (as `tcc:<bundle id>`), plus what needs your password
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

`trash` and `delete` print the plan and ask. Without a terminal they only preview, unless you add
`--yes`. They are all or nothing: if one target is refused, nothing happens and every refusal is
printed, so an app is never half removed. `delete` refuses ⚠ items (what you made or saved in an
app) unless you add `--risky`.

The skill (`skills/pureko/SKILL.md`, also built into the binary) teaches AI coding agents to
preview first, show you the list, prefer the Trash and ask before anything risky.
`pureko skill` puts it where Claude Code, Codex and agents reading `~/.agents/skills` look for
it, for the ones you have; the installer runs it for you. A skill folder you linked there
yourself is left as it is.

## Safety

A tool that deletes files is only worth having if it can't be turned against you: by a typo, by a
script, or by an agent that read the wrong web page. So:

- **One gate.** Every delete, from every screen and command, passes the same check right before it
  happens. The path must be absolute, without `..`, inside your home folder (or the per-user temp
  folder, or `/Library/Logs` for crash reports), with no symlink anywhere on the way, so a swapped
  link can't redirect it.
- **Never**: your home folder, or the folders macOS expects in it (`~/Library`, `~/Documents`, ...)
  themselves; `~/.ssh`, `~/.gnupg`, `~/Library/Keychains`; anything in `/System`. The scanners also
  stay out of `~/Documents`, `~/Desktop`, `~/.config` and `~/Library/Mail`.
- **Not as root.** pureko refuses to run under `sudo` and checks that `HOME` is a folder you own,
  so a doctored environment can't widen what it may touch. The one thing that needs root, system
  crash reports, asks for your password on the terminal and is skipped without one.
- **Open apps are left alone**, and so are their files in `~/Library`.
- **Permissions go only with their app.** `tcc:` targets are refused while the app is installed,
  unless the app goes in the same command, so pureko can't quietly take Full Disk Access away from
  your backup or security tool. macOS's own apps keep theirs.
- **A record of everything removed**, in `~/Library/Application Support/pureko/history.log`: when,
  what, how big, and whether from a terminal or not. pureko refuses to delete that folder.
- **File names can't fake the output.** Control characters in names are shown as `?`, so a crafted
  name can't recolour the screen or forge a line, and targets containing them are refused.
- **No network, no telemetry, no daemon, no self-update.** It runs when you run it, and only then.
- Tools that own a cache clean it themselves (`pnpm store prune`, `uv cache clean`, `go clean`), so
  their locks are respected.

Not cleaned on purpose: language packs inside apps (stripping them breaks the code signature),
anything in `/System`, and anything you made, unless you mark it yourself.

Found a way around any of this? See [SECURITY.md](SECURITY.md).

## What the categories hold

Pick some with `--only`, for example `pureko junk --only cache,trash`.

| Category | What | How it comes back |
|---|---|---|
| `dev` | `target/` next to a `Cargo.toml`; `node_modules`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo` next to a `package.json`, in projects idle for `--min-idle` days | next build or install |
| `cache` | bun, npm, pnpm, Yarn, uv, pip, Cargo registry and git checkouts, Go, Homebrew downloads | downloaded again when needed |
| `app` | `~/Library/Caches/*` (not Apple's), `~/Library/Logs`, Electron cache folders | the app rebuilds them |
| `system` | temp files untouched for a day, Xcode DerivedData and simulator caches, system crash reports | rebuilt, or not needed |
| `browser` | old `code_sign_clone` copies Chrome, Brave, Edge, Helium and other Chromium browsers leave after updates | not needed |
| `trash` | `~/.Trash` (through Finder if the terminal has no Full Disk Access) | gone |
| `installers` | `.dmg`, `.pkg`, `.iso`, `.xip` in `~/Downloads`, never preselected | download again |

Sizes marked `≤` are upper bounds (APFS clones share disk blocks). The real result is the
`Free space A → B` line printed at the end.

## Options

```sh
pureko -n                 # dry run: list what would go, delete nothing
pureko junk -y            # no questions: clean what is selected by default
pureko -j 8               # clean 8 items at a time (default: CPU cores)
pureko dev --root ~/src   # look for projects only here (default: your home folder)
pureko dev --min-idle 30  # a project counts as idle after 30 days (default 14)
```

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

CI runs these on macOS, plus `cargo deny` for advisories and licenses. Releases are built by
GitHub Actions from a tag, with signed build provenance.

## License

MIT
