//! Phần chỉ có trên macOS: WKWebView.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
};

use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::NSObjectProtocol, runtime::ProtocolObject, sel,
};
use objc2_foundation::{NSError, NSObject, NSString, NSURL};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKScriptMessage,
    WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use tao::{platform::macos::WindowExtMacOS, window::Window};
use wry::{
    WebView, WebViewBuilder, WebViewBuilderExtDarwin, WebViewBuilderExtMacos, WebViewExtMacOS,
};

use super::{HostOptions, host::FilterDirs};
use crate::{
    AcceleratorHandler, ContentBlocker, DownloadDecision, DownloadPolicy, DownloadRequest,
    EngineError, EngineEvent, EventSink, RunAt, UserScript, ViewId,
};

const EXTENSION_MESSAGE_HANDLER: &str = "oxideExtension";

fn main_thread() -> Result<MainThreadMarker, EngineError> {
    MainThreadMarker::new()
        .ok_or_else(|| EngineError::Backend("WKWebView chỉ dùng được trên luồng chính".into()))
}

pub struct Container {
    /// Kho dữ liệu chỉ nằm trong RAM, dùng chung cho mọi tab ẩn danh.
    private_store: Option<Retained<WKWebsiteDataStore>>,
}

impl Container {
    pub fn attach(_window: &Window, options: &HostOptions) -> Result<Self, EngineError> {
        let private_store = if options.incognito {
            // SAFETY: đang ở luồng chính, đã được `main_thread` kiểm chứng.
            Some(unsafe { WKWebsiteDataStore::nonPersistentDataStore(main_thread()?) })
        } else {
            None
        };
        Ok(Self { private_store })
    }

    pub fn build(
        &self,
        window: &Window,
        _options: &HostOptions,
        mut builder: WebViewBuilder<'_>,
    ) -> Result<WebView, EngineError> {
        if let Some(store) = &self.private_store {
            // SAFETY: đang ở luồng chính, đã được `main_thread` kiểm chứng.
            let configuration = unsafe {
                let configuration = WKWebViewConfiguration::new(main_thread()?);
                configuration.setWebsiteDataStore(store);
                configuration
            };
            builder = builder.with_webview_configuration(configuration);
        }
        Ok(builder.build_as_child(window)?)
    }

    /// Hệ điều hành này không cho chỉnh cách vẽ của từng WebView.
    pub fn economize(&self, _webview: &WebView) {}

    pub fn raise(&self, window: &Window, webview: &WebView) -> Result<(), EngineError> {
        // `addSubview:` với một view đã có sẵn sẽ chuyển nó lên trên cùng.
        Ok(webview.reparent(window.ns_window().cast())?)
    }
}

/// Phím tắt trên macOS đi qua thanh menu của ứng dụng, do `browser-ui` dựng.
pub fn watch_accelerators(
    _webview: &WebView,
    _handler: &AcceleratorHandler,
) -> Result<(), EngineError> {
    Ok(())
}

pub fn configure_downloads<'a>(
    builder: WebViewBuilder<'a>,
    view: ViewId,
    policy: &DownloadPolicy,
    sink: &EventSink,
) -> WebViewBuilder<'a> {
    let policy = policy.clone();
    let on_finished = sink.clone();
    let on_gone = sink.clone();
    builder
        .with_download_started_handler(move |url, path| {
            let suggested_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match policy(&DownloadRequest {
                view: Some(view),
                url,
                suggested_name,
            }) {
                DownloadDecision::TakeOver => false,
                DownloadDecision::Native(destination) => {
                    *path = destination;
                    true
                }
            }
        })
        .with_download_completed_handler(move |url, path, success| {
            on_finished(EngineEvent::DownloadFinished { url, path, success });
        })
        .with_on_web_content_process_terminate_handler(move || {
            on_gone(EngineEvent::ProcessGone { view });
        })
}

pub fn reload_bypass_cache(webview: &WebView) -> Result<(), EngineError> {
    // SAFETY: gọi trên luồng chính, nơi WebView sống.
    unsafe { webview.webview().reloadFromOrigin() };
    Ok(())
}

pub fn stop(webview: &WebView) -> Result<(), EngineError> {
    // SAFETY: gọi trên luồng chính, nơi WebView sống.
    unsafe { webview.webview().stopLoading() };
    Ok(())
}

pub fn user_agent(webview: &WebView) -> Option<String> {
    // SAFETY: gọi trên luồng chính, nơi WebView sống.
    unsafe { webview.webview().customUserAgent() }
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

struct RuleState {
    sink: EventSink,
    current: RefCell<Option<Retained<WKContentRuleList>>>,
    controllers: RefCell<HashMap<ViewId, Retained<WKUserContentController>>>,
    generation: Cell<u64>,
}

impl RuleState {
    fn apply(&self, rules: Option<Retained<WKContentRuleList>>) {
        for controller in self.controllers.borrow().values() {
            // SAFETY: gọi trên luồng chính, nơi các WebView sống.
            unsafe {
                controller.removeAllContentRuleLists();
                if let Some(rules) = &rules {
                    controller.addContentRuleList(rules);
                }
            }
        }
        *self.current.borrow_mut() = rules;
        (self.sink)(EngineEvent::ContentBlockerReady);
    }

    /// Bỏ qua kết quả đến muộn nếu người dùng đã đổi bộ lọc trong lúc chờ.
    fn finish(&self, generation: u64, rules: Retained<WKContentRuleList>) {
        if self.generation.get() == generation {
            self.apply(Some(rules));
        }
    }
}

/// Tra bản biên dịch sẵn lần lượt trong `stores`; không kho nào có thì biên dịch vào kho cuối,
/// kho duy nhất được ghi.
fn load_rules(
    state: Rc<RuleState>,
    generation: u64,
    blocker: ContentBlocker,
    stores: Vec<Retained<WKContentRuleListStore>>,
    index: usize,
) {
    let Some(store) = stores.get(index).cloned() else {
        return;
    };
    let identifier = NSString::from_str(&blocker.revision);
    let on_found = RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
        // SAFETY: WebKit truyền con trỏ hợp lệ hoặc null; `retain` xử lý cả hai.
        if let Some(list) = unsafe { Retained::retain(list) } {
            state.finish(generation, list);
        } else if index + 1 < stores.len() {
            load_rules(
                state.clone(),
                generation,
                blocker.clone(),
                stores.clone(),
                index + 1,
            );
        } else {
            compile_rules(state.clone(), generation, &blocker, &stores[index]);
        }
    });
    // SAFETY: chuỗi và block đều được WebKit giữ lại tới khi tra xong.
    unsafe {
        store.lookUpContentRuleListForIdentifier_completionHandler(
            Some(&identifier),
            Some(&on_found),
        );
    }
}

fn compile_rules(
    state: Rc<RuleState>,
    generation: u64,
    blocker: &ContentBlocker,
    store: &WKContentRuleListStore,
) {
    let on_compiled = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        // SAFETY: WebKit truyền con trỏ hợp lệ hoặc null; `retain` xử lý cả hai.
        if let Some(list) = unsafe { Retained::retain(list) } {
            state.finish(generation, list);
            return;
        }
        // SAFETY: như trên.
        let reason = unsafe { error.as_ref() }
            .map(|error| error.localizedDescription().to_string())
            .unwrap_or_default();
        tracing::error!(reason, "WebKit không biên dịch được bộ lọc quảng cáo");
    });
    // SAFETY: các chuỗi và block đều được WebKit giữ lại tới khi biên dịch xong.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str(&blocker.revision)),
            Some(&NSString::from_str(&(blocker.webkit_rules)())),
            Some(&on_compiled),
        );
    }
}

/// Kho bộ lọc tại `directory`, dành cho cửa sổ ẩn danh.
fn rule_store_at(
    directory: &Path,
    mtm: MainThreadMarker,
) -> Option<Retained<WKContentRuleListStore>> {
    let url =
        NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&directory.to_string_lossy()), true);
    // SAFETY: `mtm` chứng minh ta đang ở luồng chính; `url` khác null.
    unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) }
}

pub struct EngineState {
    rules: Rc<RuleState>,
    /// Chỉ cửa sổ ẩn danh đặt; khi đó kho mặc định của WebKit chỉ được đọc.
    private_filter_dir: Option<PathBuf>,
    user_scripts: HashMap<ViewId, InstalledScripts>,
    processes: HashMap<ViewId, u32>,
}

impl EngineState {
    pub(super) fn new(filter_dirs: &FilterDirs, sink: &EventSink) -> Self {
        let rules = RuleState {
            sink: sink.clone(),
            current: RefCell::default(),
            controllers: RefCell::default(),
            generation: Cell::new(0),
        };
        Self {
            rules: Rc::new(rules),
            private_filter_dir: filter_dirs
                .read_only
                .is_some()
                .then(|| filter_dirs.writable.clone()),
            user_scripts: HashMap::new(),
            processes: HashMap::new(),
        }
    }

    pub fn attach(
        &mut self,
        id: ViewId,
        webview: &WebView,
        sink: &EventSink,
        _downloads: &DownloadPolicy,
        scripts: &[UserScript],
    ) -> Result<(), EngineError> {
        let controller = webview.manager();
        if let Some(rules) = &*self.rules.current.borrow() {
            // SAFETY: gọi trên luồng chính, nơi WebView sống.
            unsafe { controller.addContentRuleList(rules) };
        }
        let mut installed = InstalledScripts::new(main_thread()?, controller.clone(), sink);
        installed.replace(scripts);
        self.user_scripts.insert(id, installed);
        self.rules.controllers.borrow_mut().insert(id, controller);
        Ok(())
    }

    pub fn set_user_scripts(&mut self, scripts: &[UserScript]) {
        for installed in self.user_scripts.values_mut() {
            installed.replace(scripts);
        }
    }

    pub fn view_loading(&mut self, _id: ViewId) {}

    pub fn detach(&mut self, id: ViewId) {
        self.rules.controllers.borrow_mut().remove(&id);
        self.user_scripts.remove(&id);
        self.processes.remove(&id);
    }

    pub fn set_content_blocker(
        &mut self,
        blocker: Option<ContentBlocker>,
    ) -> Result<(), EngineError> {
        let generation = self.rules.generation.get() + 1;
        self.rules.generation.set(generation);
        let Some(blocker) = blocker else {
            self.rules.apply(None);
            return Ok(());
        };
        let mtm = main_thread()?;
        let unavailable = || EngineError::Backend("không mở được kho bộ lọc của WebKit".into());
        // SAFETY: đang ở luồng chính, đã được `main_thread` kiểm chứng.
        let shared =
            unsafe { WKContentRuleListStore::defaultStore(mtm) }.ok_or_else(unavailable)?;
        let mut stores = vec![shared];
        if let Some(directory) = &self.private_filter_dir {
            stores.push(rule_store_at(directory, mtm).ok_or_else(unavailable)?);
        }
        load_rules(self.rules.clone(), generation, blocker, stores, 0);
        Ok(())
    }

    pub fn process_id(&self, view: ViewId) -> Option<u32> {
        self.processes.get(&view).copied()
    }

    pub fn refresh_process_ids(&mut self, views: &HashMap<ViewId, WebView>) {
        self.processes = views
            .iter()
            .filter_map(|(id, view)| Some((*id, web_process_id(view)?)))
            .collect();
    }
}

/// WebKit chỉ có API nội bộ cho PID, nên phải kiểm tra nó còn tồn tại trước khi gọi.
fn web_process_id(webview: &WebView) -> Option<u32> {
    let view = webview.webview();
    if !view.respondsToSelector(sel!(_webProcessIdentifier)) {
        return None;
    }
    // SAFETY: đã kiểm tra selector tồn tại; nó trả về `pid_t` và không có tác dụng phụ.
    let pid: i32 = unsafe { msg_send![&*view, _webProcessIdentifier] };
    u32::try_from(pid).ok().filter(|pid| *pid != 0)
}

struct MessageHandlerIvars {
    sink: EventSink,
}

define_class!(
    // SAFETY: NSObject không đặt yêu cầu gì với lớp con, và lớp này không cài đặt Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MessageHandlerIvars]
    struct ExtensionMessageHandler;

    unsafe impl NSObjectProtocol for ExtensionMessageHandler {}

    unsafe impl WKScriptMessageHandler for ExtensionMessageHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: gọi trên luồng chính bởi WebKit.
            let body = unsafe { message.body() };
            let Ok(text) = body.downcast::<NSString>() else {
                return;
            };
            if let Some((world, body)) = text.to_string().split_once('\n') {
                (self.ivars().sink)(EngineEvent::UserScriptMessage {
                    world: world.to_owned(),
                    body: body.to_owned(),
                });
            }
        }
    }
);

/// Content script của ta trong một view, tách khỏi những script do wry cài.
struct InstalledScripts {
    mtm: MainThreadMarker,
    controller: Retained<WKUserContentController>,
    handler: Retained<ExtensionMessageHandler>,
    scripts: Vec<Retained<WKUserScript>>,
    worlds: BTreeSet<String>,
}

impl InstalledScripts {
    fn new(
        mtm: MainThreadMarker,
        controller: Retained<WKUserContentController>,
        sink: &EventSink,
    ) -> Self {
        let handler = ExtensionMessageHandler::alloc(mtm)
            .set_ivars(MessageHandlerIvars { sink: sink.clone() });
        // SAFETY: `init` của NSObject luôn thành công.
        let handler: Retained<ExtensionMessageHandler> = unsafe { msg_send![super(handler), init] };
        Self {
            mtm,
            controller,
            handler,
            scripts: Vec::new(),
            worlds: BTreeSet::new(),
        }
    }

    fn world(&self, name: &str) -> Retained<WKContentWorld> {
        // SAFETY: `self.mtm` chứng minh ta đang ở luồng chính.
        unsafe { WKContentWorld::worldWithName(&NSString::from_str(name), self.mtm) }
    }

    fn replace(&mut self, scripts: &[UserScript]) {
        let name = NSString::from_str(EXTENSION_MESSAGE_HANDLER);
        let worlds: BTreeSet<String> = scripts.iter().map(|script| script.world.clone()).collect();
        // SAFETY: gọi trên luồng chính, nơi WebView sống.
        unsafe {
            for world in self.worlds.difference(&worlds) {
                self.controller
                    .removeScriptMessageHandlerForName_contentWorld(&name, &self.world(world));
            }
            for world in worlds.difference(&self.worlds) {
                self.controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*self.handler),
                    &self.world(world),
                    &name,
                );
            }
            if !self.scripts.is_empty() {
                // WebKit chỉ cho xóa tất cả, nên phải cài lại những script không phải của ta.
                let others = self.controller.userScripts();
                self.controller.removeAllUserScripts();
                for script in others {
                    if !self.scripts.contains(&script) {
                        self.controller.addUserScript(&script);
                    }
                }
            }
        }
        self.worlds = worlds;
        self.scripts = scripts.iter().map(|script| self.install(script)).collect();
    }

    fn install(&self, script: &UserScript) -> Retained<WKUserScript> {
        // SAFETY: gọi trên luồng chính, nơi WebView sống.
        unsafe {
            let user_script =
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(self.mtm),
                    &NSString::from_str(&script.source),
                    match script.run_at {
                        RunAt::DocumentStart => WKUserScriptInjectionTime::AtDocumentStart,
                        RunAt::DocumentEnd => WKUserScriptInjectionTime::AtDocumentEnd,
                    },
                    !script.all_frames,
                    &self.world(&script.world),
                );
            self.controller.addUserScript(&user_script);
            user_script
        }
    }
}
