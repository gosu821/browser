use std::{
    collections::VecDeque,
    env,
    process::Command as Process,
    rc::Rc,
    sync::{Arc, Mutex},
};

use browser_core::{
    Browser, BrowserParts, Command, ContentArea, CoreEvent, CoreSink, DownloadRouter, Effect, Http,
    Profile, command_for,
};
use browser_engine::{
    Bounds, EngineCookie, EngineEvent, EngineKind, EventSink, KeyChord, create_engine,
    wry_backend::{HostOptions, WebViewHost},
};
use muda::MenuId;
use tao::{
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    window::{Fullscreen, Window},
};
use tokio::runtime::Runtime;

use crate::{
    args,
    interface::Interface,
    layout::{self, Layout, LayoutInput},
    menu::Popup,
    message::UiMessage,
    presenter::Presenter,
    window,
};

/// Mọi thứ đi vào event loop. Callback native chỉ gửi sự kiện rồi thoát ngay: gọi ngược vào
/// WebView2 từ callback của chính nó gây deadlock.
pub enum UserEvent {
    Core(CoreEvent),
    Interface(String),
    Execute(Command),
    Menu(MenuId),
    /// Nạp tiếp lô cookie kế tiếp.
    ImportCookies,
}

pub type Proxy = EventLoopProxy<UserEvent>;

/// Số cookie nạp trong một lượt, đủ nhỏ để giao diện không bị khựng.
const COOKIE_BATCH: usize = 25;

pub struct App {
    window: Rc<Window>,
    /// Khai báo trước `host` để các WebView được hủy trước ngữ cảnh dùng chung.
    browser: Browser,
    interface: Interface,
    host: Rc<WebViewHost>,
    proxy: Proxy,
    presenter: Presenter,
    popup: Option<Popup>,
    #[cfg(target_os = "macos")]
    menu_bar: crate::menu::MenuBar,
    layout: Layout,
    area: ContentArea,
    overlay: f64,
    title: String,
    cookies: VecDeque<EngineCookie>,
    failed_cookies: usize,
    interface_ready: bool,
    /// Việc cần giao diện làm nhưng nó chưa nạp xong.
    waiting: Vec<Effect>,
    dirty: bool,
    quit: bool,
}

fn core_sink(proxy: &Proxy) -> CoreSink {
    // `EventLoopProxy` là `Send` nhưng không `Sync` trên mọi nền tảng.
    let proxy = Mutex::new(proxy.clone());
    Arc::new(move |event| {
        let proxy = proxy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Lỗi ở đây nghĩa là event loop đã kết thúc: trình duyệt đang thoát.
        let _ = proxy.send_event(UserEvent::Core(event));
    })
}

fn window_size(window: &Window) -> (f64, f64) {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    (size.width, size.height)
}

impl App {
    pub fn new(
        target: &EventLoopWindowTarget<UserEvent>,
        proxy: Proxy,
        profile: Profile,
        runtime: Runtime,
        engine: EngineKind,
        urls: &[String],
    ) -> anyhow::Result<Self> {
        let window = Rc::new(window::create(target, profile.incognito)?);
        let accelerators = {
            let proxy = proxy.clone();
            Rc::new(move |chord: KeyChord| match command_for(chord) {
                Some(command) => {
                    let _ = proxy.send_event(UserEvent::Execute(command));
                    true
                }
                None => false,
            })
        };
        let host = Rc::new(WebViewHost::new(
            window.clone(),
            HostOptions {
                web_data_dir: profile.paths.web_data.clone(),
                filter_cache_dir: profile.paths.filter_cache(),
                // `web_data` của ẩn danh là thư mục tạm, bị xóa khi đóng cửa sổ.
                private_filter_dir: profile
                    .incognito
                    .then(|| profile.paths.web_data.join("filters")),
                extensions_dir: (!profile.incognito).then(|| profile.paths.extensions()),
                incognito: profile.incognito,
                accelerators,
            },
        )?);

        let sink = core_sink(&proxy);
        let router = DownloadRouter::new(sink.clone());
        let engine_sink: EventSink = {
            let sink = sink.clone();
            Arc::new(move |event| sink(CoreEvent::Engine(event)))
        };
        let engine = create_engine(engine, host.clone(), engine_sink, router.policy())?;
        let browser = Browser::new(BrowserParts {
            engine,
            profile,
            router,
            sink,
            runtime,
            http: Http::new()?,
        })?;

        let (width, height) = window_size(&window);
        let whole = Bounds {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let interface = Interface::new(&host, whole, {
            let proxy = proxy.clone();
            move |message| {
                let _ = proxy.send_event(UserEvent::Interface(message));
            }
        })?;

        let mut app = Self {
            #[cfg(target_os = "macos")]
            menu_bar: crate::menu::MenuBar::install()?,
            window,
            browser,
            interface,
            host,
            proxy,
            presenter: Presenter::default(),
            popup: None,
            layout: Layout {
                interface: Some(whole),
                page: whole,
            },
            area: ContentArea::Interface,
            overlay: 0.0,
            title: String::new(),
            cookies: VecDeque::new(),
            failed_cookies: 0,
            interface_ready: false,
            waiting: Vec::new(),
            dirty: true,
            quit: false,
        };
        // Tính vùng hiển thị trước để tab đầu tiên được tạo đúng kích thước ngay.
        app.apply_layout();
        app.browser.start(urls);
        Ok(app)
    }

    pub fn handle(&mut self, event: UserEvent) {
        // CEF xin chạy hàng chục lần mỗi giây; bản thân việc đó không đổi gì trên giao diện.
        self.dirty |= !matches!(
            event,
            UserEvent::Core(CoreEvent::Engine(EngineEvent::WorkScheduled))
        );
        match event {
            UserEvent::Core(event) => self.browser.handle(event),
            UserEvent::Execute(command) => self.browser.execute(command),
            UserEvent::Interface(message) => match serde_json::from_str(&message) {
                Ok(message) => self.handle_message(message),
                Err(error) => tracing::error!(%error, "giao diện gửi thông điệp lạ"),
            },
            UserEvent::Menu(id) => {
                if let Some(command) = self.menu_command(&id) {
                    self.browser.execute(command);
                }
            }
            UserEvent::ImportCookies => self.import_cookies(),
        }
    }

    fn menu_command(&self, id: &MenuId) -> Option<Command> {
        #[cfg(target_os = "macos")]
        if let Some(command) = self.menu_bar.command(id) {
            return Some(command);
        }
        self.popup.as_ref()?.command(id)
    }

    fn handle_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::Ready => {
                self.interface_ready = true;
                self.presenter.reset();
                for effect in std::mem::take(&mut self.waiting) {
                    self.perform(effect);
                }
            }
            UiMessage::Command { command } => self.browser.execute(command),
            UiMessage::Request { id, query } => {
                let result = self.browser.query(query).map_err(|error| error.to_string());
                self.interface.reply(id, result);
            }
            UiMessage::Overlay { height } => self.overlay = height.max(0.0),
            UiMessage::FocusPage => {
                self.browser.focus_page();
            }
            UiMessage::Menu { menu, x, y } => match Popup::new(&menu, &self.browser) {
                Ok(popup) => self.popup.insert(popup).show(&self.window, x, y),
                Err(error) => self.interface.toast(&error.to_string()),
            },
        }
    }

    pub fn resized(&mut self) {
        self.apply_layout();
    }

    /// Trên Windows, cửa sổ nhận tiêu điểm chứ không phải WebView bên trong.
    pub fn focused(&mut self) {
        if cfg!(windows) && !self.browser.focus_page() {
            self.interface.focus();
        }
    }

    /// Đưa kết quả của các sự kiện vừa xử lý lên màn hình. Trả về `false` khi cần thoát.
    pub fn settle(&mut self) -> bool {
        if !std::mem::take(&mut self.dirty) {
            return !self.quit;
        }
        for effect in self.browser.take_effects() {
            self.perform(effect);
        }
        if self.quit {
            return false;
        }
        self.apply_layout();
        let title = self.browser.window_title();
        if self.title != title {
            self.window.set_title(&title);
            self.title = title;
        }
        if self.interface_ready
            && let Some(script) = self.presenter.update(self.browser.sections())
        {
            self.interface.run(&script);
        }
        true
    }

    fn apply_layout(&mut self) {
        let (width, height) = window_size(&self.window);
        let area = self.browser.content_area();
        let layout = layout::compute(&LayoutInput {
            width,
            height,
            area,
            bookmarks_bar: self.browser.shows_bookmarks_bar(),
            infobar: self.browser.shows_infobar(),
            overlay: self.overlay,
        });
        if self.layout != layout {
            self.layout = layout;
            self.browser.set_content_bounds(layout.page);
            self.browser.set_content_covered(layout.covered());
            if let Err(error) = self.interface.set_bounds(layout.interface) {
                tracing::warn!(%error, "không đổi được kích thước giao diện");
            }
            if let Err(error) = self.host.raise(self.interface.webview()) {
                tracing::warn!(%error, "không đưa được giao diện lên trên");
            }
        }
        // Trang nội bộ do giao diện vẽ, nên bàn phím phải thuộc về giao diện.
        if self.area != area && area == ContentArea::Interface {
            self.interface.focus();
        }
        self.area = area;
    }

    fn perform(&mut self, effect: Effect) {
        let needs_interface = matches!(effect, Effect::FocusOmnibox | Effect::Toast(_));
        if needs_interface && !self.interface_ready {
            self.waiting.push(effect);
            return;
        }
        match effect {
            Effect::FocusOmnibox => self.interface.focus_omnibox(),
            Effect::Toast(message) => self.interface.toast(&message),
            Effect::FocusWindow => {
                self.window.set_minimized(false);
                self.window.set_focus();
            }
            Effect::SetFullscreen(fullscreen) => {
                self.window
                    .set_fullscreen(fullscreen.then(|| Fullscreen::Borderless(None)));
            }
            Effect::OpenIncognitoWindow => {
                if let Err(error) = open_incognito_window(self.browser.engine_kind()) {
                    self.interface
                        .toast(&format!("Không mở được cửa sổ ẩn danh: {error}"));
                }
            }
            Effect::OpenPath(path) => {
                if let Err(error) = open::that_detached(&path) {
                    self.interface
                        .toast(&format!("Không mở được {}: {error}", path.display()));
                }
            }
            Effect::ImportCookies(cookies) => {
                self.cookies.extend(cookies);
                self.import_cookies();
            }
            Effect::Quit => self.quit = true,
        }
    }

    fn import_cookies(&mut self) {
        for cookie in self.cookies.drain(..COOKIE_BATCH.min(self.cookies.len())) {
            let imported = self
                .browser
                .import_cookie(&cookie)
                .unwrap_or_else(|| self.host.import_cookie(self.interface.webview(), &cookie));
            if let Err(error) = imported {
                tracing::debug!(%error, domain = cookie.domain, "cookie bị từ chối");
                self.failed_cookies += 1;
            }
        }
        if !self.cookies.is_empty() {
            let _ = self.proxy.send_event(UserEvent::ImportCookies);
        } else if self.failed_cookies > 0 {
            let failed = std::mem::take(&mut self.failed_cookies);
            self.interface
                .toast(&format!("{failed} cookie không nạp được"));
        }
    }

    pub fn shut_down(&mut self) {
        self.browser.shut_down();
    }
}

/// Cửa sổ ẩn danh là một tiến trình riêng, nên không chia sẻ gì với hồ sơ chính kể cả trong
/// RAM; khi đóng lại, hệ điều hành thu hồi toàn bộ.
fn open_incognito_window(engine: EngineKind) -> std::io::Result<()> {
    let mut child = Process::new(env::current_exe()?)
        .arg("--incognito")
        .env(args::ENGINE_VARIABLE, engine.to_string())
        .spawn()?;
    // Chờ ở luồng riêng để tiến trình con không thành zombie trên Unix.
    std::thread::spawn(move || child.wait());
    Ok(())
}
