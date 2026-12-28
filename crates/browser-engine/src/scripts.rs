//! JavaScript chạy trong trang web. Mọi kết quả trả về đều do trang kiểm soát được.

use serde::Deserialize;
use url::Url;

/// URL tuyệt đối của favicon mà trang khai báo, hoặc `/favicon.ico` theo quy ước.
pub const FAVICON: &str = r#"(() => {
  const icons = [...document.querySelectorAll('link[rel~="icon" i][href]')];
  const best = icons.find((i) => /svg/.test(i.type)) || icons.find((i) => /32|48|64/.test(i.sizes)) || icons[0];
  if (best) return best.href;
  return /^https?:$/.test(location.protocol) ? location.origin + '/favicon.ico' : '';
})()"#;

pub const PAGE_STATE: &str = r#"(() => {
  const edited = (e) => {
    if (e.disabled || e.readOnly) return false;
    if (/^(checkbox|radio)$/.test(e.type)) return e.checked !== e.defaultChecked;
    if (/^(hidden|submit|button|reset|image|search)$/.test(e.type)) return false;
    return e.value !== e.defaultValue;
  };
  return JSON.stringify({
    scrollX: window.scrollX,
    scrollY: window.scrollY,
    hasUnsavedInput: [...document.querySelectorAll('input, textarea')].some(edited),
    isPlayingMedia: [...document.querySelectorAll('video, audio')].some((m) => !m.paused && !m.ended && !m.muted),
  });
})()"#;

/// Báo cho trình duyệt khi người dùng gửi biểu mẫu có ô mật khẩu.
pub const CREDENTIALS: &str = r#"(() => {
  const post = window.ipc.postMessage.bind(window.ipc);
  let last = '';
  const report = (root) => {
    const password = [...root.querySelectorAll('input[type=password]')].find((i) => i.value);
    if (!password) return;
    const fields = [...root.querySelectorAll('input')];
    const username = fields.slice(0, fields.indexOf(password)).reverse()
      .find((i) => /^(text|email|tel|)$/.test(i.type) && i.value);
    const message = JSON.stringify({ username: username ? username.value : '', password: password.value });
    if (message === last) return;
    last = message;
    post(message);
  };
  addEventListener('submit', (e) => { if (e.isTrusted) report(e.target); }, true);
  addEventListener('keydown', (e) => {
    if (e.isTrusted && e.key === 'Enter' && e.target.type === 'password') report(e.target.form || document);
  }, true);
  addEventListener('click', (e) => {
    const button = e.isTrusted && e.target.closest && e.target.closest('button, input[type=submit], [role=button]');
    if (button) report(button.form || document);
  }, true);
})();"#;

const MAX_FAVICON_URL_LEN: usize = 64 * 1024;
const MAX_CREDENTIAL_LEN: usize = 4 * 1024;

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// Các nền tảng trả kết quả script dưới dạng JSON; kết quả của ta luôn là chuỗi.
pub fn decode_string(result: &str) -> Option<String> {
    serde_json::from_str::<String>(result)
        .ok()
        .filter(|value| !value.is_empty())
}

pub fn decode_favicon(result: &str) -> Option<String> {
    let value = decode_string(result).filter(|value| value.len() <= MAX_FAVICON_URL_LEN)?;
    let url = Url::parse(&value).ok()?;
    let allowed = match url.scheme() {
        "http" | "https" => true,
        "data" => url.path().starts_with("image/"),
        _ => false,
    };
    allowed.then_some(value)
}

pub fn decode_credentials(message: &str) -> Option<Credentials> {
    if message.len() > MAX_CREDENTIAL_LEN {
        return None;
    }
    serde_json::from_str::<Credentials>(message)
        .ok()
        .filter(|c| !c.password.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favicon_accepts_only_image_like_urls() {
        assert_eq!(
            decode_favicon(r#""https://a.vn/i.png""#).as_deref(),
            Some("https://a.vn/i.png")
        );
        assert!(decode_favicon(r#""data:image/png;base64,AA==""#).is_some());
        assert!(decode_favicon(r#""data:text/html,<script>""#).is_none());
        assert!(decode_favicon(r#""javascript:alert(1)""#).is_none());
        assert!(decode_favicon("null").is_none());
    }

    #[test]
    fn credentials_require_a_password_and_sane_size() {
        assert!(decode_credentials(r#"{"username":"a","password":"b"}"#).is_some());
        assert!(decode_credentials(r#"{"username":"a","password":""}"#).is_none());
        assert!(decode_credentials("không phải json").is_none());
        let huge = format!(r#"{{"username":"","password":"{}"}}"#, "x".repeat(5000));
        assert!(decode_credentials(&huge).is_none());
    }
}
