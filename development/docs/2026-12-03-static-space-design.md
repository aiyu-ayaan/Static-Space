# Static-Space design

Date: 2026-12-03. Status: approved.

All RAM and VRAM figures in this document are estimates until the spikes in
milestones M1 and M2 replace them with measurements.

## Intent

A wallpaper app in the spirit of Wallpaper Engine that does less and costs far
less. A person picks a photo or a video for each monitor in a clear UI, closes
the window, and the wallpaper stays while using as little RAM, VRAM, CPU and
battery as possible.

## Goals

- Photo or video wallpaper, chosen independently for each monitor.
- Linux (GNOME on X11) and Windows 10/11.
- Written in Rust, including the UI.
- Photo-only setups leave no Static-Space process running.
- Video costs nothing noticeable when nobody can see it.

## Non-goals (version 1)

- Web, scene or interactive wallpapers, a workshop or store, audio-reactive effects.
- Audio playback. Video wallpaper is always muted.
- Playlists, schedules and transitions.
- Video on GNOME Wayland (a later milestone).
- KDE/wlroots and macOS.

Anti-goal: a wallpaper app that is pleasant to configure but keeps hundreds of
megabytes resident. That counts as failure even if every feature works.

## Constraints

- Development machine: GNOME 46 on X11, three monitors (DP-0 2560x1440,
  HDMI-0 1080x1920 portrait, eDP-1-1 1920x1080), Intel UHD 610 plus NVIDIA
  GTX 1650. The planning pass found the X server running on the NVIDIA GPU.
- Windows cannot be run or visually verified from this machine.
- No development packages for mpv, GStreamer or libav are installed.
  `libmpv-dev` is needed for video and requires `sudo`.
- The repository sits on an NTFS volume, so the Cargo target directory goes on
  an ext4 path.
- GNOME 49 disables the X11 session and GNOME 50 removes it.

## Approaches considered

| Approach | Trade-off |
|---|---|
| **A. Daemon, short-lived libmpv player, separate UI (chosen)** | Least code, one decoder engine on both systems. Killing the player returns all RAM and VRAM. libmpv is GPL by default. |
| B. Same split with GStreamer | LGPL, but more RAM, a large Windows bundle and more pipeline code. |
| C. Own renderer (libavcodec, Media Foundation) | Lowest VRAM floor and easy shared decode, but a renderer written twice. |

Decided by the user: approach A, licence GPL-3.0 with the Slint UI toolkit,
X11 now with a GNOME Shell extension for Wayland later, Linux and Windows.

## Processes

| Process | Lives | Job | Target RAM (estimate) |
|---|---|---|---|
| `static-spaced` | Only while at least one monitor has video | Watches the system, applies pause rules, starts and kills players, owns the wallpaper windows. No GPU libraries. | 3–8 MB |
| `static-space-player` | Only while a video is visible, or paused for less than the grace period | Embeds libmpv into a window handle given by the daemon. One per video monitor. | 60–150 MB, plus 80–200 MB VRAM at 1440p |
| `static-space` | Only while the settings window is open, or for the one-shot `apply` command | Slint UI, photo apply, thumbnails. | 20–50 MB |

## Saving RAM, VRAM, CPU and battery

Ordered by expected payoff.

1. Photo-only setups use the operating system's own wallpaper. No process stays.
2. A video paused longer than the grace period (default 30 s) saves a still
   frame, sets it as the OS wallpaper and kills the player. It resumes at the
   saved position.
3. Per-monitor pause when a fullscreen or maximised window covers that monitor.
4. Pause on screen lock, display off and inactive session.
5. Pause on battery or power-saver (user setting).
6. Pause after N minutes without input (user setting).
7. Hardware decode on the GPU that drives the display, chosen by measurement,
   with an `auto / integrated / discrete / software` override.
8. Lean mpv options: no config files, scripts, audio track, on-screen display
   or large demuxer cache.
9. Lower player priority (`nice` on Linux, EcoQoS on Windows).
10. The daemon uses plain threads and blocking waits, with no async runtime of
    our own and no timers while nothing plays.

Later: opt-in transcode on import to the monitor's exact resolution at 30 fps or
less, and shared decode when two monitors show the same file.

The pause rules are a pure function in the core crate:
`(config, signals, time) -> per monitor Playing | Paused | TornDown`.

## Linux

- Photo: stitch all monitors into one image sized to their bounding box
  (5560x1920 here), then set `picture-options` to `spanned` and set both
  `picture-uri` and `picture-uri-dark`. A new file name is written each time.
- Video: one X11 window per video monitor (`x11rb`), type
  `_NET_WM_WINDOW_TYPE_DESKTOP`, on all workspaces, kept below, hidden from the
  taskbar, with an empty input shape so clicks pass through. mpv draws into it.
- Monitors are identified by an EDID hash, with the connector name as fallback.
- Signals: EWMH window state through X events, logind and ScreenSaver for lock,
  UPower for battery, Mutter IdleMonitor for idle.
- Known limit: the overview, lock screen and blur extensions show the OS
  wallpaper, so it is kept equal to the current still frame.

## Windows

- Photo: `IDesktopWallpaper`, per monitor, no resident process.
- Video: a window parented into the desktop layer behind the icons (the
  `WorkerW` technique), detecting both the older layout and the Windows 11 24H2
  layout at runtime. The 24H2 details are unverified and need a spike on real
  hardware.
- Recovery after Explorer restart, display change and DPI change.
- Signals: WinEvent hooks, session notifications, power setting notifications,
  `GetLastInputInfo`.

## Code layout

```
crates/
  core/      config, monitor ids, pause policy, stitch geometry, IPC messages. No OS calls.
  platform/  Desktop and signal interfaces, with linux/ and windows/ modules
  daemon/    static-spaced and static-space-player
  ui/        static-space (Slint) and the apply command
```

- Config is a TOML file and the single source of truth. The UI writes it
  atomically and sends `Reload`.
- IPC is newline-delimited JSON over a Unix socket or named pipe:
  `Reload`, `Status`, `PauseAll`, `ResumeAll`, `Quit`.
- Binding the socket doubles as the single-instance check.

## Interface design

The subject is the person's own desk, so the memorable element is a **monitor
map drawn to scale** from the real layout, each screen showing its current
wallpaper. Everything else stays quiet so that the wallpapers supply the colour.

```
+--------------------------------------------------------------+
| Static-Space                                  Pause all      |
+--------------------------------------------------------------+
|      +------+                                                |
|      |      |  +------------------+  +-------------+         |
|      |HDMI-0|  |  DP-0 (primary)  |  |   eDP-1-1   |         |
|      |      |  |                  |  +-------------+         |
|      |      |  +------------------+   Playing                |
|      +------+                                                |
+--------------------------------------------+-----------------+
| Library                [Add files]         | DP-0            |
|  [thumb] [thumb] [thumb] [thumb]           | rain.mp4        |
|  [thumb] [thumb] [thumb]                   | Fit: Fill       |
|                                            | Paused: covered |
|                                            | [Remove]        |
+--------------------------------------------+-----------------+
```

- Select a monitor, then pick a file. The monitor shows the result at once.
- Dragging a file onto a monitor also works where the toolkit supports it; every
  drag action has a click and keyboard equivalent.
- Power rules live on a second page, written in plain words ("Pause when a
  window covers the screen").
- Each monitor states in text why it is paused. State is never colour alone.
- Empty library: one sentence and an **Add files** button.
- Library thumbnails are small cached images. No video previews in the grid.

Tokens (dark and light follow the system):

| Role | Dark | Light |
|---|---|---|
| Background | `#1E1F22` | `#F4F5F7` |
| Surface | `#2A2C30` | `#FFFFFF` |
| Text | `#F1F2F4` | `#1A1C1F` |
| Muted text | `#A9ADB5` | `#565B64` |
| Selection and focus | `#F2A93B` | `#8A5300` |
| Error | `#FF8A80` | `#B3261E` |

Contrast must be checked to 4.5:1 for text and 3:1 for focus rings when built.
Type is the system UI font, which avoids shipping a font. Icons are one outline
SVG set. Motion only answers an action.

The `ui-ux-pro-max` generator proposed a purple and pink marketing-page system
for this query. It does not fit a desktop utility and was not used; its
accessibility rules are applied.

## Milestones

| | Milestone | Done when |
|---|---|---|
| M0 | Workspace, licence, CI | Linux and Windows CI jobs pass format, lint, tests and build. |
| M1 | Photo per monitor | Three different photos on three monitors, correct portrait crop, light and dark mode, survives logout, no process left. |
| M2 | X11 video, one monitor | Video loops behind windows, clicks pass through, not in alt-tab, survives Super+D. RAM and VRAM measured and recorded. |
| M3 | Multi-monitor and hotplug | Mixed photo and video; unplugging and replugging a monitor recovers. |
| M4 | Power rules and teardown | Maximising pauses only that monitor; after 30 s the player is gone and the still frame shows; lock, battery and idle pause. |
| M5 | Settings UI | Everything in the interface design works by mouse and keyboard; closing it leaves only the daemon. |
| M6 | Windows | Checklist passes on real Windows 11 24H2: photos, video behind icons, negative coordinates, Explorer restart, 150% scaling, pause rules. |
| M7 | Packaging | Linux package and Windows installer with licence notices. |
| Later | GNOME Wayland extension, transcode on import, shared decode | |

CI builds and unit tests run on Windows runners. Desktop-layer behaviour can
only be accepted on a real Windows machine.

## Risks and spikes

| Risk | Spike |
|---|---|
| `spanned` handles monitor offsets differently than expected | Apply a labelled test image (M1) |
| mpv cannot draw into the X11 desktop window, or into an Explorer-owned parent | Window-embed test (M2, M6) |
| Hybrid GPU decode copies frames or keeps the wrong GPU awake | Measure NVDEC, VA-API copy and software (M2) |
| Windows 11 24H2 desktop layering | Coloured child window test on real hardware (M6) |
| GNOME removes X11 | Later Wayland extension milestone |

## Left to the builder

Crate versions, internal module structure, exact mpv option names (checked
against mpv 0.37), thumbnail size and log format.
