#!/usr/bin/env bash
# Biên dịch bản phát hành rồi đóng gói thành .deb và .tar.gz trong target/dist.
#
#   package.sh          nhân WebKitGTK của hệ thống
#   package.sh --cef    kèm nhân Chromium để chạy tiện ích Manifest V3
set -euo pipefail
cd "$(dirname "$0")/../.."

package=oxide
other=oxide-cef
features=()
if [[ "${1:-}" == --cef ]]; then
    package=oxide-cef
    other=oxide
    features=(--features cef)
fi
cargo build --release --locked "${features[@]}"
version=$(target/release/oxide --version | cut -d' ' -f2)
# Bản glibc mới nhất mà tệp chạy cần; thiếu điều kiện này gói vẫn cài được trên máy quá cũ.
glibc=$(objdump -T target/release/oxide | grep -oE 'GLIBC_2\.[0-9]+' | sort -uV | tail -n1 | cut -d_ -f2)
architecture=$(dpkg --print-architecture)
name="${package}_${version}_${architecture}"
dist=target/dist
stage="$dist/$name"

rm -rf "$stage"
install -Dm644 packaging/linux/oxide.desktop "$stage/usr/share/applications/oxide.desktop"
if [[ $package == oxide-cef ]]; then
    # Chromium tìm thư viện và tài nguyên của nó ở cạnh tệp chạy.
    library="$stage/usr/lib/oxide"
    install -Dm755 target/release/oxide "$library/oxide"
    for file in libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json \
        icudtl.dat v8_context_snapshot.bin resources.pak \
        chrome_100_percent.pak chrome_200_percent.pak CREDITS.html; do
        install -m644 "target/release/$file" "$library/$file"
    done
    strip --strip-unneeded "$library"/*.so*
    cp -r target/release/locales "$library/locales"
    mkdir -p "$stage/usr/bin"
    ln -s ../lib/oxide/oxide "$stage/usr/bin/oxide"
    sed -i 's|^Exec=oxide|Exec=env GDK_BACKEND=x11 oxide --engine cef|' \
        "$stage/usr/share/applications/oxide.desktop"
else
    install -Dm755 target/release/oxide "$stage/usr/bin/oxide"
fi
install -Dm644 packaging/icon.svg "$stage/usr/share/icons/hicolor/scalable/apps/oxide.svg"
for size in 256 512; do
    install -Dm644 "packaging/icon-$size.png" \
        "$stage/usr/share/icons/hicolor/${size}x${size}/apps/oxide.png"
done
tar -C "$stage" --owner=0 --group=0 -czf "$dist/$name.tar.gz" usr

extra=
if [[ $package == oxide-cef ]]; then
    extra=", libnss3, libasound2t64 | libasound2, libgbm1, libx11-6"
fi
mkdir -p "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: $package
Version: $version
Architecture: $architecture
Maintainer: Oxide <noreply@localhost>
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libdbus-1-3, libc6 (>= $glibc)$extra
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-libav, gnome-keyring | kwalletmanager
Provides: www-browser
Conflicts: $other
Replaces: $other
Section: web
Priority: optional
Description: Trình duyệt web nhẹ RAM
 Cho thẻ không dùng ngủ đông để trả lại bộ nhớ, chặn quảng cáo ngay từ tầng mạng
 và chuyển dữ liệu từ Google Chrome bằng một cú bấm.
CONTROL
dpkg-deb --root-owner-group --build "$stage" "$dist/$name.deb"
rm -rf "$stage"
ls -lh "$dist"/"$name".*
