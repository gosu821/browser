use rusqlite::{
    params,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef},
};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{Result, Store, StoreError};

/// Mức độ chạy được của một tiện ích trên nhân hiển thị hiện tại.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionSupport {
    /// Mọi thành phần của tiện ích đều chạy được.
    Full,
    /// Chỉ content script chạy được; phần nền, popup... thì không.
    Partial,
    /// Cần nhân Chromium (WebView2 hoặc CEF).
    Unsupported,
}

const SUPPORT: [(ExtensionSupport, &str); 3] = [
    (ExtensionSupport::Full, "full"),
    (ExtensionSupport::Partial, "partial"),
    (ExtensionSupport::Unsupported, "unsupported"),
];

impl ToSql for ExtensionSupport {
    fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
        let name = SUPPORT
            .iter()
            .find(|(s, _)| s == self)
            .map_or("unsupported", |(_, name)| name);
        name.to_sql(target)
    }
}

impl FromSql for ExtensionSupport {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        SUPPORT
            .iter()
            .find(|(_, name)| *name == text)
            .map(|(support, _)| *support)
            .ok_or(FromSqlError::InvalidType)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub manifest_version: i64,
    /// Thư mục đã giải nén trong hồ sơ của trình duyệt.
    pub path: String,
    pub enabled: bool,
    pub support: ExtensionSupport,
    /// Những tính năng của tiện ích không chạy được, để hiển thị cho người dùng.
    pub limitations: Vec<String>,
}

impl Store {
    /// Cài lại một tiện ích đã có sẽ giữ nguyên trạng thái bật/tắt và dữ liệu của nó.
    pub fn save_extension(&self, extension: &ExtensionRecord) -> Result<()> {
        self.connection.execute(
            "INSERT INTO extensions
                 (id, name, version, description, manifest_version, path, enabled, support, limitations)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET
                 name = excluded.name, version = excluded.version,
                 description = excluded.description, manifest_version = excluded.manifest_version,
                 path = excluded.path, support = excluded.support, limitations = excluded.limitations",
            params![
                extension.id,
                extension.name,
                extension.version,
                extension.description,
                extension.manifest_version,
                extension.path,
                extension.enabled,
                extension.support,
                serde_json::to_string(&extension.limitations)?,
            ],
        )?;
        Ok(())
    }

    pub fn extensions(&self) -> Result<Vec<ExtensionRecord>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, name, version, description, manifest_version, path, enabled, support, limitations
             FROM extensions ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], |row| {
            let limitations: String = row.get(8)?;
            Ok((
                ExtensionRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    version: row.get(2)?,
                    description: row.get(3)?,
                    manifest_version: row.get(4)?,
                    path: row.get(5)?,
                    enabled: row.get(6)?,
                    support: row.get(7)?,
                    limitations: Vec::new(),
                },
                limitations,
            ))
        })?;
        rows.map(|row| {
            let (extension, limitations) = row?;
            Ok(ExtensionRecord {
                limitations: serde_json::from_str(&limitations)?,
                ..extension
            })
        })
        .collect()
    }

    pub fn set_extension_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let changed = self.connection.execute(
            "UPDATE extensions SET enabled = ?2 WHERE id = ?1",
            params![id, enabled],
        )?;
        if changed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn remove_extension(&self, id: &str) -> Result<()> {
        let removed = self
            .connection
            .execute("DELETE FROM extensions WHERE id = ?1", [id])?;
        if removed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    /// Nội dung `chrome.storage.<area>` của một tiện ích.
    pub fn extension_storage(&self, id: &str, area: &str) -> Result<Map<String, Value>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT key, value FROM extension_storage WHERE extension_id = ?1 AND area = ?2",
        )?;
        let rows = statement.query_map([id, area], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (key, value) = row?;
            Ok((key, serde_json::from_str(&value)?))
        })
        .collect()
    }

    pub fn set_extension_value(
        &self,
        id: &str,
        area: &str,
        key: &str,
        value: &Value,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO extension_storage (extension_id, area, key, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (extension_id, area, key) DO UPDATE SET value = excluded.value",
            params![id, area, key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn remove_extension_value(&self, id: &str, area: &str, key: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM extension_storage WHERE extension_id = ?1 AND area = ?2 AND key = ?3",
            [id, area, key],
        )?;
        Ok(())
    }

    pub fn clear_extension_storage(&self, id: &str, area: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM extension_storage WHERE extension_id = ?1 AND area = ?2",
            [id, area],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reinstalling_keeps_state_and_storage() {
        let store = Store::open_in_memory().unwrap();
        let mut extension = ExtensionRecord {
            id: "abc".into(),
            name: "Tiện ích".into(),
            version: "1.0".into(),
            description: String::new(),
            manifest_version: 3,
            path: "/x".into(),
            enabled: true,
            support: ExtensionSupport::Partial,
            limitations: vec!["service worker".into()],
        };
        store.save_extension(&extension).unwrap();
        store
            .set_extension_value("abc", "local", "k", &json!({"a": 1}))
            .unwrap();
        store.set_extension_enabled("abc", false).unwrap();
        extension.version = "2.0".into();
        store.save_extension(&extension).unwrap();

        let saved = &store.extensions().unwrap()[0];
        assert_eq!((saved.version.as_str(), saved.enabled), ("2.0", false));
        assert_eq!(saved.limitations, ["service worker"]);
        assert_eq!(
            store.extension_storage("abc", "local").unwrap()["k"],
            json!({"a": 1})
        );
        store.remove_extension("abc").unwrap();
        assert!(store.extension_storage("abc", "local").unwrap().is_empty());
    }
}
