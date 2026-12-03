# Measurements

Date: 2026-12-03. Development machine, release build.

| What | Value | How |
|---|---|---|
| Resident processes after `set` or `apply`, photos only | none | `pgrep -a static-space` |
| `apply` peak RSS, three 1920x1080 JPEGs on a 5560x1920 layout | 68 MB | `getrusage(RUSAGE_CHILDREN)`, single run |
| Release binary size | 1.7 MB | `ls -la` |

The peak is momentary: the process exits after applying.

## Settings window

Date: 2026-12-03. Release build, software renderer, GNOME X11, dark theme, six
photos in the library, three monitors, single run, read 8 s after start from
`/proc/<pid>/smaps_rollup`.

| What | Value |
|---|---|
| RSS | 31.9 MB |
| PSS | 24.6 MB |
| Private dirty | 6.3 MB |
| GL, EGL, NVIDIA or CUDA libraries mapped | none |
| Release binary size (measured before the redesign) | 14.9 MB |

The FemtoVG renderer was not measured: `i-slint-renderer-femtovg` 1.19.1 was not
available from the crate index.

## Window with a large library (2026-12-03, release build, virtual display)

52 photos, mostly 5120 x 2880, added as one folder. Memory is VmRSS / VmHWM.

| Case | Result |
|---|---|
| Window, empty library | 27 MB |
| Folder add, thumbnails built | filled within about 14 s; peak 248 MB; 49 MB afterwards |
| Reopened with the library cached and a photo on 3 monitors | 61 MB, peak 69 MB |
| `set all` with a 7999 x 5335 photo | 3.5 s (4.0 s before decoding it once), peak 443 MB, process exits |

Library tiles are not virtualised, so memory grows with the number of photos.

## Video decode and output paths (2026-12-03, M2 spike)

mpv 0.37, NVIDIA 580 driver, X server on the GTX 1650, window on the 1920x1080
laptop panel. Generated `testsrc2` H.264 clip, 30 fps, which is cheaper to
decode than most real footage. One run each, read after 8 s; CPU is percent of
one core over the next 10 s; VRAM is the process entry in `nvidia-smi`.

| Output and decoder | RSS | PSS | VRAM | CPU | Note |
|---|---|---|---|---|---|
| Vulkan, NVDEC | 430-456 MB | 353-375 MB | 303 MB | 3% | |
| Vulkan, NVDEC copy | 439 MB | 363 MB | 243 MB | 7% | |
| Vulkan, software | 445 MB | 365 MB | 83 MB | 17% | |
| EGL (NVIDIA), NVDEC | 309 MB | 264 MB | 319 MB | 3% | |
| Xv, NVDEC copy | 216 MB | 197 MB | 148 MB | 13% | |
| Xv, VA-API copy (Intel) | 117 MB | 94 MB | not listed | 19% | |
| Xv, software, auto threads | 158 MB | 139 MB | not listed | 16% | |
| **Xv, software, 2 threads (chosen)** | 110 MB | 90 MB | not listed | 15% | |
| Xv, software, 2 threads, 2560x1440 clip | 138 MB | 119 MB | not listed | 26% | no dropped frames |
| X11, software, 2 threads | 122 MB | 103 MB | not listed | 43% | fallback |
| VDPAU | 101 MB | 81 MB | 44 MB | - | playback stalls, unusable |

EGL without forcing the NVIDIA vendor fell back to software GL (655% CPU).
"Not listed" means `nvidia-smi` shows no entry for the process; memory the X
server holds for the Xv surface is not counted.

Chosen: `vo=xv,x11` with software decode on two threads, because RAM and VRAM
come first. The price is CPU: about 15% of a core against 3% with NVDEC.

## Daemon and player (2026-12-03, release build, 1920x1080 clip)

| Process | RSS | PSS | Private dirty |
|---|---|---|---|
| `static-spaced` | 2.6 MB | 0.9 MB | 0.2 MB |
| `static-space-player` | 108 MB | 87 MB | 55 MB |

The daemon used no CPU tick in 10 s and maps no mpv or GPU library (`ldd`).
Single run.

## GPU route for heavy videos (2026-12-03, release build, real desktop)

Real clips at 60 fps on the 2560x1440 monitor, GTX 1650. One run each. CPU is
percent of one core. "Before" is `vo=xv` with software decode on two threads,
measured through Python, which adds some RSS.

| Clip | Before: CPU, RSS, dropped frames | Now: CPU, RSS, VRAM |
|---|---|---|
| 2560x1440 | 75%, 146 MB, 0 | 6%, 326 MB, 404 MB (before the spare-frame limit) |
| 3840x2160 | 157%, 228 MB, 31 in 12 s | 7%, 383 MB, 646 MB |
| 1920x1080, 30 fps | software route kept | 27%, 114 MB, not listed |

`auto` uses the GPU only above about 1080p at 30 fps and only with the NVIDIA
driver. It trades RAM and VRAM for CPU and smoothness. `software` keeps the old
route. Spare decoded frames are limited to three: one lowered 4K VRAM from 1100 MB to
646-770 MB but ran out of surfaces on one clip; three gave 712-804 MB and no errors. A 4.8 s 4K
clip still hitches up to 100 ms at its loop point. First frame after a restart: 0.2 to 0.8 s, with the wallpaper
showing instead of black.
