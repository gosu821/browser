use std::path::Path;

use browser_store::{HistoryUrl, Store};

use crate::{Result, database, time::webkit_to_unix_ms};

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Nhập bảng `urls` và `visits`. Trả về số URL đã nhập.
pub fn import(file: &Path, store: &Store) -> Result<usize> {
    let history = database::open(file)?;
    let mut imported = 0;

    let mut urls = history.prepare(
        "SELECT url, title, visit_count, typed_count, last_visit_time FROM urls
         WHERE hidden = 0",
    )?;
    let mut rows = urls.query([])?;
    while let Some(row) = rows.next()? {
        let entry = HistoryUrl {
            url: row.get(0)?,
            title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            visit_count: row.get(2)?,
            typed_count: row.get(3)?,
            last_visit_ms: webkit_to_unix_ms(row.get(4)?).unwrap_or_default(),
        };
        if is_web(&entry.url) {
            store.import_history_url(&entry)?;
            imported += 1;
        }
    }

    let mut visits = history.prepare(
        "SELECT u.url, v.visit_time FROM visits v JOIN urls u ON u.id = v.url WHERE u.hidden = 0",
    )?;
    let mut rows = visits.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(visit_ms) = webkit_to_unix_ms(row.get(1)?) {
            // URL không phải web chưa được nhập ở trên nên lượt truy cập của nó bị bỏ qua.
            store.add_visit(&row.get::<_, String>(0)?, visit_ms)?;
        }
    }
    Ok(imported)
}

/// Các trang ghim ở trang thẻ mới của Chrome có thể đã bị xóa khỏi lịch sử (Chrome chỉ giữ 90
/// ngày); thêm chúng như trang từng được gõ tay để vẫn hiện trong danh sách hay dùng.
pub fn import_top_sites(file: &Path, store: &Store, now_ms: i64) -> Result<usize> {
    let database = database::open(file)?;
    if !database::has_table(&database, "top_sites")? {
        return Ok(0);
    }
    let mut statement =
        database.prepare("SELECT url, title FROM top_sites ORDER BY url_rank LIMIT 20")?;
    let mut rows = statement.query([])?;
    let mut imported = 0;
    while let Some(row) = rows.next()? {
        let url: String = row.get(0)?;
        if !is_web(&url) {
            continue;
        }
        store.import_history_url(&HistoryUrl {
            url,
            title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            visit_count: 1,
            typed_count: 1,
            last_visit_ms: now_ms,
        })?;
        imported += 1;
    }
    Ok(imported)
}
