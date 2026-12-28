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
        EngineKind::Cef => Err(EngineError::BackendUnavailable(kind)),
    }
}
