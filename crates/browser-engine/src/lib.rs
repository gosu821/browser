//! Tầng trừu tượng hóa nhân hiển thị.
//!
//! Phần còn lại của trình duyệt chỉ biết tới [`WebEngineTrait`] và [`EngineEvent`].
//! Backend mặc định ([`wry_backend`]) dùng WebView có sẵn của hệ điều hành nên không phải
//! đóng gói (và nạp vào RAM) một bản Chromium riêng.

mod blocker;
#[cfg(all(feature = "cef", any(target_os = "linux", windows)))]
mod cef_backend;
mod engine;
mod error;
mod factory;
mod input;
mod scripts;
mod user_script;
pub mod wry_backend;

pub use blocker::{ContentBlocker, ResourceKind, ResourceRequest, ShouldBlock};
pub use engine::{
    Bounds, DownloadDecision, DownloadPolicy, DownloadRequest, EngineCookie, EngineEvent,
    EngineKind, EventSink, NavigationState, PageState, SameSite, ViewId, ViewOptions,
    WebEngineTrait,
};
pub use error::EngineError;
pub use factory::{create_engine, run_subprocess};
pub use input::{AcceleratorHandler, Key, KeyChord};
pub use user_script::{RunAt, UserScript};
