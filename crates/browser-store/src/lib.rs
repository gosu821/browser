//! Kho dữ liệu của trình duyệt, lưu trong một tệp SQLite duy nhất.
//!
//! Mỗi luồng mở một [`Store`] riêng; chế độ WAL cho phép luồng nhập dữ liệu ghi trong khi
//! giao diện vẫn đọc. Cửa sổ ẩn danh dùng [`Store::open_in_memory`] nên không để lại dấu vết.

mod autofill;
mod bookmarks;
mod downloads;
mod error;
mod extensions;
mod history;
mod passwords;
mod schema;
mod search_engines;
mod settings;
mod time;
mod vault;

use std::{path::Path, time::Duration};

use rusqlite::Connection;

pub use autofill::{AddressProfile, AutofillEntry};
pub use bookmarks::{Bookmark, BookmarkId, BookmarkKind, BookmarkNode, RootFolder};
pub use downloads::{DownloadId, DownloadRecord, DownloadState};
pub use error::StoreError;
pub use extensions::{ExtensionRecord, ExtensionSupport};
pub use history::{HistoryEntry, HistoryUrl};
pub use passwords::{Login, LoginSummary, NewLogin, login_origin};
pub use search_engines::SearchEngine;
pub use settings::Settings;
pub use time::now_ms;
pub use vault::Vault;

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        Self::prepare(connection)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut connection: Connection) -> Result<Self> {
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        // Mặc định SQLite giữ tới 2 MB cache cho mỗi kết nối; 512 KB là đủ ở đây.
        connection.pragma_update(None, "cache_size", -512)?;
        schema::migrate(&mut connection)?;
        Ok(Self { connection })
    }

    /// Chạy nhiều thao tác ghi trong một giao dịch: nhanh hơn hàng trăm lần khi nhập dữ
    /// liệu, và lỗi giữa chừng không để lại dữ liệu dở dang.
    pub fn transaction<T, E: From<StoreError>>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(StoreError::from)?;
        let value = work(self)?;
        transaction.commit().map_err(StoreError::from)?;
        Ok(value)
    }
}
