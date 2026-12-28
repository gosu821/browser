use std::{fmt, path::Path};

use sha2::{Digest, Sha256};

use crate::{
    Result,
    crypto::{DecryptError, Decryptor},
    database,
    migrate::Outcome,
    time::webkit_to_unix_ms,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieSameSite {
    None,
    Lax,
    Strict,
}

/// Cookie đã giải mã. Chỉ sống trong RAM cho tới khi được nạp vào nhân hiển thị.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportedCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// Giây Unix; `None` là cookie phiên.
    pub expires_at: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<CookieSameSite>,
}

impl fmt::Debug for ImportedCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedCookie")
            .field("name", &self.name)
            .field("domain", &self.domain)
            .finish_non_exhaustive()
    }
}

pub fn read(
    file: &Path,
    decryptor: &Decryptor,
    now_ms: i64,
) -> Result<(Vec<ImportedCookie>, Outcome)> {
    let database = database::open(file)?;
    // Cookie phân vùng (CHIPS) gắn với trang nhúng nó; WebView không có API để tạo lại, và
    // nạp như cookie thường sẽ làm sai phạm vi của nó.
    let partitioned = if database::has_column(&database, "cookies", "top_frame_site_key")? {
        "top_frame_site_key IS NOT ''"
    } else {
        "0"
    };
    let mut statement = database.prepare(&format!(
        "SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure,
                is_httponly, samesite, {partitioned}
         FROM cookies"
    ))?;
    let mut rows = statement.query([])?;
    let mut cookies = Vec::new();
    let mut outcome = Outcome::default();
    while let Some(row) = rows.next()? {
        let expires_at = webkit_to_unix_ms(row.get(5)?);
        if expires_at.is_some_and(|expires| expires <= now_ms) {
            continue;
        }
        if row.get(9)? {
            outcome.skipped += 1;
            continue;
        }
        let domain: String = row.get(0)?;
        let encrypted: Vec<u8> = row.get(3)?;
        let value = if encrypted.is_empty() {
            Ok(row.get(2)?)
        } else {
            decryptor
                .decrypt(&encrypted)
                .and_then(|plain| decode_value(&plain, &domain))
        };
        match value {
            Ok(value) => {
                cookies.push(ImportedCookie {
                    name: row.get(1)?,
                    value,
                    domain,
                    path: row.get(4)?,
                    expires_at: expires_at.map(|ms| ms / 1000),
                    secure: row.get(6)?,
                    http_only: row.get(7)?,
                    same_site: match row.get::<_, i64>(8)? {
                        0 => Some(CookieSameSite::None),
                        1 => Some(CookieSameSite::Lax),
                        2 => Some(CookieSameSite::Strict),
                        _ => None,
                    },
                });
                outcome.imported += 1;
            }
            Err(error) => outcome.fail(error),
        }
    }
    Ok((cookies, outcome))
}

/// Từ phiên bản 24 của bảng cookie, Chrome đặt SHA-256 của tên miền trước giá trị.
fn decode_value(plain: &[u8], domain: &str) -> Result<String, DecryptError> {
    let digest = Sha256::digest(domain.as_bytes());
    let value = plain.strip_prefix(digest.as_slice()).unwrap_or(plain);
    String::from_utf8(value.to_vec()).map_err(|_| DecryptError::Corrupt)
}
