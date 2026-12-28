use rusqlite::Connection;

use crate::{Result, StoreError};

/// Mỗi phần tử nâng cơ sở dữ liệu lên một phiên bản. Chỉ được thêm vào cuối.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE bookmarks (
    id        INTEGER PRIMARY KEY,
    parent_id INTEGER REFERENCES bookmarks(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL,
    title     TEXT NOT NULL,
    url       TEXT,
    added_ms  INTEGER NOT NULL
);
CREATE INDEX bookmarks_by_parent ON bookmarks(parent_id, position);
CREATE INDEX bookmarks_by_url ON bookmarks(url) WHERE url IS NOT NULL;
INSERT INTO bookmarks (id, parent_id, position, title, url, added_ms) VALUES
    (1, NULL, 0, 'Thanh dấu trang', NULL, 0),
    (2, NULL, 1, 'Dấu trang khác', NULL, 0),
    (3, NULL, 2, 'Dấu trang trên di động', NULL, 0);

CREATE TABLE favicons (
    page_url TEXT PRIMARY KEY,
    data_url TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE history_urls (
    id            INTEGER PRIMARY KEY,
    url           TEXT NOT NULL UNIQUE,
    title         TEXT NOT NULL,
    visit_count   INTEGER NOT NULL,
    typed_count   INTEGER NOT NULL,
    last_visit_ms INTEGER NOT NULL
);
CREATE INDEX history_by_last_visit ON history_urls(last_visit_ms DESC);

CREATE TABLE history_visits (
    id       INTEGER PRIMARY KEY,
    url_id   INTEGER NOT NULL REFERENCES history_urls(id) ON DELETE CASCADE,
    visit_ms INTEGER NOT NULL,
    UNIQUE (url_id, visit_ms)
);
CREATE INDEX visits_by_time ON history_visits(visit_ms DESC);

CREATE TABLE logins (
    id           INTEGER PRIMARY KEY,
    origin       TEXT NOT NULL,
    username     TEXT NOT NULL,
    secret       BLOB NOT NULL,
    created_ms   INTEGER NOT NULL,
    last_used_ms INTEGER NOT NULL,
    UNIQUE (origin, username)
);
CREATE TABLE login_exclusions (origin TEXT PRIMARY KEY) WITHOUT ROWID;

CREATE TABLE autofill_entries (
    field        TEXT NOT NULL,
    value        TEXT NOT NULL,
    use_count    INTEGER NOT NULL,
    last_used_ms INTEGER NOT NULL,
    PRIMARY KEY (field, value)
) WITHOUT ROWID;
CREATE TABLE address_profiles (
    guid   TEXT PRIMARY KEY,
    fields TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE search_engines (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL,
    keyword      TEXT NOT NULL UNIQUE,
    url_template TEXT NOT NULL
);
INSERT INTO search_engines (name, keyword, url_template) VALUES
    ('Google', 'google.com', 'https://www.google.com/search?q={searchTerms}'),
    ('Bing', 'bing.com', 'https://www.bing.com/search?q={searchTerms}'),
    ('DuckDuckGo', 'duckduckgo.com', 'https://duckduckgo.com/?q={searchTerms}'),
    ('Cốc Cốc', 'coccoc.com', 'https://coccoc.com/search?query={searchTerms}');

CREATE TABLE downloads (
    id             INTEGER PRIMARY KEY,
    url            TEXT NOT NULL,
    path           TEXT NOT NULL,
    state          TEXT NOT NULL,
    received_bytes INTEGER NOT NULL,
    total_bytes    INTEGER,
    error          TEXT,
    started_ms     INTEGER NOT NULL
);

CREATE TABLE extensions (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    version          TEXT NOT NULL,
    description      TEXT NOT NULL,
    manifest_version INTEGER NOT NULL,
    path             TEXT NOT NULL,
    enabled          INTEGER NOT NULL,
    support          TEXT NOT NULL,
    limitations      TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE extension_storage (
    extension_id TEXT NOT NULL REFERENCES extensions(id) ON DELETE CASCADE,
    area         TEXT NOT NULL,
    key          TEXT NOT NULL,
    value        TEXT NOT NULL,
    PRIMARY KEY (extension_id, area, key)
) WITHOUT ROWID;
"#];

pub fn migrate(connection: &mut Connection) -> Result<()> {
    let supported = MIGRATIONS.len() as i64;
    // IMMEDIATE: hai kết nối cùng mở lần đầu sẽ xếp hàng thay vì cùng tạo bảng.
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let found: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if found > supported {
        return Err(StoreError::NewerSchema { found, supported });
    }
    let pending = usize::try_from(found).unwrap_or_default();
    for migration in &MIGRATIONS[pending..] {
        transaction.execute_batch(migration)?;
    }
    transaction.pragma_update(None, "user_version", supported)?;
    transaction.commit()?;
    Ok(())
}
