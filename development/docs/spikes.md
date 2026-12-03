# Spikes

## `spanned` on the three-monitor layout (M1)

Date: 2026-12-03. GNOME 46, X11.

Layout: DP-0 2560x1440 at (1080,360), HDMI-0 1080x1920 at (0,0), eDP-1-1
1920x1080 at (3640,360). Bounding box 5560x1920.

A 5560x1920 image with each monitor rectangle filled, bordered and named was
applied with `picture-options spanned` and both URIs. The developer confirmed
that every monitor showed exactly its own rectangle with all four borders.

Result: the image maps one to one onto the monitor bounding box. Task 4 of the
M0/M1 plan needs no change. The previous background settings were restored.

Not covered: other layouts, fractional scaling, negative X coordinates.

## M1 check with real commands

Date: 2026-12-03. Three generated test photos set with `static-space set`.

Confirmed by the developer on screen: each monitor showed its own photo, the
portrait monitor showed a centre crop with correct proportions, and the photos
stayed in both light and dark mode. No process was left running.

Not checked: logout and login, EXIF rotation with a real phone photo (unit test
only), hotplug.

To check logout: run `static-space set <connector> <photo>` for each monitor,
log out and in, then confirm the photos and that `pgrep static-space` is empty.

## mpv in an X11 desktop window (M2)

Date: 2026-12-03. GNOME 46, X11, NVIDIA.

A window of type `_NET_WM_WINDOW_TYPE_DESKTOP` (all desktops, below, skip
taskbar and pager, empty input shape) was given to libmpv as `wid`. The window
manager kept its position and states. mpv draws into a child window; the empty
input shape of the parent clips the child's input too (X shape rule).

- A new desktop window is stacked above `conky`, so it is lowered after mapping.
- Pixels were checked by capturing a topmost copy of the window for Xv and X11
  output. `xwd` on the redirected window reads white for those two outputs, so
  it is not a valid check for them.
- GNOME background settings were not changed.

Still to be confirmed on screen by the developer: behind windows, clicks and
right-click reach the desktop, not in alt-tab or the overview, survives
Super+D, no visible tearing with Xv.

Not covered: desktop-icon extensions (none is enabled here), Intel or AMD X
servers.
