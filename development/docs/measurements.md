# Measurements

Date: 2026-12-03. Development machine, release build.

| What | Value | How |
|---|---|---|
| Resident processes after `set` or `apply`, photos only | none | `pgrep -a static-space` |
| `apply` peak RSS, three 1920x1080 JPEGs on a 5560x1920 layout | 68 MB | `getrusage(RUSAGE_CHILDREN)`, single run |
| Release binary size | 1.7 MB | `ls -la` |

The peak is momentary: the process exits after applying.
