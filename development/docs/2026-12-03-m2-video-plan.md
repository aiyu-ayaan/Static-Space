# M2 implementation plan: video wallpaper on one monitor (X11)

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:executing-plans
> (or superpowers:subagent-driven-development) task by task.

**Goal:** `static-space set <connector> clip.mp4` loops that video behind the
windows of one monitor.

**Architecture:** A new `daemon` crate holds two binaries. `static-spaced` owns
the desktop window (made by `platform`) and a socket, and starts the player.
`static-space-player` is the only binary that links libmpv and draws into the
window id it is given.

**Tech stack:** `x11rb` (shape extension added), libmpv 0.37 (client API 2.2)
through our own `extern` block, Unix socket from the standard library. No new
crate from the index.

**Spec:** [2026-12-03-static-space-design.md](2026-12-03-static-space-design.md)

## Global constraints

- Video wallpaper is always muted.
- `static-spaced` never links libmpv or a GPU library.
- No async runtime and no polling timer in the daemon.
- Photo-only setups leave no Static-Space process running.
- Player and mpv code is `cfg(target_os = "linux")`;
  `cargo check --target x86_64-pc-windows-gnu` and Windows CI still pass.
- RAM and VRAM figures go to `measurements.md`.
- One video monitor only. No pause rules, still frame, hotplug or UI controls.

## Review focus

1. The video file is missing or not a video: the config is not changed, or the
   player exits and the daemon exits too, without a restart loop.
2. The daemon is killed: the player does not stay behind.
3. A stale socket file after a crash: the next daemon starts.
4. The last video is replaced by a photo or cleared: no process remains.
5. Login with a video-only config: `apply` starts the daemon and leaves the
   system wallpaper alone.

## Known limits

- The video monitor is black in the stitched photo when other monitors have
  photos, so the overview and lock screen show black there. The still frame
  comes in M4.
- If several monitors have a video, only the first plays until M3.
- A video cannot span monitors.

## Task 1: Spike, mpv in an X11 desktop window

Throwaway code in a scratch directory. Record the GNOME background settings
first and restore them afterwards.

- [ ] Window: `_NET_WM_WINDOW_TYPE_DESKTOP`, all desktops, below, skip taskbar
      and pager, empty input shape; mpv gets its id as `wid`.
- [ ] Check: input shape of the child window mpv creates, stacking position,
      client list properties.
- [ ] Developer confirms on screen: behind windows, clicks and right-click reach
      the desktop, not in alt-tab or overview, survives Super+D.
- [ ] Record the result in `spikes.md`.

## Task 2: Spike, decode path

- [ ] Same clip with `hwdec=nvdec`, `vaapi-copy` and `no`: RSS and PSS from
      `/proc/<pid>/smaps_rollup`, CPU percent, VRAM from `nvidia-smi`.
- [ ] Record in `measurements.md`; pick the default `hwdec`.

## Task 3: Core: video kind and messages

**Files:** `core/src/config.rs`, `core/src/compose.rs`, `core/src/ipc.rs` (new).

**Produces:**
- `Kind::of(path: &Path) -> Kind` (`mp4 mkv webm mov m4v avi`, any case, is video).
- `video(config: &Config, monitors: &[Monitor]) -> Option<(Rect, PathBuf, Fit)>`,
  the first connected monitor with a video; `None` while a photo spans.
- `ipc::RELOAD`, `ipc::QUIT`: JSON lines `"Reload"` and `"Quit"`.

- [ ] Tests: `kind_follows_the_extension`,
      `video_skips_unplugged_monitors_and_photo_spans`.
- [ ] `cargo test -p static-space-core` passes.

## Task 4: Platform: desktop window and socket path

**Files:** `platform/src/linux_video.rs` (new), `platform/src/lib.rs`.

**Produces:**
- `VideoWindow::open(rect: Rect) -> Result<VideoWindow, PlatformError>`,
  `VideoWindow::id(&self) -> u32`; dropping it destroys the window.
- `socket_path() -> Result<PathBuf, PlatformError>`:
  `$XDG_RUNTIME_DIR/static-space.sock`.

- [ ] Code follows what Task 1 proved.

## Task 5: Daemon and player

**Files:** `crates/daemon/{Cargo.toml,src/lib.rs,src/bin/static-spaced.rs,src/bin/static-space-player.rs}`,
`.github/workflows/ci.yml` (add `libmpv-dev`).

**Produces:**
- `static-space-player <wid> <file> <fill|fit|stretch|center>`; quits when its
  stdin closes; exit code is not zero when mpv cannot play the file.
- `static-spaced`: binds the socket (single instance, stale file removed),
  reads the config, plays `video(..)`, reloads on `Reload`, exits on `Quit`,
  when no video is left, or when the player exits by itself. It blocks on one
  channel fed by the socket thread and the player-wait thread.
- `listen(path: &Path) -> io::Result<Option<UnixListener>>`; `None` means
  another daemon answers.

- [ ] Test: `listen_replaces_a_stale_socket_and_yields_to_a_live_one`.
- [ ] Verify: `ldd static-spaced | grep -Ei 'mpv|libgl|egl|nvidia|cuda'` prints
      nothing.

## Task 6: Command line

**Files:** `ui/src/actions.rs`, `ui/src/main.rs`, `platform/src/lib.rs`.

**Produces:** `Desktop::sync_video(&self, wanted: bool) -> Result<(), PlatformError>`:
sends `Reload` to a running daemon, else starts `static-spaced` (next to the
running executable) when `wanted`.

- `set` accepts a video for one monitor or `all`; `span` refuses it.
- Every change calls `sync_video`; `set` and `apply` do not repaint the system
  wallpaper when no monitor has a photo.

- [ ] Tests: `a_video_starts_the_daemon_and_leaves_the_wallpaper_alone`,
      `replacing_the_last_video_tells_the_daemon`, `a_video_cannot_span`.

## Task 7: Verify and record

- [ ] The four build commands and the Windows cross-check pass.
- [ ] On the real desktop: Review focus 1 to 5, then the M2 "done when" list.
- [ ] Daemon and player memory in `measurements.md`; `TODO.md`, `CLAUDE.md` and
      issue #4 updated.
