#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Linux ]]; then
    echo 'Run this script on Linux.' >&2
    exit 1
fi

arch=$(uname -m)
case "$arch" in
    x86_64)
        deb_arch=amd64
        tool_hash=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
        runtime_hash=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64)
        deb_arch=arm64
        tool_hash=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
        runtime_hash=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
    *)
        echo "Unsupported Linux architecture: $arch" >&2
        exit 1
        ;;
esac

output=$(realpath -m -- "${1:-target/linux}")
cd "$(dirname "$0")/.."
metadata=$(cargo metadata --locked --no-deps --format-version 1)
target_dir=$(jq -er '.target_directory' <<< "$metadata")
version=$(jq -er '.packages[] | select(.name == "joytext") | .version' <<< "$metadata")
JOYTEXT_PACKAGED=1 cargo build --locked --release
binary="$target_dir/release/joytext"
mkdir -p "$output"
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT

appdir="$stage/JoyText.AppDir"
app_id=io.github.willmove.joytext
install -Dm755 "$binary" "$appdir/usr/bin/joytext"
install -Dm644 "packaging/linux/$app_id.desktop" "$appdir/usr/share/applications/$app_id.desktop"
install -Dm644 assets/joytext.png "$appdir/usr/share/icons/hicolor/1024x1024/apps/$app_id.png"
install -Dm644 assets/joytext-window.png "$appdir/usr/share/icons/hicolor/128x128/apps/$app_id.png"
install -Dm644 packaging/THIRD-PARTY-NOTICES.md "$appdir/usr/share/doc/joytext/copyright"
desktop-file-validate "$appdir/usr/share/applications/$app_id.desktop"

# Reuse the installed desktop entry and icon in the AppDir root.
install -m755 packaging/linux/AppRun "$appdir/AppRun"
ln -s "usr/share/applications/$app_id.desktop" "$appdir/$app_id.desktop"
ln -s "usr/share/icons/hicolor/1024x1024/apps/$app_id.png" "$appdir/$app_id.png"
ln -s "$app_id.png" "$appdir/.DirIcon"
(
    cd "$stage"
    tool="appimagetool-$arch.AppImage"
    runtime="runtime-$arch"
    curl -fsSL --retry 3 -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/1.9.1/$tool"
    curl -fsSL --retry 3 -o "$runtime" "https://github.com/AppImage/type2-runtime/releases/download/20251108/$runtime"
    printf '%s  %s\n' "$tool_hash" "$tool" "$runtime_hash" "$runtime" | sha256sum -c -
    chmod +x "$tool"
    ARCH="$arch" "./$tool" --appimage-extract-and-run --runtime-file "$runtime" \
        "$appdir" "$output/JoyText-linux-$arch.AppImage"
)

debroot="$stage/deb-root"
mkdir -p "$debroot/DEBIAN" "$stage/debian"
cp -a "$appdir/usr" "$debroot/"
# dpkg-shlibdeps finds the minimum versions of the libraries linked by the executable.
# Winit also loads keyboard/display libraries dynamically, so list those explicitly.
cat > "$stage/debian/control" <<'CONTROL'
Source: joytext
Section: editors
Priority: optional
Maintainer: JoyText contributors <12906684+willmove@users.noreply.github.com>

Package: joytext
Architecture: any
Description: Native desktop text editor
CONTROL
deps=$(cd "$stage" && dpkg-shlibdeps -O "$debroot/usr/bin/joytext")
cat > "$debroot/DEBIAN/control" <<CONTROL
Package: joytext
Version: $version
Section: editors
Priority: optional
Architecture: $deb_arch
Maintainer: JoyText contributors <12906684+willmove@users.noreply.github.com>
Depends: ${deps#shlibs:Depends=}, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libx11-6, libxcursor1, libxi6, libxrandr2
Recommends: fonts-dejavu-core, fonts-noto-cjk, fonts-noto-color-emoji, xdg-desktop-portal
Homepage: https://github.com/willmove/joytext
Description: Native desktop text editor
 JoyText is a CPU-rendered editor for text, Markdown, and source code.
CONTROL
dpkg-deb --root-owner-group --build "$debroot" "$output/JoyText-linux-$arch.deb"
install -m644 packaging/THIRD-PARTY-NOTICES.md "$stage/THIRD-PARTY-NOTICES.md"
tar -czf "$output/JoyText-linux-$arch.tar.gz" \
    -C "$target_dir/release" joytext -C "$stage" THIRD-PARTY-NOTICES.md
