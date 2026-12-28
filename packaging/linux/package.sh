#!/usr/bin/env bash
# Biên dịch bản phát hành rồi đóng gói thành .deb và .tar.gz trong target/dist.
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo build --release --locked
version=$(target/release/oxide --version | cut -d' ' -f2)
architecture=$(dpkg --print-architecture)
name="oxide_${version}_${architecture}"
dist=target/dist
stage="$dist/$name"

rm -rf "$stage"
install -Dm755 target/release/oxide "$stage/usr/bin/oxide"
install -Dm644 packaging/linux/oxide.desktop "$stage/usr/share/applications/oxide.desktop"
install -Dm644 packaging/icon.svg "$stage/usr/share/icons/hicolor/scalable/apps/oxide.svg"
for size in 256 512; do
    install -Dm644 "packaging/icon-$size.png" \
        "$stage/usr/share/icons/hicolor/${size}x${size}/apps/oxide.png"
done
tar -C "$stage" --owner=0 --group=0 -czf "$dist/$name.tar.gz" usr

mkdir -p "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: oxide
Version: $version
Architecture: $architecture
Maintainer: Oxide <noreply@localhost>
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libc6
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-libav, gnome-keyring | kwalletmanager
Provides: www-browser
Section: web
Priority: optional
Description: Trình duyệt web nhẹ RAM
 Cho thẻ không dùng ngủ đông để trả lại bộ nhớ, chặn quảng cáo ngay từ tầng mạng
 và chuyển dữ liệu từ Google Chrome bằng một cú bấm.
CONTROL
dpkg-deb --root-owner-group --build "$stage" "$dist/$name.deb"
rm -rf "$stage"
ls -lh "$dist"/"$name".*
