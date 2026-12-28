//! Chuyển nhà trọn gói từ Google Chrome.
//!
//! Quy trình: [`find_profiles`] tìm các hồ sơ → [`migrate`] chép tệp cần thiết sang thư mục
//! tạm (nên chạy được khi Chrome đang mở) → đọc, giải mã → ghi vào [`browser_store::Store`].
//!
//! Chrome trên Windows từ bản 127 khóa cookie (và dần cả mật khẩu) bằng App-Bound
//! Encryption: chỉ chính Chrome giải mã được. Crate này không tìm cách vượt qua lớp bảo vệ
//! đó mà báo rõ trong [`ImportReport`], để người dùng xuất tệp từ Chrome rồi nhập bằng
//! [`import_password_csv`] và [`parse_cookie_file`].

mod bookmarks;
mod cookies;
mod crypto;
mod database;
mod error;
mod extensions;
mod fallback;
mod history;
mod locate;
mod logins;
mod migrate;
mod sessions;
mod snapshot;
mod time;
mod web_data;

pub use cookies::{CookieSameSite, ImportedCookie};
pub use error::MigrateError;
pub use fallback::{CsvImport, import_password_csv, parse_cookie_file};
pub use locate::{ChromeProfile, find_profiles, find_profiles_in};
pub use migrate::{Category, CategoryReport, ImportOptions, ImportReport, migrate};
pub use sessions::ImportedTab;

pub type Result<T, E = MigrateError> = std::result::Result<T, E>;
