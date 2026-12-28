use browser_engine::{Bounds, wry_backend::WebViewHost};
use serde_json::Value;
use wry::WebView;

const PAGE: &str = include_str!("../assets/index.html");
const STYLE: &str = include_str!("../assets/style.css");
const SCRIPT: &str = include_str!("../assets/app.js");

/// WebView vẽ thanh công cụ và các trang nội bộ.
///
/// Nó không bao giờ chạm tới mạng: CSP chỉ cho chạy script nhúng sẵn và ảnh `data:`, còn mọi
/// điều hướng đều bị chặn. Nhờ vậy nội dung web không có đường nào lẻn vào nơi được phép
/// gửi lệnh cho trình duyệt.
pub struct Interface {
    webview: WebView,
    visible: bool,
}

fn document(nonce: &str) -> String {
    // Thay `{{nonce}}` trước để nội dung của script không bị đụng tới.
    PAGE.replace("{{nonce}}", nonce)
        .replace("{{style}}", STYLE)
        .replace("{{script}}", SCRIPT)
}

impl Interface {
    pub fn new(
        host: &WebViewHost,
        bounds: Bounds,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let nonce: String = {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes)?;
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        let webview = host.build(|builder| {
            builder
                .with_bounds(bounds.into())
                .with_html(document(&nonce))
                .with_transparent(false)
                .with_focused(true)
                .with_devtools(cfg!(debug_assertions))
                .with_navigation_handler(|url| {
                    // Chỉ cho phép tài liệu nhúng sẵn; `with_html` nạp nó dưới các dạng này.
                    url.is_empty() || url.starts_with("about:") || url.starts_with("data:text/html")
                })
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_ipc_handler(move |request| on_message(request.into_body()))
        })?;
        host.economize(&webview);
        Ok(Self {
            webview,
            visible: true,
        })
    }

    pub fn webview(&self) -> &WebView {
        &self.webview
    }

    /// `None` để ẩn hoàn toàn.
    pub fn set_bounds(&mut self, bounds: Option<Bounds>) -> wry::Result<()> {
        if let Some(bounds) = bounds {
            self.webview.set_bounds(bounds.into())?;
        }
        if self.visible != bounds.is_some() {
            self.visible = bounds.is_some();
            self.webview.set_visible(self.visible)?;
        }
        Ok(())
    }

    pub fn run(&self, script: &str) {
        if let Err(error) = self.webview.evaluate_script(script) {
            tracing::error!(%error, "không cập nhật được giao diện");
        }
    }

    pub fn reply(&self, id: u64, result: Result<Value, String>) {
        let (name, value) = match result {
            Ok(value) => ("resolve", value),
            Err(message) => ("reject", Value::String(message)),
        };
        self.run(&format!("oxide.{name}({id},{value})"));
    }

    pub fn toast(&self, message: &str) {
        self.run(&format!("oxide.toast({})", Value::from(message)));
    }

    pub fn focus(&self) {
        if let Err(error) = self.webview.focus() {
            tracing::warn!(%error, "không chuyển được bàn phím về giao diện");
        }
    }

    pub fn focus_omnibox(&self) {
        self.focus();
        self.run("oxide.focusOmnibox()");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_is_fully_assembled() {
        let page = document("abc");
        assert!(page.contains("script-src 'nonce-abc'"));
        assert!(!page.contains("{{"));
        // HTML kết thúc script tại đây dù nó nằm trong chuỗi hay chú thích.
        assert_eq!(page.matches("</script").count(), 1);
        assert!(!SCRIPT.contains("innerHTML"));
    }

    #[test]
    fn the_script_exposes_every_entry_point_used_from_rust() {
        let (_, exposed) = SCRIPT.split_once("window.oxide = {").unwrap();
        let (exposed, _) = exposed.split_once("};").unwrap();
        for name in ["apply", "resolve", "reject", "toast", "focusOmnibox"] {
            assert!(exposed.contains(name), "thiếu oxide.{name}");
        }
    }
}
