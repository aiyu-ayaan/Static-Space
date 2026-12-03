# Static-Space

Photo and video wallpaper app, per monitor, for Linux (GNOME X11) and Windows,
written in Rust. The first priority is low RAM and VRAM. Licence: GPL-3.0-only.

## Where things are

| What | Where |
|---|---|
| Design and decisions | `development/docs/2026-12-03-static-space-design.md` |
| Current implementation plan | `development/docs/2026-12-03-m2-video-plan.md` (video); photos UI in `2026-12-03-m5-photos-ui-plan.md`, `2026-12-03-ui-redesign.md` |
| Task list | `development/TODO.md` |
| Releases (commit markers, installer) | `development/docs/RELEASE.md` |
| All other documentation | `development/docs/` |
| Issues | `aiyu-ayaan/Static-Space`, tracked on Aiyu Dev Board (global CLAUDE.md) |

## State

M1 photo wallpaper works on GNOME X11. The settings window (part of M5) supports
photos and videos: library import (files and folders, cached video frame
thumbnails), monitor map with video previews/badges, fit and remove, apply
to one monitor, all monitors, or span (photos only; videos guarded against
span), and an enabled Performance page (pause rules, teardown grace period,
decode mode, and Pause/Resume all). M2 video and M4 power rules (coverage,
lock, battery, idle pause, player teardown with still frame, resume position)
are built; their real-desktop on-screen checks are open. Open: Debian package,
logout/login check, real-desktop checks for M2/M4/M5, and M3 hotplug.
The default branch is `master`.

## Architecture

- `static-spaced`: small daemon, runs only while a monitor has video. Never loads GPU libraries.
- `static-space-player`: one per video monitor, libmpv. Killed after a long pause to free RAM and VRAM.
- `static-space`: Slint settings window and command line. Exits when closed.
- Crates: `core` (no OS calls), `platform` (Linux and Windows), `daemon`, `ui`.

## Rules

- Photo-only setups must leave no process running.
- Any feature that adds resident memory needs a measured number in `development/docs/`.
- Label unmeasured figures as estimates.
- No async runtime or polling timer of our own in the daemon.
- Video wallpaper is always muted.
- Windows behaviour is not "done" until checked on real Windows.

## Build

The repository is on an NTFS volume, so keep build output elsewhere:

Linux builds need `libmpv-dev`.

```sh
export CARGO_TARGET_DIR="$HOME/.cache/cargo-target/static-space"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo check --target x86_64-pc-windows-gnu
```

Or build the workspace and run `static-space` via `./run.sh [--release] [args...]`.

## Working on this repo

- Update `development/TODO.md` and the matching issue when a task changes state.
- Never commit secrets or personal files. The repository is public.
- Testing wallpaper code changes the developer's desktop: record the current
  GNOME background settings first and restore them afterwards.
