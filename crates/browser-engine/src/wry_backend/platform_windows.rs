//! Phần chỉ có trên Windows: WebView2.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use tao::{platform::windows::WindowExtWindows, window::Window};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    GetProcessExtendedInfosCompletedHandler, HistoryChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler, SourceChangedEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos},
        },
    },
    core::{BOOL, HSTRING, Interface, PWSTR, w},
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use super::{HostOptions, host::FilterDirs};
use crate::{
    AcceleratorHandler, ContentBlocker, DownloadDecision, DownloadPolicy, DownloadRequest,
    EngineError, EngineEvent, EventSink, Key, KeyChord, ResourceKind, ResourceRequest, UserScript,
    ViewId,
};

pub struct Container {
    parent: HWND,
    extensions_loaded: Cell<bool>,
}

impl Container {
    pub fn attach(window: &Window, _options: &HostOptions) -> Result<Self, EngineError> {
        Ok(Self {
            parent: HWND(window.hwnd() as _),
            extensions_loaded: Cell::new(false),
        })
    }

    pub fn build(
        &self,
        window: &Window,
        options: &HostOptions,
        mut builder: WebViewBuilder<'_>,
    ) -> Result<WebView, EngineError> {
        builder = builder.with_incognito(options.incognito);
        if let Some(directory) = &options.extensions_dir {
            // Mọi view dùng chung thư mục dữ liệu phải bật cùng tùy chọn, nhưng tiện ích chỉ
            // cần nạp một lần cho cả profile.
            builder = builder.with_browser_extensions_enabled(true);
            // Hồ sơ mới chưa có thư mục này, mà wry đọc nó và báo lỗi nếu thiếu. Khi đó chưa
            // đánh dấu đã nạp, để view tạo sau khi cài tiện ích đầu tiên còn nạp được.
            if directory.is_dir() && !self.extensions_loaded.replace(true) {
                builder = builder.with_extensions_path(directory);
            }
        }
        Ok(builder.build_as_child(window)?)
    }

    /// Hệ điều hành này không cho chỉnh cách vẽ của từng WebView.
    pub fn economize(&self, _webview: &WebView) {}

    pub fn raise(&self, _window: &Window, webview: &WebView) -> Result<(), EngineError> {
        debug_assert!(!self.parent.is_invalid());
        // SAFETY: `hwnd` là cửa sổ chứa của một WebView đang sống trên luồng này.
        unsafe {
            SetWindowPos(
                webview.hwnd(),
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
}

pub fn watch_accelerators(
    webview: &WebView,
    handler: &AcceleratorHandler,
) -> Result<(), EngineError> {
    let handler = handler.clone();
    let mut token = 0;
    // SAFETY: đăng ký và callback đều diễn ra trên luồng UI sở hữu WebView.
    unsafe {
        webview.controller().add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP;
                args.KeyEventKind(&mut kind)?;
                let pressed = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                if !pressed {
                    return Ok(());
                }
                let mut virtual_key = 0;
                args.VirtualKey(&mut virtual_key)?;
                if let Some(chord) = chord_from_virtual_key(virtual_key)
                    && handler(chord)
                {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

fn chord_from_virtual_key(code: u32) -> Option<KeyChord> {
    // SAFETY: GetKeyState chỉ đọc trạng thái bàn phím của luồng hiện tại.
    let is_down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    let key = match VIRTUAL_KEY(u16::try_from(code).ok()?) {
        VK_TAB => Key::Tab,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_OEM_PLUS | VK_ADD => Key::Char('='),
        VK_OEM_MINUS | VK_SUBTRACT => Key::Char('-'),
        VK_NUMPAD0 => Key::Char('0'),
        VIRTUAL_KEY(n) if (VK_F1.0..=VK_F24.0).contains(&n) => {
            Key::Function(u8::try_from(n - VK_F1.0 + 1).ok()?)
        }
        // Mã phím ảo của 0-9 và A-Z trùng với mã ASCII.
        VIRTUAL_KEY(n) if (0x30..=0x39).contains(&n) || (0x41..=0x5A).contains(&n) => {
            Key::Char(char::from(u8::try_from(n).ok()?))
        }
        _ => return None,
    };
    Some(KeyChord {
        ctrl: is_down(VK_CONTROL),
        shift: is_down(VK_SHIFT),
        alt: is_down(VK_MENU),
        key,
    })
}

pub fn configure_downloads<'a>(
    builder: WebViewBuilder<'a>,
    view: ViewId,
    policy: &DownloadPolicy,
    sink: &EventSink,
) -> WebViewBuilder<'a> {
    let policy = policy.clone();
    let sink = sink.clone();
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
            sink(EngineEvent::DownloadFinished { url, path, success });
        })
}

pub fn reload_bypass_cache(webview: &WebView) -> Result<(), EngineError> {
    // SAFETY: gọi COM trên luồng UI sở hữu WebView.
    unsafe {
        webview.webview().CallDevToolsProtocolMethod(
            w!("Page.reload"),
            w!(r#"{"ignoreCache":true}"#),
            None,
        )?;
    }
    Ok(())
}

pub fn stop(webview: &WebView) -> Result<(), EngineError> {
    // SAFETY: gọi COM trên luồng UI sở hữu WebView.
    unsafe { webview.webview().Stop()? };
    Ok(())
}

pub fn user_agent(webview: &WebView) -> Option<String> {
    // SAFETY: gọi COM trên luồng UI; chuỗi trả về được `take_pwstr` giải phóng.
    unsafe {
        let settings: ICoreWebView2Settings2 = webview.webview().Settings().ok()?.cast().ok()?;
        let mut value = PWSTR::null();
        settings.UserAgent(&mut value).ok()?;
        Some(take_pwstr(value))
    }
}

type SharedBlocker = Rc<RefCell<Option<ContentBlocker>>>;

pub struct EngineState {
    sink: EventSink,
    blocker: SharedBlocker,
    /// PID theo view; điền bất đồng bộ bởi [`EngineState::refresh_process_ids`].
    processes: Rc<RefCell<HashMap<ViewId, u32>>>,
}

impl EngineState {
    pub(super) fn new(_filter_dirs: &FilterDirs, sink: &EventSink) -> Self {
        Self {
            sink: sink.clone(),
            blocker: SharedBlocker::default(),
            processes: Rc::default(),
        }
    }

    pub fn attach(
        &mut self,
        id: ViewId,
        webview: &WebView,
        sink: &EventSink,
        _downloads: &DownloadPolicy,
        _scripts: &[UserScript],
    ) -> Result<(), EngineError> {
        // Content script do chính WebView2 chạy khi nạp tiện ích, không cần cầu nối.
        observe(id, webview, sink)?;
        block_requests(id, webview, sink, &self.blocker)?;
        Ok(())
    }

    /// WebView2 tự nạp tiện ích từ thư mục của chúng.
    pub fn set_user_scripts(&mut self, _scripts: &[UserScript]) {}

    pub fn view_loading(&mut self, _id: ViewId) {}

    pub fn detach(&mut self, id: ViewId) {
        self.processes.borrow_mut().remove(&id);
    }

    pub fn set_content_blocker(
        &mut self,
        blocker: Option<ContentBlocker>,
    ) -> Result<(), EngineError> {
        *self.blocker.borrow_mut() = blocker;
        (self.sink)(EngineEvent::ContentBlockerReady);
        Ok(())
    }

    pub fn process_id(&self, view: ViewId) -> Option<u32> {
        self.processes.borrow().get(&view).copied()
    }

    pub fn refresh_process_ids(&mut self, views: &HashMap<ViewId, WebView>) {
        if let Err(error) = request_process_ids(views, self.processes.clone()) {
            // WebView2 Runtime cũ chưa có API này: chỉ mất số liệu RAM theo tab.
            tracing::debug!(%error, "không đọc được danh sách tiến trình WebView2");
        }
    }
}

fn observe(id: ViewId, webview: &WebView, sink: &EventSink) -> Result<(), EngineError> {
    let core = webview.webview();
    let mut token = 0;
    let on_source = sink.clone();
    let on_history = sink.clone();
    let on_fullscreen = sink.clone();
    let on_failed = sink.clone();
    // SAFETY: đăng ký và callback đều diễn ra trên luồng UI sở hữu WebView.
    unsafe {
        core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |_, _| {
                on_source(EngineEvent::NavigationStateChanged { view: id });
                Ok(())
            })),
            &mut token,
        )?;
        core.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                on_history(EngineEvent::NavigationStateChanged { view: id });
                Ok(())
            })),
            &mut token,
        )?;
        core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |webview, _| {
                if let Some(webview) = webview {
                    let mut fullscreen = BOOL::default();
                    webview.ContainsFullScreenElement(&mut fullscreen)?;
                    on_fullscreen(EngineEvent::FullscreenChanged {
                        view: id,
                        fullscreen: fullscreen.as_bool(),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                {
                    on_failed(EngineEvent::ProcessGone { view: id });
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

fn block_requests(
    id: ViewId,
    webview: &WebView,
    sink: &EventSink,
    blocker: &SharedBlocker,
) -> Result<(), EngineError> {
    let core = webview.webview();
    let environment = webview.environment();
    let blocker = blocker.clone();
    let sink = sink.clone();
    let mut token = 0;
    // SAFETY: đăng ký và callback đều diễn ra trên luồng UI sở hữu WebView.
    unsafe {
        core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |webview, args| {
                let (Some(webview), Some(args)) = (webview, args) else {
                    return Ok(());
                };
                let blocker = blocker.borrow();
                let Some(blocker) = blocker.as_ref() else {
                    return Ok(());
                };

                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut context)?;
                let mut url = PWSTR::null();
                args.Request()?.Uri(&mut url)?;
                let url = take_pwstr(url);
                let mut source_url = PWSTR::null();
                webview.Source(&mut source_url)?;
                let source_url = take_pwstr(source_url);

                let request = ResourceRequest {
                    url: &url,
                    source_url: &source_url,
                    kind: resource_kind(context),
                };
                if (blocker.should_block)(&request) {
                    let response = environment.CreateWebResourceResponse(
                        None,
                        403,
                        &HSTRING::from("Blocked"),
                        &HSTRING::new(),
                    )?;
                    args.SetResponse(&response)?;
                    sink(EngineEvent::RequestBlocked { view: id });
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

fn resource_kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> ResourceKind {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => ResourceKind::Document,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => ResourceKind::Stylesheet,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => ResourceKind::Image,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => ResourceKind::Media,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => ResourceKind::Font,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => ResourceKind::Script,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => ResourceKind::Xhr,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => ResourceKind::WebSocket,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => ResourceKind::Ping,
        _ => ResourceKind::Other,
    }
}

/// Ghi PID của một tiến trình vẽ trang vào những view có khung chính nằm trong nó.
///
/// # Safety
///
/// Chỉ được gọi trên luồng UI, từ callback của `GetProcessExtendedInfos`.
unsafe fn collect_frames(
    infos: &ICoreWebView2ProcessExtendedInfoCollection,
    index: u32,
    view_by_frame: &HashMap<u32, ViewId>,
    found: &mut HashMap<ViewId, u32>,
) -> windows::core::Result<()> {
    // SAFETY: gọi COM trên luồng UI, theo điều kiện của hàm.
    unsafe {
        let info = infos.GetValueAtIndex(index)?;
        let process = info.ProcessInfo()?;
        let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
        process.Kind(&mut kind)?;
        if kind != COREWEBVIEW2_PROCESS_KIND_RENDERER {
            return Ok(());
        }
        let mut pid = 0;
        process.ProcessId(&mut pid)?;
        let Ok(pid) = u32::try_from(pid) else {
            return Ok(());
        };
        // Iterator không tự giữ tập hợp của nó: tập hợp phải sống tới hết vòng lặp, nếu
        // không WebView2 đọc bộ nhớ đã giải phóng và trình duyệt sập.
        let collection = info.AssociatedFrameInfos()?;
        let frames = collection.GetIterator()?;
        let mut has_current = BOOL::default();
        frames.HasCurrent(&mut has_current)?;
        while has_current.as_bool() {
            let mut frame = 0;
            frames
                .GetCurrent()?
                .cast::<ICoreWebView2FrameInfo2>()?
                .FrameId(&mut frame)?;
            if let Some(view) = view_by_frame.get(&frame) {
                found.insert(*view, pid);
            }
            frames.MoveNext(&mut has_current)?;
        }
    }
    Ok(())
}

/// Hỏi WebView2 tiến trình nào đang vẽ khung chính của từng view.
fn request_process_ids(
    views: &HashMap<ViewId, WebView>,
    processes: Rc<RefCell<HashMap<ViewId, u32>>>,
) -> windows::core::Result<()> {
    let Some(any_view) = views.values().next() else {
        return Ok(());
    };
    let mut view_by_frame = HashMap::new();
    for (id, webview) in views {
        let mut frame = 0;
        // SAFETY: gọi COM trên luồng UI sở hữu WebView.
        unsafe {
            webview
                .webview()
                .cast::<ICoreWebView2_20>()?
                .FrameId(&mut frame)?
        };
        view_by_frame.insert(frame, *id);
    }
    // SAFETY: gọi COM trên luồng UI; callback cũng được gọi trên luồng này.
    unsafe {
        any_view
            .environment()
            .cast::<ICoreWebView2Environment13>()?
            .GetProcessExtendedInfos(&GetProcessExtendedInfosCompletedHandler::create(Box::new(
                move |status, infos| {
                    status?;
                    let Some(infos) = infos else { return Ok(()) };
                    let mut found = HashMap::new();
                    let mut count = 0;
                    infos.Count(&mut count)?;
                    for index in 0..count {
                        // Một tiến trình trả lỗi thì chỉ bỏ qua tiến trình đó.
                        let _ = collect_frames(&infos, index, &view_by_frame, &mut found);
                    }
                    *processes.borrow_mut() = found;
                    Ok(())
                },
            )))
    }
}
