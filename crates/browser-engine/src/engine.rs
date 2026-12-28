use std::{fmt, path::PathBuf, rc::Rc, str::FromStr, sync::Arc};

use serde::Deserialize;

use crate::{ContentBlocker, EngineError, UserScript};

/// Định danh một trang web đang sống trong nhân hiển thị.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewId(pub u64);

/// Vùng hiển thị tính bằng pixel logic, gốc ở góc trên trái của cửa sổ.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EngineKind {
    /// WebView2 (Windows), WKWebView (macOS), WebKitGTK (Linux).
    #[default]
    SystemWebView,
    /// Chromium Embedded Framework, cần cho Chrome Extensions Manifest V3 đầy đủ.
    Cef,
}

impl fmt::Display for EngineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SystemWebView => "webview",
            Self::Cef => "cef",
        })
    }
}

impl FromStr for EngineKind {
    type Err = EngineError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "webview" => Ok(Self::SystemWebView),
            "cef" => Ok(Self::Cef),
            _ => Err(EngineError::UnknownBackend(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ViewOptions {
    pub url: String,
    pub bounds: Bounds,
    pub zoom: f64,
}

/// Trạng thái điều hướng đọc trực tiếp từ nhân hiển thị.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NavigationState {
    pub url: Option<String>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// Những gì cần biết về trang trước khi cho nó ngủ đông.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PageState {
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// Người dùng đã nhập dữ liệu vào biểu mẫu mà chưa gửi.
    pub has_unsaved_input: bool,
    pub is_playing_media: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    None,
    Lax,
    Strict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCookie {
    pub name: String,
    pub value: String,
    /// Có dấu chấm ở đầu nếu cookie áp dụng cho cả tên miền con.
    pub domain: String,
    pub path: String,
    /// Giây kể từ Unix epoch; `None` là cookie phiên.
    pub expires_at: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<SameSite>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRequest {
    pub view: Option<ViewId>,
    pub url: String,
    pub suggested_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadDecision {
    /// Hủy bản tải của nhân hiển thị; trình tải đa luồng của trình duyệt sẽ tự tải.
    TakeOver,
    /// Để nhân hiển thị tự tải vào đường dẫn này (dùng cho `blob:`, `data:`...).
    Native(PathBuf),
}

/// Được gọi đồng bộ trong callback native mỗi khi trang muốn tải tệp xuống.
pub type DownloadPolicy = Rc<dyn Fn(&DownloadRequest) -> DownloadDecision>;

/// Sự kiện từ nhân hiển thị.
///
/// Backend có thể phát sự kiện ngay trong callback native, nên [`EventSink`] phải chuyển nó
/// vào event loop thay vì xử lý tại chỗ: gọi ngược vào WebView2 từ callback của chính nó gây
/// deadlock.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    LoadStarted {
        view: ViewId,
    },
    LoadFinished {
        view: ViewId,
    },
    /// URL hoặc khả năng tiến/lùi đã đổi mà không tải trang (ví dụ `history.pushState`).
    NavigationStateChanged {
        view: ViewId,
    },
    TitleChanged {
        view: ViewId,
        title: String,
    },
    FaviconChanged {
        view: ViewId,
        url: String,
    },
    PageStateCaptured {
        view: ViewId,
        state: PageState,
    },
    NewTabRequested {
        opener: ViewId,
        url: String,
        foreground: bool,
    },
    /// Trang bật/tắt chế độ toàn màn hình (ví dụ trình phát video).
    FullscreenChanged {
        view: ViewId,
        fullscreen: bool,
    },
    /// Tiến trình hiển thị của trang đã chết (crash hoặc hết bộ nhớ).
    ProcessGone {
        view: ViewId,
    },
    /// Bộ chặn nội dung vừa chặn một yêu cầu mạng của trang.
    RequestBlocked {
        view: ViewId,
    },
    /// Bộ chặn nội dung mới đã có hiệu lực trên mọi view.
    ContentBlockerReady,
    /// Người dùng gửi biểu mẫu đăng nhập. Dữ liệu do trang cung cấp nên không đáng tin;
    /// `page_url` thì do nhân hiển thị xác nhận.
    CredentialsSubmitted {
        view: ViewId,
        page_url: String,
        username: String,
        password: String,
    },
    /// Tin nhắn từ content script của một tiện ích.
    UserScriptMessage {
        world: String,
        body: String,
    },
    /// Nhân hiển thị cần chạy một lượt trên luồng chính.
    WorkScheduled,
    DownloadFinished {
        url: String,
        path: Option<PathBuf>,
        success: bool,
    },
}

pub type EventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// Hợp đồng mà mọi nhân hiển thị phải tuân theo.
///
/// `destroy_view` phải trả lại tài nguyên cho hệ điều hành: cơ chế ngủ đông tab dựa vào đó.
pub trait WebEngineTrait {
    fn kind(&self) -> EngineKind;

    /// Nhân hiển thị tự chạy được tiện ích Chrome (service worker, popup, declarativeNetRequest).
    fn runs_extensions_natively(&self) -> bool;

    /// Tạo view ở trạng thái ẩn và bắt đầu tải `options.url`.
    fn create_view(&mut self, options: ViewOptions) -> Result<ViewId, EngineError>;
    fn destroy_view(&mut self, view: ViewId) -> Result<(), EngineError>;

    fn navigate(&mut self, view: ViewId, url: &str) -> Result<(), EngineError>;
    fn reload(&mut self, view: ViewId, bypass_cache: bool) -> Result<(), EngineError>;
    fn stop(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn go_back(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn go_forward(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn navigation_state(&self, view: ViewId) -> Result<NavigationState, EngineError>;

    /// Tìm biểu tượng của trang; kết quả trả về qua [`EngineEvent::FaviconChanged`].
    fn request_favicon(&mut self, view: ViewId) -> Result<(), EngineError>;
    /// Đọc trạng thái trang; kết quả trả về qua [`EngineEvent::PageStateCaptured`].
    fn capture_page_state(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn run_script(&mut self, view: ViewId, script: &str) -> Result<(), EngineError>;

    fn set_bounds(&mut self, view: ViewId, bounds: Bounds) -> Result<(), EngineError>;
    /// Giao diện đang vẽ đè lên `height` pixel đầu tiên của các trang. Chỉ nhân nào không xếp
    /// chồng được với WebView của giao diện mới cần chừa chỗ.
    fn set_covered(&mut self, _height: f64) -> Result<(), EngineError> {
        Ok(())
    }
    fn set_visible(&mut self, view: ViewId, visible: bool) -> Result<(), EngineError>;
    fn focus(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn set_zoom(&mut self, view: ViewId, factor: f64) -> Result<(), EngineError>;
    fn toggle_devtools(&mut self, view: ViewId) -> Result<(), EngineError>;
    fn print(&mut self, view: ViewId) -> Result<(), EngineError>;

    /// Thay bộ chặn nội dung cho mọi view hiện có và về sau; `None` để tắt.
    fn set_content_blocker(&mut self, blocker: Option<ContentBlocker>) -> Result<(), EngineError>;
    /// Thay toàn bộ content script. Có hiệu lực trên mọi view từ lần tải trang kế tiếp.
    fn set_user_scripts(&mut self, scripts: Vec<UserScript>);

    /// Giá trị header `Cookie` mà trang sẽ gửi tới `url`.
    fn cookie_header(&self, view: ViewId, url: &str) -> Result<Option<String>, EngineError>;
    fn user_agent(&self) -> Option<String>;

    /// Ghi một cookie vào kho của nhân hiển thị. `None` nghĩa là nhân này dùng chung kho
    /// cookie với thanh công cụ, hãy ghi qua đó.
    fn import_cookie(&mut self, _cookie: &EngineCookie) -> Option<Result<(), EngineError>> {
        None
    }

    /// Xử lý việc mà nhân hiển thị đã xin bằng [`EngineEvent::WorkScheduled`].
    fn run_scheduled_work(&mut self) {}

    /// PID của tiến trình hiển thị trang, `None` nếu nền tảng chưa xác định được chắc chắn.
    fn process_id(&self, view: ViewId) -> Option<u32>;
    /// Yêu cầu cập nhật ánh xạ view → tiến trình (có thể hoàn tất bất đồng bộ).
    fn refresh_process_ids(&mut self);
}
