#!/bin/sh
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
target=${CARGO_TARGET_DIR:-"$root/target"}
mkdir -p "$target"
target=$(cd "$target" && pwd)
if [ "$#" -eq 0 ]; then
    cargo build --release --locked -p droidpilot-desktop
    binary="$target/release/droidpilot-desktop"
else
    binary=$1
fi
test -x "$binary"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' desktop/Cargo.toml)
out="$target/packages"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

case "$(uname -s)" in
    Darwin)
        case "$(/usr/bin/lipo -archs "$binary")" in
            arm64) arch=arm64 ;;
            x86_64) arch=x86_64 ;;
            "arm64 x86_64"|"x86_64 arm64") arch=universal ;;
            *) echo "Unsupported macOS executable architecture" >&2; exit 1 ;;
        esac
        /usr/bin/lipo src-tauri/binaries/macos/adb -verify_arch arm64 x86_64
        app="$stage/DroidPilot.app/Contents"
        mkdir -p "$app/MacOS" "$app/Resources"
        install -m 755 "$binary" "$app/MacOS/droidpilot-desktop"
        install -m 644 src-tauri/icons/icon.icns "$app/Resources/DroidPilot.icns"
        /usr/bin/plutil -create xml1 "$app/Info.plist"
        set_value() { /usr/bin/plutil -insert "$1" -string "$2" "$app/Info.plist"; }
        set_value CFBundleExecutable droidpilot-desktop
        set_value CFBundleIdentifier com.gs.droidpilot
        set_value CFBundleName DroidPilot
        set_value CFBundlePackageType APPL
        set_value CFBundleIconFile DroidPilot.icns
        set_value CFBundleShortVersionString "$version"
        set_value CFBundleVersion "$version"
        set_value NSAppleEventsUsageDescription 'DroidPilot 需要通过访达将更新安装到应用程序目录。'
        /usr/bin/codesign --force --sign - "$stage/DroidPilot.app"
        /usr/bin/codesign --verify --strict "$stage/DroidPilot.app"
        file="$out/DroidPilot-$version-$arch.app.zip"
        /usr/bin/ditto -c -k --keepParent "$stage/DroidPilot.app" "$file"
        ;;
    Linux)
        arch=$(dpkg --print-architecture)
        case "$arch" in
            amd64) elf_machine="Advanced Micro Devices X86-64"; adb=src-tauri/binaries/linux/adb ;;
            arm64) elf_machine="AArch64"; adb=src-tauri/binaries/linux-arm64/adb ;;
            *) echo "Unsupported Linux package architecture: $arch" >&2; exit 1 ;;
        esac
        for program in "$binary" "$adb"; do
            LC_ALL=C readelf -h "$program" | grep -Eq "Machine: +${elf_machine}$" || {
                echo "Wrong $arch executable: $program" >&2; exit 1;
            }
        done
        pkg="$stage/package"
        install -Dm755 "$binary" "$pkg/usr/bin/droidpilot-desktop"
        install -Dm644 desktop/com.gs.droidpilot.desktop "$pkg/usr/share/applications/com.gs.droidpilot.desktop"
        install -Dm644 src-tauri/icons/128x128.png "$pkg/usr/share/icons/hicolor/128x128/apps/com.gs.droidpilot.png"
        mkdir -p "$pkg/DEBIAN" "$stage/debian"
        if [ "$arch" = arm64 ]; then
            install -Dm644 src-tauri/binaries/linux-arm64/copyright "$pkg/usr/share/doc/droidpilot/adb-copyright"
        fi
        printf 'Source: droidpilot\n\nPackage: droidpilot\nArchitecture: any\n' > "$stage/debian/control"
        deps=$(cd "$stage" && dpkg-shlibdeps -O -e"$pkg/usr/bin/droidpilot-desktop" -e"$root/$adb")
        deps=${deps#shlibs:Depends=}
        cat > "$pkg/DEBIAN/control" <<EOF
Package: droidpilot
Version: $version
Architecture: $arch
Maintainer: DroidPilot contributors
Depends: $deps, libvulkan1, libwayland-client0, libfontconfig1, pkexec
Recommends: xdg-desktop-portal, fonts-noto-cjk, android-sdk-platform-tools-common
Description: Android device manager, screen mirror and integrated ADB terminal
EOF
        file="$out/droidpilot_${version}_${arch}.deb"
        dpkg-deb --build --root-owner-group "$pkg" "$file"
        ;;
    *) echo "This script packages macOS and Debian-based Linux builds." >&2; exit 1 ;;
esac
printf '%s\n' "$file"
