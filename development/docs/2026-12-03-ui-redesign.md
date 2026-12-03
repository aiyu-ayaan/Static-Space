# Settings window redesign

Date: 2026-12-03. Approved by the developer from mockups.

The first window looked plain. References: Wallpaper Engine and Lively
(large thumbnails, dark surfaces, a clear inspector).

## Approaches

| Layout | Trade-off |
|---|---|
| A. Gallery with a right panel | Most wallpapers visible; monitors small. |
| B. Monitor map as hero, filmstrip library | Striking; few wallpapers visible. |
| **C. Sidebar, monitor map on top, grid below (chosen)** | Room for more pages; a little less grid. |

## Parts

- Sidebar: **Library**; **Performance** shown disabled with "with video" until M4
  exists. No other entries without a page behind them.
- Top: monitor map with the current photos; inspector with monitor, file, fit
  as a four-part switch, and **Remove**.
- Below: library grid of 16:9 tiles with the name over the picture; the photo in
  use on the selected monitor is outlined and labelled **In use**.
- Dark and light follow the system. Everything works by keyboard.
- Software renderer: no shadows, no blur, no vector paths.

## Colours

These replace the table in the main design.

| Role | Dark | Light |
|---|---|---|
| Background | `#0E1118` | `#F4F6FA` |
| Surface | `#161B26` | `#FFFFFF` |
| Border | `#2A3242` | `#D5DBE6` |
| Text | `#EEF1F7` | `#141821` |
| Muted text | `#99A2B4` | `#515A6B` |
| Accent fill (white text) | `#2A6BDB` | `#1D5FCC` |
| Selection and focus | `#5C9DFF` | `#1D5FCC` |
| Error | `#FF8A80` | `#B3261E` |
