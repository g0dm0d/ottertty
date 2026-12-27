#!/bin/sh
# Installs the packages in target/dist on the systems they are for, in Docker, and starts a program there.
# On Debian, Ubuntu and Fedora it also opens the window on a virtual screen and looks whether it draws.
#
#   scripts/test-packages.sh [NAME...]     # such as debian; without one, all at the same time
set -eu
cd "$(dirname "$0")/.."
dist=$PWD/target/dist
arch=$(uname -m)

# Everything the window links or loads must be there, and the server must run a program.
check='
set -eu
app=$(command -v ottertty-app)
if ldd "$app" | grep "not found"; then exit 1; fi
for lib in libwayland-client.so.0 libwayland-egl.so.1 libvulkan.so.1 libEGL.so.1; do
  ldconfig -p | grep -q "$lib" || { echo "$lib is missing" >&2; exit 1; }
done
'
server='
# The socket is in XDG_RUNTIME_DIR. The window has to find this server, not start another one.
export HOME=/tmp/home SHELL=/bin/sh XDG_RUNTIME_DIR=/tmp/runtime
mkdir -p "$HOME"; mkdir -p -m 700 "$XDG_RUNTIME_DIR"
ottertty --version
ottertty new test
test "$(ottertty run --wait -s test -- echo it-runs | grep -c it-runs)" -ge 1
'
window='
export DISPLAY=:9
Xvfb :9 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 1
# With OpenGL: the Vulkan that Debian 12 and Ubuntu 22.04 have for computers without a graphics card shows only black.
VK_DRIVER_FILES=/none VK_ICD_FILENAMES=/none timeout 40 ottertty-app test >/tmp/window 2>&1 &
colors=0
for i in $(seq 30); do
  sleep 1
  id=$(xwininfo -root -tree | sed -n "s/^ *\(0x[0-9a-f]*\) .*(\"ottertty\" \"ottertty\").*/\1/p" | head -1)
  [ -n "$id" ] && import -window "$id" /tmp/window.png 2>/dev/null || continue
  colors=$(identify -format %k /tmp/window.png)
  [ "$colors" -le 50 ] || break
done
# Text with smooth edges has many colors, and an empty window has one.
[ "$colors" -gt 50 ] || { cat /tmp/window; echo "the window shows nothing" >&2; exit 1; }
echo "the window shows $colors colors"
'
clean='ottertty server stop --force >/dev/null 2>&1 || true'

run() { docker run --rm --init -v "$dist:/dist:ro" "$1" sh -c "$2"; }
tools="xvfb x11-utils imagemagick fonts-dejavu-core"
deb="export DEBIAN_FRONTEND=noninteractive; apt-get update -qq
apt-get install -y -qq /dist/ottertty_*.deb $tools >/dev/null 2>&1 || apt-get install -y /dist/ottertty_*.deb $tools"
one() {
  case "$1" in
    ubuntu-22.04) run ubuntu:22.04 "$deb; $check $server $window $clean" ;;
    debian) run debian:12 "$deb; $check $server $window $clean" ;;
    ubuntu) run ubuntu:26.04 "$deb; $check $server $window $clean" ;;
    fedora) run fedora:latest "dnf install -y -q /dist/ottertty-*.rpm xorg-x11-server-Xvfb xwininfo ImageMagick dejavu-sans-mono-fonts >/dev/null; $check $server $window $clean" ;;
    opensuse) run opensuse/tumbleweed "zypper -qn install --allow-unsigned-rpm /dist/ottertty-*.rpm >/dev/null; $check $server $clean" ;;
    arch) run archlinux:latest "pacman -Syu --noconfirm >/dev/null 2>&1; pacman -U --noconfirm /dist/ottertty-*.pkg.tar.zst >/dev/null; $check $server $clean" ;;
    # No glibc: only the server and the commands.
    alpine) run alpine:latest "tar -xzf /dist/ottertty-*-linux-*.tar.gz -C /usr/local --strip-components=1; $server $clean" ;;
    *) echo "unknown system $1" >&2; return 2 ;;
  esac
}

if [ $# -eq 0 ]; then
  set -- ubuntu-22.04 debian ubuntu fedora opensuse alpine
  # Arch itself is only for x86_64.
  [ "$arch" != x86_64 ] || set -- "$@" arch
fi
logs=$(mktemp -d)
trap 'rm -r "$logs"' EXIT
for name; do
  (one "$name" > "$logs/$name" 2>&1 && touch "$logs/$name.ok") &
done
wait
failed=
for name; do
  if [ -e "$logs/$name.ok" ]; then echo "ok      $name $(grep "window shows" "$logs/$name" || true)"; else failed=1; echo "FAILED  $name"; sed 's/^/        /' "$logs/$name"; fi
done
[ -z "$failed" ]
