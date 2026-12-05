#!/bin/sh
# Install, update or remove Static-Space on Linux (x86_64, GNOME on X11), for this user, no root.
#
#   curl -fsSL https://raw.githubusercontent.com/aiyu-ayaan/Static-Space/master/scripts/install-linux.sh | sh
#   ... | sh -s -- --channel alpha    alpha builds (and steadier ones); beta likewise
#   ... | sh -s -- --version 0.0.1    a specific release
#   ... | sh -s -- --uninstall        remove it (settings and wallpaper stay)
#   ... | sh -s -- --from-file PATH   install a local tarball
#
# The three programs go side by side into ~/.local/share/static-space/app (they find each other
# there), with a menu entry and a `static-space` command. Re-running it updates.
#
# POSIX sh: it is piped into whatever `sh` is, which on Debian and Ubuntu is dash.
set -eu

API="${STATIC_SPACE_RELEASES_URL:-https://api.github.com/repos/aiyu-ayaan/Static-Space/releases?per_page=100}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
# A subdirectory: the app keeps the applied wallpaper image in the directory above.
APP_DIR="$DATA_HOME/static-space/app"
BIN="$HOME/.local/bin/static-space"
DESKTOP_FILE="$DATA_HOME/applications/static-space.desktop"
AUTOSTART="$CONFIG_HOME/autostart/static-space.desktop"
ICONS="$DATA_HOME/icons/hicolor"
ICON_SIZES="16 24 32 48 64 128 256 512"
PROGRAMS="static-space static-spaced static-space-player"

CHANNEL=stable
VERSION=""
FROM_FILE=""
UNINSTALL=0

die() { printf 'error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --channel) CHANNEL="${2:?--channel needs a value}"; shift 2 ;;
    --version) VERSION="${2:?--version needs a value}"; VERSION="${VERSION#v}"; shift 2 ;;
    --from-file) FROM_FILE="${2:?--from-file needs a path}"; shift 2 ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h | --help) sed -n '2,9p' "$0" 2>/dev/null || true; exit 0 ;;
    *) die "unknown option: $1" ;;
  esac
done
case "$CHANNEL" in stable | beta | alpha) ;; *) die "--channel must be stable, beta or alpha" ;; esac
[ "$(id -u)" -ne 0 ] || die "run this as the user who will use Static-Space, not as root."

refresh_menus() {
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$DATA_HOME/applications" 2>/dev/null || true
}

if [ "$UNINSTALL" -eq 1 ]; then
  # The video daemon and players started from this install.
  command -v pkill >/dev/null 2>&1 && pkill -u "$(id -u)" -f "^$APP_DIR/static-space" 2>/dev/null || true
  # Only our own login entry and link.
  if [ -f "$AUTOSTART" ] && grep -qF "$APP_DIR/static-space" "$AUTOSTART"; then rm -f "$AUTOSTART"; fi
  if [ -L "$BIN" ] && [ "$(readlink "$BIN")" = "$APP_DIR/static-space" ]; then rm -f "$BIN"; fi
  rm -rf "$APP_DIR"
  rm -f "$DESKTOP_FILE" "$ICONS/scalable/apps/static-space.svg"
  for size in $ICON_SIZES; do rm -f "$ICONS/${size}x$size/apps/static-space.png"; done
  refresh_menus
  echo "Static-Space is removed. Its settings are kept in $CONFIG_HOME/static-space."
  exit 0
fi

case "$(uname -m)" in x86_64 | amd64) ;; *) die "Static-Space for Linux is built for x86_64 only; this machine is $(uname -m)." ;; esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM

if [ -n "$FROM_FILE" ]; then
  cp "$FROM_FILE" "$work/app.tar.gz" || die "cannot read $FROM_FILE"
  label="$(basename "$FROM_FILE")"
else
  if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL --retry 3 "$1"; }
    fetch_to() { curl -fL --retry 3 --progress-bar -o "$2" "$1"; }
  elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -qO- "$1"; }
    fetch_to() { wget -q --show-progress -O "$2" "$1"; }
  else
    die "curl or wget is needed to download Static-Space."
  fi

  echo "Looking up Static-Space releases..."
  releases="$(fetch "$API")" || die "could not reach GitHub. Try again in a while."
  # Every tarball URL as "<sort key> <version> <url>"; the newest is last after a sort. The key
  # orders by number, then alpha < beta < stable, then the pre-release number (plain `sort -V`
  # puts 0.0.1 before 0.0.1-alpha.1). A channel takes its own builds and every steadier one.
  newest="$(printf '%s\n' "$releases" | grep -oE 'https://[^"]*/static-space-[0-9][^"/]*-linux-x86_64\.tar\.gz' | sort -u |
    awk -v channel="$CHANNEL" -v want="$VERSION" '{
      v = $0; sub(/.*\/static-space-/, "", v); sub(/-linux-x86_64\.tar\.gz$/, "", v)
      if (v !~ /^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta)\.[0-9]+)?$/) next
      split(v, p, /[.-]/)
      stage = 2; n = 99999
      if (p[4] == "alpha") { stage = 0; n = p[5] } else if (p[4] == "beta") { stage = 1; n = p[5] }
      if (want != "" ? v != want : (stage == 0 && channel != "alpha") || (stage == 1 && channel == "stable")) next
      printf "%08d.%08d.%08d.%d.%08d %s %s\n", p[1], p[2], p[3], stage, n, v, $0
    }' | sort | tail -n 1)"
  [ -n "$newest" ] || die "no Linux build found for ${VERSION:-the $CHANNEL channel}. Try --channel alpha, or see the releases page."
  label="$(printf '%s' "$newest" | cut -d' ' -f2)"
  url="$(printf '%s' "$newest" | cut -d' ' -f3)"
  echo "Downloading Static-Space $label..."
  fetch_to "$url" "$work/app.tar.gz" || die "the download failed. Nothing was changed."
  sum="$(fetch "$url.sha256")" || die "could not download the checksum. Nothing was changed."
  [ "${sum%% *}" = "$(sha256sum "$work/app.tar.gz" | cut -d' ' -f1)" ] || die "the checksum does not match. Nothing was changed."
fi

mkdir "$work/x"
tar -xzf "$work/app.tar.gz" -C "$work/x" --strip-components=1 2>/dev/null || die "that is not a Static-Space tarball. Nothing was changed."
for program in $PROGRAMS; do
  [ "$(head -c 4 "$work/x/$program" 2>/dev/null | od -An -c | tr -d ' \n')" = '177ELF' ] || die "$program is missing or not a program. Nothing was changed."
done

mkdir -p "$APP_DIR"
for file in $PROGRAMS LICENSE README.md; do
  [ -f "$work/x/$file" ] || continue
  # Copy beside, then rename: a running copy keeps running from the old file until restarted.
  cp "$work/x/$file" "$APP_DIR/$file.part"
  mv -f "$APP_DIR/$file.part" "$APP_DIR/$file"
done
for program in $PROGRAMS; do chmod 755 "$APP_DIR/$program"; done

# Tarballs before 0.0.1-alpha.3 have no icons: keep the stock one for those.
icon=preferences-desktop-wallpaper
if [ -f "$work/x/icons/static-space.svg" ]; then
  icon=static-space
  mkdir -p "$ICONS/scalable/apps"
  cp "$work/x/icons/static-space.svg" "$ICONS/scalable/apps/static-space.svg"
  for size in $ICON_SIZES; do
    [ -f "$work/x/icons/static-space-$size.png" ] || continue
    mkdir -p "$ICONS/${size}x$size/apps"
    cp "$work/x/icons/static-space-$size.png" "$ICONS/${size}x$size/apps/static-space.png"
  done
fi

mkdir -p "$(dirname "$DESKTOP_FILE")"
cat >"$DESKTOP_FILE" <<ENTRY
[Desktop Entry]
Type=Application
Name=Static-Space
Comment=Photo and video wallpaper per monitor
Exec="$APP_DIR/static-space"
TryExec=$APP_DIR/static-space
Icon=$icon
StartupWMClass=static-space
Terminal=false
Categories=Utility;
ENTRY
refresh_menus

mkdir -p "$(dirname "$BIN")"
if [ ! -e "$BIN" ] || [ -L "$BIN" ]; then ln -sf "$APP_DIR/static-space" "$BIN"; fi

echo "Static-Space $label is installed: find it in your applications menu, or run 'static-space'."
missing="$(ldd "$APP_DIR/static-space" "$APP_DIR/static-space-player" 2>/dev/null | awk '/not found/ { print $1 }' | sort -u | tr '\n' ' ')"
if [ -n "$missing" ]; then
  echo "warning: missing libraries: $missing- on Ubuntu 24.04: sudo apt install libmpv2 libfontconfig1 libxkbcommon-x11-0" >&2
fi
# The window loads this one at run time, so ldd does not list it.
if command -v ldconfig >/dev/null 2>&1 || [ -x /sbin/ldconfig ]; then
  PATH="$PATH:/sbin" ldconfig -p | grep -q 'libxkbcommon-x11\.so' || echo "warning: install libxkbcommon-x11-0, which the window needs." >&2
fi
command -v zenity >/dev/null 2>&1 || echo "warning: install zenity, which the file dialog needs." >&2
