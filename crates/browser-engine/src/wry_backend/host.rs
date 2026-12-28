use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use tao::window::Window;
use wry::{
    Rect, WebContext, WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize},
};

use super::platform;
use crate::{AcceleratorHandler, Bounds, EngineError};

pub struct HostOptions {
    pub web_data_dir: PathBuf,
    /// Nơi giữ bộ lọc quảng cáo đã biên dịch. Tách khỏi `web_data_dir` để cửa sổ ẩn danh
    /// dùng lại được thay vì biên dịch lại từ đầu.
    pub filter_cache_dir: PathBuf,
    /// Thư mục chứa tiện ích đã giải nén, mỗi tiện ích một thư mục con.
    /// Chỉ WebView2 nạp trực tiếp được.
    pub extensions_dir: Option<PathBuf>,
    pub incognito: bool,
    pub accelerators: AcceleratorHandler,
}

/// Cửa sổ native cùng mọi thứ các WebView bên trong nó dùng chung.
///
/// Thanh công cụ và các tab chia sẻ một [`WebContext`], nhờ vậy chỉ có một bộ tiến trình
/// nền (mạng, GPU, cache) cho cả trình duyệt.
pub struct WebViewHost {
    window: Rc<Window>,
    container: platform::Container,
    context: RefCell<WebContext>,
    options: HostOptions,
}

impl WebViewHost {
    pub fn new(window: Rc<Window>, options: HostOptions) -> Result<Self, EngineError> {
        let container = platform::Container::attach(&window, &options)?;
        let context = RefCell::new(WebContext::new(Some(options.web_data_dir.clone())));
        Ok(Self {
            window,
            container,
            context,
            options,
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    #[cfg(all(feature = "cef", any(target_os = "linux", windows)))]
    pub(crate) fn options(&self) -> &HostOptions {
        &self.options
    }

    /// Gọi `callback` mỗi khi một WebView của cửa sổ nhận bàn phím.
    #[cfg(all(feature = "cef", target_os = "linux"))]
    pub(crate) fn on_webview_focus(&self, callback: impl Fn() + 'static) {
        self.container.on_webview_focus(Box::new(callback));
    }

    pub fn filter_cache_dir(&self) -> &Path {
        &self.options.filter_cache_dir
    }

    pub fn loads_extensions(&self) -> bool {
        cfg!(windows) && self.options.extensions_dir.is_some()
    }

    /// Tạo một WebView con của cửa sổ, đã gắn sẵn bộ bắt phím tắt.
    pub fn build(
        &self,
        configure: impl for<'a> FnOnce(WebViewBuilder<'a>) -> WebViewBuilder<'a>,
    ) -> Result<WebView, EngineError> {
        let mut context = self.context.borrow_mut();
        let builder = configure(WebViewBuilder::new_with_web_context(&mut context));
        let webview = self.container.build(&self.window, &self.options, builder)?;
        platform::watch_accelerators(&webview, &self.options.accelerators)?;
        Ok(webview)
    }

    /// Giảm bộ nhớ cho một WebView chỉ hiển thị giao diện đơn giản.
    pub fn economize(&self, webview: &WebView) {
        self.container.economize(webview);
    }

    /// Đưa WebView lên trên các WebView khác cùng cửa sổ.
    pub fn raise(&self, webview: &WebView) -> Result<(), EngineError> {
        self.container.raise(&self.window, webview)
    }

    /// Ghi cookie vào kho dùng chung thông qua một WebView bất kỳ của cửa sổ.
    pub fn import_cookie(
        &self,
        webview: &WebView,
        cookie: &crate::EngineCookie,
    ) -> Result<(), EngineError> {
        Ok(webview.set_cookie(&super::cookies::to_wry(cookie))?)
    }
}

impl From<Bounds> for Rect {
    fn from(bounds: Bounds) -> Self {
        // WebView kích thước 0 gây lỗi X11 và khiến WebView2 ngừng vẽ.
        Rect {
            position: LogicalPosition::new(bounds.x, bounds.y).into(),
            size: LogicalSize::new(bounds.width.max(1.0), bounds.height.max(1.0)).into(),
        }
    }
}
