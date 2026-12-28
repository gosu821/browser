use std::{fs, path::Path};

use base64::{Engine, prelude::BASE64_STANDARD};
use browser_store::{BookmarkId, RootFolder, Store};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;

use crate::{MigrateError, Result, time::webkit_to_unix_ms};

/// Favicon lớn hơn mức này gần như chắc chắn không phải biểu tượng nhỏ cho thanh dấu trang.
const MAX_FAVICON_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
struct BookmarkFile {
    roots: Roots,
}

#[derive(Deserialize)]
struct Roots {
    bookmark_bar: Option<Node>,
    other: Option<Node>,
    synced: Option<Node>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(default)]
    name: String,
    url: Option<String>,
    /// Chrome ghi số 64-bit dưới dạng chuỗi.
    #[serde(default)]
    date_added: String,
    #[serde(default)]
    children: Vec<Node>,
}

/// Nhập cây dấu trang, giữ nguyên thứ tự và thư mục. Trả về số dấu trang mới.
pub fn import(file: &Path, favicons: Option<&Connection>, store: &Store) -> Result<usize> {
    let bytes = fs::read(file).map_err(MigrateError::io(file))?;
    let roots = serde_json::from_slice::<BookmarkFile>(&bytes)?.roots;
    let mut importer = Importer {
        store,
        favicons,
        added: 0,
    };
    for (node, root) in [
        (roots.bookmark_bar, RootFolder::Bar),
        (roots.other, RootFolder::Other),
        (roots.synced, RootFolder::Mobile),
    ] {
        if let Some(node) = node {
            importer.import_children(&node.children, root.id())?;
        }
    }
    Ok(importer.added)
}

struct Importer<'a> {
    store: &'a Store,
    favicons: Option<&'a Connection>,
    added: usize,
}

impl Importer<'_> {
    /// Thư mục trùng tên được gộp và liên kết đã có được bỏ qua, nên nhập lại lần nữa không
    /// tạo bản sao.
    fn import_children(&mut self, nodes: &[Node], parent: BookmarkId) -> Result<()> {
        for node in nodes {
            let added_ms = node
                .date_added
                .parse()
                .ok()
                .and_then(webkit_to_unix_ms)
                .unwrap_or_default();
            let Some(url) = &node.url else {
                let folder = self
                    .store
                    .ensure_bookmark_folder(parent, &node.name, added_ms)?;
                self.import_children(&node.children, folder)?;
                continue;
            };
            if self.store.has_bookmark_in(parent, url)? {
                continue;
            }
            self.store
                .add_bookmark(parent, &node.name, Some(url), added_ms)?;
            self.added += 1;
            if let Some(icon) = self.favicon(url)? {
                self.store.save_favicon(url, &icon)?;
            }
        }
        Ok(())
    }

    fn favicon(&self, page_url: &str) -> Result<Option<String>> {
        let Some(favicons) = self.favicons else {
            return Ok(None);
        };
        let image: Option<Vec<u8>> = favicons
            .prepare_cached(
                "SELECT b.image_data FROM icon_mapping m
                 JOIN favicon_bitmaps b ON b.icon_id = m.icon_id
                 WHERE m.page_url = ?1 AND b.image_data IS NOT NULL
                 ORDER BY abs(b.width - 32) LIMIT 1",
            )?
            .query_row([page_url], |row| row.get(0))
            .optional()?;
        Ok(image.and_then(|image| {
            let mime = match image.as_slice() {
                [0x89, b'P', b'N', b'G', ..] => "image/png",
                [0xff, 0xd8, ..] => "image/jpeg",
                _ => return None,
            };
            (image.len() <= MAX_FAVICON_BYTES)
                .then(|| format!("data:{mime};base64,{}", BASE64_STANDARD.encode(&image)))
        }))
    }
}
