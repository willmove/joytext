#!/bin/bash
set -euo pipefail

if [[ $(uname -s) != Darwin ]]; then
    echo 'Run this script on macOS.' >&2
    exit 1
fi

cd "$(dirname "$0")/.."
metadata=$(cargo metadata --locked --no-deps --format-version 1)
target_dir=$(plutil -extract target_directory raw -o - - <<< "$metadata")
version=$(plutil -extract packages.0.version raw -o - - <<< "$metadata")
output_dir="$target_dir/macos"
case ${1:-} in
    '') target=$(rustc -vV | sed -n 's/^host: //p') ;;
    arm64) target=aarch64-apple-darwin; output_dir="$output_dir/arm64" ;;
    x86_64) target=x86_64-apple-darwin; output_dir="$output_dir/x86_64" ;;
    *) echo "Usage: $0 [arm64|x86_64]" >&2; exit 1 ;;
esac
JOYTEXT_PACKAGED=1 cargo build --locked --release --target "$target"

mkdir -p "$output_dir"
stage=$(mktemp -d "$output_dir/.joytext.XXXXXX")
trap 'rm -rf "$stage"' EXIT
contents="$stage/JoyText.app/Contents"
iconset="$stage/JoyText.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$iconset"
install -m 755 "$target_dir/$target/release/joytext" "$contents/MacOS/joytext"
cp packaging/macos/Info.plist "$contents/Info.plist"
install -m 644 packaging/THIRD-PARTY-NOTICES.md "$contents/Resources/THIRD-PARTY-NOTICES.md"
plutil -insert CFBundleShortVersionString -string "$version" "$contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$contents/Info.plist"

for size in 16 32 128 256 512; do
    name="icon_${size}x${size}"
    sips -z "$size" "$size" assets/joytext.png --out "$iconset/$name.png" >/dev/null
    retina=$((size * 2))
    sips -z "$retina" "$retina" assets/joytext.png --out "$iconset/$name@2x.png" >/dev/null
done
iconutil -c icns -o "$contents/Resources/JoyText.icns" "$iconset"
codesign --force --sign - "$stage/JoyText.app"
codesign --verify --strict "$stage/JoyText.app"

bundle="$output_dir/JoyText.app"
rm -rf "$bundle"
mv "$stage/JoyText.app" "$bundle"
printf '%s\n' "$bundle"
