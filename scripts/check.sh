#!/usr/bin/env bash
# Chạy đủ các lệnh kiểm tra của dự án, dừng ở lỗi đầu tiên, chỉ in phần cần đọc.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
log=$(mktemp)
trap 'rm -f "$log"' EXIT

run() {
    if ! "$@" > "$log" 2>&1; then
        echo "STATUS: FAIL"
        echo "Lệnh: $*"
        grep -E -A6 '^(error|warning)|^Diff in|panicked at|^test .* FAILED|^failures:' "$log" | head -25 > "$log.short"
        if [[ -s $log.short ]]; then cat "$log.short"; else tail -25 "$log"; fi
        rm -f "$log.short"
        exit 1
    fi
}

run cargo fmt --all --check
run cargo clippy --workspace --all-targets --color never -- -D warnings
run cargo clippy --workspace --all-targets --color never --features browser-ui/cef-check -- -D warnings
run cargo test --workspace --color never
echo "STATUS: PASS"
