//! Gắn biểu tượng và thông tin phiên bản vào `oxide.exe`.

fn main() {
    println!("cargo::rerun-if-changed=../../packaging/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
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
