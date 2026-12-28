#!/usr/bin/env bash
# Chạy trên macOS: biên dịch rồi tạo target/dist/Oxide.app và tệp .dmg.
#
# Mặc định ký tạm (ad-hoc): máy khác vẫn chạy được sau khi người dùng tự cho phép trong
# System Settings. Để không bị chặn, đặt CODESIGN_IDENTITY="Developer ID Application: ..."
# rồi gửi tệp .dmg đi công chứng.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Trùng với LSMinimumSystemVersion trong Info.plist.
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --release --locked
version=$(target/release/oxide --version | cut -d' ' -f2)
case $(uname -m) in
    arm64) architecture=arm64 ;;
    *) architecture=x64 ;;
esac
dist=target/dist
app="$dist/Oxide.app"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/oxide "$app/Contents/MacOS/oxide"
sed "s/@VERSION@/$version/" packaging/macos/Info.plist > "$app/Contents/Info.plist"

iconset=$(mktemp -d)/oxide.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" packaging/icon-512.png --out "$iconset/icon_${size}x${size}.png" > /dev/null
done
for size in 16 32 128 256; do
    double=$((size * 2))
    sips -z "$double" "$double" packaging/icon-512.png --out "$iconset/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/oxide.icns"

codesign --force --options runtime --entitlements packaging/macos/entitlements.plist \
    --sign "${CODESIGN_IDENTITY:--}" "$app"
codesign --verify --strict --verbose=2 "$app"

stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
image="$dist/Oxide-$version-macos-$architecture.dmg"
# hdiutil thỉnh thoảng báo "Resource busy" khi hệ thống đang quét tệp mới.
for attempt in 1 2 3; do
    if hdiutil create -volname Oxide -srcfolder "$stage" -ov -format UDZO "$image"; then
        break
    fi
    [[ $attempt -lt 3 ]] || exit 1
    sleep 5
done
rm -rf "$stage"
hdiutil verify "$image"
