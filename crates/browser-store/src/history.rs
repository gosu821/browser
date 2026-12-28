use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{Result, Store};

/// Một lượt truy cập, để hiển thị trong trang Lịch sử.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub visit_id: i64,
    pub url: String,
    pub title: String,
    pub visit_ms: i64,
}

/// Thống kê gộp của một URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryUrl {
    pub url: String,
    pub title: String,
    pub visit_count: i64,
    pub typed_count: i64,
    pub last_visit_ms: i64,
}

/// Điểm xếp hạng: URL từng được gõ tay đáng giá hơn nhiều, và lượt truy cập cũ mất dần giá
/// trị (giảm một nửa sau mỗi 30 ngày).
const RANK: &str = "(visit_count + 5.0 * typed_count)
     / (1.0 + MAX(0, ?1 - last_visit_ms) / 2592000000.0)";

impl Store {
    pub fn record_visit(&self, url: &str, title: &str, visit_ms: i64, typed: bool) -> Result<()> {
        self.transaction(|store| {
            store.connection.execute(
                "INSERT INTO history_urls (url, title, visit_count, typed_count, last_visit_ms)
                 VALUES (?1, ?2, 1, ?3, ?4)
                 ON CONFLICT (url) DO UPDATE SET
                     title = CASE WHEN excluded.title = '' THEN title ELSE excluded.title END,
                     visit_count = visit_count + 1,
                     typed_count = typed_count + excluded.typed_count,
                     last_visit_ms = MAX(last_visit_ms, excluded.last_visit_ms)",
                params![url, title, i64::from(typed), visit_ms],
            )?;
            store.add_visit(url, visit_ms)
        })
    }

    /// Nhập thống kê của một URL từ trình duyệt khác. Chạy lại nhiều lần không làm số liệu
    /// phình ra vì ta lấy giá trị lớn hơn thay vì cộng dồn.
    pub fn import_history_url(&self, entry: &HistoryUrl) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT INTO history_urls (url, title, visit_count, typed_count, last_visit_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (url) DO UPDATE SET
                     title = CASE WHEN title = '' THEN excluded.title ELSE title END,
                     visit_count = MAX(visit_count, excluded.visit_count),
                     typed_count = MAX(typed_count, excluded.typed_count),
                     last_visit_ms = MAX(last_visit_ms, excluded.last_visit_ms)",
            )?
            .execute(params![
                entry.url,
                entry.title,
                entry.visit_count,
                entry.typed_count,
                entry.last_visit_ms
            ])?;
        Ok(())
    }

    pub fn add_visit(&self, url: &str, visit_ms: i64) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT OR IGNORE INTO history_visits (url_id, visit_ms)
                 SELECT id, ?2 FROM history_urls WHERE url = ?1",
            )?
            .execute(params![url, visit_ms])?;
        Ok(())
    }

    /// Trang thường chỉ có tiêu đề sau khi lượt truy cập đã được ghi.
    pub fn update_history_title(&self, url: &str, title: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE history_urls SET title = ?2 WHERE url = ?1",
            params![url, title],
        )?;
        Ok(())
    }

    /// Các lượt truy cập mới nhất trước mốc `before_ms`, lọc theo từ khóa.
    pub fn history(&self, query: &str, before_ms: i64, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT v.id, u.url, u.title, v.visit_ms
             FROM history_visits v JOIN history_urls u ON u.id = v.url_id
             WHERE v.visit_ms < ?1
               AND (?2 = '%%' OR u.url LIKE ?2 ESCAPE '\\' OR u.title LIKE ?2 ESCAPE '\\')
             ORDER BY v.visit_ms DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![before_ms, like_pattern(query), limit as i64],
            |row| {
                Ok(HistoryEntry {
                    visit_id: row.get(0)?,
                    url: row.get(1)?,
                    title: row.get(2)?,
                    visit_ms: row.get(3)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Các URL khớp với những gì đang gõ trong omnibox, xếp theo mức độ hay dùng.
    pub fn search_history(
        &self,
        query: &str,
        now_ms: i64,
        limit: usize,
    ) -> Result<Vec<HistoryUrl>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT url, title, visit_count, typed_count, last_visit_ms FROM history_urls
             WHERE url LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\'
             ORDER BY {RANK} DESC LIMIT ?3"
        ))?;
        let rows = statement.query_map(
            params![now_ms, like_pattern(query), limit as i64],
            read_history_url,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn top_sites(&self, now_ms: i64, limit: usize) -> Result<Vec<HistoryUrl>> {
        self.search_history("", now_ms, limit)
    }

    pub fn delete_visit(&self, visit_id: i64) -> Result<()> {
        self.transaction(|store| {
            let url_id: Option<i64> = store
                .connection
                .query_row(
                    "DELETE FROM history_visits WHERE id = ?1 RETURNING url_id",
                    [visit_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(url_id) = url_id {
                store.connection.execute(
                    "DELETE FROM history_urls WHERE id = ?1
                     AND NOT EXISTS (SELECT 1 FROM history_visits WHERE url_id = ?1)",
                    [url_id],
                )?;
            }
            Ok(())
        })
    }

    /// Favicon cũng tiết lộ những trang đã xem, nên chỉ giữ lại của dấu trang.
    pub fn clear_history(&self) -> Result<()> {
        self.connection.execute_batch(
            "DELETE FROM history_visits;
             DELETE FROM history_urls;
             DELETE FROM favicons WHERE page_url NOT IN (SELECT url FROM bookmarks WHERE url IS NOT NULL);",
        )?;
        Ok(())
    }
}

fn read_history_url(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryUrl> {
    Ok(HistoryUrl {
        url: row.get(0)?,
        title: row.get(1)?,
        visit_count: row.get(2)?,
        typed_count: row.get(3)?,
        last_visit_ms: row.get(4)?,
    })
}

pub(crate) fn like_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for c in query.trim().chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn visits_accumulate_and_search_ranks_typed_urls_first() {
        let store = Store::open_in_memory().unwrap();
        for day in 0..4 {
            store
                .record_visit("https://tin.vn/", "Tin tức", day * DAY, false)
                .unwrap();
        }
        store
            .record_visit("https://tin-hay.vn/", "Tin hay", 3 * DAY, true)
            .unwrap();

        let found = store.search_history("tin", 3 * DAY, 10).unwrap();
        assert_eq!(found[0].url, "https://tin-hay.vn/");
        assert_eq!(found[1].visit_count, 4);
        assert_eq!(store.history("", i64::MAX, 10).unwrap().len(), 5);
        assert_eq!(store.history("hay", i64::MAX, 10).unwrap().len(), 1);
    }

    #[test]
    fn wildcards_in_queries_are_literal() {
        let store = Store::open_in_memory().unwrap();
        store.record_visit("https://a.vn/x", "x", 1, false).unwrap();
        store
            .record_visit("https://a.vn/100%", "y", 2, false)
            .unwrap();
        assert_eq!(store.search_history("100%", 2, 10).unwrap().len(), 1);
        assert_eq!(store.search_history("_", 2, 10).unwrap().len(), 0);
    }

    #[test]
    fn importing_twice_is_idempotent() {
        let store = Store::open_in_memory().unwrap();
        let entry = HistoryUrl {
            url: "https://a.vn/".into(),
            title: "A".into(),
            visit_count: 7,
            typed_count: 2,
            last_visit_ms: 100,
        };
        for _ in 0..2 {
            store.import_history_url(&entry).unwrap();
            store.add_visit(&entry.url, 100).unwrap();
        }
        assert_eq!(store.top_sites(100, 5).unwrap(), [entry]);
        assert_eq!(store.history("", i64::MAX, 10).unwrap().len(), 1);
    }

    #[test]
    fn deleting_the_last_visit_forgets_the_url() {
        let store = Store::open_in_memory().unwrap();
        store.record_visit("https://a.vn/", "A", 1, false).unwrap();
        let visit = store.history("", i64::MAX, 1).unwrap()[0].visit_id;
        store.delete_visit(visit).unwrap();
        assert!(store.top_sites(1, 5).unwrap().is_empty());
    }
}
