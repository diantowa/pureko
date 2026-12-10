# Changelog

## Unreleased

- Windows: the same caches, temp files, crash reports, shader caches, browser caches (Chrome,
  Edge, Brave, Vivaldi, Firefox and more), old Squirrel and Scoop app versions, the Recycle Bin
  and old installers, all in your own folders and without an administrator. Uninstall and
  `trace` stay macOS only for now.
- A Windows installer: `irm https://pureko.diantowa.com/install.ps1 | iex` checks the download
  the same way, puts pureko in `~\.pureko\bin` and adds that to your user PATH.
- Scoop: `scoop bucket add pureko https://github.com/diantowa/pureko`, then
  `scoop install pureko`.
- Releases now carry Windows builds for x64 and ARM64.

## 0.3.0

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
