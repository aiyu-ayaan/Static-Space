# Releases

How a commit on `master` becomes a release. Workflow: `.github/workflows/release.yml`. Version
rules: `scripts/release-version.mjs` (`--check` runs its self-test).

## Flow

```mermaid
flowchart TD
    C["Commit on master"] --> M{"Subject starts with a marker?"}
    M -- no --> N["Nothing happens"]
    M -- "!alpha !beta !stable !fix !feat !major" --> PR["Release PR chore/release-vX<br/>version + CHANGELOG"]
    M -- "!patch" --> B
    PR -- merge --> B["Test, build, package<br/>Linux tarball, .deb, Windows zip + sha256"]
    B --> P["Publish: tag vX + GitHub Release"]
```

Step 1 builds nothing; the PR diff is the last look at what ships and at its notes. A failed
release leaves no tag and no Release. Retry it from the Actions tab: **Release, Run workflow,
mode `release`**.

## Markers

The marker starts the commit subject.

| Marker | From | To |
|---|---|---|
| `!alpha` | nothing released | `0.0.1-alpha.1` |
| `!alpha` | `0.0.1-alpha.1` | `0.0.1-alpha.2` |
| `!beta` | `0.0.1-alpha.3` | `0.0.1-beta.1` |
| `!stable` | `0.0.1-beta.2` | `0.0.1` |
| `!alpha` | `0.0.1` | `0.0.2-alpha.1` |
| `!fix` | `1.4.2` | `1.4.3` |
| `!feat` | `1.4.2` | `1.5.0` |
| `!major` | `1.4.2` | `2.0.0` |
| `!patch` | `0.0.2` | `0.0.2`, rebuilt in place, no PR |

The current version is the last `v*` tag, or `0.0.0` when there is none. Several markers in one
push: the strongest wins (`major > feat > fix > stable > beta > alpha > patch`).

```sh
git commit --allow-empty -m "!alpha : Next alpha"
git push            # opens the release PR; merge it to release
```

The version lives in `[workspace.package]` of `Cargo.toml`; the release PR writes it with
`scripts/set-version.mjs`.

## What ships

`static-space-<version>-linux-x86_64.tar.gz`, made by `scripts/package-linux.sh` on Ubuntu 24.04,
and its `.sha256`. It needs the system `libmpv2`, `libxkbcommon-x11-0` and
`zenity`. `scripts/install-linux.sh` installs it for one
user; `--channel stable|beta|alpha` or `--version` chooses the release.

`static-space_<version>_amd64.deb` (version with `~` for `-`, so prereleases sort first), made by
`scripts/package-deb.sh`, installs the programs into `/usr/bin` and declares every dependency. The
release job installs it with apt in a clean `ubuntu:24.04` container before publishing.

`static-space-<version>-windows-x86_64.zip` and its `.sha256`, made on `windows-latest` by
`scripts/package-windows.ps1`: the three programs, `libmpv-2.dll` from the newest
[mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake) build (fetched by
`scripts/fetch-libmpv.ps1`, named in `libmpv-BUILD.txt`), `LICENSE.txt` and
`THIRD-PARTY-NOTICES.txt`. Before it is published, `scripts/smoke-windows.ps1` installs it on
the runner, lists monitors, sets a photo and uninstalls; CI also plays and clears a video.
`scripts/install-windows.ps1` installs it for one user with the same `-Channel`/`-Version`
choices as the Linux script. Real-hardware checks are still open (M6 in `TODO.md`).

## Repository setup

Turn on **Settings, Actions, General, Allow GitHub Actions to create and approve pull requests**,
or add a `RELEASE_TOKEN` secret.
