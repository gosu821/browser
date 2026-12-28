//! Cầu nối tiện ích Chrome.
//!
//! WebView2 tự chạy được tiện ích đã giải nén, nên trên Windows crate này chỉ lo việc cài đặt.
//! WebKit thì không, nên ở đó [`content_scripts`] dịch phần content script của tiện ích thành
//! các đoạn mã chạy trong JavaScript world riêng, kèm một lớp `chrome.*` tối thiểu.
//! [`analyze`] nói rõ phần nào của tiện ích sẽ không chạy để giao diện báo cho người dùng.

mod compat;
mod crx;
mod error;
mod install;
mod manifest;
mod match_pattern;
mod scripts;

pub use compat::{Compatibility, Support, analyze};
pub use crx::{CrxPackage, is_extension_id};
pub use error::ExtensionError;
pub use install::{install_crx, install_directory};
pub use manifest::{ContentScript, Manifest};
pub use scripts::{InjectedScript, StorageCommand, content_scripts, parse_storage_message};

pub type Result<T, E = ExtensionError> = std::result::Result<T, E>;
