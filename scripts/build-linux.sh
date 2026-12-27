#!/bin/sh
# Builds a static `ottertty` for Linux, on macOS or Linux, with Zig as the C compiler and linker.
# It needs no libraries on the host, so one file also runs on NixOS or Alpine.
#
#   scripts/build-linux.sh [x86_64|aarch64]
#
# Prints the path of the program. Without the window: only the server and the commands.
set -eu
cd "$(dirname "$0")/.."
arch=${1:-x86_64}
case "$arch" in x86_64 | aarch64) ;; *) echo "x86_64 or aarch64, not $arch" >&2; exit 2 ;; esac
target=$arch-unknown-linux-musl
# Without rustup, as in Nix, cargo must already have the standard library for that target.
if command -v rustup >/dev/null; then
  # Not Homebrew's own cargo, which may come first and has no standard library for Linux.
  PATH=$(dirname "$(rustup which cargo)"):$PATH
  export PATH
  rustup target add "$target" >&2
fi

tools=$(mktemp -d)
trap 'rm -r "$tools"' EXIT
for tool in cc c++; do
  # rustc and cc-rs name the target their own way; Zig gets its own.
  # Zig's linker has no workaround for the fault of early Cortex-A53 chips (Raspberry Pi 3).
  cat > "$tools/$tool" <<END
#!/bin/sh
for a; do shift; case "\$a" in --target=* | *--fix-cortex-a53-843419) ;; *) set -- "\$@" "\$a" ;; esac; done
exec zig $tool -target $arch-linux-musl "\$@"
END
done
printf '#!/bin/sh\nexec zig ar "$@"\n' > "$tools/ar"
chmod +x "$tools"/*

lower=${arch}_unknown_linux_musl
upper=$(echo "$lower" | tr '[:lower:]' '[:upper:]')
env "CC_$lower=$tools/cc" "CXX_$lower=$tools/c++" "AR_$lower=$tools/ar" \
  "CARGO_TARGET_${upper}_LINKER=$tools/cc" "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-self-contained=no" \
  cargo build --release --locked -p ottertty-cli --target "$target" >&2
echo "${CARGO_TARGET_DIR:-target}/$target/release/ottertty"
