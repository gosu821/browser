//! Phần chỉ có trên Linux: GTK 3 + WebKitGTK.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    ffi::CString,
    fs,
    path::{Path, PathBuf},
    ptr,
    rc::Rc,
    sync::Arc,
};

use gtk::{
    gdk,
    gio::{self, ffi as gio_ffi},
    glib::{self, translate::*},
    prelude::*,
};
use tao::{platform::unix::WindowExtUnix, window::Window};
use url::Url;
use webkit2gtk::{
    CacheModel, DownloadExt, HardwareAccelerationPolicy, NavigationPolicyDecision,
    NavigationPolicyDecisionExt, NavigationType, PolicyDecisionExt, PolicyDecisionType,
    SettingsExt, URIRequestExt, UserContentInjectedFrames, UserContentManager,
    UserContentManagerExt, UserScript as WebKitUserScript, UserScriptInjectionTime, WebContextExt,
    WebViewExt, ffi,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

use super::{HostOptions, host::FilterDirs};
use crate::{
    AcceleratorHandler, ContentBlocker, DownloadDecision, DownloadPolicy, DownloadRequest,
    EngineError, EngineEvent, EventSink, Key, KeyChord, RunAt, UserScript, ViewId,
};

const EXTENSION_MESSAGE_HANDLER: &str = "oxideExtension";
/// Tên tệp mà WebKit đặt cho mỗi bộ lọc đã biên dịch: tiền tố này rồi tới mã phiên bản.
const COMPILED_FILTER_PREFIX: &str = "ContentRuleList-";

pub struct Container {
    fixed: gtk::Fixed,
    #[cfg(feature = "cef")]
    focus_listener: FocusListener,
}

#[cfg(feature = "cef")]
type FocusListener = Rc<RefCell<Option<Box<dyn Fn()>>>>;

impl Container {
    pub fn attach(window: &Window, options: &HostOptions) -> Result<Self, EngineError> {
        let vbox = window.default_vbox().ok_or(EngineError::MissingContainer)?;

        // GtkFixed đòi cửa sổ luôn đủ lớn để chứa các con của nó, khiến người dùng không thể
        // thu nhỏ cửa sổ. Bọc trong ScrolledWindow để bỏ ràng buộc đó.
        let scroller = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
        let fixed = gtk::Fixed::new();
        scroller.add(&fixed);
        vbox.pack_start(&scroller, true, true, 0);
        scroller.show_all();

        // GTK giao phím cho cửa sổ trước rồi mới tới WebView đang có focus, nên chỉ cần bắt
        // một lần ở đây là phím tắt hoạt động trên mọi trang.
        let handler = options.accelerators.clone();
        window
            .gtk_window()
            .connect_key_press_event(move |_, event| match chord_from_event(event) {
                Some(chord) if handler(chord) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            });
        repaint_when_uncovered(window.gtk_window());
        Ok(Self {
            fixed,
            #[cfg(feature = "cef")]
            focus_listener: FocusListener::default(),
        })
    }

    pub fn build(
        &self,
        _window: &Window,
        _options: &HostOptions,
        builder: WebViewBuilder<'_>,
    ) -> Result<WebView, EngineError> {
        let webview = builder.build_gtk(&self.fixed)?;
        if let Some(context) = webview.webview().context() {
            // Tắt bộ đệm tiến trình của WebKit: đóng một tab là tiến trình của nó kết thúc
            // ngay thay vì nằm chờ tái sử dụng.
            context.set_cache_model(CacheModel::DocumentBrowser);
        }
        #[cfg(feature = "cef")]
        {
            let listener = self.focus_listener.clone();
            webview.webview().connect_grab_focus(move |_| {
                if let Some(listener) = &*listener.borrow() {
                    listener();
                }
            });
        }
        Ok(webview)
    }

    #[cfg(feature = "cef")]
    pub fn on_webview_focus(&self, callback: Box<dyn Fn()>) {
        *self.focus_listener.borrow_mut() = Some(callback);
    }

    /// Vẽ bằng CPU: giao diện chỉ gồm chữ và vài hình phẳng, không đáng để tiến trình của nó
    /// giữ cả một ngữ cảnh OpenGL.
    pub fn economize(&self, webview: &WebView) {
        if let Some(settings) = WebViewExt::settings(&webview.webview()) {
            settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
        }
    }

    pub fn raise(&self, _window: &Window, webview: &WebView) -> Result<(), EngineError> {
        if let Some(window) = webview.webview().window() {
            window.raise();
        }
        Ok(())
    }
}

/// Trên X11 không có compositor, WebKit không vẽ lại phần trang vừa bị menu hoặc cửa sổ khác
/// che. Khi có compositor hoặc trên Wayland, sự kiện này không xảy ra.
fn repaint_when_uncovered(window: &gtk::ApplicationWindow) {
    window.add_events(gdk::EventMask::VISIBILITY_NOTIFY_MASK);
    window.connect_event(|window, event| {
        let visibility = event.downcast_ref::<gdk::EventVisibility>();
        if visibility.is_some_and(|event| event.state() == gdk::VisibilityState::Unobscured) {
            window.queue_draw();
        }
        glib::Propagation::Proceed
    });
}

/// Trên GTK phím tắt được bắt ở cấp cửa sổ (xem [`Container::attach`]).
pub fn watch_accelerators(
    _webview: &WebView,
    _handler: &AcceleratorHandler,
) -> Result<(), EngineError> {
    Ok(())
}

fn chord_from_event(event: &gdk::EventKey) -> Option<KeyChord> {
    use gdk::keys::constants as k;

    let state = event.state();
    let keyval = event.keyval();
    let key = match keyval {
        k::Tab | k::ISO_Left_Tab => Key::Tab,
        k::Left => Key::Left,
        k::Right => Key::Right,
        k::Page_Up => Key::PageUp,
        k::Page_Down => Key::PageDown,
        k::plus | k::equal | k::KP_Add => Key::Char('='),
        k::minus | k::underscore | k::KP_Subtract => Key::Char('-'),
        k::KP_0 => Key::Char('0'),
        _ => match keyval
            .name()?
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
        {
            Some(number) => Key::Function(number),
            None => Key::Char(keyval.to_unicode()?.to_ascii_uppercase()),
        },
    };
    Some(KeyChord {
        ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        alt: state.contains(gdk::ModifierType::MOD1_MASK),
        key,
    })
}

/// WebKitGTK báo tải xuống theo từng `WebContext` chứ không theo từng view, nên việc bắt sự
/// kiện nằm trong [`EngineState::attach`].
pub fn configure_downloads<'a>(
    builder: WebViewBuilder<'a>,
    _view: ViewId,
    _policy: &DownloadPolicy,
    _sink: &EventSink,
) -> WebViewBuilder<'a> {
    builder
}

pub fn reload_bypass_cache(webview: &WebView) -> Result<(), EngineError> {
    webview.webview().reload_bypass_cache();
    Ok(())
}

pub fn stop(webview: &WebView) -> Result<(), EngineError> {
    webview.webview().stop_loading();
    Ok(())
}

pub fn user_agent(webview: &WebView) -> Option<String> {
    WebViewExt::settings(&webview.webview())?
        .user_agent()
        .map(Into::into)
}

type ViewRegistry = Rc<RefCell<HashMap<ViewId, webkit2gtk::WebView>>>;

pub struct EngineState {
    views: ViewRegistry,
    filters: Rc<FilterStore>,
    processes: ProcessMap,
    user_scripts: HashMap<ViewId, InstalledScripts>,
}

impl EngineState {
    pub(super) fn new(filter_dirs: &FilterDirs, sink: &EventSink) -> Self {
        let filters = FilterStore::new(
            filter_dirs.writable.clone(),
            filter_dirs.read_only.clone(),
            sink.clone(),
        );
        Self {
            views: ViewRegistry::default(),
            filters: Rc::new(filters),
            processes: ProcessMap::default(),
            user_scripts: HashMap::new(),
        }
    }

    pub fn attach(
        &mut self,
        id: ViewId,
        webview: &WebView,
        sink: &EventSink,
        downloads: &DownloadPolicy,
        scripts: &[UserScript],
    ) -> Result<(), EngineError> {
        let view = webview.webview();
        if let Some(manager) = view.user_content_manager() {
            self.filters.register(id, &manager);
            let mut installed = InstalledScripts::new(manager, sink);
            installed.replace(scripts);
            self.user_scripts.insert(id, installed);
        }
        if let Some(context) = view.context() {
            disconnect_download_handlers(&context);
            hook_downloads(
                &context,
                self.views.clone(),
                downloads.clone(),
                sink.clone(),
            );
        }
        observe(id, &view, sink);
        self.views.borrow_mut().insert(id, view);
        Ok(())
    }

    pub fn set_user_scripts(&mut self, scripts: &[UserScript]) {
        for installed in self.user_scripts.values_mut() {
            installed.replace(scripts);
        }
    }

    pub fn view_loading(&mut self, id: ViewId) {
        self.processes.assign_new_process(id);
    }

    pub fn detach(&mut self, id: ViewId) {
        self.views.borrow_mut().remove(&id);
        self.filters.unregister(id);
        self.user_scripts.remove(&id);
        self.processes.by_view.remove(&id);
    }

    pub fn set_content_blocker(
        &mut self,
        blocker: Option<ContentBlocker>,
    ) -> Result<(), EngineError> {
        self.filters.clone().replace(blocker)
    }

    pub fn process_id(&self, view: ViewId) -> Option<u32> {
        self.processes.by_view.get(&view).copied()
    }

    pub fn refresh_process_ids(&mut self, views: &HashMap<ViewId, WebView>) {
        self.processes.refresh(views.keys().copied());
    }
}

fn observe(id: ViewId, view: &webkit2gtk::WebView, sink: &EventSink) {
    let on_uri = sink.clone();
    view.connect_uri_notify(move |_| on_uri(EngineEvent::NavigationStateChanged { view: id }));

    let on_gone = sink.clone();
    view.connect_web_process_terminated(move |_, reason| {
        tracing::warn!(?id, ?reason, "tiến trình hiển thị trang đã dừng");
        on_gone(EngineEvent::ProcessGone { view: id });
    });

    // Trả về `false` để WebKit vẫn tự mở rộng phần tử ra toàn trang.
    let on_enter = sink.clone();
    view.connect_enter_fullscreen(move |_| {
        on_enter(EngineEvent::FullscreenChanged {
            view: id,
            fullscreen: true,
        });
        false
    });
    let on_leave = sink.clone();
    view.connect_leave_fullscreen(move |_| {
        on_leave(EngineEvent::FullscreenChanged {
            view: id,
            fullscreen: false,
        });
        false
    });

    // WebKitGTK không tự mở tab mới khi nhấp chuột giữa hoặc Ctrl+nhấp vào liên kết.
    let on_link = sink.clone();
    view.connect_decide_policy(move |_, decision, kind| {
        if kind != PolicyDecisionType::NavigationAction {
            return false;
        }
        let Some(action) = decision
            .downcast_ref::<NavigationPolicyDecision>()
            .and_then(|navigation| navigation.navigation_action())
        else {
            return false;
        };
        let ctrl = action.modifiers() & gdk::ModifierType::CONTROL_MASK.bits() != 0;
        let opens_tab = action.mouse_button() == 2 || (action.mouse_button() == 1 && ctrl);
        if action.navigation_type() != NavigationType::LinkClicked || !opens_tab {
            return false;
        }
        let Some(url) = action.request().and_then(|request| request.uri()) else {
            return false;
        };
        decision.ignore();
        on_link(EngineEvent::NewTabRequested {
            opener: id,
            url: url.into(),
            foreground: action.modifiers() & gdk::ModifierType::SHIFT_MASK.bits() != 0,
        });
        true
    });
}

/// Content script của ta trong một view, tách khỏi những script do wry cài.
struct InstalledScripts {
    manager: UserContentManager,
    scripts: Vec<WebKitUserScript>,
    worlds: BTreeSet<String>,
}

impl InstalledScripts {
    fn new(manager: UserContentManager, sink: &EventSink) -> Self {
        let sink = sink.clone();
        // WebKit không cho biết tin nhắn đến từ world nào, nên cầu nối tự ghi ID tiện ích vào
        // đầu tin nhắn. Trang web không với tới handler này vì nó chỉ tồn tại trong các world.
        manager.connect_script_message_received(
            Some(EXTENSION_MESSAGE_HANDLER),
            move |_, message| {
                let Some(text) = message.js_value().map(|value| value.to_string()) else {
                    return;
                };
                if let Some((world, body)) = text.split_once('\n') {
                    sink(EngineEvent::UserScriptMessage {
                        world: world.to_owned(),
                        body: body.to_owned(),
                    });
                }
            },
        );
        Self {
            manager,
            scripts: Vec::new(),
            worlds: BTreeSet::new(),
        }
    }

    fn replace(&mut self, scripts: &[UserScript]) {
        for script in self.scripts.drain(..) {
            self.manager.remove_script(&script);
        }
        let worlds: BTreeSet<String> = scripts.iter().map(|script| script.world.clone()).collect();
        for world in self.worlds.difference(&worlds) {
            self.manager
                .unregister_script_message_handler_in_world(EXTENSION_MESSAGE_HANDLER, world);
        }
        for world in worlds.difference(&self.worlds) {
            self.manager
                .register_script_message_handler_in_world(EXTENSION_MESSAGE_HANDLER, world);
        }
        self.worlds = worlds;
        for script in scripts {
            let script = to_webkit_script(script);
            self.manager.add_script(&script);
            self.scripts.push(script);
        }
    }
}

fn to_webkit_script(script: &UserScript) -> WebKitUserScript {
    WebKitUserScript::for_world(
        &script.source,
        if script.all_frames {
            UserContentInjectedFrames::AllFrames
        } else {
            UserContentInjectedFrames::TopFrame
        },
        match script.run_at {
            RunAt::DocumentStart => UserScriptInjectionTime::Start,
            RunAt::DocumentEnd => UserScriptInjectionTime::End,
        },
        &script.world,
        &[],
        &[],
    )
}

/// wry gắn thêm một trình xử lý tải xuống mặc định vào ngữ cảnh dùng chung với mỗi WebView
/// được tạo. Chúng không bao giờ được gỡ, và cái đầu tiên giành quyền quyết định của ta.
fn disconnect_download_handlers(context: &webkit2gtk::WebContext) {
    use glib::{gobject_ffi, prelude::ObjectType, translate::IntoGlib};

    // SAFETY: `context` còn sống, tên tín hiệu là chuỗi C hợp lệ, và việc gỡ một trình xử lý
    // chỉ hủy closure mà wry đã giao cho GObject sở hữu.
    unsafe {
        let signal =
            gobject_ffi::g_signal_lookup(c"download-started".as_ptr(), context.type_().into_glib());
        gobject_ffi::g_signal_handlers_disconnect_matched(
            context.as_ptr().cast(),
            gobject_ffi::G_SIGNAL_MATCH_ID,
            signal,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
}

fn hook_downloads(
    context: &webkit2gtk::WebContext,
    views: ViewRegistry,
    policy: DownloadPolicy,
    sink: EventSink,
) {
    context.connect_download_started(move |_, download| {
        let views = views.clone();
        let policy = policy.clone();
        let sink = sink.clone();
        download.connect_decide_destination(move |download, suggested_name| {
            let Some(url) = download.request().and_then(|request| request.uri()) else {
                return false;
            };
            let source = download.web_view();
            let view = views
                .borrow()
                .iter()
                .find_map(|(id, view)| (Some(view) == source.as_ref()).then_some(*id));
            let request = DownloadRequest {
                view,
                url: url.to_string(),
                suggested_name: suggested_name.to_owned(),
            };
            match policy(&request) {
                DownloadDecision::TakeOver => download.cancel(),
                DownloadDecision::Native(path) => {
                    let Ok(destination) = Url::from_file_path(&path) else {
                        return false;
                    };
                    download.set_destination(destination.as_str());
                    report_native_download(download, request.url, path, sink.clone());
                }
            }
            true
        });
    });
}

fn report_native_download(
    download: &webkit2gtk::Download,
    url: String,
    path: PathBuf,
    sink: EventSink,
) {
    // `finished` luôn được phát sau `failed`, nên ghi nhận lỗi rồi báo một lần duy nhất.
    let failed = Rc::new(Cell::new(false));
    let on_failed = failed.clone();
    download.connect_failed(move |_, _| on_failed.set(true));
    download.connect_finished(move |_| {
        sink(EngineEvent::DownloadFinished {
            url: url.clone(),
            path: Some(path.clone()),
            success: !failed.get(),
        });
    });
}

/// Bộ luật chặn đã biên dịch, dùng chung cho mọi view.
///
/// WebKit biên dịch luật thành bytecode trên đĩa rồi ánh xạ vào bộ nhớ, nên hàng chục nghìn
/// luật chỉ tốn một vùng nhớ chia sẻ duy nhất.
struct FilterStore {
    /// Kho được ghi và dọn.
    directory: PathBuf,
    /// Kho chung mà cửa sổ ẩn danh chỉ được đọc.
    read_only_directory: Option<PathBuf>,
    sink: EventSink,
    store: RefCell<Option<StorePtr>>,
    read_only_store: RefCell<Option<StorePtr>>,
    current: RefCell<Option<FilterPtr>>,
    managers: RefCell<HashMap<ViewId, UserContentManager>>,
    generation: Cell<u64>,
}

struct StorePtr(*mut ffi::WebKitUserContentFilterStore);

impl Drop for StorePtr {
    fn drop(&mut self) {
        // SAFETY: con trỏ do `webkit_user_content_filter_store_new` trả về và ta sở hữu nó.
        unsafe { glib::gobject_ffi::g_object_unref(self.0.cast()) }
    }
}

struct FilterPtr(*mut ffi::WebKitUserContentFilter);

impl Drop for FilterPtr {
    fn drop(&mut self) {
        // SAFETY: con trỏ do hàm `*_finish` trả về kèm một tham chiếu thuộc về ta.
        unsafe { ffi::webkit_user_content_filter_unref(self.0) }
    }
}

/// Ngữ cảnh của một lần nạp/biên dịch luật bất đồng bộ.
struct PendingFilter {
    owner: Rc<FilterStore>,
    generation: u64,
    identifier: CString,
    rules: Arc<dyn Fn() -> String + Send + Sync>,
    /// Đang tra trong kho chỉ đọc; không thấy thì còn phải tra kho được ghi.
    in_read_only: bool,
}

/// Mở kho tại `directory` ở lần gọi đầu, những lần sau trả lại kho đã mở.
fn open_store(
    slot: &RefCell<Option<StorePtr>>,
    directory: &Path,
) -> Result<*mut ffi::WebKitUserContentFilterStore, EngineError> {
    if let Some(store) = &*slot.borrow() {
        return Ok(store.0);
    }
    fs::create_dir_all(directory).map_err(|error| {
        EngineError::Backend(format!("không tạo được {}: {error}", directory.display()))
    })?;
    let path = directory.to_string_lossy();
    // SAFETY: `path` sống tới hết lời gọi; hàm trả về một GObject mới thuộc về ta.
    let store =
        unsafe { ffi::webkit_user_content_filter_store_new(path.as_ref().to_glib_none().0) };
    *slot.borrow_mut() = Some(StorePtr(store));
    Ok(store)
}

/// Tìm bản biên dịch sẵn của `pending` trong `store`, kết quả về ở [`on_loaded`].
fn load(store: *mut ffi::WebKitUserContentFilterStore, pending: Box<PendingFilter>) {
    let identifier = pending.identifier.as_ptr();
    // SAFETY: `store` sống cùng `pending.owner`; `identifier` được WebKit sao chép trước khi
    // hàm trả về; quyền sở hữu `pending` chuyển cho `on_loaded`, vốn được gọi đúng một lần.
    unsafe {
        ffi::webkit_user_content_filter_store_load(
            store,
            identifier,
            ptr::null_mut(),
            Some(on_loaded),
            Box::into_raw(pending).cast(),
        );
    }
}

impl FilterStore {
    fn new(directory: PathBuf, read_only_directory: Option<PathBuf>, sink: EventSink) -> Self {
        Self {
            directory,
            read_only_directory,
            sink,
            store: RefCell::new(None),
            read_only_store: RefCell::new(None),
            current: RefCell::new(None),
            managers: RefCell::default(),
            generation: Cell::new(0),
        }
    }

    fn register(&self, id: ViewId, manager: &UserContentManager) {
        if let Some(filter) = &*self.current.borrow() {
            add_filter(manager, filter);
        }
        self.managers.borrow_mut().insert(id, manager.clone());
    }

    fn unregister(&self, id: ViewId) {
        self.managers.borrow_mut().remove(&id);
    }

    fn store(&self) -> Result<*mut ffi::WebKitUserContentFilterStore, EngineError> {
        open_store(&self.store, &self.directory)
    }

    /// Kho chỉ đọc, nếu có. WebKit tạo thư mục khi mở kho, nên chỉ mở khi thư mục đã tồn tại.
    fn read_only_store(&self) -> Option<*mut ffi::WebKitUserContentFilterStore> {
        let directory = self.read_only_directory.as_deref()?;
        if !directory.is_dir() {
            return None;
        }
        open_store(&self.read_only_store, directory).ok()
    }

    fn replace(self: Rc<Self>, blocker: Option<ContentBlocker>) -> Result<(), EngineError> {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let Some(blocker) = blocker else {
            self.apply(None);
            return Ok(());
        };
        let identifier = CString::new(blocker.revision)
            .map_err(|_| EngineError::Backend("mã phiên bản bộ lọc chứa ký tự NUL".into()))?;
        let read_only = self.read_only_store();
        let in_read_only = read_only.is_some();
        let store = match read_only {
            Some(store) => store,
            None => self.store()?,
        };
        let pending = Box::new(PendingFilter {
            owner: self,
            generation,
            identifier,
            rules: blocker.webkit_rules,
            in_read_only,
        });
        load(store, pending);
        Ok(())
    }

    fn apply(&self, filter: Option<FilterPtr>) {
        for manager in self.managers.borrow().values() {
            manager.remove_all_filters();
            if let Some(filter) = &filter {
                add_filter(manager, filter);
            }
        }
        *self.current.borrow_mut() = filter;
        release_free_memory();
        (self.sink)(EngineEvent::ContentBlockerReady);
    }

    /// Mỗi bản biên dịch chiếm vài chục MB đĩa, chỉ giữ bản đang dùng.
    fn remove_outdated(&self, identifier: &str) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let is_outdated = name
                .to_str()
                .and_then(|name| name.strip_prefix(COMPILED_FILTER_PREFIX))
                .is_some_and(|known| known != identifier);
            if is_outdated && let Err(error) = fs::remove_file(entry.path()) {
                tracing::warn!(%error, "không xóa được bộ lọc cũ");
            }
        }
    }
}

/// Biên dịch hơn trăm nghìn luật cần cả trăm MB tạm thời, mà glibc giữ lại phần đã giải phóng
/// để dùng tiếp. Trả nó về cho hệ điều hành vì việc này hiếm khi lặp lại.
fn release_free_memory() {
    #[cfg(target_env = "gnu")]
    // SAFETY: `malloc_trim` an toàn với đa luồng và không đụng tới vùng nhớ đang dùng.
    unsafe {
        libc::malloc_trim(0);
    }
}

fn add_filter(manager: &UserContentManager, filter: &FilterPtr) {
    // SAFETY: cả hai con trỏ đều đang sống; WebKit tự giữ thêm tham chiếu tới bộ lọc.
    unsafe { ffi::webkit_user_content_manager_add_filter(manager.to_glib_none().0, filter.0) }
}

/// Đã tìm xong bản biên dịch sẵn trên đĩa; nếu không có thì biên dịch từ JSON.
unsafe extern "C" fn on_loaded(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut gio_ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    // SAFETY: `data` là `Box<PendingFilter>` do `load` chuyển giao.
    let mut pending = unsafe { Box::from_raw(data.cast::<PendingFilter>()) };
    let mut error = ptr::null_mut();
    // SAFETY: `source` và `result` do chính lời gọi `load` cung cấp.
    let filter = unsafe {
        ffi::webkit_user_content_filter_store_load_finish(source.cast(), result, &mut error)
    };
    if !filter.is_null() {
        finish(&pending, FilterPtr(filter));
        return;
    }
    // SAFETY: khi thất bại, `error` là một GError thuộc về ta.
    unsafe { glib::ffi::g_clear_error(&mut error) };
    if pending.in_read_only {
        pending.in_read_only = false;
        match pending.owner.store() {
            Ok(store) => load(store, pending),
            Err(error) => tracing::error!(%error, "không mở được kho bộ lọc"),
        }
        return;
    }
    glib::MainContext::default().spawn_local(compile(pending));
}

async fn compile(pending: Box<PendingFilter>) {
    let generate = pending.rules.clone();
    let Ok(rules) = gio::spawn_blocking(move || generate()).await else {
        tracing::error!("không sinh được luật chặn quảng cáo");
        return;
    };
    let store = match pending.owner.store() {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(%error, "không mở được kho bộ lọc");
            return;
        }
    };
    let rules = glib::Bytes::from_owned(rules);
    let identifier = pending.identifier.as_ptr();
    // SAFETY: như trong `replace`; `rules` được WebKit giữ tham chiếu riêng, còn `pending`
    // được chuyển cho `on_saved`.
    unsafe {
        ffi::webkit_user_content_filter_store_save(
            store,
            identifier,
            rules.to_glib_none().0,
            ptr::null_mut(),
            Some(on_saved),
            Box::into_raw(pending).cast(),
        );
    }
}

unsafe extern "C" fn on_saved(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut gio_ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    // SAFETY: `data` là `Box<PendingFilter>` do `on_loaded` chuyển giao.
    let pending = unsafe { Box::from_raw(data.cast::<PendingFilter>()) };
    let mut error = ptr::null_mut();
    // SAFETY: `source` và `result` do chính lời gọi `save` cung cấp.
    let filter = unsafe {
        ffi::webkit_user_content_filter_store_save_finish(source.cast(), result, &mut error)
    };
    if filter.is_null() {
        // SAFETY: khi thất bại, `error` là một GError hợp lệ và thuộc về ta.
        let error: glib::Error = unsafe { from_glib_full(error) };
        tracing::error!(%error, "WebKit không biên dịch được bộ lọc quảng cáo");
        return;
    }
    finish(&pending, FilterPtr(filter));
}

fn finish(pending: &PendingFilter, filter: FilterPtr) {
    // Bỏ qua kết quả đến muộn nếu người dùng đã đổi bộ lọc trong lúc chờ.
    if pending.owner.generation.get() == pending.generation {
        pending.owner.apply(Some(filter));
        pending
            .owner
            .remove_outdated(&pending.identifier.to_string_lossy());
    }
}

/// Ánh xạ view → PID của `WebKitWebProcess`.
///
/// WebKitGTK không công bố PID, nhưng nó sinh tiến trình ngay trong lời gọi tải trang, nên
/// tiến trình con mới xuất hiện sau `load_url` chính là của view đó. Khi điều hướng sang tên
/// miền khác WebKit có thể đổi tiến trình; nếu cùng lúc có nhiều ứng viên thì ta để trống
/// thay vì đoán.
#[derive(Default)]
struct ProcessMap {
    by_view: HashMap<ViewId, u32>,
}

impl ProcessMap {
    fn unassigned(&self) -> Vec<u32> {
        let taken: BTreeSet<u32> = self.by_view.values().copied().collect();
        web_processes()
            .into_iter()
            .filter(|pid| !taken.contains(pid))
            .collect()
    }

    fn assign_new_process(&mut self, view: ViewId) {
        // Tiến trình sinh sau cùng có PID lớn nhất (trừ khi PID quay vòng).
        if let Some(pid) = self.unassigned().into_iter().max() {
            self.by_view.insert(view, pid);
        }
    }

    fn refresh(&mut self, views: impl Iterator<Item = ViewId>) {
        let alive: BTreeSet<u32> = web_processes().into_iter().collect();
        self.by_view.retain(|_, pid| alive.contains(pid));
        let orphans: Vec<ViewId> = views
            .filter(|view| !self.by_view.contains_key(view))
            .collect();
        let candidates = self.unassigned();
        // Thanh công cụ cũng có một tiến trình riêng: nó luôn là PID nhỏ nhất chưa gán.
        if let ([view], [_, pid]) = (orphans.as_slice(), candidates.as_slice()) {
            self.by_view.insert(*view, *pid);
        }
    }
}

fn web_processes() -> Vec<u32> {
    let own_pid = std::process::id();
    let mut pids: Vec<u32> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| is_web_process_of(*pid, own_pid))
        .collect();
    pids.sort_unstable();
    pids
}

fn is_web_process_of(pid: u32, parent: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    // Định dạng: `pid (comm) state ppid ...`; comm có thể chứa dấu ngoặc nên tìm từ cuối.
    let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
        return false;
    };
    let mut fields = stat[close + 1..].split_whitespace();
    let state = fields.next();
    stat[open + 1..close].starts_with("WebKitWebProces")
        && state != Some("Z")
        && fields.next().and_then(|ppid| ppid.parse().ok()) == Some(parent)
}
