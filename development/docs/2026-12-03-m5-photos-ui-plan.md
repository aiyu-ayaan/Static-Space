# M5 (photos) implementation plan: settings window and Debian package

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:executing-plans
> task by task.

**Goal:** `static-space` with no arguments opens a window that sets a photo per
monitor, and `static-space_*.deb` installs it with every dependency.

**Architecture:** The window lives in `crates/ui` beside the command line and
reuses its `set` and `clear`. State is built by plain Rust (`view.rs`); Slint
only draws it. Applying and thumbnailing run on one worker thread. Closing the
window exits the process.

**Tech stack:** Slint 1.19 (GPL-3.0), `zenity` for the file dialog, `cargo-deb`.

**Spec:** [2026-12-03-static-space-design.md](2026-12-03-static-space-design.md)

Order decided by the developer on 2026-12-03: this comes before M2 to M4.

## Not in this plan

Video, "Pause all", pause reasons, the power rules page, drag and drop, removing
a file from the library, the Windows installer.

## Global constraints

- Colour tokens exactly as in the design's table, dark and light following the system.
- Contrast 4.5:1 for text, 3:1 for focus rings.
- Every action works by mouse and by keyboard. State is never colour alone.
- Every runtime dependency is listed in the package: linked ones through `$auto`,
  `dlopen` ones and run programs by name.
- RAM figures come from a measurement, recorded in `measurements.md`.

## Review focus

1. A library file was deleted or is corrupt: it is shown as unreadable, nothing crashes.
2. The config file is invalid: the window says so and never overwrites it.
3. `zenity` is cancelled: nothing changes and no error is shown.
4. A file is picked before any monitor is selected: the primary monitor is selected at start.
5. Two quick changes in a row: they are applied in order, the window stays responsive.

## Task 1: Library and thumbnails (`core`)

- `Config { pub library: Vec<PathBuf>, .. }`, defaults empty, written before the tables.
- `compose::thumbnail(path: &Path, cache: &Path) -> Result<Thumb, String>` with
  `pub struct Thumb { pub image: RgbImage, pub source: (u32, u32) }`. Longest
  side at most 320 px, EXIF applied, cached under a name made from path, length
  and modification time.
- Tests: `config_round_trips` includes the library; `thumbnail_is_small_and_cached`;
  `thumbnail_of_a_missing_or_corrupt_file_is_an_error`.

## Task 2: View state and actions (`ui`)

- `view.rs`: `pub fn screens(config: &Config, monitors: &[Monitor], selected: &str) -> Vec<Screen>`,
  `Screen { connector, primary, selected, x, y, w, h: f32 (fractions of the layout),
  size: (u32, u32), photo: Option<(PathBuf, Fit)>, status: String }`, and
  `pub fn aspect(monitors) -> f32`.
- `actions.rs`: `set` and `clear` moved from `main.rs`, plus
  `add_to_library(config_path, files) -> Result<(), String>` (unreadable files
  reported, readable ones kept, no duplicates).
- Tests: `screens_are_fractions_of_the_layout`, `status_is_in_words`,
  `add_to_library_keeps_good_files`, `add_to_library_never_overwrites_invalid_config`,
  `cancelled_dialog_adds_nothing` (empty `zenity` output).

## Task 3: The window

- `ui/app.slint`, `window.rs`, `build.rs`. Monitor map drawn to scale, library
  grid with **Add files**, panel for the selected monitor (file, fit, **Remove**),
  a line for errors. Empty library: one sentence and the button.
- `static-space` with no arguments opens it. Primary monitor selected at start.
- Measure RSS with the software and the FemtoVG renderer; keep the smaller one
  that renders correctly.
- Verify: screenshot of the window; keyboard-only use; `pgrep` empty after close.

## Task 4: Debian package

- `[package.metadata.deb]`, `packaging/static-space.desktop`, icon, copyright.
- Find `dlopen` libraries with `strace -f -e trace=openat` on the running window.
- Verify: `cargo deb`, then install in a clean `ubuntu:24.04` container and run
  the window under `xvfb-run`.
- CI builds the package on Ubuntu.

## Task 5: Documentation

`README.md`, `TODO.md`, `CLAUDE.md`, `measurements.md`, issues #7 and #9.
