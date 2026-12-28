use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use sha2::{Digest, Sha256};

use crate::{ExtensionError, Result};

const ID_BYTES: usize = 16;
const SIGNATURE_CONTEXT: &[u8] = b"CRX3 SignedData\0";
/// DER của `AlgorithmIdentifier { rsaEncryption, NULL }`.
const RSA_ALGORITHM: &[u8] = &[
    0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
];

/// ID tiện ích gồm 32 chữ cái từ `a` tới `p`.
pub fn is_extension_id(id: &str) -> bool {
    id.len() == ID_BYTES * 2 && id.bytes().all(|b| matches!(b, b'a'..=b'p'))
}

/// Gói CRX3 đã xác minh chữ ký.
#[derive(Debug)]
pub struct CrxPackage<'a> {
    pub id: String,
    pub zip: &'a [u8],
}

impl<'a> CrxPackage<'a> {
    /// Kiểm tra gói được ký bởi đúng khóa sinh ra ID của nó, để không gói nào mạo danh được
    /// tiện ích khác (và đọc dữ liệu của tiện ích đó).
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let rest = bytes
            .strip_prefix(b"Cr24")
            .ok_or(ExtensionError::InvalidCrx("sai dấu hiệu"))?;
        let (version, rest) = read_u32(rest)?;
        if version != 3 {
            return Err(ExtensionError::InvalidCrx("chỉ hỗ trợ CRX phiên bản 3"));
        }
        let (header_len, rest) = read_u32(rest)?;
        let (header, zip) = rest
            .split_at_checked(header_len as usize)
            .ok_or(ExtensionError::InvalidCrx("phần đầu bị cắt cụt"))?;

        let mut proofs = Vec::new();
        let mut signed_data: &[u8] = &[];
        for (field, value) in Fields(header) {
            match field {
                2 => proofs.push(value),
                10000 => signed_data = value,
                _ => {}
            }
        }
        let id_bytes = Fields(signed_data)
            .find_map(|(field, value)| (field == 1).then_some(value))
            .filter(|id| id.len() == ID_BYTES)
            .ok_or(ExtensionError::InvalidCrx("thiếu ID"))?;

        let mut message = SIGNATURE_CONTEXT.to_vec();
        let signed_len = u32::try_from(signed_data.len())
            .map_err(|_| ExtensionError::InvalidCrx("phần ký quá lớn"))?;
        message.extend_from_slice(&signed_len.to_le_bytes());
        message.extend_from_slice(signed_data);
        message.extend_from_slice(zip);

        for proof in proofs {
            let mut public_key: &[u8] = &[];
            let mut signature: &[u8] = &[];
            for (field, value) in Fields(proof) {
                match field {
                    1 => public_key = value,
                    2 => signature = value,
                    _ => {}
                }
            }
            if Sha256::digest(public_key)[..ID_BYTES] != *id_bytes {
                continue;
            }
            let key = rsa_key_from_spki(public_key)
                .ok_or(ExtensionError::InvalidCrx("khóa công khai không phải RSA"))?;
            return UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key)
                .verify(&message, signature)
                .map(|()| Self {
                    id: encode_id(id_bytes),
                    zip,
                })
                .map_err(|_| ExtensionError::BadSignature);
        }
        Err(ExtensionError::BadSignature)
    }
}

fn encode_id(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .map(|nibble| char::from(b'a' + nibble))
        .collect()
}

fn read_u32(bytes: &[u8]) -> Result<(u32, &[u8])> {
    let (value, rest) = bytes
        .split_first_chunk::<4>()
        .ok_or(ExtensionError::InvalidCrx("tệp bị cắt cụt"))?;
    Ok((u32::from_le_bytes(*value), rest))
}

/// Các trường kiểu bytes (wire type 2) của một thông điệp protobuf.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let tag = self.varint()?;
        if tag & 7 != 2 {
            return None;
        }
        let length = usize::try_from(self.varint()?).ok()?;
        let (value, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some((tag >> 3, value))
    }
}

/// `ring` cần `RSAPublicKey` (PKCS#1) còn CRX chứa `SubjectPublicKeyInfo` bọc ngoài nó.
fn rsa_key_from_spki(spki: &[u8]) -> Option<&[u8]> {
    let (body, _) = der_value(spki, 0x30)?;
    let bit_string = body.strip_prefix(RSA_ALGORITHM)?;
    let (content, _) = der_value(bit_string, 0x03)?;
    // Byte đầu của BIT STRING là số bit thừa, luôn bằng 0 ở đây.
    content.strip_prefix(&[0])
}

fn der_value(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let rest = bytes.strip_prefix(&[tag])?;
    let (first, rest) = rest.split_first()?;
    if first & 0x80 == 0 {
        return rest.split_at_checked(usize::from(*first));
    }
    let (length, rest) = rest.split_at_checked(usize::from(first & 0x7f))?;
    if length.len() > 4 {
        return None;
    }
    let length = length
        .iter()
        .fold(0usize, |total, byte| (total << 8) | usize::from(*byte));
    rest.split_at_checked(length)
}

#[cfg(test)]
pub(crate) mod tests {
    use ring::{
        rand::SystemRandom,
        signature::{KeyPair, RSA_PKCS1_SHA256, RsaKeyPair},
    };

    use super::*;

    /// Khóa RSA 2048 chỉ dùng cho kiểm thử, sinh bằng `openssl genpkey`.
    const TEST_KEY: &[u8] = include_bytes!("../tests/fixtures/test-key.pk8");

    fn field(number: u64, value: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        for mut n in [number << 3 | 2, value.len() as u64] {
            while n >= 0x80 {
                output.push((n as u8 & 0x7f) | 0x80);
                n >>= 7;
            }
            output.push(n as u8);
        }
        output.extend_from_slice(value);
        output
    }

    fn der(tag: u8, value: &[u8]) -> Vec<u8> {
        let length = (value.len() as u16).to_be_bytes();
        [&[tag, 0x82], length.as_slice(), value].concat()
    }

    pub fn build_crx(zip: &[u8]) -> Vec<u8> {
        let key = RsaKeyPair::from_pkcs8(TEST_KEY).unwrap();
        let bits = der(0x03, &[&[0], key.public_key().as_ref()].concat());
        let spki = der(0x30, &[RSA_ALGORITHM, &bits].concat());
        let signed_data = field(1, &Sha256::digest(&spki)[..ID_BYTES]);
        let message = [
            SIGNATURE_CONTEXT,
            &(signed_data.len() as u32).to_le_bytes(),
            &signed_data,
            zip,
        ]
        .concat();
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            &message,
            &mut signature,
        )
        .unwrap();
        let proof = [field(1, &spki), field(2, &signature)].concat();
        let header = [field(2, &proof), field(10000, &signed_data)].concat();
        [
            b"Cr24",
            &3u32.to_le_bytes()[..],
            &(header.len() as u32).to_le_bytes(),
            &header,
            zip,
        ]
        .concat()
    }

    #[test]
    fn accepts_valid_and_rejects_modified_packages() {
        let crx = build_crx(b"noi dung zip");
        let package = CrxPackage::parse(&crx).unwrap();
        assert!(is_extension_id(&package.id));
        assert_eq!(package.zip, b"noi dung zip");

        let mut modified = crx.clone();
        *modified.last_mut().unwrap() ^= 1;
        assert!(matches!(
            CrxPackage::parse(&modified),
            Err(ExtensionError::BadSignature)
        ));
    }

    #[test]
    fn truncated_input_never_panics() {
        let crx = build_crx(b"zip");
        for length in 0..crx.len() - 3 {
            assert!(CrxPackage::parse(&crx[..length]).is_err());
        }
    }
}
