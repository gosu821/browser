use std::{sync::Arc, time::Duration};

use base64::{Engine, prelude::BASE64_STANDARD};
use reqwest::{
    Client, Response,
    header::{CONTENT_TYPE, USER_AGENT},
};

use crate::CoreError;

const MAX_ICON_BYTES: usize = 64 * 1024;
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;
const SMALL_FILE_TIMEOUT: Duration = Duration::from_secs(60);

/// Kết nối mạng của chính trình duyệt (tải tệp, favicon, danh sách bộ lọc).
#[derive(Clone)]
pub struct Http {
    pub client: Client,
}

impl Http {
    pub fn new() -> Result<Self, CoreError> {
        // Đã có provider khác được cài thì dùng luôn cái đó.
        #[expect(
            deprecated,
            reason = "aws-lc có thuật toán hậu lượng tử nhưng cần CMake và NASM"
        )]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .pool_idle_timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self { client })
    }

    pub async fn fetch_text(&self, url: &str) -> Result<String, CoreError> {
        let response = self
            .client
            .get(url)
            .timeout(SMALL_FILE_TIMEOUT)
            .send()
            .await?
            .error_for_status()?;
        let bytes = read_limited(response, MAX_LIST_BYTES)
            .await?
            .unwrap_or_default();
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Tải favicon thành `data:` URL, nhờ đó giao diện không bao giờ phải truy cập mạng.
    pub async fn fetch_icon(&self, url: &str, user_agent: Option<String>) -> Option<Arc<str>> {
        let mut request = self.client.get(url).timeout(SMALL_FILE_TIMEOUT);
        if let Some(user_agent) = user_agent {
            request = request.header(USER_AGENT, user_agent);
        }
        let response = request.send().await.ok()?.error_for_status().ok()?;
        let declared = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let bytes = read_limited(response, MAX_ICON_BYTES).await.ok()??;
        let mime = image_type(&bytes, &declared)?;
        Some(format!("data:{mime};base64,{}", BASE64_STANDARD.encode(&bytes)).into())
    }
}

/// `None` nếu nội dung vượt quá giới hạn.
async fn read_limited(mut response: Response, limit: usize) -> Result<Option<Vec<u8>>, CoreError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > limit {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

/// Tin nội dung hơn header: nhiều máy chủ trả trang lỗi HTML với mã 200.
fn image_type(bytes: &[u8], declared: &str) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [0, 0, 1, 0, ..] => Some("image/x-icon"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ if declared == "image/svg+xml" => Some("image/svg+xml"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_recognised_by_content() {
        assert_eq!(image_type(b"\x89PNG\r\n", "text/plain"), Some("image/png"));
        assert_eq!(
            image_type(b"<svg/>", "image/svg+xml"),
            Some("image/svg+xml")
        );
        assert_eq!(image_type(b"<!doctype html>", "image/png"), None);
    }
}
