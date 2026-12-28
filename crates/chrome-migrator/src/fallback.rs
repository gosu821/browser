//! Nhập từ tệp do người dùng tự xuất, dùng khi Chrome không cho đọc trực tiếp.

use std::io::Read;

use browser_store::{NewLogin, Store, Vault};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{CookieSameSite, ImportedCookie, MigrateError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct CsvImport {
    pub imported: usize,
    /// Dòng thiếu mật khẩu, URL không hợp lệ, hoặc tài khoản đã có sẵn.
    pub skipped: usize,
}

/// Nhập tệp CSV do Chrome xuất (Cài đặt → Trình quản lý mật khẩu → Xuất). Cột được tìm theo
/// tên nên cũng đọc được tệp của Edge, Firefox, Bitwarden...
pub fn import_password_csv(
    input: impl Read,
    store: &Store,
    vault: &Vault,
    now_ms: i64,
) -> Result<CsvImport> {
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(input);
    let headers = reader.headers()?.clone();
    let column = |names: &[&str]| {
        headers.iter().position(|header| {
            names.contains(
                &header
                    .trim_start_matches('\u{feff}')
                    .trim()
                    .to_lowercase()
                    .as_str(),
            )
        })
    };
    let url = column(&["url", "login_uri", "website"]).ok_or(MigrateError::MissingColumn("url"))?;
    let username = column(&["username", "login_username", "user"])
        .ok_or(MigrateError::MissingColumn("username"))?;
    let password =
        column(&["password", "login_password"]).ok_or(MigrateError::MissingColumn("password"))?;

    store.transaction(|store| {
        let mut result = CsvImport::default();
        for record in reader.records() {
            let record = record?;
            let secret = Zeroizing::new(record.get(password).unwrap_or_default().to_owned());
            let imported = !secret.is_empty()
                && store.import_login(
                    vault,
                    &NewLogin {
                        url: record.get(url).unwrap_or_default(),
                        username: record.get(username).unwrap_or_default(),
                        password: &secret,
                        created_ms: now_ms,
                    },
                )?;
            if imported {
                result.imported += 1;
            } else {
                result.skipped += 1;
            }
        }
        Ok(result)
    })
}

/// Đọc tệp cookie dạng JSON (tiện ích Cookie-Editor, EditThisCookie) hoặc Netscape
/// (`cookies.txt`).
pub fn parse_cookies(text: &str, now_ms: i64) -> Result<Vec<ImportedCookie>> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let cookies = if text.starts_with(['[', '{']) {
        parse_json(text)?
    } else {
        parse_netscape(text)?
    };
    let now = now_ms / 1000;
    Ok(cookies
        .into_iter()
        .filter(|cookie| cookie.expires_at.is_none_or(|expires| expires > now))
        .collect())
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonFile {
    List(Vec<JsonCookie>),
    Wrapped { cookies: Vec<JsonCookie> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonCookie {
    name: String,
    value: String,
    domain: String,
    #[serde(default = "root_path")]
    path: String,
    /// Một số công cụ ghi số thập phân.
    #[serde(alias = "expires", default)]
    expiration_date: Option<f64>,
    #[serde(default)]
    secure: bool,
    #[serde(default)]
    http_only: bool,
    #[serde(default)]
    same_site: Option<String>,
}

fn root_path() -> String {
    "/".into()
}

fn parse_json(text: &str) -> Result<Vec<ImportedCookie>> {
    let (JsonFile::List(cookies) | JsonFile::Wrapped { cookies }) = serde_json::from_str(text)?;
    Ok(cookies
        .into_iter()
        .map(|cookie| ImportedCookie {
            name: cookie.name,
            value: cookie.value,
            domain: cookie.domain,
            path: cookie.path,
            // Puppeteer dùng -1 cho cookie phiên.
            expires_at: cookie
                .expiration_date
                .filter(|date| *date > 0.0)
                .map(|date| date as i64),
            secure: cookie.secure,
            http_only: cookie.http_only,
            same_site: match cookie
                .same_site
                .map(|value| value.to_lowercase())
                .as_deref()
            {
                Some("no_restriction" | "none") => Some(CookieSameSite::None),
                Some("lax") => Some(CookieSameSite::Lax),
                Some("strict") => Some(CookieSameSite::Strict),
                _ => None,
            },
        })
        .collect())
}

/// Bảy cột ngăn bằng tab: domain, include_subdomains, path, secure, expires, name, value.
fn parse_netscape(text: &str) -> Result<Vec<ImportedCookie>> {
    let mut cookies = Vec::new();
    for line in text.lines() {
        // Phần mở rộng của curl: cookie HttpOnly bắt đầu bằng một "chú thích" đặc biệt.
        let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(line) => (line, true),
            None => (line, false),
        };
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [domain, subdomains, path, secure, expires, name, value] = fields[..] else {
            return Err(MigrateError::UnknownCookieFormat);
        };
        let is_true = |field: &str| field.eq_ignore_ascii_case("true");
        let domain = domain.trim_start_matches('.');
        cookies.push(ImportedCookie {
            name: name.into(),
            value: value.into(),
            domain: if is_true(subdomains) {
                format!(".{domain}")
            } else {
                domain.into()
            },
            path: path.into(),
            expires_at: expires
                .parse()
                .map(|expires: i64| (expires > 0).then_some(expires))
                .map_err(|_| MigrateError::UnknownCookieFormat)?,
            secure: is_true(secure),
            http_only,
            same_site: None,
        });
    }
    Ok(cookies)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_chrome_and_firefox_csv() {
        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();
        let chrome = "\u{feff}name,url,username,password,note\n\
                      a,https://a.vn/login,an,\"p,1\"\"\",\n\
                      b,https://b.vn/,binh,,\n\
                      c,khong-phai-url,c,x,\n";
        let result = import_password_csv(chrome.as_bytes(), &store, &vault, 1).unwrap();
        assert_eq!(
            result,
            CsvImport {
                imported: 1,
                skipped: 2
            }
        );
        let id = store.logins_for("https://a.vn/").unwrap()[0].id;
        assert_eq!(
            store.reveal_login(&vault, id).unwrap().password.as_str(),
            "p,1\""
        );

        let firefox = "\"url\",\"username\",\"password\"\n\"https://c.vn\",\"c\",\"x\"\n";
        assert_eq!(
            import_password_csv(firefox.as_bytes(), &store, &vault, 1)
                .unwrap()
                .imported,
            1
        );
        assert!(matches!(
            import_password_csv("a,b\n1,2".as_bytes(), &store, &vault, 1),
            Err(MigrateError::MissingColumn("url"))
        ));
    }

    fn parse(text: &str) -> Result<Vec<ImportedCookie>> {
        parse_cookies(text, 1_000_000)
    }

    #[test]
    fn reads_both_cookie_formats_and_drops_expired() {
        let netscape = parse(
            "# Netscape HTTP Cookie File\n\
             .a.vn\tTRUE\t/\tTRUE\t99999\tsid\t1\n\
             #HttpOnly_a.vn\tFALSE\t/x\tFALSE\t0\ttoken\t2\n\
             .a.vn\tTRUE\t/\tTRUE\t5\told\t3\n",
        )
        .unwrap();
        assert_eq!(netscape.len(), 2);
        assert_eq!(
            (netscape[0].domain.as_str(), netscape[0].secure),
            (".a.vn", true)
        );
        assert!(netscape[1].http_only && netscape[1].expires_at.is_none());

        let json = parse(
            r#"[{"name":"sid","value":"1","domain":".a.vn","expirationDate":99999.5,
                 "secure":true,"httpOnly":true,"sameSite":"no_restriction"}]"#,
        )
        .unwrap();
        assert_eq!(json[0].same_site, Some(CookieSameSite::None));
        assert_eq!(json[0].expires_at, Some(99999));

        assert!(matches!(
            parse("linh tinh"),
            Err(MigrateError::UnknownCookieFormat)
        ));
    }
}
