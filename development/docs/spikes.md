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
