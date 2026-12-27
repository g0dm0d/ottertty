#!/bin/sh
# Builds the packages for Linux, for the kind of processor this computer has, into target/dist:
# .deb, .rpm, .pkg.tar.zst for Arch and a .tar.gz for everything else. Needs only Docker.
#
#   scripts/package-linux.sh
#   scripts/package-linux.sh --here    # without Docker; packaging/linux/Dockerfile says what that needs
#
# /usr/bin/ottertty in them is static, so that it also runs on whatever host the window installs it on.
# The one for the other kind of processor is in /usr/lib/ottertty/hosts.
set -eu
cd "$(dirname "$0")/.."
case "${1-}" in
  "")
    docker build -t ottertty-package -f packaging/linux/Dockerfile .
    # A folder of its own: what the system's own cargo built needs a newer C library.
    mkdir -p target/package
    exec docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/src/target/package/cargo \
      -e CARGO_TARGET_DIR=/src/target/package -v "$PWD:/src" -w /src ottertty-package scripts/package-linux.sh --here
    ;;
  --here) ;;
  *) echo "usage: $0 [--here]" >&2; exit 2 ;;
esac

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
case "$arch" in
  x86_64) ARCH=amd64 other=aarch64 ;;
  aarch64) ARCH=arm64 other=x86_64 ;;
  *) echo "no packages for $arch" >&2; exit 1 ;;
esac
export VERSION ARCH CARGO_PROFILE_RELEASE_STRIP=symbols

cargo build --release --locked -p ottertty-app
own=$(scripts/build-linux.sh "$arch")
host=$(scripts/build-linux.sh "$other")

name=ottertty-$VERSION-linux-$arch
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
STAGE=$work/$name
export STAGE
umask 022
mkdir -p "$STAGE/bin" "$STAGE/lib/ottertty/hosts"
install -m 755 "$own" "${CARGO_TARGET_DIR:-target}/release/ottertty-app" "$STAGE/bin/"
install -m 755 "$host" "$STAGE/lib/ottertty/hosts/ottertty-linux-$other"
scripts/linux-files.sh "$STAGE" "$STAGE/bin/ottertty"

dist=target/dist
mkdir -p "$dist"
rm -f "$dist"/ottertty[-_]*
tar -C "$work" --owner=0 --group=0 --numeric-owner --sort=name -czf "$dist/$name.tar.gz" "$name"
for kind in deb rpm archlinux; do
  nfpm package --config packaging/linux/nfpm.yaml --packager "$kind" --target "$dist/"
done
ls -l "$dist"
