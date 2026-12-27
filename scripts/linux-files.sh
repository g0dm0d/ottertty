#!/bin/sh
# Puts everything but the programs below PREFIX/share: menu entry, icon, completions, licenses.
# Every way to install ottertty on Linux uses it, so that all of them have the same files.
#
#   scripts/linux-files.sh PREFIX OTTERTTY     # OTTERTTY runs here and prints its completions
#   scripts/linux-files.sh --uninstall PREFIX
set -eu
if [ "${1-}" = --uninstall ]; then
  share=${2:?PREFIX is missing}/share
  rm -f "$share/applications/ottertty.desktop" "$share/icons/hicolor/scalable/apps/ottertty.svg" \
    "$share/metainfo/dev.ottertty.ottertty.metainfo.xml" "$share/bash-completion/completions/ottertty" \
    "$share/zsh/site-functions/_ottertty" "$share/fish/vendor_completions.d/ottertty.fish" \
    "$share/licenses/ottertty/LICENSE" "$share/licenses/ottertty/LICENSE.icons"
  rmdir "$share/licenses/ottertty" 2>/dev/null || true
  exit 0
fi
share=${1:?PREFIX is missing}/share
program=${2:?OTTERTTY is missing}
root=$(cd "$(dirname "$0")/.." && pwd)
put() { mkdir -p "$(dirname "$2")"; install -m 644 "$1" "$2"; }
put "$root/packaging/linux/ottertty.desktop" "$share/applications/ottertty.desktop"
put "$root/packaging/linux/dev.ottertty.ottertty.metainfo.xml" "$share/metainfo/dev.ottertty.ottertty.metainfo.xml"
put "$root/assets/icon.svg" "$share/icons/hicolor/scalable/apps/ottertty.svg"
put "$root/LICENSE" "$share/licenses/ottertty/LICENSE"
put "$root/crates/ottertty-app/fonts/LICENSE" "$share/licenses/ottertty/LICENSE.icons"
completion() {
  mkdir -p "$(dirname "$2")"
  "$program" completions "$1" > "$2"
  chmod 644 "$2"
}
completion bash "$share/bash-completion/completions/ottertty"
completion zsh "$share/zsh/site-functions/_ottertty"
completion fish "$share/fish/vendor_completions.d/ottertty.fish"
