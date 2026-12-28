//! Tùy chỉnh khâu liên kết: biểu tượng và phiên bản trên Windows, ký hiệu và thư viện trên Linux.

fn main() {
    println!("cargo::rerun-if-changed=../../packaging/icon.ico");
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target == "linux" {
        // Giấu bản SQLite đi kèm: nếu không, WebKit và NSS sẽ gọi lẫn giữa nó với bản SQLite
        // của hệ thống rồi sập.
        println!("cargo::rustc-link-arg-bins=-Wl,--exclude-libs,ALL");
        if std::env::var_os("CARGO_FEATURE_CEF").is_some() {
            // Tìm `libcef.so` ở cạnh tệp chạy.
            println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
        }
    }
    if target != "windows" {
        return;
    }
    let result = winresource::WindowsResource::new()
        .set_icon("../../packaging/icon.ico")
        .set("ProductName", "Oxide")
        .set("FileDescription", "Oxide")
        .compile();
    // Thiếu `rc.exe` (ví dụ khi biên dịch chéo) thì chương trình chỉ mất biểu tượng.
    if let Err(error) = result {
        println!("cargo::warning=không gắn được biểu tượng: {error}");
    }
}
