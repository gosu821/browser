use rusqlite::params;
use serde::Serialize;
use url::Url;

use crate::{Result, Store};

/// Chỗ giữ từ khóa trong mẫu URL, theo chuẩn OpenSearch.
const PLACEHOLDER: &str = "{searchTerms}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchEngine {
    pub name: String,
    pub keyword: String,
    pub url_template: String,
}

impl SearchEngine {
    pub fn is_valid(&self) -> bool {
        self.url_template.contains(PLACEHOLDER)
            && Url::parse(&self.search_url("x"))
                .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    }

    pub fn search_url(&self, terms: &str) -> String {
        let encoded: String = url::form_urlencoded::byte_serialize(terms.as_bytes()).collect();
        self.url_template.replace(PLACEHOLDER, &encoded)
    }
}

impl Store {
    pub fn search_engines(&self) -> Result<Vec<SearchEngine>> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT name, keyword, url_template FROM search_engines ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(SearchEngine {
                name: row.get(0)?,
                keyword: row.get(1)?,
                url_template: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Trả về `false` nếu mẫu URL không dùng được hoặc từ khóa đã tồn tại.
    pub fn import_search_engine(&self, engine: &SearchEngine) -> Result<bool> {
        if !engine.is_valid() {
            return Ok(false);
        }
        let added = self.connection.execute(
            "INSERT OR IGNORE INTO search_engines (name, keyword, url_template) VALUES (?1, ?2, ?3)",
            params![engine.name, engine.keyword, engine.url_template],
        )?;
        Ok(added > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_engines_are_valid_and_encode_queries() {
        let store = Store::open_in_memory().unwrap();
        let engines = store.search_engines().unwrap();
        assert!(engines.iter().all(SearchEngine::is_valid));
        assert_eq!(
            engines[0].search_url("phở & bún"),
            "https://www.google.com/search?q=ph%E1%BB%9F+%26+b%C3%BAn"
        );
    }

    #[test]
    fn rejects_unusable_templates_and_duplicates() {
        let store = Store::open_in_memory().unwrap();
        let mut engine = SearchEngine {
            name: "X".into(),
            keyword: "x".into(),
            url_template: "javascript:alert('{searchTerms}')".into(),
        };
        assert!(!store.import_search_engine(&engine).unwrap());
        engine.url_template = "https://x.vn/?q={searchTerms}".into();
        assert!(store.import_search_engine(&engine).unwrap());
        assert!(!store.import_search_engine(&engine).unwrap());
    }
}
