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
