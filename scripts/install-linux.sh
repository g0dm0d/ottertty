#!/bin/sh
# Builds ottertty with its window for this Linux computer and installs it for this user:
# the programs into ~/.local/bin, a menu entry and the icon into ~/.local/share.
#
#   scripts/install-linux.sh [--prefix DIR]     # DIR instead of ~/.local
#   scripts/install-linux.sh --uninstall [--prefix DIR]
#
# Needs rustup, Zig 0.17 and the headers of fontconfig, wayland, xkbcommon-x11 and x11-xcb.
set -eu
cd "$(dirname "$0")/.."
prefix=$HOME/.local
uninstall=
while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) prefix=$2; shift 2 ;;
    --uninstall) uninstall=1; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done
bin=$prefix/bin
apps=$prefix/share/applications
icons=$prefix/share/icons/hicolor/scalable/apps

if [ -n "$uninstall" ]; then
  rm -f "$bin/ottertty" "$bin/ottertty-app" "$apps/ottertty.desktop" "$icons/ottertty.svg"
  echo "removed ottertty from $prefix"
  exit 0
fi

cargo build --release --locked -p ottertty-cli -p ottertty-app
target=${CARGO_TARGET_DIR:-target}/release

mkdir -p "$bin" "$apps" "$icons"
# The window finds the server's program next to its own.
install -m 755 "$target/ottertty" "$target/ottertty-app" "$bin/"
install -m 644 assets/icon.svg "$icons/ottertty.svg"
cat > "$apps/ottertty.desktop" <<END
[Desktop Entry]
Type=Application
Name=ottertty
GenericName=Terminal
Comment=Terminal multiplexer whose programs outlive the window
Exec=$bin/ottertty-app
Icon=ottertty
Terminal=false
Categories=System;TerminalEmulator;
Keywords=terminal;shell;multiplexer;agents;
StartupWMClass=ottertty
END
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$prefix/share/icons/hicolor" 2>/dev/null || true

echo "installed into $bin"
case ":$PATH:" in *":$bin:"*) ;; *) echo "$bin is not in PATH: add it to use the ottertty command" ;; esac
