use std::fmt;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use url::Url;
use zeroize::Zeroizing;

use crate::{Result, Store, StoreError, Vault};

/// Thông tin đăng nhập cần lưu.
pub struct NewLogin<'a> {
    pub url: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    pub created_ms: i64,
}

/// Thông tin hiển thị trong danh sách; không chứa mật khẩu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginSummary {
    pub id: i64,
    pub origin: String,
    pub username: String,
    pub last_used_ms: i64,
}

pub struct Login {
    pub origin: String,
    pub username: String,
    pub password: Zeroizing<String>,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("origin", &self.origin)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Rút gọn URL về `scheme://host[:port]`. Trả về `None` với những địa chỉ không thể gắn mật
/// khẩu (ví dụ `about:blank`).
pub fn login_origin(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    match url.scheme() {
        "http" | "https" => Some(url.origin().ascii_serialization()),
        // Mật khẩu ứng dụng Android trong Chrome: android://<chữ ký>@<gói>/
        "android" => Some(format!("android://{}", url.host_str()?)),
        _ => None,
    }
}

fn context(origin: &str, username: &str) -> String {
    format!("{origin}\n{username}")
}

impl Store {
    /// Thêm hoặc cập nhật mật khẩu. Trả về `false` nếu URL không thể gắn mật khẩu.
    pub fn save_login(&self, vault: &Vault, login: &NewLogin<'_>) -> Result<bool> {
        let Some(origin) = login_origin(login.url) else {
            return Ok(false);
        };
        let secret = vault.seal(login.password, &context(&origin, login.username))?;
        self.connection
            .prepare_cached(
                "INSERT INTO logins (origin, username, secret, created_ms, last_used_ms)
                 VALUES (?1, ?2, ?3, ?4, ?4)
                 ON CONFLICT (origin, username) DO UPDATE SET secret = excluded.secret",
            )?
            .execute(params![origin, login.username, secret, login.created_ms])?;
        Ok(true)
    }

    /// Như [`Store::save_login`] nhưng không ghi đè mật khẩu đã có: bản lưu trong trình
    /// duyệt này có thể mới hơn bản đang được nhập.
    pub fn import_login(&self, vault: &Vault, login: &NewLogin<'_>) -> Result<bool> {
        let Some(origin) = login_origin(login.url) else {
            return Ok(false);
        };
        if self.find_login(&origin, login.username)?.is_some() {
            return Ok(false);
        }
        self.save_login(vault, login)
    }

    pub fn logins(&self, query: &str) -> Result<Vec<LoginSummary>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, origin, username, last_used_ms FROM logins
             WHERE instr(lower(origin), ?1) OR instr(lower(username), ?1)
             ORDER BY origin, username",
        )?;
        let rows = statement.query_map([query.trim().to_lowercase()], read_summary)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Tài khoản đã lưu cho đúng nguồn gốc của `url`; tài khoản dùng gần nhất đứng đầu.
    pub fn logins_for(&self, url: &str) -> Result<Vec<LoginSummary>> {
        let Some(origin) = login_origin(url) else {
            return Ok(Vec::new());
        };
        let mut statement = self.connection.prepare_cached(
            "SELECT id, origin, username, last_used_ms FROM logins
             WHERE origin = ?1 ORDER BY last_used_ms DESC, username",
        )?;
        let rows = statement.query_map([origin], read_summary)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn find_login(&self, origin: &str, username: &str) -> Result<Option<i64>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM logins WHERE origin = ?1 AND username = ?2",
                [origin, username],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn reveal_login(&self, vault: &Vault, id: i64) -> Result<Login> {
        let (origin, username, secret): (String, String, Vec<u8>) = self
            .connection
            .query_row(
                "SELECT origin, username, secret FROM logins WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;
        let password = vault.unseal(&secret, &context(&origin, &username))?;
        Ok(Login {
            origin,
            username,
            password,
        })
    }

    pub fn touch_login(&self, id: i64, now_ms: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE logins SET last_used_ms = ?2 WHERE id = ?1",
            params![id, now_ms],
        )?;
        Ok(())
    }

    pub fn remove_login(&self, id: i64) -> Result<()> {
        let removed = self
            .connection
            .execute("DELETE FROM logins WHERE id = ?1", [id])?;
        if removed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    /// Ghi nhớ lựa chọn "Không bao giờ lưu cho trang này".
    pub fn exclude_login_origin(&self, url: &str) -> Result<()> {
        if let Some(origin) = login_origin(url) {
            self.connection.execute(
                "INSERT OR IGNORE INTO login_exclusions (origin) VALUES (?1)",
                [origin],
            )?;
        }
        Ok(())
    }

    pub fn is_login_excluded(&self, url: &str) -> Result<bool> {
        let Some(origin) = login_origin(url) else {
            return Ok(true);
        };
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM login_exclusions WHERE origin = ?1)",
            [origin],
            |row| row.get(0),
        )?)
    }
}

fn read_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<LoginSummary> {
    Ok(LoginSummary {
        id: row.get(0)?,
        origin: row.get(1)?,
        username: row.get(2)?,
        last_used_ms: row.get(3)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login<'a>(url: &'a str, password: &'a str) -> NewLogin<'a> {
        NewLogin {
            url,
            username: "an",
            password,
            created_ms: 1,
        }
    }

    #[test]
    fn passwords_are_bound_to_their_exact_origin() {
        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();
        assert!(
            store
                .save_login(&vault, &login("https://a.vn/dang-nhap?x=1", "p1"))
                .unwrap()
        );
        assert_eq!(store.logins_for("https://a.vn/khac").unwrap().len(), 1);
        for other in [
            "http://a.vn/",
            "https://a.vn:8443/",
            "https://b.a.vn/",
            "about:blank",
        ] {
            assert!(store.logins_for(other).unwrap().is_empty(), "{other}");
        }
        assert!(
            !store
                .save_login(&vault, &login("about:blank", "p"))
                .unwrap()
        );
    }

    #[test]
    fn saving_overwrites_but_importing_does_not() {
        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();
        store
            .save_login(&vault, &login("https://a.vn/", "cũ"))
            .unwrap();
        store
            .save_login(&vault, &login("https://a.vn/", "mới"))
            .unwrap();
        assert!(
            !store
                .import_login(&vault, &login("https://a.vn/", "nhập"))
                .unwrap()
        );
        let id = store.logins_for("https://a.vn/").unwrap()[0].id;
        assert_eq!(
            store.reveal_login(&vault, id).unwrap().password.as_str(),
            "mới"
        );
    }

    #[test]
    fn database_never_contains_plaintext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db");
        let store = Store::open(&path).unwrap();
        store
            .save_login(
                &Vault::ephemeral(),
                &login("https://a.vn/", "bi-mat-tuyet-doi"),
            )
            .unwrap();
        drop(store);
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !bytes
                .windows(16)
                .any(|window| window == b"bi-mat-tuyet-doi")
        );
    }
}
