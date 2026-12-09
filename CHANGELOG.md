# Changelog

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
