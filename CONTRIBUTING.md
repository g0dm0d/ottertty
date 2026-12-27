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
| `scripts/package-linux.sh` | builds the packages for Linux into `target/dist`: `.deb`, `.rpm`, `.pkg.tar.zst`, `.tar.gz`. Needs only Docker |
| `scripts/test-packages.sh` | installs those on Debian, Ubuntu, Fedora, openSUSE, Arch and Alpine in Docker and tries them |
| `scripts/linux-files.sh` | the menu entry, icon, completions and licenses; every kind of package uses it |
| `scripts/aur.sh` | prepares the AUR packages from a published release |
| `scripts/release-macos.sh` | builds a signed and notarized disk image and a Homebrew cask |
| `scripts/make-icon.sh`, `scripts/make-icon-font.py` | rebuild the icon and the font with icons |

## Releasing

1. Set `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and commit.
2. `git tag v0.1.0 && git push origin main v0.1.0`, with that version.

[release.yml](.github/workflows/release.yml) runs the tests, builds the disk image, the packages for Linux and the flake, installs the packages on the systems they are for, and publishes them. Started by hand in the Actions tab, it builds without publishing. It has no certificate, so that disk image isn't signed; `scripts/release-macos.sh` does that on a Mac that has one.

After a release, `scripts/aur.sh` on Arch writes `ottertty` and `ottertty-bin` for the AUR into `target/aur`. Push each to `ssh://aur@aur.archlinux.org/NAME.git`.

When `libghostty-vt` in `Cargo.toml` changes, so do the hashes in `nix/package.nix` and `packaging/aur/ottertty/PKGBUILD`. A new Zig goes into `packaging/linux/Dockerfile` and both workflows. `nix flake update` brings a newer nixpkgs.

There is no AppImage, Flatpak or Snap on purpose: an AppImage unmounts its files when the window closes, while the server must go on, and the other two would lock the shells in panes into a sandbox.
