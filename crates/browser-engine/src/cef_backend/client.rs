use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use cef::{
    BeforeDownloadCallback, Browser, BrowserHost, BrowserSettings, Callback, CefString, Client,
    DevToolsMessageObserver, DictionaryValue, DisplayHandler, DownloadHandler, DownloadItem,
    DownloadItemCallback, Frame, ImplBeforeDownloadCallback, ImplBrowser, ImplBrowserHost,
    ImplClient, ImplDevToolsMessageObserver, ImplDisplayHandler, ImplDownloadHandler,
    ImplDownloadItem, ImplDownloadItemCallback, ImplFrame, ImplKeyboardHandler,
    ImplLifeSpanHandler, ImplListValue, ImplLoadHandler, ImplProcessMessage, ImplRequest,
    ImplRequestHandler, ImplResourceRequestHandler, KeyEvent, KeyEventType, KeyboardHandler,
    LifeSpanHandler, LoadHandler, PopupFeatures, ProcessId, ProcessMessage, Registration, Request,
    RequestHandler, ResourceRequestHandler, ResourceType, ReturnValue, TerminationStatus,
    WindowInfo, WindowOpenDisposition, WrapClient, WrapDevToolsMessageObserver, WrapDisplayHandler,
    WrapDownloadHandler, WrapKeyboardHandler, WrapLifeSpanHandler, WrapLoadHandler,
    WrapRequestHandler, WrapResourceRequestHandler, rc::Rc as _, wrap_client,
    wrap_dev_tools_message_observer, wrap_display_handler, wrap_download_handler,
    wrap_keyboard_handler, wrap_life_span_handler, wrap_load_handler, wrap_request_handler,
    wrap_resource_request_handler,
};
use serde_json::{Value, json};

use super::{
    BlockerSlot, OpenBrowsers, app::PROCESS_ID_MESSAGE, devtools_message, window::OsKeyEvent,
};
use crate::{
    AcceleratorHandler, DownloadDecision, DownloadPolicy, DownloadRequest, EngineEvent, EventSink,
    Key, KeyChord, PageState, ResourceKind, ResourceRequest, ViewId, scripts,
};

/// "World" cô lập chứa script của ta: trang không đọc hay giả mạo được cầu nối trong đó.
const WORLD: &str = "oxide";
const BINDING: &str = "oxidePost";

/// `cef_event_flags_t`
const SHIFT_DOWN: u32 = 1 << 1;
const CONTROL_DOWN: u32 = 1 << 2;
const ALT_DOWN: u32 = 1 << 3;

/// Câu hỏi đang chờ trang trả lời qua giao thức DevTools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevToolsQuery {
    Favicon,
    PageState,
    UserAgent,
}

/// Trạng thái của một view, dùng chung cho mọi trình xử lý sự kiện của nó.
///
/// CEF giữ và buông các trình xử lý từ nhiều luồng, nên chúng dùng `Arc`. Nhưng nội dung thì
/// chỉ được chạm tới và hủy trên luồng chính: xem [`super::CefEngine::release_states`].
pub struct ViewState {
    id: ViewId,
    sink: EventSink,
    downloads: DownloadPolicy,
    blocker: BlockerSlot,
    accelerators: AcceleratorHandler,
    user_agent: Rc<RefCell<Option<String>>>,
    open: OpenBrowsers,
    /// View đã bị hủy; CEF còn gửi thêm vài sự kiện trong lúc đóng trang.
    detached: Cell<bool>,
    next_message: Cell<i32>,
    queries: RefCell<HashMap<i32, DevToolsQuery>>,
    /// Giữ cho bộ lắng nghe DevTools còn hiệu lực.
    observer: RefCell<Option<Registration>>,
    /// Những tệp mà trình tải của trình duyệt đã nhận thay CEF.
    taken_over: RefCell<HashSet<u32>>,
    /// PID do tiến trình hiển thị trang tự báo. Không đáng tin, chỉ dùng để đo RAM.
    process_id: Cell<Option<u32>>,
}

impl ViewState {
    pub fn new(
        id: ViewId,
        sink: EventSink,
        downloads: DownloadPolicy,
        blocker: BlockerSlot,
        accelerators: AcceleratorHandler,
        user_agent: Rc<RefCell<Option<String>>>,
        open: OpenBrowsers,
    ) -> Self {
        Self {
            id,
            sink,
            downloads,
            blocker,
            accelerators,
            user_agent,
            open,
            detached: Cell::new(false),
            next_message: Cell::new(1),
            queries: RefCell::default(),
            observer: RefCell::default(),
            taken_over: RefCell::default(),
            process_id: Cell::default(),
        }
    }

    pub fn process_id(&self) -> Option<u32> {
        self.process_id.get()
    }

    /// Nhận tin nhắn báo PID; trả về `false` nếu đó không phải tin nhắn của ta.
    fn process_reported(&self, source: ProcessId, message: Option<&mut ProcessMessage>) -> bool {
        let Some(message) = message else {
            return false;
        };
        if source != ProcessId::RENDERER || text(&message.name()) != PROCESS_ID_MESSAGE {
            return false;
        }
        let pid = message.argument_list().map(|arguments| arguments.int(0));
        if let Some(pid) = pid.and_then(|pid| u32::try_from(pid).ok())
            && pid > 0
        {
            self.process_id.set(Some(pid));
        }
        true
    }

    pub fn detach(&self) {
        self.detached.set(true);
        self.observer.take();
    }

    fn emit(&self, event: EngineEvent) {
        if !self.detached.get() {
            (self.sink)(event);
        }
    }

    fn send(&self, host: &BrowserHost, method: &str, params: Value) -> i32 {
        let id = self.next_message.get();
        self.next_message.set(id.wrapping_add(1).max(1));
        host.send_dev_tools_message(Some(&devtools_message(id, method, params)));
        id
    }

    /// Cài script nền và mở kênh trả kết quả. Dùng giao thức DevTools để không phải viết mã
    /// chạy bên trong tiến trình hiển thị trang.
    pub fn attach_devtools(self: &Arc<Self>, host: &BrowserHost) {
        *self.observer.borrow_mut() =
            host.add_dev_tools_message_observer(Some(&mut Observer::new(self.clone())));
        self.send(host, "Runtime.enable", json!({}));
        self.send(host, "Page.enable", json!({}));
        self.send(
            host,
            "Runtime.addBinding",
            json!({ "name": BINDING, "executionContextName": WORLD }),
        );
        let script = format!(
            "if (window === top) {{ const ipc = {{ postMessage: {BINDING} }}; {} }}",
            scripts::CREDENTIALS.replace("window.ipc", "ipc")
        );
        self.send(
            host,
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": script, "worldName": WORLD }),
        );
        if self.user_agent.borrow().is_none() {
            let id = self.send(host, "Browser.getVersion", json!({}));
            self.queries
                .borrow_mut()
                .insert(id, DevToolsQuery::UserAgent);
        }
    }

    pub fn evaluate(&self, host: &BrowserHost, query: DevToolsQuery, script: &str) {
        let id = self.send(
            host,
            "Runtime.evaluate",
            json!({ "expression": script, "returnByValue": true }),
        );
        self.queries.borrow_mut().insert(id, query);
    }

    fn answered(&self, id: i32, result: &[u8]) {
        let Some(query) = self.queries.borrow_mut().remove(&id) else {
            return;
        };
        let Ok(result) = serde_json::from_slice::<Value>(result) else {
            return;
        };
        // Các hàm giải mã nhận chuỗi ở dạng JSON, như những backend khác trả về.
        let text = result["result"]["value"].to_string();
        match query {
            DevToolsQuery::Favicon => {
                if let Some(url) = scripts::decode_favicon(&text) {
                    self.emit(EngineEvent::FaviconChanged { view: self.id, url });
                }
            }
            DevToolsQuery::PageState => {
                let state = scripts::decode_string(&text)
                    .and_then(|json| serde_json::from_str::<PageState>(&json).ok());
                if let Some(state) = state {
                    self.emit(EngineEvent::PageStateCaptured {
                        view: self.id,
                        state,
                    });
                }
            }
            DevToolsQuery::UserAgent => {
                *self.user_agent.borrow_mut() = result["userAgent"].as_str().map(str::to_owned);
            }
        }
    }

    fn posted(&self, browser: Option<&mut Browser>, params: &[u8]) {
        let Ok(params) = serde_json::from_slice::<Value>(params) else {
            return;
        };
        let payload = (params["name"] == BINDING)
            .then(|| params["payload"].as_str())
            .flatten();
        let page = browser.and_then(|browser| browser.main_frame());
        if let (Some(credentials), Some(page)) =
            (payload.and_then(scripts::decode_credentials), page)
        {
            self.emit(EngineEvent::CredentialsSubmitted {
                view: self.id,
                page_url: text(&page.url()),
                username: credentials.username,
                password: credentials.password,
            });
        }
    }

    fn open_tab(&self, url: Option<&CefString>, disposition: WindowOpenDisposition) {
        if let Some(url) = url {
            self.emit(EngineEvent::NewTabRequested {
                opener: self.id,
                url: url.to_string(),
                foreground: disposition != WindowOpenDisposition::NEW_BACKGROUND_TAB,
            });
        }
    }
}

fn text(value: &cef::CefStringUserfree) -> String {
    CefString::from(value).to_string()
}

wrap_dev_tools_message_observer! {
    struct Observer {
        state: Arc<ViewState>,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut Browser>,
            message_id: ::std::os::raw::c_int,
            success: ::std::os::raw::c_int,
            result: Option<&[u8]>,
        ) {
            if success == 1 {
                self.state.answered(message_id, result.unwrap_or_default());
            } else {
                self.state.queries.borrow_mut().remove(&message_id);
                let error = String::from_utf8_lossy(result.unwrap_or_default());
                tracing::warn!(%error, message_id, "trang từ chối lệnh DevTools");
            }
        }

        fn on_dev_tools_event(
            &self,
            browser: Option<&mut Browser>,
            method: Option<&CefString>,
            params: Option<&[u8]>,
        ) {
            if method.is_some_and(|method| method.to_string() == "Runtime.bindingCalled") {
                self.state.posted(browser, params.unwrap_or_default());
            }
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpan {
        state: Arc<ViewState>,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            self.state.open_tab(target_url, target_disposition);
            1
        }

        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            *self.state.open.borrow_mut() += 1;
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            let mut open = self.state.open.borrow_mut();
            *open = open.saturating_sub(1);
        }
    }
}

wrap_load_handler! {
    struct Load {
        state: Arc<ViewState>,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            _can_go_back: ::std::os::raw::c_int,
            _can_go_forward: ::std::os::raw::c_int,
        ) {
            let view = self.state.id;
            self.state.emit(if is_loading == 1 {
                EngineEvent::LoadStarted { view }
            } else {
                EngineEvent::LoadFinished { view }
            });
        }
    }
}

wrap_display_handler! {
    struct Display {
        state: Arc<ViewState>,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _url: Option<&CefString>,
        ) {
            if frame.is_some_and(|frame| frame.is_main() == 1) {
                self.state.emit(EngineEvent::NavigationStateChanged { view: self.state.id });
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                self.state.emit(EngineEvent::TitleChanged {
                    view: self.state.id,
                    title: title.to_string(),
                });
            }
        }

        fn on_fullscreen_mode_change(
            &self,
            _browser: Option<&mut Browser>,
            fullscreen: ::std::os::raw::c_int,
        ) {
            self.state.emit(EngineEvent::FullscreenChanged {
                view: self.state.id,
                fullscreen: fullscreen == 1,
            });
        }
    }
}

wrap_keyboard_handler! {
    struct Keyboard {
        state: Arc<ViewState>,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: OsKeyEvent<'_>,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let handled = event
                .filter(|event| event.type_ == KeyEventType::RAWKEYDOWN)
                .and_then(|event| chord(event.modifiers, event.windows_key_code))
                .is_some_and(|chord| (self.state.accelerators)(chord));
            i32::from(handled)
        }
    }
}

/// CEF dùng mã phím ảo của Windows trên mọi hệ điều hành.
fn chord(modifiers: u32, key_code: i32) -> Option<KeyChord> {
    let key = match key_code {
        0x09 => Key::Tab,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x25 => Key::Left,
        0x27 => Key::Right,
        0x30..=0x39 | 0x41..=0x5A => Key::Char(char::from(u8::try_from(key_code).ok()?)),
        0x60 => Key::Char('0'),
        0x6B | 0xBB => Key::Char('='),
        0x6D | 0xBD => Key::Char('-'),
        0x70..=0x87 => Key::Function(u8::try_from(key_code - 0x70 + 1).ok()?),
        _ => return None,
    };
    Some(KeyChord {
        ctrl: modifiers & CONTROL_DOWN != 0,
        shift: modifiers & SHIFT_DOWN != 0,
        alt: modifiers & ALT_DOWN != 0,
        key,
    })
}

wrap_download_handler! {
    struct Download {
        state: Arc<ViewState>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            1
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> ::std::os::raw::c_int {
            let (Some(item), Some(callback)) = (download_item, callback) else { return 0 };
            let request = DownloadRequest {
                view: Some(self.state.id),
                url: text(&item.url()),
                suggested_name: suggested_name.map(ToString::to_string).unwrap_or_default(),
            };
            match (self.state.downloads)(&request) {
                DownloadDecision::TakeOver => {
                    // Chưa có quyền hủy ở đây; `on_download_updated` sẽ hủy ngay sau đó.
                    self.state.taken_over.borrow_mut().insert(item.id());
                }
                DownloadDecision::Native(path) => {
                    callback.cont(Some(&path.to_string_lossy().as_ref().into()), 0);
                }
            }
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            let Some(item) = download_item else { return };
            let ended = item.is_complete() == 1
                || item.is_canceled() == 1
                || item.is_interrupted() == 1;
            if self.state.taken_over.borrow().contains(&item.id()) {
                if ended {
                    self.state.taken_over.borrow_mut().remove(&item.id());
                } else if let Some(callback) = callback {
                    callback.cancel();
                }
            } else if ended {
                let path = text(&item.full_path());
                self.state.emit(EngineEvent::DownloadFinished {
                    url: text(&item.url()),
                    path: (!path.is_empty()).then(|| path.into()),
                    success: item.is_complete() == 1,
                });
            }
        }
    }
}

wrap_request_handler! {
    struct Requests {
        state: Arc<ViewState>,
        blocking: ResourceRequestHandler,
    }

    impl RequestHandler {
        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            self.state.open_tab(target_url, target_disposition);
            1
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            is_navigation: ::std::os::raw::c_int,
            is_download: ::std::os::raw::c_int,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut ::std::os::raw::c_int>,
        ) -> Option<ResourceRequestHandler> {
            // Luồng mạng gọi hàm này nên không được chạm vào `state`.
            (is_navigation == 0 && is_download == 0).then(|| self.blocking.clone())
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            error_code: ::std::os::raw::c_int,
            _error_string: Option<&CefString>,
        ) {
            tracing::warn!(id = ?self.state.id, error_code, "tiến trình hiển thị trang đã dừng");
            self.state.process_id.set(None);
            self.state.emit(EngineEvent::ProcessGone { view: self.state.id });
        }
    }
}

// Sống hoàn toàn trên luồng mạng của CEF.
wrap_resource_request_handler! {
    struct Blocking {
        view: ViewId,
        sink: EventSink,
        blocker: BlockerSlot,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            let should_block =
                self.blocker.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            let Some(should_block) = should_block else { return ReturnValue::CONTINUE };
            let source_url = browser
                .and_then(|browser| browser.main_frame())
                .map(|frame| text(&frame.url()))
                .unwrap_or_default();
            let blocked = should_block(&ResourceRequest {
                url: &text(&request.url()),
                source_url: &source_url,
                kind: resource_kind(request.resource_type()),
            });
            if blocked {
                (self.sink)(EngineEvent::RequestBlocked { view: self.view });
                ReturnValue::CANCEL
            } else {
                ReturnValue::CONTINUE
            }
        }
    }
}

fn resource_kind(kind: ResourceType) -> ResourceKind {
    match kind {
        ResourceType::MAIN_FRAME | ResourceType::SUB_FRAME => ResourceKind::Document,
        ResourceType::STYLESHEET => ResourceKind::Stylesheet,
        ResourceType::SCRIPT
        | ResourceType::WORKER
        | ResourceType::SHARED_WORKER
        | ResourceType::SERVICE_WORKER => ResourceKind::Script,
        ResourceType::IMAGE | ResourceType::FAVICON => ResourceKind::Image,
        ResourceType::FONT_RESOURCE => ResourceKind::Font,
        ResourceType::MEDIA => ResourceKind::Media,
        ResourceType::XHR => ResourceKind::Xhr,
        ResourceType::PING | ResourceType::CSP_REPORT => ResourceKind::Ping,
        _ => ResourceKind::Other,
    }
}

wrap_client! {
    struct ViewClient {
        state: Arc<ViewState>,
        life_span: LifeSpanHandler,
        load: LoadHandler,
        display: DisplayHandler,
        keyboard: KeyboardHandler,
        download: DownloadHandler,
        requests: RequestHandler,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(self.life_span.clone())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(self.load.clone())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(self.display.clone())
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(self.keyboard.clone())
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(self.download.clone())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(self.requests.clone())
        }

        fn on_process_message_received(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            i32::from(self.state.process_reported(source_process, message))
        }
    }
}

pub fn new(state: &Arc<ViewState>) -> Client {
    let blocking = Blocking::new(state.id, state.sink.clone(), state.blocker.clone());
    ViewClient::new(
        state.clone(),
        LifeSpan::new(state.clone()),
        Load::new(state.clone()),
        Display::new(state.clone()),
        Keyboard::new(state.clone()),
        Download::new(state.clone()),
        Requests::new(state.clone(), blocking),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_codes_follow_the_shared_conventions() {
        let key = |code| chord(0, code).map(|chord| chord.key);
        assert_eq!(key(0x54), Some(Key::Char('T')));
        assert_eq!(key(0x6B), Some(Key::Char('=')));
        assert_eq!(key(0x7B), Some(Key::Function(12)));
        assert_eq!(key(0x10), None);
        let chord = chord(CONTROL_DOWN | SHIFT_DOWN, 0x54).unwrap();
        assert!(chord.ctrl && chord.shift && !chord.alt);
    }
}
