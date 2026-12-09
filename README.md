# pureko

プレコ, the pleco: the fish that eats the junk off the glass of your tank.

`pureko` finds what is quietly filling a macOS dev machine and cleans it in one command:
build artifacts of idle projects, package-manager caches, app caches, stale temp files and crash
reports, the leftover code-signing clones Chromium browsers pile up, the Trash, and old installers.

```
 pureko  プレコ  ·  46.0 GB free  ·  scanned in 1.4s

› ▸ ● Dev junk  rebuilt on next build/install                 2 items               256.2 MB
  ▸ ● Package caches  re-downloaded when needed               4 items, 1 blocked    344.6 MB
  ▸ ✓ App caches & logs  close those apps first               clean
  ▸ ● System junk  temp files, Xcode, crash reports           13 items              998.5 MB
  ▸ ○ Browser signing clones  left behind by browser updates  10 items, 10 blocked       0 B
  ▸ ● Trash  already thrown away                              1 item                       ?
  ▸ ○ Installers  your downloads, not selected                5 items                 1.1 GB

 19 selected · 1.6 GB + Trash
  space toggle · →/← open/close · a all/none · enter clean · q quit
```

The screen opens at once and fills in while the scan runs. Everything safe is already selected:
press `enter`, then `y`.

## Install

```sh
cargo install pureko
```

macOS only. Rust 1.88 or newer.

## Usage

```sh
pureko                    # interactive: review, enter, y
pureko --dry-run          # list what would go, delete nothing
pureko --yes              # clean everything selected by default, no prompts
pureko --only dev,cache   # limit to some categories
pureko -j 8               # clean 8 items at a time (default: CPU cores)
pureko --root ~/src       # look for projects only here (default: your home folder)
pureko --min-idle 30      # a project counts as idle after 30 days (default 14)
```

| Key | Does |
|---|---|
| `enter`, then `y` | clean the selection (`enter` while scanning confirms when the scan ends) |
| `space` | toggle an item, or a whole category on its row |
| `→` / `←` | open or close a category to pick single items |
| `a` | select all / none |
| `j` `k` `g` `G` | move |
| `q`, `esc` | quit without deleting |

## What it cleans

| Category | What | How it comes back |
|---|---|---|
| `dev` | `target/` next to a `Cargo.toml`; `node_modules`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo` next to a `package.json`, in projects idle for `--min-idle` days | next build or install |
| `cache` | bun, npm, pnpm (`pnpm store prune`), Yarn, uv (`uv cache clean`), pip, Cargo registry and git checkouts, Go (`go clean`), Homebrew downloads | downloaded again when needed |
| `app` | `~/Library/Caches/*` (not Apple's), `~/Library/Logs`, Electron cache folders in Application Support | the app rebuilds them |
| `system` | temp entries in `$TMPDIR` untouched for a day, Xcode DerivedData, device support and simulator caches, `/Library/Logs` crash and diagnostic reports (through `sudo`) | rebuilt, or not needed |
| `browser` | old `code_sign_clone` copies Chrome, Helium, Brave, Edge, Chromium and ego lite leave in the per-user temp folder after updates | not needed |
| `trash` | `~/.Trash` (emptied through Finder if the terminal has no Full Disk Access) | gone |
| `installers` | `.dmg`, `.pkg`, `.iso`, `.xip` in `~/Downloads`; listed, but **never selected by default** | download again |

## Safety

- Nothing is deleted without `enter` + `y`, or `--yes`.
- Every path is checked right before deletion. It must be under your home folder, the per-user temp
  folder or `/Library/Logs`. It must not be one of those roots itself, must not pass through a
  symlink, and must not be in or contain `~/.ssh`, `~/.gnupg`, `~/.config`, `~/Documents`,
  `~/Desktop`, `~/Library/Keychains` or `~/Library/Mail`.
- Items that are unsafe right now are shown but can't be selected, with the reason:
  - a browser's clones while that browser runs;
  - a cache whose tool is broken;
  - root-owned items when there is no terminal to ask for the sudo password.
- Tools that own their cache clean it themselves (`pnpm`, `uv`, `go`), so their locks and
  read-only files are respected.
- Sizes marked `≤` are upper bounds (APFS clones share disk blocks). The real result is the
  `Free space A → B` line printed after a run.

Not cleaned on purpose:
- language packs inside apps, because stripping them breaks the app's code signature;
- anything in `/System`;
- anything you made: documents, photos, mail.

## Agent skill

`skills/pureko/SKILL.md` teaches AI coding agents (Claude Code and others that read `SKILL.md`) to
preview first, ask before cleaning, and report the result. Link it into your agent's skills folder:

```sh
ln -s "$PWD/skills/pureko" ~/.claude/skills/pureko
```

## License

MIT
