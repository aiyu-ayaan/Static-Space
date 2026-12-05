# Static-Space

Photo and video wallpaper, per monitor, for Linux and Windows. Low RAM and VRAM
come first.

Today: a different photo or video on each monitor on GNOME X11. Photos leave no
process running once the window is closed. Video is alpha and still being checked
on real desktops. Windows 10 and 11 builds exist and pass automated checks on a
Windows runner, but have not been checked on real hardware yet. See [the tasks](development/TODO.md) and
[the design](development/docs/2026-12-03-static-space-design.md).

![Settings window](development/docs/images/window-dark.png)

## Install

Ubuntu 24.04 or newer, GNOME on X11, x86_64. Installs for your user, no root.
Only alpha builds exist so far.

```sh
sudo apt install libmpv2 libxkbcommon-x11-0 zenity
curl -fsSL https://raw.githubusercontent.com/aiyu-ayaan/Static-Space/master/scripts/install-linux.sh | sh -s -- --channel alpha
# ... | sh -s -- --channel alpha        again to update
# ... | sh -s -- --uninstall            remove it; settings are kept
```

Windows 10 or 11, x86_64, in PowerShell. Installs for your user, no admin; libmpv
is included.

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/aiyu-ayaan/Static-Space/master/scripts/install-windows.ps1))) -Channel alpha
# ... -Uninstall                         remove it; settings are kept
```

A Debian package (`static-space_*_amd64.deb`) is attached to each release too:
`sudo apt install ./static-space_*_amd64.deb`.

How releases are made: [RELEASE.md](development/docs/RELEASE.md).

## Use

From source it needs a Rust toolchain, `libfontconfig1-dev` and `libmpv-dev` to build, and `zenity` for the file
dialog. Run `static-space` with no arguments to open the window.

```sh
cargo build --release
static-space monitors
static-space set DP-0 ~/Pictures/photo.jpg --fit fill   # fill|fit|stretch|center
static-space set all ~/Pictures/photo.jpg               # same photo on every monitor
static-space set span ~/Pictures/panorama.jpg           # one photo across all monitors
# In the window, "+ Folder" adds every photo in a folder and its subfolders.
static-space clear DP-0
static-space apply
```

The binary is `release/static-space` in the Cargo target directory. `set` also
adds a login entry that runs `static-space login` from the binary's current
location, so run `set` again after moving it.

While a video plays, plugging, unplugging or rotating a monitor is picked up by
itself. With photos only nothing runs, so run `static-space apply` afterwards.

On Windows the connectors are `DISPLAY1`, `DISPLAY2` and so on, as
`static-space monitors` lists them. Video there pauses when the display turns off
rather than after a set idle time, because Windows has no idle event to wait on.

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
