#!/bin/sh
# Xuất biểu tượng từ icon.svg. Cần ImageMagick và librsvg; chỉ phải chạy lại khi đổi icon.svg.
set -eu
cd "$(dirname "$0")"
render() { convert -background none icon.svg -resize "$1x$1" -depth 8 "$2"; }
render 64 rgba:../crates/browser-ui/assets/icon-64.rgba
render 256 icon-256.png
render 512 icon-512.png
convert -background none icon.svg -define icon:auto-resize=256,64,48,32,16 icon.ico
