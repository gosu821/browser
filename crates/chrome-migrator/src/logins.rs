use std::path::Path;

use browser_store::{NewLogin, Store, Vault};
use zeroize::Zeroizing;

use crate::{
    Result,
    crypto::{DecryptError, Decryptor},
    database,
    migrate::Outcome,
    time::webkit_to_unix_ms,
};

pub fn import(file: &Path, decryptor: &Decryptor, store: &Store, vault: &Vault) -> Result<Outcome> {
    let logins = database::open(file)?;
    let mut statement = logins.prepare(
        "SELECT origin_url, signon_realm, username_value, password_value, date_created,
                blacklisted_by_user
         FROM logins",
    )?;
    let mut rows = statement.query([])?;
    let mut outcome = Outcome::default();
    while let Some(row) = rows.next()? {
        let origin_url: String = row.get(0)?;
        let signon_realm: String = row.get(1)?;
        // Mật khẩu của ứng dụng Android chỉ có `signon_realm`.
        let url = if origin_url.is_empty() {
            &signon_realm
        } else {
            &origin_url
        };
        if row.get(5)? {
            store.exclude_login_origin(url)?;
            continue;
        }
        let password = decryptor
            .decrypt(&row.get::<_, Vec<u8>>(3)?)
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map(Zeroizing::new)
                    .map_err(|_| DecryptError::Corrupt)
            });
        match password {
            // Mục đăng nhập liên kết (Google, Facebook...) không có mật khẩu.
            Ok(password) if password.is_empty() => {}
            Ok(password) => {
                let username: String = row.get(2)?;
                let created_ms = webkit_to_unix_ms(row.get(4)?).unwrap_or_default();
                let added = store.import_login(
                    vault,
                    &NewLogin {
                        url,
                        username: &username,
                        password: &password,
                        created_ms,
                    },
                )?;
                if added {
                    outcome.imported += 1;
                } else {
                    outcome.skipped += 1;
                }
            }
            Err(error) => outcome.fail(error),
        }
    }
    Ok(outcome)
}
