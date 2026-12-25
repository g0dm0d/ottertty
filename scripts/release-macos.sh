#!/bin/sh
# Builds target/ottertty-VERSION-ARCH.dmg and the Homebrew cask for it.
#
#   SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=ottertty scripts/release-macos.sh OWNER
#
# OWNER is the GitHub account the release goes to. The profile comes from `xcrun notarytool store-credentials`.
# --unsigned instead of the two variables tries everything but Apple's part. It publishes nothing.
set -eu
unsigned=
[ "${1-}" = --unsigned ] && { unsigned=1; shift; }
owner=${1:?"usage: $0 [--unsigned] OWNER"}
cd "$(dirname "$0")/.."
if [ -z "$unsigned" ]; then
  : "${SIGN_IDENTITY:?a Developer ID Application certificate}" "${NOTARY_PROFILE:?a profile of notarytool}"
  [ -z "$(git status --porcelain)" ] || { echo "there are changes that are not committed" >&2; exit 1; }
else
  unset SIGN_IDENTITY
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
dmg=target/ottertty-$version-$arch.dmg
scripts/bundle-macos.sh --dmg
if [ -z "$unsigned" ]; then
  xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY_PROFILE" --wait
  # The ticket goes into the image, so it opens without a network too.
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose "$dmg"
fi
sum=$(shasum -a 256 "$dmg" | cut -d' ' -f1)
cat > target/ottertty.rb <<CASK
cask "ottertty" do
  version "$version"
  sha256 "$sum"

  url "https://github.com/$owner/ottertty/releases/download/v#{version}/ottertty-#{version}-$arch.dmg"
  name "ottertty"
  desc "Terminal multiplexer that keeps programs running and shows what agents do"
  homepage "https://github.com/$owner/ottertty"

  depends_on arch: :$([ "$arch" = arm64 ] && echo arm64 || echo x86_64)
  depends_on macos: ">= :big_sur"

  app "ottertty.app"
  binary "#{appdir}/ottertty.app/Contents/MacOS/ottertty"

  zap trash: [
    "~/.config/ottertty",
    "~/Library/Application Support/ottertty",
  ]
end
CASK
echo "$dmg"
echo target/ottertty.rb
