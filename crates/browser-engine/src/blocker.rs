use std::sync::Arc;

/// Loại tài nguyên trang web đang xin tải, theo cách gọi của bộ lọc quảng cáo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Document,
    Stylesheet,
    Image,
    Media,
    Font,
    Script,
    Xhr,
    WebSocket,
    Ping,
    Other,
}

impl ResourceKind {
    pub fn as_filter_type(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Stylesheet => "stylesheet",
            Self::Image => "image",
            Self::Media => "media",
            Self::Font => "font",
            Self::Script => "script",
            Self::Xhr => "xmlhttprequest",
            Self::WebSocket => "websocket",
            Self::Ping => "ping",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ResourceRequest<'a> {
    pub url: &'a str,
    /// URL của trang phát sinh yêu cầu.
    pub source_url: &'a str,
    pub kind: ResourceKind,
}

/// Trả lời có chặn một yêu cầu mạng hay không. CEF hỏi từ luồng mạng của nó.
pub type ShouldBlock = Arc<dyn Fn(&ResourceRequest<'_>) -> bool + Send + Sync>;

/// Bộ chặn nội dung ở tầng mạng, dưới hai dạng tương đương của cùng một tập luật.
///
/// - WebView2 và CEF cho phép hỏi từng yêu cầu mạng: backend gọi `should_block`.
/// - WebKit (Linux, macOS) không cho chặn từng yêu cầu từ tiến trình cha, nhưng nhận một
///   tập luật rồi tự biên dịch và áp dụng ngay trong tiến trình mạng: backend dùng
///   `webkit_rules`.
#[derive(Clone)]
pub struct ContentBlocker {
    pub should_block: ShouldBlock,
    /// Sinh JSON theo định dạng "content blocker" của WebKit. Tốn nhiều RAM nên chỉ được gọi
    /// khi WebKit chưa có bản biên dịch sẵn của `revision` trên đĩa.
    pub webkit_rules: Arc<dyn Fn() -> String + Send + Sync>,
    /// Đổi khi nội dung luật đổi, để backend biết cần biên dịch lại.
    pub revision: String,
}
