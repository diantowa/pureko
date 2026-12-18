# Security

pureko deletes files, so its safety rules are its most important feature. This page says what
they defend against, and how to tell me when one fails.

## Reporting

Use GitHub's private reporting: **Security → Report a vulnerability** on this repository. Please
don't open a public issue for a way around a safety rule. I answer within a week, and a confirmed
problem gets a release and a note in [CHANGELOG.md](CHANGELOG.md) crediting you, unless you'd
rather not be named.

Supported: the latest release only.

## What pureko defends against

| Threat | Defence |
|---|---|
| A bug in a scanner suggests the wrong path | Every delete passes one gate (`src/guard.rs`) right before it happens, whatever produced the path |
| A symlink, swapped in, redirects a delete | No symlink is allowed anywhere between the root and the target; `remove_dir_all` never follows links inside |
| An agent or script, misled by text it read, asks to remove your work or your keys | Targets outside your home folder, your home's own top folders, `~/.ssh`, `~/.gnupg` and `~/Library/Keychains` are refused; ⚠ items need `--risky` to be deleted; one refused target cancels the whole command |
| Being run with more power than you have | pureko refuses to run as root and checks that `HOME` is a folder you own |
| Quietly disarming another app (backup, security) by resetting its privacy permissions | `tcc:` targets are refused while their app is installed, unless the app goes in the same command; Apple's apps are refused |
| Covering tracks | Everything removed is written to `~/Library/Application Support/pureko/history.log`, which pureko refuses to delete. pureko has no secure erase: deleted files are ordinary unlinks |
| A crafted file name that forges pureko's output or the terminal's state | Control characters are shown as `?`; targets containing them are refused; JSON output escapes them |
| Command injection into helpers | Helpers are called by absolute path (`/usr/bin/trash`, `/usr/bin/tccutil`, ...) with arguments, never through a shell; the Finder fallback passes the path as an AppleScript argument, never spliced into the script |
| A compromised dependency or build | `Cargo.lock` is committed, CI runs `cargo deny` (RustSec advisories, licenses, crates.io only), GitHub Actions are pinned by commit, and release binaries carry signed build provenance (`gh attestation verify`), which the installer checks when the GitHub CLI is signed in, after the sha256 |

## What it doesn't defend against

- Someone who can already run commands as you. They have `rm`; pureko adds nothing to it.
- What you mark yourself in Do it yourself, or pass yourself with `--risky`: that is your call,
  made after the warning.
- Tools pureko asks to clean their own caches (`pnpm`, `uv`, `go`) are found on your `PATH`, like
  when you run them yourself.

`pureko skill` writes one file, `SKILL.md`, in the skill folders of agents you have, never through a link, and `--remove` takes away only a SKILL.md that is pureko's.

pureko sends no telemetry, never installs updates on its own, and runs no background daemon unless
you explicitly enable `pureko monitor on` (which uses the OS scheduler — launchd or a systemd user
timer — with 0 KB RAM resident between checks, and `pureko monitor off` removes it completely). In
an interactive terminal TUI, pureko checks the latest GitHub Releases redirect URL at most once
every 24 hours to show an update hint (disabled with `pureko config check_updates false`; never
runs in scripts, `--yes`, `--json`, `check` or `monitor`). Running `pureko update` downloads over
HTTPS (TLS 1.2+), verifies the sha256 checksum (and signed build provenance when `gh` is signed in)
and only replaces a binary inside your home folder.
