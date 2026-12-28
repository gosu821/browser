use rusqlite::{
    params,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef},
};
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadState {
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

const STATES: [(DownloadState, &str); 5] = [
    (DownloadState::Running, "running"),
    (DownloadState::Paused, "paused"),
    (DownloadState::Completed, "completed"),
    (DownloadState::Failed, "failed"),
    (DownloadState::Cancelled, "cancelled"),
];

impl ToSql for DownloadState {
    fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
        let name = STATES
            .iter()
            .find(|(state, _)| state == self)
            .map_or("failed", |(_, name)| name);
        name.to_sql(target)
    }
}

impl FromSql for DownloadState {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        STATES
            .iter()
            .find(|(_, name)| *name == text)
            .map(|(state, _)| *state)
            .ok_or(FromSqlError::InvalidType)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRecord {
    pub id: DownloadId,
    pub url: String,
    pub path: String,
    pub state: DownloadState,
    pub received_bytes: i64,
    pub total_bytes: Option<i64>,
    pub error: Option<String>,
    pub started_ms: i64,
}

impl Store {
    pub fn add_download(&self, url: &str, path: &str, started_ms: i64) -> Result<DownloadId> {
        self.connection.execute(
            "INSERT INTO downloads (url, path, state, received_bytes, started_ms)
             VALUES (?1, ?2, ?3, 0, ?4)",
            params![url, path, DownloadState::Running, started_ms],
        )?;
        Ok(DownloadId(self.connection.last_insert_rowid()))
    }

    pub fn update_download(&self, record: &DownloadRecord) -> Result<()> {
        self.connection.execute(
            "UPDATE downloads SET path = ?2, state = ?3, received_bytes = ?4, total_bytes = ?5, error = ?6
             WHERE id = ?1",
            params![
                record.id.0,
                record.path,
                record.state,
                record.received_bytes,
                record.total_bytes,
                record.error
            ],
        )?;
        Ok(())
    }

    pub fn downloads(&self) -> Result<Vec<DownloadRecord>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, url, path, state, received_bytes, total_bytes, error, started_ms
             FROM downloads ORDER BY id DESC LIMIT 500",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(DownloadRecord {
                id: DownloadId(row.get(0)?),
                url: row.get(1)?,
                path: row.get(2)?,
                state: row.get(3)?,
                received_bytes: row.get(4)?,
                total_bytes: row.get(5)?,
                error: row.get(6)?,
                started_ms: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Xóa khỏi danh sách; không đụng tới tệp trên đĩa.
    pub fn remove_download(&self, id: DownloadId) -> Result<()> {
        self.connection
            .execute("DELETE FROM downloads WHERE id = ?1", [id.0])?;
        Ok(())
    }

    /// Bản tải còn dở khi trình duyệt tắt đột ngột được chuyển sang tạm dừng để tải tiếp.
    pub fn pause_interrupted_downloads(&self) -> Result<()> {
        self.connection.execute(
            "UPDATE downloads SET state = ?1 WHERE state = ?2",
            params![DownloadState::Paused, DownloadState::Running],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_downloads_become_paused() {
        let store = Store::open_in_memory().unwrap();
        let id = store
            .add_download("https://a.vn/f.zip", "/tmp/f.zip", 1)
            .unwrap();
        store.pause_interrupted_downloads().unwrap();
        let record = &store.downloads().unwrap()[0];
        assert_eq!((record.id, record.state), (id, DownloadState::Paused));
    }
}
