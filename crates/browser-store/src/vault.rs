use std::{fs, io::Write, path::Path};

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Generate, Payload},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use zeroize::Zeroizing;

use crate::{Result, StoreError};

const SERVICE: &str = "Oxide Browser Safe Storage";
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

/// Mã hóa mật khẩu trước khi ghi vào SQLite (AES-256-GCM).
///
/// Khóa chính nằm trong kho khóa của hệ điều hành. Trên máy Linux không có Secret Service,
/// khóa nằm trong một tệp chỉ chủ sở hữu đọc được; khi đó [`Vault::is_os_protected`] trả về
/// `false` để giao diện cảnh báo người dùng.
pub struct Vault {
    cipher: Aes256Gcm,
    os_protected: bool,
}

impl Vault {
    /// `account` phân biệt khóa của từng thư mục hồ sơ trên cùng một máy.
    pub fn open(account: &str, fallback_file: &Path) -> Result<Self> {
        // Khóa đã nằm trong tệp thì phải tiếp tục dùng nó: đổi sang khóa mới sẽ làm mọi mật
        // khẩu đã lưu không giải mã được nữa.
        if fallback_file.exists() {
            let key = read_key_file(fallback_file)?;
            return Ok(Self::with_key(&key, false));
        }
        match os_key(account) {
            Ok(key) => Ok(Self::with_key(&key, true)),
            Err(OsKeyError::Invalid) => Err(StoreError::InvalidKey),
            Err(OsKeyError::Unavailable(error)) => {
                tracing::warn!(%error, "không dùng được kho khóa hệ thống, chuyển sang tệp khóa");
                let key = new_key();
                write_key_file(fallback_file, &key)?;
                Ok(Self::with_key(&key, false))
            }
        }
    }

    /// Khóa chỉ sống trong RAM, dùng cho cửa sổ ẩn danh.
    pub fn ephemeral() -> Self {
        Self::with_key(&new_key(), true)
    }

    fn with_key(key: &[u8; KEY_LEN], os_protected: bool) -> Self {
        Self {
            cipher: Aes256Gcm::new(key.into()),
            os_protected,
        }
    }

    pub fn is_os_protected(&self) -> bool {
        self.os_protected
    }

    /// `context` được xác thực cùng bản mã: chép bản mã sang dòng khác sẽ không giải mã được.
    pub(crate) fn seal(&self, plaintext: &str, context: &str) -> Result<Vec<u8>> {
        let nonce = Nonce::generate();
        let payload = Payload {
            msg: plaintext.as_bytes(),
            aad: context.as_bytes(),
        };
        let ciphertext = self
            .cipher
            .encrypt(&nonce, payload)
            .map_err(|_| StoreError::Encrypt)?;
        Ok([nonce.as_slice(), &ciphertext].concat())
    }

    pub(crate) fn unseal(&self, sealed: &[u8], context: &str) -> Result<Zeroizing<String>> {
        let (nonce, ciphertext) = sealed
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(StoreError::Decrypt)?;
        let payload = Payload {
            msg: ciphertext,
            aad: context.as_bytes(),
        };
        let plaintext = self
            .cipher
            .decrypt(&Nonce::from(*nonce), payload)
            .map_err(|_| StoreError::Decrypt)?;
        String::from_utf8(plaintext)
            .map(Zeroizing::new)
            .map_err(|_| StoreError::Decrypt)
    }
}

fn new_key() -> Zeroizing<[u8; KEY_LEN]> {
    Zeroizing::new(aes_gcm::Key::<Aes256Gcm>::generate().into())
}

enum OsKeyError {
    Unavailable(keyring::Error),
    Invalid,
}

fn os_key(account: &str) -> Result<Zeroizing<[u8; KEY_LEN]>, OsKeyError> {
    let entry = keyring::Entry::new(SERVICE, account).map_err(OsKeyError::Unavailable)?;
    match entry.get_password() {
        Ok(encoded) => decode_key(&encoded).ok_or(OsKeyError::Invalid),
        Err(keyring::Error::NoEntry) => {
            let key = new_key();
            entry
                .set_password(&BASE64_STANDARD.encode(key.as_slice()))
                .map_err(OsKeyError::Unavailable)?;
            Ok(key)
        }
        Err(error) => Err(OsKeyError::Unavailable(error)),
    }
}

fn decode_key(encoded: &str) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    let bytes = Zeroizing::new(BASE64_STANDARD.decode(encoded.trim()).ok()?);
    <[u8; KEY_LEN]>::try_from(bytes.as_slice())
        .ok()
        .map(Zeroizing::new)
}

fn read_key_file(path: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    decode_key(&Zeroizing::new(fs::read_to_string(path)?)).ok_or(StoreError::InvalidKey)
}

fn write_key_file(path: &Path, key: &[u8; KEY_LEN]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(BASE64_STANDARD.encode(key).as_bytes())?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_and_detects_tampering() {
        let vault = Vault::ephemeral();
        let sealed = vault.seal("mật khẩu", "https://a.vn|an").unwrap();
        assert_eq!(
            vault.unseal(&sealed, "https://a.vn|an").unwrap().as_str(),
            "mật khẩu"
        );
        assert!(vault.unseal(&sealed, "https://evil.vn|an").is_err());

        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(vault.unseal(&tampered, "https://a.vn|an").is_err());
        assert!(vault.unseal(&[1, 2, 3], "").is_err());
        assert_ne!(sealed, vault.seal("mật khẩu", "https://a.vn|an").unwrap());
    }

    #[test]
    fn key_file_is_private_and_reused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("key");
        let key = new_key();
        write_key_file(&path, &key).unwrap();
        let sealed = Vault::with_key(&key, false).seal("x", "").unwrap();
        let reopened = Vault::open("test", &path).unwrap();
        assert!(!reopened.is_os_protected());
        assert_eq!(reopened.unseal(&sealed, "").unwrap().as_str(), "x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
