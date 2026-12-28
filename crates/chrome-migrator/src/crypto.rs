//! Giải mã các giá trị Chrome bảo vệ bằng `os_crypt`.
//!
//! | Tiền tố | Hệ điều hành | Khóa |
//! |---|---|---|
//! | `v10` | Windows | AES-256-GCM, khóa trong `Local State` được DPAPI bọc |
//! | `v10` | macOS | AES-128-CBC, khóa dẫn xuất từ mục "Chrome Safe Storage" trong Keychain |
//! | `v10` | Linux | AES-128-CBC, khóa cố định của Chromium |
//! | `v11` | Linux | AES-128-CBC, khóa dẫn xuất từ Secret Service |
//! | `v20` | Windows | App-Bound Encryption, chỉ Chrome giải mã được |

use std::path::Path;

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, array::Array},
};
use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use sha1::Sha1;
use zeroize::Zeroizing;

const PREFIX_LEN: usize = 3;
const GCM_NONCE_LEN: usize = 12;
#[cfg_attr(windows, allow(dead_code))]
const PBKDF2_SALT: &[u8] = b"saltysalt";
const CBC_IV: [u8; 16] = [b' '; 16];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecryptError {
    #[error("được bảo vệ bằng App-Bound Encryption")]
    AppBound,
    #[error("không lấy được khóa giải mã từ hệ điều hành")]
    MissingKey,
    #[error("dữ liệu hỏng hoặc sai khóa")]
    Corrupt,
}

pub enum Key {
    #[cfg_attr(windows, allow(dead_code))]
    Cbc(Zeroizing<[u8; 16]>),
    #[cfg_attr(not(windows), allow(dead_code))]
    Gcm(Zeroizing<[u8; 32]>),
}

impl Key {
    #[cfg_attr(windows, allow(dead_code))]
    fn from_password(password: &[u8], rounds: u32) -> Self {
        let mut key = Zeroizing::new([0; 16]);
        pbkdf2::pbkdf2_hmac::<Sha1>(password, PBKDF2_SALT, rounds, key.as_mut());
        Self::Cbc(key)
    }

    fn decrypt(&self, data: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::Cbc(key) => {
                cbc::Decryptor::<aes::Aes128>::new(&Array::from(**key), &Array::from(CBC_IV))
                    .decrypt_padded_vec::<Pkcs7>(data)
                    .ok()
            }
            Self::Gcm(key) => {
                let (nonce, ciphertext) = data.split_first_chunk::<GCM_NONCE_LEN>()?;
                Aes256Gcm::new(&Array::from(**key))
                    .decrypt(&Nonce::from(*nonce), ciphertext)
                    .ok()
            }
        }
    }
}

/// Bộ khóa của một thư mục `User Data`.
#[derive(Default)]
pub struct Decryptor {
    pub v10: Option<Key>,
    pub v11: Vec<Key>,
}

impl Decryptor {
    pub fn load(user_data_dir: &Path) -> Self {
        platform::load(user_data_dir)
    }

    pub fn decrypt(&self, value: &[u8]) -> Result<Vec<u8>, DecryptError> {
        if value.is_empty() {
            return Ok(Vec::new());
        }
        let Some((prefix, data)) = value.split_at_checked(PREFIX_LEN) else {
            return platform::decrypt_unprefixed(value);
        };
        match prefix {
            b"v10" => {
                let key = self.v10.as_ref().ok_or(DecryptError::MissingKey)?;
                key.decrypt(data).ok_or(DecryptError::Corrupt)
            }
            b"v11" if self.v11.is_empty() => Err(DecryptError::MissingKey),
            b"v11" => self
                .v11
                .iter()
                .find_map(|key| key.decrypt(data))
                .ok_or(DecryptError::Corrupt),
            b"v20" => Err(DecryptError::AppBound),
            b"v12" => Err(DecryptError::MissingKey),
            _ => platform::decrypt_unprefixed(value),
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::{ptr, slice};

    use base64::{Engine, prelude::BASE64_STANDARD};
    use windows::Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData},
    };

    use super::*;
    use crate::locate::read_json;

    pub fn load(user_data_dir: &Path) -> Decryptor {
        Decryptor {
            v10: load_key(user_data_dir),
            v11: Vec::new(),
        }
    }

    fn load_key(user_data_dir: &Path) -> Option<Key> {
        let local_state = read_json(&user_data_dir.join("Local State"));
        let encoded = local_state["os_crypt"]["encrypted_key"].as_str()?;
        let wrapped = BASE64_STANDARD.decode(encoded).ok()?;
        let key = Zeroizing::new(unprotect(wrapped.strip_prefix(b"DPAPI")?)?);
        Some(Key::Gcm(Zeroizing::new(key.as_slice().try_into().ok()?)))
    }

    /// Chrome trước bản 80 mã hóa từng giá trị trực tiếp bằng DPAPI.
    pub fn decrypt_unprefixed(value: &[u8]) -> Result<Vec<u8>, DecryptError> {
        unprotect(value).ok_or(DecryptError::Corrupt)
    }

    /// DPAPI chỉ giải mã được dữ liệu do chính tài khoản Windows đang đăng nhập tạo ra.
    fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(data.len()).ok()?,
            pbData: data.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: `input` trỏ tới `data` còn sống và chỉ được đọc. Khi thành công, Windows
        // cấp phát `output` và ta giải phóng nó bằng LocalFree đúng một lần.
        unsafe {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut output).ok()?;
            let plaintext = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(output.pbData.cast())));
            Some(plaintext)
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    const ROUNDS: u32 = 1003;

    pub fn load(_user_data_dir: &Path) -> Decryptor {
        // macOS sẽ hỏi người dùng có cho phép đọc mục này không.
        let password = keyring::Entry::new("Chrome Safe Storage", "Chrome")
            .and_then(|entry| entry.get_password());
        let v10 = match password {
            Ok(password) => Some(Key::from_password(
                Zeroizing::new(password).as_bytes(),
                ROUNDS,
            )),
            Err(error) => {
                tracing::warn!(%error, "không đọc được khóa của Chrome trong Keychain");
                None
            }
        };
        Decryptor {
            v10,
            v11: Vec::new(),
        }
    }

    pub fn decrypt_unprefixed(value: &[u8]) -> Result<Vec<u8>, DecryptError> {
        Ok(value.to_vec())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::collections::HashMap;

    use secret_service::{EncryptionType, blocking::SecretService};

    use super::*;

    const ROUNDS: u32 = 1;

    pub fn load(user_data_dir: &Path) -> Decryptor {
        let is_chromium = user_data_dir
            .components()
            .any(|c| c.as_os_str() == "chromium");
        let application = if is_chromium { "chromium" } else { "chrome" };
        let v11 = match passwords(application) {
            Ok(passwords) => passwords
                .iter()
                .map(|password| Key::from_password(password, ROUNDS))
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "không truy cập được Secret Service");
                Vec::new()
            }
        };
        Decryptor {
            v10: Some(Key::from_password(b"peanuts", ROUNDS)),
            v11,
        }
    }

    fn passwords(application: &str) -> Result<Vec<Zeroizing<Vec<u8>>>, secret_service::Error> {
        let service = SecretService::connect(EncryptionType::Dh)?;
        let found = service.search_items(HashMap::from([("application", application)]))?;
        for item in &found.locked {
            item.unlock()?;
        }
        found
            .unlocked
            .iter()
            .chain(&found.locked)
            .map(|item| item.get_secret().map(Zeroizing::new))
            .collect()
    }

    pub fn decrypt_unprefixed(value: &[u8]) -> Result<Vec<u8>, DecryptError> {
        Ok(value.to_vec())
    }
}

#[cfg(test)]
pub mod tests {
    use aes_gcm::aead::Generate;
    use cbc::cipher::BlockModeEncrypt;

    use super::*;

    /// Mã hóa giống Chrome trên Linux khi không có kho khóa.
    pub fn encrypt_v10_linux(plaintext: &[u8]) -> Vec<u8> {
        let Key::Cbc(key) = Key::from_password(b"peanuts", 1) else {
            unreachable!()
        };
        let encrypted =
            cbc::Encryptor::<aes::Aes128>::new(&Array::from(*key), &Array::from(CBC_IV))
                .encrypt_padded_vec::<Pkcs7>(plaintext);
        [b"v10".as_slice(), &encrypted].concat()
    }

    fn linux_decryptor() -> Decryptor {
        Decryptor {
            v10: Some(Key::from_password(b"peanuts", 1)),
            v11: Vec::new(),
        }
    }

    #[test]
    fn derives_the_well_known_linux_key() {
        // Giá trị công khai trong mã nguồn Chromium (os_crypt_linux.cc).
        let Key::Cbc(key) = Key::from_password(b"peanuts", 1) else {
            unreachable!()
        };
        let expected = [
            0xfd, 0x62, 0x1f, 0xe5, 0xa2, 0xb4, 0x02, 0x53, 0x9d, 0xfa, 0x14, 0x7c, 0xa9, 0x27,
            0x27, 0x78,
        ];
        assert_eq!(*key, expected);
    }

    #[test]
    fn decrypts_cbc_values() {
        let encrypted = encrypt_v10_linux("mật khẩu".as_bytes());
        assert_eq!(
            linux_decryptor().decrypt(&encrypted).unwrap(),
            "mật khẩu".as_bytes()
        );
    }

    #[test]
    fn decrypts_windows_gcm_values() {
        let key = [7; 32];
        let nonce = Nonce::generate();
        let ciphertext = Aes256Gcm::new(&Array::from(key))
            .encrypt(&nonce, b"cookie".as_slice())
            .unwrap();
        let value = [b"v10".as_slice(), &nonce, &ciphertext].concat();
        let decryptor = Decryptor {
            v10: Some(Key::Gcm(Zeroizing::new(key))),
            v11: Vec::new(),
        };
        assert_eq!(decryptor.decrypt(&value).unwrap(), b"cookie");
    }

    #[test]
    fn reports_why_a_value_cannot_be_decrypted() {
        let decryptor = linux_decryptor();
        assert_eq!(decryptor.decrypt(b"v20abcdef"), Err(DecryptError::AppBound));
        assert_eq!(
            decryptor.decrypt(b"v11abcdef"),
            Err(DecryptError::MissingKey)
        );
        assert_eq!(decryptor.decrypt(b"v10abcdef"), Err(DecryptError::Corrupt));
        assert_eq!(decryptor.decrypt(b""), Ok(Vec::new()));
    }
}
