#!/bin/sh
# Prepares the packages for the AUR from a release that is published. Runs on Arch.
#
#   scripts/aur.sh [VERSION]     # the one in Cargo.toml by default
#
# Writes target/aur/ottertty and target/aur/ottertty-bin, each with a PKGBUILD and a .SRCINFO to push to
# ssh://aur@aur.archlinux.org/NAME.git. Try one first with `makepkg -si` in its folder.
set -eu
cd "$(dirname "$0")/.."
version=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
url=https://github.com/g0dm0d/ottertty
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
curl -fsSLo "$work/sums" "$url/releases/download/v$version/SHA256SUMS"
curl -fsSLo "$work/source" "$url/archive/refs/tags/v$version.tar.gz"
source=$(sha256sum "$work/source" | cut -d' ' -f1)
sum() {
  awk -v file="ottertty-$version-linux-$1.tar.gz" '$2 == file { print $1; ok = 1 } END { exit !ok }' "$work/sums" ||
    { echo "the release has no package for $1" >&2; return 1; }
}
x86_64=$(sum x86_64)
aarch64=$(sum aarch64)
for name in ottertty ottertty-bin; do
  out=target/aur/$name
  mkdir -p "$out"
  sed -e '/^# A template: /d' -e "s/@VERSION@/$version/" -e "s/@SOURCE@/$source/" \
    -e "s/@X86_64@/$x86_64/" -e "s/@AARCH64@/$aarch64/" "packaging/aur/$name/PKGBUILD" > "$out/PKGBUILD"
  (cd "$out" && makepkg --printsrcinfo > .SRCINFO)
  echo "$out"
done
