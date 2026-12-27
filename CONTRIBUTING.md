# Contributing

You need the tools named under [Build it yourself](README.md#build-it-yourself). On Linux also `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev`, or what your system calls them. How the parts fit together is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

```sh
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

CI runs the same on macOS and Linux.

| Script | |
|---|---|
| `scripts/bundle-macos.sh` | builds the app; `--install` installs it, `--dmg` makes a disk image |
| `scripts/install-linux.sh` | builds ottertty with its window for this Linux computer and installs it into `~/.local` |
| `scripts/build-linux.sh` | builds a static `ottertty` for Linux, on macOS too |
| `scripts/release-macos.sh` | builds a signed and notarized disk image and a Homebrew cask |
| `scripts/make-icon.sh`, `scripts/make-icon-font.py` | rebuild the icon and the font with icons |

## Releasing

1. Set `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and commit.
2. `git tag v0.1.0 && git push origin main v0.1.0`, with that version.

[release.yml](.github/workflows/release.yml) runs the tests, builds the disk image and the programs for Linux, and publishes them. Started by hand in the Actions tab, it builds without publishing. It has no certificate, so that disk image isn't signed; `scripts/release-macos.sh` does that on a Mac that has one.
