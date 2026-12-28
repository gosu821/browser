use std::path::Path;

use rusqlite::Connection;

use crate::Result;

/// Mở bản sao của một cơ sở dữ liệu Chrome.
pub fn open(path: &Path) -> Result<Connection> {
    Ok(Connection::open(path)?)
}

/// Chrome đổi cấu trúc bảng theo phiên bản, nên phải hỏi trước khi truy vấn.
pub fn has_table(connection: &Connection, name: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )?)
}

pub fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get(0),
    )?)
}
