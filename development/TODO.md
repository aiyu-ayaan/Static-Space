# Static-Space tasks

Design: [docs/2026-12-03-static-space-design.md](docs/2026-12-03-static-space-design.md)

Tracking issue: [#1](https://github.com/aiyu-ayaan/Static-Space/issues/1)

Tick a box only when the change is made and its check has passed.

## M0 Workspace, licence, CI ([plan](docs/2026-12-03-m0-m1-plan.md)) - [#2](https://github.com/aiyu-ayaan/Static-Space/issues/2)

- [x] Cargo workspace, GPL-3.0 licence, `.gitignore`
- [ ] CI on Linux and Windows runners passes

## M1 Photo per monitor ([plan](docs/2026-12-03-m0-m1-plan.md)) - [#3](https://github.com/aiyu-ayaan/Static-Space/issues/3)

- [x] Spike: `spanned` image on the three-monitor layout
- [x] Config and monitor identity
- [x] Geometry and composition
- [x] Linux desktop and `static-space` commands
- [x] Verified: three photos, portrait crop, light and dark, no process left
- [ ] Verified: survives logout and login

## M2 X11 video, one monitor - [#4](https://github.com/aiyu-ayaan/Static-Space/issues/4)

- [ ] Plan written
- [ ] Spike: mpv draws into an X11 desktop window
- [ ] Spike: NVDEC, VA-API copy and software compared (RAM, VRAM, CPU)
- [ ] Done: video loops behind windows, clicks pass through, not in alt-tab, survives Super+D

## M3 Multi-monitor and hotplug - [#5](https://github.com/aiyu-ayaan/Static-Space/issues/5)

- [ ] Done: mixed photo and video; unplug and replug recovers

## M4 Power rules and teardown - [#6](https://github.com/aiyu-ayaan/Static-Space/issues/6)

- [ ] Done: per-monitor pause when covered; player gone after 30 s with still frame; lock, battery and idle pause

## M5 Settings UI - [#7](https://github.com/aiyu-ayaan/Static-Space/issues/7)

- [ ] Done: monitor map, library, per-monitor settings, power rules page, mouse and keyboard

## M6 Windows - [#8](https://github.com/aiyu-ayaan/Static-Space/issues/8)

- [ ] Per-monitor photos (`IDesktopWallpaper`)
- [ ] Video behind icons, old and 24H2 layouts
- [ ] Manual checklist passed on real Windows 11 24H2

## M7 Packaging - [#9](https://github.com/aiyu-ayaan/Static-Space/issues/9)

- [ ] Linux package and Windows installer with licence notices

## Later

- [ ] GNOME Wayland Shell extension
- [ ] Transcode on import to monitor resolution
- [ ] Shared decode for the same video on several monitors
