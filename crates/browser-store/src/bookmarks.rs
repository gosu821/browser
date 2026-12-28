use std::collections::HashMap;

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Result, Store, StoreError, history::like_pattern};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BookmarkId(pub i64);

/// Ba thư mục gốc cố định, giống Chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootFolder {
    Bar,
    Other,
    Mobile,
}

impl RootFolder {
    pub const ALL: [Self; 3] = [Self::Bar, Self::Other, Self::Mobile];

    pub fn id(self) -> BookmarkId {
        BookmarkId(match self {
            Self::Bar => 1,
            Self::Other => 2,
            Self::Mobile => 3,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BookmarkKind {
    Folder,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: BookmarkId,
    pub parent_id: Option<BookmarkId>,
    pub kind: BookmarkKind,
    pub title: String,
    pub url: Option<String>,
    pub favicon: Option<String>,
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkNode {
    #[serde(flatten)]
    pub bookmark: Bookmark,
    pub children: Vec<BookmarkNode>,
}

const COLUMNS: &str = "b.id, b.parent_id, b.title, b.url, f.data_url, b.added_ms
     FROM bookmarks b LEFT JOIN favicons f ON f.page_url = b.url";

fn read(row: &Row<'_>) -> rusqlite::Result<Bookmark> {
    let url: Option<String> = row.get(3)?;
    Ok(Bookmark {
        id: BookmarkId(row.get(0)?),
        parent_id: row.get::<_, Option<i64>>(1)?.map(BookmarkId),
        kind: if url.is_some() {
            BookmarkKind::Link
        } else {
            BookmarkKind::Folder
        },
        title: row.get(2)?,
        url,
        favicon: row.get(4)?,
        added_ms: row.get(5)?,
    })
}

impl Store {
    pub fn add_bookmark(
        &self,
        parent: BookmarkId,
        title: &str,
        url: Option<&str>,
        added_ms: i64,
    ) -> Result<BookmarkId> {
        self.connection.execute(
            "INSERT INTO bookmarks (parent_id, position, title, url, added_ms)
             VALUES (?1, (SELECT COALESCE(MAX(position) + 1, 0) FROM bookmarks WHERE parent_id = ?1),
                     ?2, ?3, ?4)",
            params![parent.0, title, url, added_ms],
        )?;
        Ok(BookmarkId(self.connection.last_insert_rowid()))
    }

    pub fn bookmarks_in(&self, parent: BookmarkId) -> Result<Vec<Bookmark>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT {COLUMNS} WHERE b.parent_id = ?1 ORDER BY b.position"
        ))?;
        let rows = statement.query_map([parent.0], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Toàn bộ cây dấu trang, bắt đầu từ ba thư mục gốc.
    pub fn bookmark_tree(&self) -> Result<Vec<BookmarkNode>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT {COLUMNS} ORDER BY b.parent_id, b.position"
        ))?;
        let mut by_parent: HashMap<Option<BookmarkId>, Vec<Bookmark>> = HashMap::new();
        for bookmark in statement.query_map([], read)? {
            let bookmark = bookmark?;
            by_parent
                .entry(bookmark.parent_id)
                .or_default()
                .push(bookmark);
        }
        Ok(build_nodes(None, &mut by_parent))
    }

    pub fn find_bookmark(&self, url: &str) -> Result<Option<BookmarkId>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM bookmarks WHERE url = ?1 LIMIT 1",
                [url],
                |row| row.get(0),
            )
            .optional()?
            .map(BookmarkId))
    }

    /// Dấu trang web khớp tiêu đề hoặc URL, mới thêm đứng trước; mỗi URL chỉ một lần.
    /// `favicon` luôn là `None`; cần biểu tượng thì gọi [`Store::favicon`].
    pub fn search_bookmarks(&self, query: &str, limit: usize) -> Result<Vec<Bookmark>> {
        // Không JOIN favicons: omnibox gọi mỗi lần gõ, dữ liệu biểu tượng sẽ phình bảng tạm.
        let mut statement = self.connection.prepare_cached(
            "SELECT b.id, b.parent_id, b.title, b.url, NULL, b.added_ms FROM bookmarks b
             WHERE (b.url LIKE 'http://%' OR b.url LIKE 'https://%')
               AND (b.title LIKE ?1 ESCAPE '\\' OR b.url LIKE ?1 ESCAPE '\\')
             GROUP BY b.url ORDER BY MAX(b.added_ms) DESC, b.url LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like_pattern(query), limit as i64], read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Tìm thư mục con theo tên, tạo mới nếu chưa có.
    pub fn ensure_bookmark_folder(
        &self,
        parent: BookmarkId,
        title: &str,
        added_ms: i64,
    ) -> Result<BookmarkId> {
        let existing: Option<i64> = self
            .connection
            .query_row(
                "SELECT id FROM bookmarks WHERE parent_id = ?1 AND url IS NULL AND title = ?2 LIMIT 1",
                params![parent.0, title],
                |row| row.get(0),
            )
            .optional()?;
        match existing {
            Some(id) => Ok(BookmarkId(id)),
            None => self.add_bookmark(parent, title, None, added_ms),
        }
    }

    pub fn has_bookmark_in(&self, parent: BookmarkId, url: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM bookmarks WHERE parent_id = ?1 AND url = ?2)",
            params![parent.0, url],
            |row| row.get(0),
        )?)
    }

    pub fn update_bookmark(&self, id: BookmarkId, title: &str, url: Option<&str>) -> Result<()> {
        reject_root(id)?;
        // Không cho phép biến thư mục thành liên kết hay ngược lại.
        let changed = self.connection.execute(
            "UPDATE bookmarks SET title = ?2, url = CASE WHEN url IS NULL THEN NULL ELSE COALESCE(?3, url) END
             WHERE id = ?1",
            params![id.0, title, url],
        )?;
        if changed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn remove_bookmark(&self, id: BookmarkId) -> Result<()> {
        reject_root(id)?;
        let removed = self
            .connection
            .execute("DELETE FROM bookmarks WHERE id = ?1", [id.0])?;
        if removed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    /// Chuyển dấu trang tới vị trí `index` trong thư mục `parent`.
    pub fn move_bookmark(&self, id: BookmarkId, parent: BookmarkId, index: usize) -> Result<()> {
        reject_root(id)?;
        self.transaction(|store| {
            let inside_itself: bool = store.connection.query_row(
                "WITH RECURSIVE ancestors(id) AS (
                     SELECT ?2 UNION ALL
                     SELECT b.parent_id FROM bookmarks b JOIN ancestors a ON b.id = a.id
                     WHERE b.parent_id IS NOT NULL)
                 SELECT EXISTS (SELECT 1 FROM ancestors WHERE id = ?1)",
                params![id.0, parent.0],
                |row| row.get(0),
            )?;
            if inside_itself {
                return Err(StoreError::FolderCycle);
            }
            let mut siblings: Vec<i64> = store
                .bookmarks_in(parent)?
                .into_iter()
                .map(|bookmark| bookmark.id.0)
                .filter(|sibling| *sibling != id.0)
                .collect();
            siblings.insert(index.min(siblings.len()), id.0);
            let mut update = store.connection.prepare_cached(
                "UPDATE bookmarks SET parent_id = ?2, position = ?3 WHERE id = ?1",
            )?;
            for (position, sibling) in siblings.iter().enumerate() {
                update.execute(params![sibling, parent.0, position as i64])?;
            }
            Ok(())
        })
    }

    /// Lưu favicon (dạng `data:` URL) cho một trang.
    pub fn save_favicon(&self, page_url: &str, data_url: &str) -> Result<()> {
        self.connection
            .prepare_cached(
                "INSERT INTO favicons (page_url, data_url) VALUES (?1, ?2)
                 ON CONFLICT (page_url) DO UPDATE SET data_url = excluded.data_url",
            )?
            .execute(params![page_url, data_url])?;
        Ok(())
    }

    /// Favicon của trang, hoặc của trang chủ cùng website nếu trang chưa có.
    pub fn favicon(&self, page_url: &str) -> Result<Option<String>> {
        let home = home_page(page_url).unwrap_or_default();
        Ok(self
            .connection
            .prepare_cached(
                "SELECT data_url FROM favicons WHERE page_url IN (?1, ?2)
                 ORDER BY page_url = ?1 DESC LIMIT 1",
            )?
            .query_row([page_url, &home], |row| row.get(0))
            .optional()?)
    }

    /// Lưu favicon cho cả website; dấu trang có sẵn của đúng trang này cũng được cập nhật.
    pub fn save_site_favicon(&self, page_url: &str, data_url: &str) -> Result<()> {
        if let Some(home) = home_page(page_url) {
            self.save_favicon(&home, data_url)?;
        }
        if self.find_bookmark(page_url)?.is_some() {
            self.save_favicon(page_url, data_url)?;
        }
        Ok(())
    }
}

fn home_page(page_url: &str) -> Option<String> {
    let url = Url::parse(page_url).ok().filter(|url| url.has_host())?;
    Some(format!("{}/", url.origin().ascii_serialization()))
}

fn reject_root(id: BookmarkId) -> Result<()> {
    if RootFolder::ALL.iter().any(|root| root.id() == id) {
        Err(StoreError::RootFolder)
    } else {
        Ok(())
    }
}

fn build_nodes(
    parent: Option<BookmarkId>,
    by_parent: &mut HashMap<Option<BookmarkId>, Vec<Bookmark>>,
) -> Vec<BookmarkNode> {
    by_parent
        .remove(&parent)
        .unwrap_or_default()
        .into_iter()
        .map(|bookmark| BookmarkNode {
            children: build_nodes(Some(bookmark.id), by_parent),
            bookmark,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(store: &Store, parent: BookmarkId) -> Vec<String> {
        store
            .bookmarks_in(parent)
            .unwrap()
            .into_iter()
            .map(|b| b.title)
            .collect()
    }

    #[test]
    fn favicons_fall_back_to_the_site() {
        let store = Store::open_in_memory().unwrap();
        store
            .save_site_favicon("https://a.vn/bai/1", "data:a")
            .unwrap();
        assert_eq!(
            store.favicon("https://a.vn/bai/2").unwrap().as_deref(),
            Some("data:a")
        );
        assert_eq!(store.favicon("https://b.a.vn/").unwrap(), None);
        store.save_favicon("https://a.vn/bai/2", "data:b").unwrap();
        assert_eq!(
            store.favicon("https://a.vn/bai/2").unwrap().as_deref(),
            Some("data:b")
        );
    }

    #[test]
    fn search_matches_title_or_url_of_web_links_once() {
        let store = Store::open_in_memory().unwrap();
        let bar = RootFolder::Bar.id();
        store.add_bookmark(bar, "Thư mục rust", None, 1).unwrap();
        for (parent, title, url) in [
            (bar, "Học Rust", "https://a.vn/"),
            (RootFolder::Other.id(), "Học Rust", "https://a.vn/"),
            (bar, "Tài liệu", "https://rust-lang.org/"),
            (bar, "rust cục bộ", "file:///tmp/rust.html"),
            (bar, "Giảm 50%", "https://b.vn/a_b"),
        ] {
            store.add_bookmark(parent, title, Some(url), 1).unwrap();
        }
        let urls = |query| -> Vec<String> {
            store
                .search_bookmarks(query, 10)
                .unwrap()
                .into_iter()
                .filter_map(|bookmark| bookmark.url)
                .collect()
        };

        assert_eq!(urls("rust"), ["https://a.vn/", "https://rust-lang.org/"]);
        assert_eq!(urls("%"), ["https://b.vn/a_b"]);
        assert_eq!(urls("_"), ["https://b.vn/a_b"]);
        assert_eq!(store.search_bookmarks("rust", 1).unwrap().len(), 1);
    }

    #[test]
    fn tree_keeps_order_and_nesting() {
        let store = Store::open_in_memory().unwrap();
        let bar = RootFolder::Bar.id();
        store
            .add_bookmark(bar, "A", Some("https://a.vn/"), 1)
            .unwrap();
        let folder = store.add_bookmark(bar, "Thư mục", None, 2).unwrap();
        store
            .add_bookmark(folder, "B", Some("https://b.vn/"), 3)
            .unwrap();

        let tree = store.bookmark_tree().unwrap();
        assert_eq!(tree.len(), 3);
        assert_eq!(tree[0].children.len(), 2);
        assert_eq!(tree[0].children[1].children[0].bookmark.title, "B");
    }

    #[test]
    fn move_reorders_and_rejects_cycles() {
        let store = Store::open_in_memory().unwrap();
        let bar = RootFolder::Bar.id();
        let a = store
            .add_bookmark(bar, "A", Some("https://a.vn/"), 1)
            .unwrap();
        store
            .add_bookmark(bar, "B", Some("https://b.vn/"), 1)
            .unwrap();
        let outer = store.add_bookmark(bar, "Ngoài", None, 1).unwrap();
        let inner = store.add_bookmark(outer, "Trong", None, 1).unwrap();

        store.move_bookmark(a, bar, 1).unwrap();
        assert_eq!(titles(&store, bar), ["B", "A", "Ngoài"]);
        store.move_bookmark(a, inner, 99).unwrap();
        assert_eq!(titles(&store, inner), ["A"]);
        assert!(matches!(
            store.move_bookmark(outer, inner, 0),
            Err(StoreError::FolderCycle)
        ));
        assert!(matches!(
            store.move_bookmark(outer, outer, 0),
            Err(StoreError::FolderCycle)
        ));
    }

    #[test]
    fn removing_a_folder_removes_its_content_but_roots_stay() {
        let store = Store::open_in_memory().unwrap();
        let folder = store
            .add_bookmark(RootFolder::Bar.id(), "F", None, 1)
            .unwrap();
        store
            .add_bookmark(folder, "B", Some("https://b.vn/"), 1)
            .unwrap();
        store.remove_bookmark(folder).unwrap();
        assert_eq!(store.find_bookmark("https://b.vn/").unwrap(), None);
        assert!(matches!(
            store.remove_bookmark(RootFolder::Bar.id()),
            Err(StoreError::RootFolder)
        ));
    }
}
