# Oxide

Trình duyệt web viết bằng Rust, trải nghiệm giống Chrome, với hai mục tiêu: **dùng ít RAM** và **chuyển toàn bộ dữ liệu từ Google Chrome bằng một cú bấm**.

Mặc định Oxide dùng nhân hiển thị có sẵn của hệ điều hành (WebKitGTK, WebView2 hoặc WKWebView) nên tệp chạy chỉ khoảng 12 MB. Ai cần tiện ích Chrome đầy đủ có thể biên dịch thêm nhân Chromium (CEF).

## Tải bản dựng sẵn

Lấy gói cho Windows, macOS hoặc Linux ở trang [Releases](https://github.com/gosu821/browser/releases). Bản Windows và macOS chưa được ký số nên hệ điều hành sẽ cảnh báo ở lần mở đầu:

- Windows (SmartScreen): bấm **More info → Run anyway**.
- macOS: vào **System Settings → Privacy & Security → Open Anyway**.

## Tự biên dịch

Cần Rust 1.95 trở lên.

| Hệ điều hành | Cần có trước |
|---|---|
| Ubuntu, Debian | `sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev` |
| Windows 10, 11 | Visual Studio Build Tools (C++) và WebView2 Runtime (Windows 11 có sẵn) |
| macOS 14 trở lên | `xcode-select --install` |

```bash
cargo run --release
```

Đóng gói để phát hành, kết quả nằm trong `target/dist`:

| Hệ điều hành | Lệnh | Kết quả |
|---|---|---|
| Linux | `packaging/linux/package.sh` | `.deb`, `.tar.gz` |
| macOS | `packaging/macos/package.sh` | `Oxide.app`, `.dmg` |
| Windows | `powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1` | `.zip` |

`oxide --help` liệt kê các tùy chọn và biến môi trường.

## Tính năng

- **Thẻ**: kéo để sắp xếp, ghim, nhân đôi, mở lại thẻ vừa đóng, khôi phục phiên khi khởi động.
- **Thanh địa chỉ**: gợi ý tức thì từ thẻ đang mở, dấu trang, lịch sử và công cụ tìm kiếm.
- **Dấu trang, lịch sử, cài đặt, mật khẩu**: mỗi mục một trang riêng, tìm kiếm được.
- **Tải xuống**: nhiều kết nối song song, tạm dừng và tải tiếp kể cả sau khi khởi động lại.
- **Ẩn danh**: chạy ở một tiến trình riêng với thư mục tạm, xóa sạch khi đóng.
- **Mật khẩu**: mã hóa AES-256-GCM, khóa nằm trong kho khóa của hệ điều hành. Nếu máy không có kho khóa thì khóa nằm trong một tệp chỉ chủ tài khoản đọc được.
- **DevTools**: F12.

### Tiết kiệm RAM

- Thẻ không dùng quá 5 phút (chỉnh được) sẽ ngủ đông: tiến trình của trang bị hủy, tiêu đề, biểu tượng và vị trí cuộn được giữ lại. Thẻ đang ghim, đang phát âm thanh hoặc đang nhập dở thì không bị đụng tới.
- Thẻ khôi phục từ phiên trước chỉ tải khi bạn bấm vào.
- Quảng cáo và trình theo dõi bị chặn ở tầng mạng theo EasyList và EasyPrivacy, tắt được cho từng trang. Lúc khởi động, trang đầu tiên chờ bộ chặn sẵn sàng tối đa 3 giây; quá thời gian đó (ví dụ lần biên dịch danh sách đầu tiên) trang vẫn tải và có thể chưa bị chặn.
- Mỗi thẻ hiện số RAM đang dùng, hoặc số đã tiết kiệm (dấu `−`) khi đang ngủ đông; thẻ hẹp và thẻ ghim hiện số dưới biểu tượng. Các thẻ chung một tiến trình được chia đều RAM của tiến trình đó.

Đo bản release trên Ubuntu 24.04 (tổng PSS của mọi tiến trình, 5 trang thử nghiệm):

| Trạng thái | RAM |
|---|---|
| Chỉ có trang thẻ mới | ~200 MB |
| 5 trang web đang mở | ~930 MB |
| Sau khi cho các thẻ nền ngủ đông | ~270 MB |

Lần chạy đầu tiên RAM lên gần 400 MB trong ít giây để biên dịch danh sách chặn; các lần sau dùng lại kết quả.

### Chuyển từ Chrome

Mở **⋮ → Import 1-Click từ Chrome**. Oxide tự tìm mọi hồ sơ Chrome, chép ra bản sao để đọc rồi nhập vào.

| Dữ liệu | Trạng thái |
|---|---|
| Dấu trang (giữ nguyên thư mục), lịch sử, thẻ đang mở | Đầy đủ |
| Tự động điền | Địa chỉ điền được từ nút chìa khóa; giá trị biểu mẫu lẻ được lưu nhưng chưa gợi ý khi gõ; thẻ thanh toán cố ý không chuyển |
| Công cụ tìm kiếm | Đầy đủ |
| Mật khẩu, cookie | Giải mã bằng kho khóa của hệ điều hành |
| Tiện ích | Sao chép lại và ghi rõ cái nào chạy được |

Từ Chrome 127 trên Windows, cookie và dần cả mật khẩu được khóa riêng cho Chrome (App-Bound Encryption, tiền tố `v20`). Oxide **không vượt qua** lớp bảo vệ này: các mục đó được đếm và báo lại, kèm hướng dẫn xuất mật khẩu từ `chrome://password-manager/settings`. Trang nhập nhận tệp CSV mật khẩu và cookie dạng JSON hoặc Netscape.

### Phím tắt

Trên macOS dùng ⌘ thay cho Ctrl.

| Phím | Tác dụng |
|---|---|
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | Mở, đóng, mở lại thẻ |
| Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1…9 | Chuyển thẻ |
| Ctrl+Shift+N, Ctrl+Shift+W | Cửa sổ ẩn danh, đóng cửa sổ |
| Ctrl+L, Alt+D, F6 | Vào thanh địa chỉ |
| Ctrl+R, Ctrl+Shift+R | Tải lại, tải lại bỏ qua bộ đệm |
| Alt+←, Alt+→ | Lùi, tiến |
| Ctrl+D, Ctrl+Shift+B, Ctrl+Shift+O | Ghim dấu trang, hiện thanh dấu trang, quản lý dấu trang |
| Ctrl+H, Ctrl+J, Ctrl+, | Lịch sử, tải xuống, cài đặt |
| Ctrl++, Ctrl+-, Ctrl+0 | Thu phóng |
| Ctrl+P, F11, F12 | In, toàn màn hình, DevTools |

## Tiện ích Chrome

Khả năng phụ thuộc nhân hiển thị:

| Nhân | Hỗ trợ |
|---|---|
| WebKitGTK, WKWebView | Cầu nối của Oxide: content script, CSS, `chrome.storage`, `runtime.getURL`. Không có service worker, popup hay `declarativeNetRequest` |
| WebView2 (Windows) | Hệ thống tiện ích có sẵn của WebView2, không có giao diện popup |
| CEF | Hệ thống tiện ích của Chromium, gồm Manifest V3 |

Trang **Tiện ích** ghi rõ phần nào của từng tiện ích không chạy được với nhân đang dùng.

### Bật nhân CEF

```bash
cargo build --release --features cef
```

```bash
target/release/oxide --engine cef
```

- Lần biên dịch đầu tải Chromium (vài trăm MB) từ `cef-builds.spotifycdn.com`, cần thêm CMake và Ninja.
- Khi phát hành phải để các tệp của CEF (`libcef`, `*.pak`, `icudtl.dat`, `locales/`…) cạnh tệp chạy. Trên Linux, `packaging/linux/package.sh --cef` lo việc này và tạo gói `oxide-cef` (khoảng 125 MB).
- Hỗ trợ Windows và Linux trên X11; với Wayland hãy đặt `GDK_BACKEND=x11`. Không hỗ trợ macOS.
- Thay đổi về tiện ích có hiệu lực sau khi khởi động lại.
- Sandbox của Chromium đang tắt, và CEF tốn RAM hơn nhiều: khoảng 450 MB khi mở một trang đơn giản, so với khoảng 125 MB của nhân mặc định.

`cargo check --features cef-check` kiểm tra phần này mà không cần tải Chromium.

## Cấu trúc

```text
browser/
├── Cargo.toml               workspace, phiên bản thư viện dùng chung
├── crates/
│   ├── browser-ui/          chương trình `oxide`: cửa sổ, menu, giao diện
│   │   ├── assets/          HTML, CSS, JS của thanh thẻ, omnibox và các trang nội bộ
│   │   └── src/             vòng lặp sự kiện, bố cục, menu gốc, cầu nối với giao diện
│   ├── browser-core/        trạng thái và hành vi, không phụ thuộc giao diện
│   │   └── src/
│   │       ├── browser/     thẻ, điều hướng, tải xuống, nhập dữ liệu, mật khẩu, ngủ đông
│   │       ├── downloads/   trình tải nhiều kết nối
│   │       └── …            omnibox, phiên, hồ sơ, phím tắt, một-phiên-bản
│   ├── browser-engine/      `WebEngineTrait` và các nhân hiển thị
│   │   └── src/
│   │       ├── wry_backend/ WebKitGTK, WebView2, WKWebView
│   │       └── cef_backend/ Chromium, sau feature `cef`
│   ├── browser-store/       SQLite: lịch sử, dấu trang, mật khẩu, cài đặt; kho khóa
│   ├── memory-guard/        chính sách ngủ đông, đo RAM, luật chặn quảng cáo
│   ├── chrome-migrator/     tìm hồ sơ, giải mã, đọc và nhập dữ liệu Chrome
│   └── extension-bridge/    đọc manifest, xác minh `.crx`, cầu nối `chrome.*`
└── packaging/               biểu tượng, đóng gói cho Linux, macOS, Windows
```

Chiều phụ thuộc: `browser-ui` → `browser-core` → các crate còn lại. `browser-core` chỉ biết `WebEngineTrait`, nên thêm nhân mới không phải sửa logic của trình duyệt.

## Phát triển

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets
```

## Giới hạn hiện tại

- Chỉ bản Linux đã được dùng thử bằng tay. Bản Windows và macOS mới qua kiểm thử tự động và khởi động thử trên máy chủ GitHub.
- Nhân CEF đã chạy thử trên Linux (X11). Bản CEF cho Windows mới qua kiểm tra kiểu.
- Thẻ ngủ đông mất lịch sử lùi/tiến.
- Chỉ vị trí cuộn của cả trang được lưu; trang cuộn trong một khung con sẽ về đầu khi thức dậy.
- Trên Linux, tiến trình của từng thẻ được suy đoán nên số RAM trên thẻ có thể tạm thời vắng.
- Thẻ ghim không tự ngủ đông.
- Cửa sổ bật lên (ví dụ đăng nhập qua Google) mở thành thẻ mới, nên trang nào cần liên lạc ngược với cửa sổ mẹ sẽ không hoàn tất được.
- Mỗi hồ sơ chỉ có một cửa sổ thường.
- Chưa có tìm trong trang, đồng bộ và tự cập nhật.
