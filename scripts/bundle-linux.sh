#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Linux ]]; then
    echo 'Run this script on Linux.' >&2
    exit 1
fi

target=${2:-$(rustc -vV | sed -n 's/^host: //p')}
arch=${target%%-*}
appimage_arch=''
case "$target" in
    x86_64-unknown-linux-gnu)
        deb_arch=amd64
        appimage_arch=x86_64
        runtime_hash=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64-unknown-linux-gnu)
        deb_arch=arm64
        appimage_arch=aarch64
        runtime_hash=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
    i686-unknown-linux-gnu)
        deb_arch=i386
        appimage_arch=i686
        runtime_hash=e72ea0b140a0a16e680713238a6f30aad278b62c4ca17919c554864124515498
        ;;
    armv7-unknown-linux-gnueabihf)
        deb_arch=armhf
        appimage_arch=armhf
        runtime_hash=e9060d37577b8a29914ec12d8740add24e19ff29012fb1fa0f60daf62db0688d
        ;;
    riscv64gc-unknown-linux-gnu) arch=riscv64; deb_arch=riscv64 ;;
    powerpc64le-unknown-linux-gnu) deb_arch=ppc64el ;;
    s390x-unknown-linux-gnu) deb_arch=s390x ;;
    x86_64-unknown-linux-musl|aarch64-unknown-linux-musl) deb_arch='' ;;
    *)
        echo "Unsupported Linux target: $target" >&2
        exit 1
        ;;
esac

archive=JoyText-linux-$arch.tar.gz
if [[ $target == *-linux-musl ]]; then
    archive=JoyText-linux-musl-$arch.tar.gz
    # musl builds also load shared desktop libraries at runtime.
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=-crt-static"
fi

output=$(realpath -m -- "${1:-target/linux}")
cd "$(dirname "$0")/.."
metadata=$(cargo metadata --locked --no-deps --format-version 1)
target_dir=$(jq -er '.target_directory' <<< "$metadata")
version=$(jq -er '.packages[] | select(.name == "joytext") | .version' <<< "$metadata")
JOYTEXT_PACKAGED=1 cargo build --locked --release --target "$target"
binary="$target_dir/$target/release/joytext"
mkdir -p "$output"
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT

install -m755 "$binary" "$stage/joytext"
install -m644 packaging/THIRD-PARTY-NOTICES.md "$stage/THIRD-PARTY-NOTICES.md"
tar -czf "$output/$archive" -C "$stage" joytext THIRD-PARTY-NOTICES.md
if [[ -z $deb_arch ]]; then
    exit 0
fi

appdir="$stage/JoyText.AppDir"
app_id=io.github.willmove.joytext
install -Dm755 "$binary" "$appdir/usr/bin/joytext"
install -Dm644 "packaging/linux/$app_id.desktop" "$appdir/usr/share/applications/$app_id.desktop"
install -Dm644 assets/joytext.png "$appdir/usr/share/icons/hicolor/1024x1024/apps/$app_id.png"
install -Dm644 assets/joytext-window.png "$appdir/usr/share/icons/hicolor/128x128/apps/$app_id.png"
install -Dm644 packaging/THIRD-PARTY-NOTICES.md "$appdir/usr/share/doc/joytext/copyright"
desktop-file-validate "$appdir/usr/share/applications/$app_id.desktop"

if [[ -n $appimage_arch ]]; then
    # Use the host tool with the target runtime when cross-compiling.
    case "$(uname -m)" in
        x86_64) tool_arch=x86_64; tool_hash=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 ;;
        aarch64) tool_arch=aarch64; tool_hash=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158 ;;
        i[3-6]86) tool_arch=i686; tool_hash=7ad9ff47c203aae0149b18f6df9e3018b2e2f470ea644a0413e3ded39e9e3bdb ;;
        armv7l) tool_arch=armhf; tool_hash=42b61cba5495d8aaf418a5c9a015a49b85ad92efabcbd3c341f1540440e4e23d ;;
        *) echo 'No appimagetool for this build host.' >&2; exit 1 ;;
    esac
    install -m755 packaging/linux/AppRun "$appdir/AppRun"
    ln -s "usr/share/applications/$app_id.desktop" "$appdir/$app_id.desktop"
    ln -s "usr/share/icons/hicolor/1024x1024/apps/$app_id.png" "$appdir/$app_id.png"
    ln -s "$app_id.png" "$appdir/.DirIcon"
    (
        cd "$stage"
        tool="appimagetool-$tool_arch.AppImage"
        runtime="runtime-$appimage_arch"
        curl -fsSL --retry 3 -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/1.9.1/$tool"
        curl -fsSL --retry 3 -o "$runtime" "https://github.com/AppImage/type2-runtime/releases/download/20251108/$runtime"
        printf '%s  %s\n' "$tool_hash" "$tool" "$runtime_hash" "$runtime" | sha256sum -c -
        chmod +x "$tool"
        ARCH="$appimage_arch" "./$tool" --appimage-extract-and-run --runtime-file "$runtime" \
            "$appdir" "$output/JoyText-linux-$arch.AppImage"
    )
fi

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
deps=$(cd "$stage" && DEB_HOST_ARCH="$deb_arch" dpkg-shlibdeps -O "$debroot/usr/bin/joytext")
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
