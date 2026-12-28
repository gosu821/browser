use crate::{EngineKind, ViewId};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("lỗi WebView hệ thống: {0}")]
    WebView(#[from] wry::Error),

    #[error("không tìm thấy view {0:?}")]
    UnknownView(ViewId),

    #[error("bản build này không chứa nhân hiển thị `{0}`")]
    BackendUnavailable(EngineKind),

    #[error("nhân hiển thị không hợp lệ: `{0}` (chấp nhận: webview, cef)")]
    UnknownBackend(String),

    #[error("cửa sổ không có vùng chứa để gắn WebView")]
    MissingContainer,

    #[error("nhân hiển thị báo lỗi: {0}")]
    Backend(String),

    #[error("nhân CEF không khởi động được: {0}")]
    CefStartup(&'static str),

    #[cfg(windows)]
    #[error("lỗi WebView2: {0}")]
    WebView2(#[from] windows::core::Error),
}
