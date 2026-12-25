#!/bin/sh
# Builds target/ottertty.app, signed for this machine only, or with the certificate $SIGN_IDENTITY names.
#
#   --install   also puts it where ottertty.app is already, or else into /Applications.
#               macOS allows notifications only from there or ~/Applications.
#   --dmg       also builds target/ottertty-VERSION-ARCH.dmg, to drag it from into Applications. Needs uv.
set -eu
case "${1-}" in
  "" | --install | --dmg) ;;
  *) echo "usage: $0 [--install | --dmg]" >&2; exit 2 ;;
esac
goal=${1-} sign=${SIGN_IDENTITY:--}
cd "$(dirname "$0")/.."
need() { command -v "$1" > /dev/null || { echo "$1 is missing: $2" >&2; exit 1; }; }
need rustup "https://rustup.rs"
need zig "brew install zig"
[ "$goal" != --dmg ] || need uv "brew install uv"
# Not Homebrew's own cargo, which may come first.
PATH=$(dirname "$(rustup which cargo)"):$PATH
export PATH
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# macOS asks in the name of the app when a program in a pane wants one of these, and refuses without a text.
mkdir -p target
cat > target/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.ottertty.ottertty</string>
  <key>CFBundleName</key><string>ottertty</string>
  <key>CFBundleExecutable</key><string>ottertty-app</string>
  <key>CFBundleIconFile</key><string>ottertty</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key><string>A program in ottertty wants to control other apps.</string>
  <key>NSAudioCaptureUsageDescription</key><string>A program in ottertty wants to record the system's sound.</string>
  <key>NSBluetoothAlwaysUsageDescription</key><string>A program in ottertty wants to use Bluetooth.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>A program in ottertty wants to use your calendars.</string>
  <key>NSCameraUsageDescription</key><string>A program in ottertty wants to use the camera.</string>
  <key>NSContactsUsageDescription</key><string>A program in ottertty wants to use your contacts.</string>
  <key>NSLocalNetworkUsageDescription</key><string>A program in ottertty wants to reach devices in your network.</string>
  <key>NSLocationUsageDescription</key><string>A program in ottertty wants to know where you are.</string>
  <key>NSMicrophoneUsageDescription</key><string>A program in ottertty wants to use the microphone.</string>
  <key>NSPhotoLibraryUsageDescription</key><string>A program in ottertty wants to use your photos.</string>
  <key>NSRemindersFullAccessUsageDescription</key><string>A program in ottertty wants to use your reminders.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>A program in ottertty wants to recognize speech.</string>
</dict>
</plist>
PLIST
# The server is a program of its own, and macOS asks in its name for what runs in panes. So it carries the
# same description as the app. The name of the file changes with its content, or cargo would not link again.
plist=$PWD/target/Info-$(cksum < target/Info.plist | cut -d' ' -f1).plist
mv target/Info.plist "$plist"
cargo build --release --locked -p ottertty-app
cargo rustc --release --locked -p ottertty-cli --bin ottertty -- -C "link-arg=-Wl,-sectcreate,__TEXT,__info_plist,$plist"

app=target/ottertty.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/hosts"
cp target/release/ottertty target/release/ottertty-app "$app/Contents/MacOS/"
cp assets/ottertty.icns "$app/Contents/Resources/"
cp "$plist" "$app/Contents/Info.plist"
# For "Install ottertty on HOST?": what the window puts on Linux computers.
for arch in x86_64 aarch64; do
  cp "$(scripts/build-linux.sh "$arch")" "$app/Contents/Resources/hosts/ottertty-linux-$arch"
done

id=dev.ottertty.ottertty
if [ "$sign" = - ]; then
  # macOS keeps a permission for whatever meets the "designated requirement". Without a certificate that is
  # the checksum of this one build, so every build would ask again, and two that run at once would take the
  # permission from each other all the time. The name alone stays the same.
  set -- --sign - --requirements "=designated => identifier \"$id\""
else
  set -- --sign "$sign" --options runtime --timestamp --entitlements scripts/ottertty.entitlements
fi
codesign --force --identifier "$id" "$@" "$app/Contents/MacOS/ottertty"
codesign --force --identifier "$id" "$@" "$app"

case "$goal" in
  --install)
    folder=/Applications
    [ ! -d "$HOME/Applications/ottertty.app" ] || folder=$HOME/Applications
    # Whole before the old one goes. A server that runs from the old one goes on.
    new=$folder/.ottertty-new.app
    rm -rf "$new"
    cp -R "$app" "$new"
    rm -rf "$folder/ottertty.app"
    mv "$new" "$folder/ottertty.app"
    app=$folder/ottertty.app
    ;;
  --dmg)
    dmg=target/ottertty-$version-$(uname -m).dmg
    rm -f "$dmg"
    uvx --from dmgbuild==2.0.0 dmgbuild -s scripts/dmg.py -D "app=$app" ottertty "$dmg" >&2
    [ "$sign" = - ] || codesign --sign "$sign" --timestamp "$dmg"
    app=$dmg
    ;;
esac
echo "$app"
