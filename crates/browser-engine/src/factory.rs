use std::rc::Rc;

use crate::{
    DownloadPolicy, EngineError, EngineKind, EventSink, WebEngineTrait,
    wry_backend::{WebViewHost, WryEngine},
};

/// Dựng nhân hiển thị được chọn lúc khởi động. Đây là nơi duy nhất cần sửa khi thêm backend.
pub fn create_engine(
    kind: EngineKind,
    host: Rc<WebViewHost>,
    sink: EventSink,
    downloads: DownloadPolicy,
) -> Result<Box<dyn WebEngineTrait>, EngineError> {
    match kind {
        EngineKind::SystemWebView => Ok(Box::new(WryEngine::new(host, sink, downloads))),
        #[cfg(all(feature = "cef", any(target_os = "linux", windows)))]
        EngineKind::Cef => Ok(Box::new(crate::cef_backend::CefEngine::new(
            host, sink, downloads,
        )?)),
        #[cfg(not(all(feature = "cef", any(target_os = "linux", windows))))]
        EngineKind::Cef => Err(EngineError::BackendUnavailable(kind)),
    }
}

/// CEF sinh các tiến trình con bằng cách chạy lại chính tệp thực thi này. Phải gọi trước mọi
/// việc khác trong `main`; `Some` là mã thoát của tiến trình con vừa hoàn thành nhiệm vụ.
pub fn run_subprocess() -> Option<i32> {
    #[cfg(all(feature = "cef", any(target_os = "linux", windows)))]
    return crate::cef_backend::run_subprocess();
    #[cfg(not(all(feature = "cef", any(target_os = "linux", windows))))]
    None
}
