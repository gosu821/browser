//! Backend dùng WebView của hệ điều hành thông qua `tao` + `wry`.

mod cookies;
mod engine;
mod host;
mod scripts;

#[cfg_attr(target_os = "linux", path = "platform_linux.rs")]
#[cfg_attr(windows, path = "platform_windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform_macos.rs")]
mod platform;

pub use engine::WryEngine;
pub use host::{HostOptions, WebViewHost};
