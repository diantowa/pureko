---
name: pureko
description: "Drive the pureko CLI on macOS: find what is filling the disk on a dev machine and clean build artifacts, package caches, app caches, system junk (temp, Xcode, crash reports), Chromium code-signing clones, the Trash and old installers in one command. Use before running any `pureko` command. Not for editing pureko's source."
when_to_use: "disk penuh, storage penuh, storage cepet penuh, bersihin disk, bersih-bersih mac, hapus cache, node_modules gede, target rust gede, System Data gede, disk full, free up space, clean my Mac, what is using my disk, clear caches, code_sign_clone, pureko"
compatibility: "macOS only. Needs the pureko binary on PATH and a local shell."
---

# pureko

`pureko` (プレコ, the pleco / ikan sapu-sapu) deletes real files. Preview first, show the user what
would go, and clean only what they approved.

## Categories

| `--only` | What | Comes back how |
|---|---|---|
| `dev` | `target/`, `node_modules`, `.next`, `.svelte-kit`, `.turbo`, `.nuxt` of projects idle ≥ `--min-idle` days (default 14) under `--root` (default: the whole home folder) | next build / install |
| `cache` | bun, npm, pnpm (`store prune`), Yarn, uv, pip, Cargo registry/git, Go mod/build, Homebrew downloads | re-downloaded on demand |
| `browser` | `…/X/<bundle-id>.code_sign_clone/*` left by Chrome, Helium, Brave, Edge, Chromium, ego lite | nothing to restore; skipped while that browser runs |
| `app` | `~/Library/Caches/*` (non-Apple), `~/Library/Logs`, Electron cache folders in Application Support | the app rebuilds them |
| `system` | `$TMPDIR` entries idle ≥ 1 day, Xcode DerivedData / device support / simulator caches, `/Library/Logs` crash + diagnostic reports (sudo) | rebuilt or not needed |
| `trash` | `~/.Trash`; size shows `?` without Full Disk Access (then Finder empties it) | gone for good |
| `installers` | `.dmg` `.pkg` `.iso` `.xip` in `~/Downloads`; **never cleaned by `--yes`**, only when picked | download again |

## Rules

1. **Preview is free, deleting is not.** `pureko --dry-run` (optionally `--only …`) is read-only; run it
   without asking. Summarise the total, the biggest items, and anything under "Skipped for now".
2. **Sizes are upper bounds.** Lines marked `≤` share APFS extents (browser clones) or keep referenced
   files (pnpm). Never promise an exact number; the real result is the `Free space A → B` line after a run.
3. **Get consent for exactly what was previewed.** "My disk is full" is not consent. After the user agrees,
   run `pureko --yes --only <the categories they approved>`. `--yes` cleans every non-blocked item in
   those categories, so narrow with `--only` rather than cleaning more than was agreed.
4. **Item-by-item picking is terminal-only.** Without a TTY, `pureko` (no flags) only previews. If the user
   wants to choose individual items, hand it over: tell them to type `! pureko` in the prompt.
5. **Blocked items stay blocked.** If a browser clone is skipped because the browser is running, ask the
   user to quit that browser; never kill the process yourself. Root-owned system reports are blocked
   without a terminal (sudo can't ask for a password): to clean them, hand over with `! pureko`.
6. **The Trash and installers are the user's own files.** Name them separately when asking for consent;
   `--only trash` empties the Trash for good. Installers can only be removed in the interactive picker.
7. **Report what happened**: the `Cleaned N/M items` line, the free-space delta, and any `✗` failures verbatim.

## Commands

```sh
pureko --dry-run                      # everything, read-only
pureko --dry-run --only dev --min-idle 30
pureko --dry-run --only dev --root ~/Spaces --root ~/src
pureko --yes --only cache,browser     # after consent
pureko --yes --only dev -j 8          # clean 8 items at a time (default: CPU cores)
pureko                                # interactive picker (user's terminal only)
```

`pureko --help` is the source of truth if this file and the binary disagree.
