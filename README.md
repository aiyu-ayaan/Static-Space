# Static-Space

Photo and video wallpaper, per monitor, for Linux and Windows. Low RAM and VRAM
come first.

Today: a different photo on each monitor on GNOME X11, from the command line,
with no process left running. Video, the settings window and Windows support are
not built yet. See [the tasks](development/TODO.md) and
[the design](development/docs/2026-12-03-static-space-design.md).

## Use

Needs a Rust toolchain.

```sh
cargo build --release
static-space monitors
static-space set DP-0 ~/Pictures/photo.jpg --fit fill   # fill|fit|stretch|center
static-space clear DP-0
static-space apply
```

The binary is `release/static-space` in the Cargo target directory. `set` also
adds a login entry that runs `static-space apply` from the binary's current
location, so run `set` again after moving it.

After plugging, unplugging or rotating a monitor, run `static-space apply`.

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
