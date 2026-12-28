use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

const KEY: &str = "settings";

/// Cài đặt người dùng. Trường thiếu trong kho sẽ lấy giá trị mặc định, nên thêm trường mới
/// không cần nâng cấp cơ sở dữ liệu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub search_engine: String,
    pub show_bookmarks_bar: bool,
    pub restore_session: bool,
    pub block_ads: bool,
    /// Các tên miền người dùng cho phép hiện quảng cáo.
    pub ad_block_exceptions: Vec<String>,
    pub suspend_tabs: bool,
    pub suspend_after_minutes: u32,
    pub offer_to_save_passwords: bool,
    pub download_directory: Option<String>,
    /// Đã chuyển dữ liệu từ Chrome, nên không mời ở trang thẻ mới nữa.
    pub imported_from_chrome: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: "google.com".into(),
            show_bookmarks_bar: true,
            restore_session: true,
            block_ads: true,
            ad_block_exceptions: Vec::new(),
            suspend_tabs: true,
            suspend_after_minutes: 5,
            offer_to_save_passwords: true,
            download_directory: None,
            imported_from_chrome: false,
        }
    }
}

impl Store {
    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> = self
            .connection
            .query_row("SELECT value FROM settings WHERE key = ?1", [KEY], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(match json {
            Some(json) => serde_json::from_str(&json)?,
            None => Settings::default(),
        })
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![KEY, serde_json::to_string(settings)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_then_round_trip() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
        let changed = Settings {
            suspend_after_minutes: 30,
            block_ads: false,
            ..Settings::default()
        };
        store.save_settings(&changed).unwrap();
        assert_eq!(store.settings().unwrap(), changed);
    }
}
