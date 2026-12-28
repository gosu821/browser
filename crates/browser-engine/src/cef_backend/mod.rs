//! Backend dùng Chromium Embedded Framework.
//!
//! Đổi vài trăm MB đĩa và nhiều RAM hơn lấy Chromium đầy đủ, nhờ đó chạy được tiện ích
//! Manifest V3 cùng service worker, popup và `declarativeNetRequest`. Chỉ có khi biên dịch
//! với feature `cef`. macOS không được hỗ trợ: ở đó CEF đòi các gói ứng dụng phụ riêng cho
//! từng loại tiến trình.
//!
//! CEF chạy ngay trên luồng chính theo chế độ `external_message_pump` (xem [`pump`]), nên mọi
//! callback, trừ phần chặn yêu cầu mạng, đều đến trên cùng luồng với phần còn lại.

mod app;
mod client;
mod cookies;
#[cfg(target_os = "linux")]
mod main_loop;
mod pump;

#[cfg_attr(target_os = "linux", path = "window_linux.rs")]
#[cfg_attr(windows, path = "window_windows.rs")]
mod window;

#[cfg(target_os = "linux")]
#[path = "keyboard_linux.rs"]
mod keyboard;

use std::{
    cell::RefCell,
    collections::HashMap,
    fs, io,
    path::Path,
    ptr,
    rc::Rc,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use cef::{
    Browser, BrowserHost, BrowserSettings, CefString, ImplBrowser, ImplBrowserHost,
    ImplCookieManager, ImplFrame, ImplPreferenceManager, ImplValue, Rect, RuntimeStyle, Settings,
    WindowInfo, args::Args, browser_host_create_browser_sync, cookie_manager_get_global_manager,
    do_message_loop_work, execute_process, initialize, shutdown, value_create,
};
use serde_json::json;

use self::{
    client::{DevToolsQuery, ViewState},
    pump::Pump,
    window::ParentWindow,
};
use crate::{
    Bounds, ContentBlocker, DownloadPolicy, EngineCookie, EngineError, EngineEvent, EngineKind,
    EventSink, NavigationState, ShouldBlock, UserScript, ViewId, ViewOptions, WebEngineTrait,
    scripts, wry_backend::WebViewHost,
};

/// Thời gian tối đa giữ luồng chính để chờ CEF trả lời một câu hỏi về cookie.
const COOKIE_WAIT: Duration = Duration::from_millis(500);
/// CEF phải đóng xong mọi trang trước khi `shutdown`, nếu không nó sẽ dừng đột ngột.
const CLOSE_WAIT: Duration = Duration::from_secs(3);
const TURN: Duration = Duration::from_millis(2);

type WindowHandle = cef::sys::cef_window_handle_t;
type BlockerSlot = Arc<RwLock<Option<ShouldBlock>>>;
/// Các trang CEF chưa đóng xong, kể cả những trang ta đã bỏ.
type OpenBrowsers = Rc<RefCell<usize>>;

pub fn run_subprocess() -> Option<i32> {
    check_api_version();
    let args = Args::new();
    let code = execute_process(
        Some(args.as_main_args()),
        Some(&mut app::new(Vec::new(), None)),
        ptr::null_mut(),
    );
    // Số âm nghĩa là đây là tiến trình chính.
    (code >= 0).then_some(code)
}

/// CEF chọn bộ API ở lời gọi đầu tiên, nên việc này phải đi trước mọi thứ khác.
fn check_api_version() {
    cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
}

struct View {
    browser: Browser,
    frame: WindowHandle,
    bounds: Bounds,
    state: Arc<ViewState>,
}

impl View {
    fn host(&self, id: ViewId) -> Result<BrowserHost, EngineError> {
        self.browser.host().ok_or(EngineError::UnknownView(id))
    }
}

pub struct CefEngine {
    host: Rc<WebViewHost>,
    parent: ParentWindow,
    sink: EventSink,
    downloads: DownloadPolicy,
    blocker: BlockerSlot,
    views: HashMap<ViewId, View>,
    /// Giữ mọi trạng thái cho tới khi CEF buông chúng, để chúng luôn bị hủy ở luồng này.
    states: Vec<(Arc<ViewState>, WindowHandle)>,
    covered: f64,
    next_id: u64,
    user_agent: Rc<RefCell<Option<String>>>,
    open: OpenBrowsers,
    loads_extensions: bool,
    pump: Pump,
}

impl CefEngine {
    pub fn new(
        host: Rc<WebViewHost>,
        sink: EventSink,
        downloads: DownloadPolicy,
    ) -> Result<Self, EngineError> {
        let parent = ParentWindow::of(&host)?;
        let options = host.options();
        let extensions = options
            .extensions_dir
            .as_deref()
            .map(app::unpacked_extensions)
            .unwrap_or_default();
        let loads_extensions = options.extensions_dir.is_some();
        let pump = Pump::start(sink.clone());

        let root = options.web_data_dir.join("cef");
        let profile = root.join("Default");
        forget_session(&profile);
        // Không có `cache_path` thì CEF giữ cookie và bộ đệm trong RAM.
        let cache = if options.incognito {
            CefString::default()
        } else {
            path_string(&profile)
        };
        let settings = Settings {
            // Sandbox của Linux cần một tệp setuid, của Windows cần liên kết thêm một thư viện
            // tĩnh; cả hai đều không đi kèm gói này.
            no_sandbox: 1,
            external_message_pump: 1,
            // Tham số dòng lệnh là của Oxide, ví dụ `--incognito`, không phải của Chromium.
            command_line_args_disabled: 1,
            root_cache_path: path_string(&root),
            cache_path: cache,
            persist_session_cookies: i32::from(!options.incognito),
            log_file: path_string(&root.join("cef.log")),
            ..Settings::default()
        };
        let args = Args::new();
        #[cfg(target_os = "linux")]
        let sources = main_loop::NewSources::watch();
        let started = initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app::new(extensions, Some(pump.scheduler()))),
            ptr::null_mut(),
        );
        if started != 1 {
            return Err(EngineError::CefStartup("xem cef.log trong thư mục hồ sơ"));
        }
        #[cfg(target_os = "linux")]
        sources.remove_restless();
        Ok(Self {
            host,
            parent,
            sink,
            downloads,
            blocker: BlockerSlot::default(),
            views: HashMap::new(),
            states: Vec::new(),
            covered: 0.0,
            next_id: 1,
            user_agent: Rc::default(),
            open: OpenBrowsers::default(),
            loads_extensions,
            pump,
        })
    }

    fn view(&self, id: ViewId) -> Result<&View, EngineError> {
        self.views.get(&id).ok_or(EngineError::UnknownView(id))
    }

    fn view_host(&self, id: ViewId) -> Result<BrowserHost, EngineError> {
        self.view(id)?.host(id)
    }

    fn release_states(&mut self) {
        self.states.retain(|(state, frame)| {
            let in_use = Arc::strong_count(state) > 1;
            if !in_use {
                self.parent.destroy_frame(*frame);
            }
            in_use
        });
    }

    fn place(&self, id: ViewId) -> Result<(), EngineError> {
        let view = self.view(id)?;
        self.parent.place(
            view.frame,
            view.host(id)?.window_handle(),
            &self.parent.to_physical(view.bounds),
            (self.covered * self.parent.scale_factor()).round() as i32,
        );
        Ok(())
    }

    /// Chạy CEF tại chỗ cho tới khi `done` hoặc hết giờ.
    ///
    /// Chỉ được gọi từ vòng lặp sự kiện của ta, không bao giờ từ trong một callback của CEF:
    /// CEF không cho lồng hai lượt xử lý vào nhau.
    fn run_until(&self, limit: Duration, done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            do_message_loop_work();
            if done() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(TURN);
        }
    }
}

impl WebEngineTrait for CefEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Cef
    }

    fn runs_extensions_natively(&self) -> bool {
        self.loads_extensions
    }

    fn create_view(&mut self, options: ViewOptions) -> Result<ViewId, EngineError> {
        let id = ViewId(self.next_id);
        self.next_id += 1;
        #[expect(
            clippy::arc_with_non_send_sync,
            reason = "CEF đếm tham chiếu từ nhiều luồng, còn nội dung chỉ dùng ở luồng chính"
        )]
        let state = Arc::new(ViewState::new(
            id,
            self.sink.clone(),
            self.downloads.clone(),
            self.blocker.clone(),
            self.host.options().accelerators.clone(),
            self.user_agent.clone(),
            self.open.clone(),
        ));
        let (frame, page) = self
            .parent
            .create_frame(&self.parent.to_physical(options.bounds));
        self.states.push((state.clone(), frame));
        let window_info = WindowInfo {
            // Chỉ kiểu Chrome mới có hệ thống tiện ích.
            runtime_style: RuntimeStyle::CHROME,
            ..WindowInfo::default().set_as_child(frame, &page)
        };
        // Mở trang trống trước để cài script nền xong rồi mới tải trang thật.
        let browser = browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client::new(&state)),
            Some(&CefString::default()),
            Some(&BrowserSettings::default()),
            None,
            None,
        )
        .ok_or_else(|| EngineError::Backend("CEF không tạo được trang".into()))?;
        let view = View {
            browser,
            frame,
            bounds: options.bounds,
            state,
        };
        let host = view.host(id)?;
        view.state.attach_devtools(&host);
        disable_duplicate_features(&host);
        self.parent.add_page(frame, host.window_handle());
        self.parent.set_visible(frame, host.window_handle(), false);
        self.views.insert(id, view);
        if options.zoom != 1.0 {
            self.set_zoom(id, options.zoom)?;
        }
        self.navigate(id, &options.url)?;
        Ok(id)
    }

    fn destroy_view(&mut self, view: ViewId) -> Result<(), EngineError> {
        let removed = self
            .views
            .remove(&view)
            .ok_or(EngineError::UnknownView(view))?;
        removed.state.detach();
        let host = removed.host(view)?;
        self.parent
            .set_visible(removed.frame, host.window_handle(), false);
        // `1`: không cho trang hỏi lại bằng `beforeunload`.
        host.close_browser(1);
        Ok(())
    }

    fn navigate(&mut self, view: ViewId, url: &str) -> Result<(), EngineError> {
        let frame = self
            .view(view)?
            .browser
            .main_frame()
            .ok_or(EngineError::UnknownView(view))?;
        frame.load_url(Some(&url.into()));
        Ok(())
    }

    fn reload(&mut self, view: ViewId, bypass_cache: bool) -> Result<(), EngineError> {
        let browser = &self.view(view)?.browser;
        if bypass_cache {
            browser.reload_ignore_cache();
        } else {
            browser.reload();
        }
        Ok(())
    }

    fn stop(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view)?.browser.stop_load();
        Ok(())
    }

    fn go_back(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view)?.browser.go_back();
        Ok(())
    }

    fn go_forward(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view)?.browser.go_forward();
        Ok(())
    }

    fn navigation_state(&self, view: ViewId) -> Result<NavigationState, EngineError> {
        let browser = &self.view(view)?.browser;
        Ok(NavigationState {
            url: browser
                .main_frame()
                .map(|frame| CefString::from(&frame.url()).to_string())
                .filter(|url| !url.is_empty() && url != "about:blank"),
            can_go_back: browser.can_go_back() == 1,
            can_go_forward: browser.can_go_forward() == 1,
        })
    }

    fn request_favicon(&mut self, view: ViewId) -> Result<(), EngineError> {
        let host = self.view_host(view)?;
        let state = &self.view(view)?.state;
        state.evaluate(&host, DevToolsQuery::Favicon, scripts::FAVICON);
        Ok(())
    }

    fn capture_page_state(&mut self, view: ViewId) -> Result<(), EngineError> {
        let host = self.view_host(view)?;
        let state = &self.view(view)?.state;
        state.evaluate(&host, DevToolsQuery::PageState, scripts::PAGE_STATE);
        Ok(())
    }

    fn run_script(&mut self, view: ViewId, script: &str) -> Result<(), EngineError> {
        if let Some(frame) = self.view(view)?.browser.main_frame() {
            frame.execute_java_script(Some(&script.into()), None, 0);
        }
        Ok(())
    }

    fn set_bounds(&mut self, view: ViewId, bounds: Bounds) -> Result<(), EngineError> {
        self.views
            .get_mut(&view)
            .ok_or(EngineError::UnknownView(view))?
            .bounds = bounds;
        self.place(view)
    }

    fn set_covered(&mut self, height: f64) -> Result<(), EngineError> {
        self.covered = height;
        self.views.keys().try_for_each(|view| self.place(*view))
    }

    fn set_visible(&mut self, view: ViewId, visible: bool) -> Result<(), EngineError> {
        let page = self.view_host(view)?.window_handle();
        self.parent
            .set_visible(self.view(view)?.frame, page, visible);
        Ok(())
    }

    fn focus(&mut self, view: ViewId) -> Result<(), EngineError> {
        let host = self.view_host(view)?;
        host.set_focus(1);
        self.parent.focus(host.window_handle());
        Ok(())
    }

    fn set_zoom(&mut self, view: ViewId, factor: f64) -> Result<(), EngineError> {
        // Chromium đo thu phóng theo thang logarit cơ số 1,2.
        self.view_host(view)?
            .set_zoom_level(factor.ln() / 1.2_f64.ln());
        Ok(())
    }

    fn toggle_devtools(&mut self, view: ViewId) -> Result<(), EngineError> {
        let host = self.view_host(view)?;
        if host.has_dev_tools() == 1 {
            host.close_dev_tools();
        } else {
            host.show_dev_tools(None, None, None, None);
        }
        Ok(())
    }

    fn print(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view_host(view)?.print();
        Ok(())
    }

    fn set_content_blocker(&mut self, blocker: Option<ContentBlocker>) -> Result<(), EngineError> {
        *self
            .blocker
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            blocker.map(|blocker| blocker.should_block);
        (self.sink)(EngineEvent::ContentBlockerReady);
        Ok(())
    }

    /// CEF tự nạp tiện ích từ thư mục của chúng.
    fn set_user_scripts(&mut self, _scripts: Vec<UserScript>) {}

    fn cookie_header(&self, _view: ViewId, url: &str) -> Result<Option<String>, EngineError> {
        let Some(manager) = cookie_manager_get_global_manager(None) else {
            return Ok(None);
        };
        let answer = cookies::Answer::default();
        let mut visitor = cookies::visitor(answer.clone());
        let accepted = manager.visit_url_cookies(Some(&url.into()), 1, Some(&mut visitor));
        // CEF không gọi `visit` khi không có cookie nào; dấu hiệu duy nhất là nó buông visitor.
        drop(visitor);
        if accepted == 1 && !self.run_until(COOKIE_WAIT, || answer.is_complete()) {
            tracing::warn!("CEF không kịp trả lời cookie cho tệp tải xuống");
        }
        Ok(answer.header())
    }

    fn user_agent(&self) -> Option<String> {
        self.user_agent.borrow().clone()
    }

    fn import_cookie(&mut self, cookie: &EngineCookie) -> Option<Result<(), EngineError>> {
        let stored = cookie_manager_get_global_manager(None).is_some_and(|manager| {
            manager.set_cookie(
                Some(&cookies::source_url(cookie).as_str().into()),
                Some(&cookies::to_cef(cookie)),
                None,
            ) == 1
        });
        Some(if stored {
            Ok(())
        } else {
            Err(EngineError::Backend("CEF từ chối cookie".into()))
        })
    }

    fn run_scheduled_work(&mut self) {
        self.pump.begin_turn();
        do_message_loop_work();
        self.release_states();
    }

    fn process_id(&self, view: ViewId) -> Option<u32> {
        self.views.get(&view)?.state.process_id()
    }

    /// Không cần dò: tiến trình hiển thị trang tự báo PID mỗi khi nhận trang mới.
    fn refresh_process_ids(&mut self) {}
}

impl Drop for CefEngine {
    fn drop(&mut self) {
        for (id, view) in self.views.drain() {
            view.state.detach();
            if let Ok(host) = view.host(id) {
                host.close_browser(1);
            }
        }
        let open = self.open.clone();
        if self.run_until(CLOSE_WAIT, || *open.borrow() == 0) {
            shutdown();
        } else {
            tracing::warn!("còn trang CEF chưa đóng xong, bỏ qua bước dọn dẹp của CEF");
        }
    }
}

/// Oxide có trình quản lý mật khẩu và tự động điền riêng; không để Chromium hỏi chồng lên.
///
/// Phải đợi tới khi có trang đầu tiên: trước đó hồ sơ của Chromium chưa mở xong.
fn disable_duplicate_features(host: &BrowserHost) {
    let Some(context) = host.request_context() else {
        return;
    };
    for name in [
        "credentials_enable_service",
        "autofill.profile_enabled",
        "autofill.credit_card_enabled",
    ] {
        let mut off = value_create();
        if let Some(off) = &off {
            off.set_bool(0);
        }
        // Chuỗi mặc định là con trỏ rỗng và làm CEF từ chối cả lời gọi.
        let mut error = CefString::from("");
        if context.set_preference(Some(&name.into()), off.as_mut(), Some(&mut error)) != 1 {
            tracing::warn!(name, %error, "Chromium từ chối đổi cài đặt");
        }
    }
}

/// Phiên do Oxide tự khôi phục. Nếu còn phiên riêng của Chromium thì sau một lần tắt đột ngột,
/// nó sẽ mở lại các trang cũ trong những cửa sổ nằm ngoài Oxide.
fn forget_session(profile: &Path) {
    let sessions = profile.join("Sessions");
    if let Err(error) = fs::remove_dir_all(&sessions)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %sessions.display(), "không xóa được phiên cũ của Chromium");
    }
}

/// Từ pixel logic sang pixel thật, làm tròn từng cạnh để các vùng kề nhau không hở.
fn scale(bounds: Bounds, factor: f64) -> Rect {
    let edge = |value: f64| (value * factor).round() as i32;
    let (x, y) = (edge(bounds.x), edge(bounds.y));
    Rect {
        x,
        y,
        width: (edge(bounds.x + bounds.width) - x).max(1),
        height: (edge(bounds.y + bounds.height) - y).max(1),
    }
}

fn path_string(path: &Path) -> CefString {
    path.to_string_lossy().as_ref().into()
}

/// Tham số JSON cho một lệnh DevTools.
fn devtools_message(id: i32, method: &str, params: serde_json::Value) -> Vec<u8> {
    json!({ "id": id, "method": method, "params": params })
        .to_string()
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_messages_are_valid_json() {
        let message = devtools_message(7, "Runtime.evaluate", json!({ "expression": "\"\n" }));
        let value: serde_json::Value = serde_json::from_slice(&message).unwrap();
        assert_eq!(value["id"], 7);
        assert_eq!(value["params"]["expression"], "\"\n");
    }
}
