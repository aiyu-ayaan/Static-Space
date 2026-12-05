## v0.0.1-alpha.3 (2026-12-05)

- !alpha : App logo and icon
- feat(ui): App logo and icon on Linux and Windows

## v0.0.1-alpha.2 (2026-12-05)

- !alpha : Windows build, Debian package, hotplug and a live settings window
- feat: Hotplug, live settings window, Debian package and Windows support (#21)
- docs(Release) : Record the published v0.0.1-alpha.1 (#13)
- fix(CI) : Make tempfile a dev dependency on every platform so the Windows tests compile

## v0.0.1-alpha.1 (2026-12-03)

- !alpha : First public alpha with photo and video wallpaper per monitor on GNOME X11
- ci(Release) : Add the marker driven release pipeline, version scripts and a per user Linux installer
- feat: Implement performance settings UI and backend logic
- docs: record verified video wallpaper UI support and run.sh
- feat(ui): support video wallpapers in library, monitor preview and controls
- feat(core): expose media extension lists and reusable thumbnail cache helpers
- chore: add run.sh wrapper to build and launch static-space
- feat(video): add static-spaced daemon, mpv player, IPC and CLI support for X11
- feat(ui): add whole folders, sharpen monitor previews and speed up large photos
- docs: update state and colour tokens after the redesign
- feat: apply a photo to one monitor, all monitors, or span them
- feat(ui): show the system wallpaper on monitors without a photo
- feat(ui): redesign the window with a sidebar, monitor map and wallpaper grid
- feat(ui): add the settings window for per-monitor photos
- feat(ui): add window state and library actions
- feat(core): add photo library and thumbnails
- docs: plan the photo settings window and Debian package
- fix(ui): write the login entry on apply too
- docs: record M1 verification and measurements
- feat: set a photo per monitor on GNOME from the command line
- feat(core): add monitor geometry and photo composition
- feat(core): add config file and monitor identity
- docs: record spanned wallpaper spike result
- chore: add Cargo workspace, GPL-3.0 licence and CI
- docs: add design, M0-M1 plan and task list

