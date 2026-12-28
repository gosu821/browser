# Oxide

Trình duyệt web viết bằng Rust, ưu tiên ít RAM và chuyển dữ liệu từ Google Chrome. Giao diện, chú thích trong code và thông điệp commit viết bằng tiếng Việt. Trên giao diện, "tab" gọi là "thẻ".

## Quy trình bắt buộc

@AGENTS.md

Đánh giá quy mô tác vụ theo "Routing Gate" trong `AGENTS.md` rồi mới gọi subagent trong `.claude/agents/`: việc nhỏ xử lý trực tiếp hoặc `editor` → `tester`; việc vừa thêm `searcher`; việc lớn, phức tạp, liên quan bảo mật hoặc `/pipeline <yêu cầu>` chạy đủ `searcher` → `planner` → `editor` → `tester` → `reviewer`.

## Cấu trúc workspace

| Crate | Nội dung |
|---|---|
| `browser-ui` | Chương trình `oxide`: cửa sổ, menu, giao diện HTML trong `assets/` |
| `browser-core` | Thẻ, điều hướng, tải xuống, phiên, ẩn danh |
| `browser-engine` | `WebEngineTrait`; `wry_backend` mặc định, `cef_backend` sau feature `cef` |
| `browser-store` | SQLite nội bộ và kho khóa |
| `memory-guard` | Ngủ đông thẻ, đo RAM, chặn quảng cáo |
| `chrome-migrator` | Tìm hồ sơ, giải mã và nhập dữ liệu Chrome |
| `extension-bridge` | Đọc manifest, `.crx`, cầu nối `chrome.*` |

- Chiều phụ thuộc: `browser-ui` → `browser-core` → các crate còn lại. `browser-core` chỉ biết `WebEngineTrait`, không gọi thẳng wry hay CEF.
- Phiên bản thư viện dùng chung và phiên bản sản phẩm nằm ở `Cargo.toml` gốc.
- Cấm `TODO`, `unimplemented!()`, hàm rỗng và dữ liệu giả.
- Không tìm cách vượt App-Bound Encryption (dữ liệu `v20`) của Chrome; hướng người dùng sang nhập từ tệp.

## Kiểm tra

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features browser-ui/cef-check -- -D warnings
cargo test --workspace
```

`cef-check` kiểm tra kiểu phần CEF mà không tải Chromium. Linux cần `libwebkit2gtk-4.1-dev` và `libgtk-3-dev`.

## Phát hành

1. Đổi `version` trong `Cargo.toml` gốc, chạy `cargo check` để cập nhật `Cargo.lock`.
2. Viết `packaging/release-notes/<version>.md`, rồi commit.
3. Đẩy lên `main`. Thấy chưa có tag `v<version>`, `.github/workflows/release.yml` biên dịch cho Windows, macOS, Linux bằng các script trong `packaging/`, tạo `SHA256SUMS.txt`, tạo tag và đăng lên tab Releases. Không cần đẩy tag bằng tay.

Đã có tag thì đẩy lên `main` không phát hành gì. Chạy tay workflow trên một nhánh chỉ tạo artifact, không đăng.
