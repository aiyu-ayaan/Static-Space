# Static-Space tasks

Design: [docs/2026-12-03-static-space-design.md](docs/2026-12-03-static-space-design.md)

Tracking issue: [#1](https://github.com/aiyu-ayaan/Static-Space/issues/1)

Tick a box only when the change is made and its check has passed.

## M0 Workspace, licence, CI ([plan](docs/2026-12-03-m0-m1-plan.md)) - [#2](https://github.com/aiyu-ayaan/Static-Space/issues/2)

- [x] Cargo workspace, GPL-3.0 licence, `.gitignore`
- [x] CI on Linux and Windows runners passes (PR #10)

## M1 Photo per monitor ([plan](docs/2026-12-03-m0-m1-plan.md)) - [#3](https://github.com/aiyu-ayaan/Static-Space/issues/3)

- [x] Spike: `spanned` image on the three-monitor layout
- [x] Config and monitor identity
- [x] Geometry and composition
- [x] Linux desktop and `static-space` commands
- [x] Verified: three photos, portrait crop, light and dark, no process left
- [ ] Verified: survives logout and login

## M2 X11 video, one monitor - [#4](https://github.com/aiyu-ayaan/Static-Space/issues/4)

- [x] Plan written ([plan](docs/2026-12-03-m2-video-plan.md))
- [ ] Spike: mpv draws into an X11 desktop window (draws; on-screen behaviour not yet confirmed)
- [x] Spike: NVDEC, VA-API copy and software compared (RAM, VRAM, CPU)
- [x] Daemon, player and `static-space set <connector> <video>`; memory recorded
- [x] Heavy videos use the NVIDIA GPU in `auto`; window stays see-through until the first frame; player no longer crashes on quit
- [ ] Cursor stays visible over the video (`cursor-autohide=no` set; needs a check on the real desktop)
- [ ] Developer has watched it on the real desktop (checks in [spikes](docs/spikes.md))
- [ ] Done: video loops behind windows, clicks pass through, not in alt-tab, survives Super+D

## M3 Multi-monitor and hotplug - [#5](https://github.com/aiyu-ayaan/Static-Space/issues/5)

- [x] Daemon reloads on RandR screen change and redraws the stitched photo; photo-only setups have no process, so they recover at the next apply or login ([#14](https://github.com/aiyu-ayaan/Static-Space/issues/14))
- [ ] Done: mixed photo and video; unplug and replug recovers

## M4 Power rules and teardown - [#6](https://github.com/aiyu-ayaan/Static-Space/issues/6)

- [x] Pure pause/teardown policy in `core`, Linux blocking watchers (EWMH coverage, ScreenSaver lock, UPower battery, X11 `IDLETIME` idle), and daemon/player pause, teardown with still frame, and resume position
- [ ] Verified on real desktop: per-monitor pause when covered; player gone after 30 s with still frame; lock, battery and idle pause

## M5 Settings UI - [#7](https://github.com/aiyu-ayaan/Static-Space/issues/7)

Photos first ([plan](docs/2026-12-03-m5-photos-ui-plan.md), [redesign](docs/2026-12-03-ui-redesign.md)):

- [x] Monitor map, library, fit and remove, by mouse and keyboard (checked on a virtual display)
- [x] Apply to one monitor, all monitors, or span; system wallpaper shown on unset monitors
- [x] Add whole folders (subfolders included); sharper monitor previews
- [x] Video wallpapers in UI: library import (files and folders) with cached frame thumbnails, monitor previews/badges, fit/remove, span guard, and daemon teardown on photo switch (checked on a virtual display)
- [x] Performance page enabled in sidebar: pause rules (covered, lock, battery, idle), teardown grace period, decode mode, and Pause/Resume all
- [x] A window left open picks up config changes made elsewhere within 2 s (checked on a virtual display) ([#15](https://github.com/aiyu-ayaan/Static-Space/issues/15))
- [x] Debian package with every dependency, checked in a clean container ([#16](https://github.com/aiyu-ayaan/Static-Space/issues/16))
- [ ] Developer has used the window on the real desktop

## M6 Windows - [#8](https://github.com/aiyu-ayaan/Static-Space/issues/8)

- [x] Per-monitor photos (`IDesktopWallpaper`), span, login `Run` key, native file dialog; builds and tests on the Windows CI runner ([#17](https://github.com/aiyu-ayaan/Static-Space/issues/17))
- [x] Daemon on Windows: named pipe, coverage (WinEvent), lock, battery, display-off as idle, display change and Explorer restart ([#18](https://github.com/aiyu-ayaan/Static-Space/issues/18))
- [x] Video window behind icons for the old and 24H2 layouts; player loads `libmpv-2.dll` at run time ([#19](https://github.com/aiyu-ayaan/Static-Space/issues/19))
- [ ] Per-monitor photos checked on real Windows
- [ ] Video behind icons checked on real Windows, old and 24H2 layouts
- [ ] Manual checklist passed on real Windows 11 24H2

## M7 Packaging - [#9](https://github.com/aiyu-ayaan/Static-Space/issues/9)

- [x] Debian package and Windows zip with libmpv, licence notices and a per-user PowerShell installer, built and smoke-tested by the release pipeline ([#16](https://github.com/aiyu-ayaan/Static-Space/issues/16), [#20](https://github.com/aiyu-ayaan/Static-Space/issues/20))
- [ ] Windows zip installed and used on real Windows

## Releases

- [x] Marker-driven release pipeline and Linux install script ([RELEASE.md](docs/RELEASE.md))
- [x] `v0.0.1-alpha.1` published and installed with the one-line installer - [#11](https://github.com/aiyu-ayaan/Static-Space/issues/11)

## Later

- [ ] GNOME Wayland Shell extension
- [ ] Transcode on import to monitor resolution
- [ ] Shared decode for the same video on several monitors
