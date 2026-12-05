#!/bin/sh
# Packs the release binaries into static-space_<version>_amd64.deb and its checksum.
#   cargo build --release --locked --workspace && scripts/package-deb.sh <out-dir>
# Built on Ubuntu 24.04; the dependencies below are that release's package names.
set -eu
cd "$(dirname "$0")/.."
out="${1:?usage: package-deb.sh <out-dir>}"
version="$(sed -n '/^\[workspace\.package\]/,/^version/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
# Debian sorts "~" before everything, so 0.0.1~alpha.1 comes before 0.0.1.
deb_version="$(printf '%s' "$version" | tr - '~')"
bin="${CARGO_TARGET_DIR:-target}/release"
name="static-space_${deb_version}_amd64"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
root="$stage/$name"
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" \
  "$root/usr/share/doc/static-space" "$out"

# Side by side: each program finds the others next to itself.
install -m 755 "$bin/static-space" "$bin/static-spaced" "$bin/static-space-player" "$root/usr/bin/"
install -m 644 README.md "$root/usr/share/doc/static-space/"
# hicolor-icon-theme's dpkg trigger refreshes the icon cache.
icons="$root/usr/share/icons/hicolor"
for png in assets/brand/icons/static-space-*.png; do
  size="${png##*-}"; size="${size%.png}"
  install -D -m 644 "$png" "$icons/${size}x${size}/apps/static-space.png"
done
install -D -m 644 assets/brand/app-icon.svg "$icons/scalable/apps/static-space.svg"
cat >"$root/usr/share/doc/static-space/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Static-Space
Source: https://github.com/aiyu-ayaan/Static-Space

Files: *
Copyright: Static-Space contributors
License: GPL-3.0-only
 On Debian systems the full text is in /usr/share/common-licenses/GPL-3.
EOF
cat >"$root/usr/share/applications/static-space.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Static-Space
Comment=Photo and video wallpaper per monitor
Exec=static-space
TryExec=static-space
Icon=static-space
StartupWMClass=static-space
Terminal=false
Categories=Utility;
EOF

size="$(du -sk "$root/usr" | cut -f1)"
cat >"$root/DEBIAN/control" <<EOF
Package: static-space
Version: $deb_version
Architecture: amd64
Maintainer: Static-Space contributors <https://github.com/aiyu-ayaan/Static-Space/issues>
Installed-Size: $size
Depends: libc6 (>= 2.39), libgcc-s1, libmpv2, libfontconfig1, libxkbcommon-x11-0, libglib2.0-bin, zenity
Recommends: ffmpegthumbnailer | ffmpeg, upower
Section: graphics
Priority: optional
Homepage: https://github.com/aiyu-ayaan/Static-Space
Description: Photo and video wallpaper per monitor, low memory
 Static-Space sets a different photo or looping, muted video on each monitor
 of a GNOME on X11 desktop. Photo-only setups leave no process running; video
 pauses when covered, locked, on battery or idle, and its player is stopped
 after a longer pause to free memory.
EOF

dpkg-deb --root-owner-group --build "$root" "$out/$name.deb" >/dev/null
(cd "$out" && sha256sum "$name.deb" >"$name.deb.sha256")
echo "$out/$name.deb"
