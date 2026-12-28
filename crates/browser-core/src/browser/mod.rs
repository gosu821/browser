mod bookmarks;
mod downloads;
mod extensions;
mod guard;
mod import;
mod logins;
mod navigation;
mod sections;
mod tab_strip;
#[cfg(test)]
mod tests;

use std::{collections::HashMap, sync::Arc, time::Duration};

use browser_engine::{
    Bounds, EngineCookie, EngineError, EngineEvent, EngineKind, ViewId, WebEngineTrait,
};
use browser_store::{Bookmark, DownloadRecord, Settings, now_ms};
use serde::Serialize;
use tokio::{runtime::Runtime, time};

use crate::{
    Command, CoreError, CoreEvent, CoreSink, DownloadRouter, Effect, Http, InternalPage, Profile,
    SearchContext, Session, TabManager, downloads::Transfers, session::SessionWriter,
    single_instance,
};
use import::ImportStatus;
use logins::LoginOffer;

type Result<T = (), E = CoreError> = std::result::Result<T, E>;

/// Nhịp kiểm tra tab nào nên ngủ đông và đo lại bộ nhớ.
const TICK_INTERVAL: Duration = Duration::from_secs(10);
const MAX_CACHED_ICONS: usize = 200;
/// Thời gian tối đa hoãn tải trang lúc khởi động để chờ bộ chặn quảng cáo.
const BLOCKER_WAIT: Duration = Duration::from_secs(3);

/// Tăng lên mỗi khi dữ liệu của một trang nội bộ đổi, để trang đang mở tự hỏi lại.
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Revisions {
    bookmarks: u64,
    history: u64,
    logins: u64,
    addresses: u64,
    extensions: u64,
    settings: u64,
    downloads: u64,
}

/// Phần cửa sổ dành cho trang web.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentArea {
    /// Tab hiện tại là trang nội bộ: giao diện chiếm cả cửa sổ.
    Interface,
    Page,
    /// Trang đang toàn màn hình: giấu hết thanh công cụ.
    Fullscreen,
}

pub struct BrowserParts {
    pub engine: Box<dyn WebEngineTrait>,
    pub profile: Profile,
    pub router: DownloadRouter,
    pub sink: CoreSink,
    pub runtime: Runtime,
    pub http: Http,
}

pub struct Browser {
    engine: Box<dyn WebEngineTrait>,
    profile: Profile,
    settings: Settings,
    search: SearchContext,
    tabs: TabManager,
    content_bounds: Bounds,
    window_fullscreen: bool,
    page_fullscreen: bool,

    router: DownloadRouter,
    transfers: Transfers,
    downloads: Vec<DownloadRecord>,
    speeds: HashMap<browser_store::DownloadId, u64>,

    bookmarks_bar: Vec<Bookmark>,
    revisions: Revisions,
    icons: HashMap<String, Arc<str>>,
    login_offer: Option<LoginOffer>,
    import: ImportStatus,
    memory_total: u64,
    user_scripts_stale: bool,
    /// Tab cần tải lại khi bộ lọc quảng cáo mới có hiệu lực.
    reload_when_filtered: Option<crate::TabId>,
    /// Chỉ đúng lúc mới khởi động, khi bộ chặn quảng cáo chưa sẵn sàng.
    waiting_for_rules: bool,
    /// Tab chờ bộ chặn để được tải.
    waiting_tabs: Vec<crate::TabId>,

    effects: Vec<Effect>,
    session: Option<SessionWriter>,
    sink: CoreSink,
    http: Http,
    /// Nằm cuối để mọi thứ khác được hủy trước các luồng nền.
    runtime: Option<Runtime>,
}

impl Browser {
    pub fn new(parts: BrowserParts) -> Result<Self> {
        let BrowserParts {
            engine,
            profile,
            router,
            sink,
            runtime,
            http,
        } = parts;
        let settings = profile.store.settings()?;
        let search = SearchContext {
            engines: profile.store.search_engines()?,
            default_keyword: settings.search_engine.clone(),
        };
        let session = (!profile.incognito)
            .then(|| SessionWriter::new(profile.paths.session(), runtime.handle()));
        let mut browser = Self {
            engine,
            search,
            tabs: TabManager::default(),
            content_bounds: Bounds::default(),
            window_fullscreen: false,
            page_fullscreen: false,
            router,
            transfers: Transfers::new(http.clone(), runtime.handle().clone(), sink.clone()),
            downloads: profile.store.downloads()?,
            speeds: HashMap::new(),
            bookmarks_bar: Vec::new(),
            revisions: Revisions::default(),
            icons: HashMap::new(),
            login_offer: None,
            import: ImportStatus::default(),
            memory_total: 0,
            user_scripts_stale: true,
            reload_when_filtered: None,
            waiting_for_rules: settings.block_ads,
            waiting_tabs: Vec::new(),
            effects: Vec::new(),
            session,
            sink,
            http,
            runtime: Some(runtime),
            profile,
            settings,
        };
        browser.reload_bookmarks_bar()?;
        browser.apply_download_directory();
        browser.start_background_work();
        Ok(browser)
    }

    fn start_background_work(&mut self) {
        let sink = self.sink.clone();
        self.spawn(async move {
            let mut ticks = time::interval(TICK_INTERVAL);
            ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                sink(CoreEvent::Tick);
            }
        });
        self.rebuild_block_rules();
        if self.waiting_for_rules {
            // Nhân hiển thị có thể biên dịch lâu hoặc lỗi mà không báo lại.
            let sink = self.sink.clone();
            self.spawn(async move {
                time::sleep(BLOCKER_WAIT).await;
                sink(CoreEvent::BlockerTimedOut);
            });
        }
        if !self.profile.incognito {
            if self.settings.block_ads {
                self.update_filter_lists(false);
            }
            if let Some(runtime) = &self.runtime {
                single_instance::listen(
                    self.profile.paths.root(),
                    runtime.handle(),
                    self.sink.clone(),
                );
            }
        }
    }

    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        if let Some(runtime) = &self.runtime {
            runtime.spawn(future);
        }
    }

    fn spawn_blocking(&self, work: impl FnOnce() + Send + 'static) {
        if let Some(runtime) = &self.runtime {
            runtime.spawn_blocking(work);
        }
    }

    /// Mở phiên làm việc trước (nếu được phép) rồi tới các URL trên dòng lệnh.
    pub fn start(&mut self, urls: &[String]) {
        let mut previous = None;
        if !self.profile.incognito && self.settings.restore_session {
            previous = self.restore(Session::load(&self.profile.paths.session()));
        }
        for url in urls {
            self.open_from_outside(url);
        }
        // Có URL trên dòng lệnh thì tab cũ cứ ngủ tiếp.
        if self.tabs.active().is_none() {
            self.execute(match previous {
                Some(tab) => Command::ActivateTab { tab },
                None => Command::NewTab,
            });
        }
        self.save_session();
    }

    /// Thực hiện yêu cầu của người dùng. Lỗi được báo lên giao diện thay vì trả về: không
    /// nơi gọi nào làm được gì hữu ích hơn thế.
    pub fn execute(&mut self, command: Command) {
        if let Err(error) = self.try_execute(command) {
            tracing::warn!(%error, "không thực hiện được yêu cầu");
            self.toast(error.to_string());
        }
        self.save_session();
    }

    fn try_execute(&mut self, command: Command) -> Result {
        use Command::*;
        match command {
            NewTab => {
                self.open_tab(crate::Location::Internal(InternalPage::NewTab), None, true)?;
                self.effects.push(Effect::FocusOmnibox);
                Ok(())
            }
            NewIncognitoWindow => {
                self.effects.push(Effect::OpenIncognitoWindow);
                Ok(())
            }
            CloseTab { tab } => match tab.or(self.tabs.active_id()) {
                Some(tab) => self.close_tab(tab),
                None => Ok(()),
            },
            CloseOtherTabs { tab } => self.close_tabs_where(|_, other| other != tab),
            CloseTabsToRight { tab } => {
                let index = self.tabs.index_of(tab).unwrap_or(usize::MAX);
                self.close_tabs_where(|position, _| position > index)
            }
            ReopenClosedTab => self.reopen_closed_tab(),
            ActivateTab { tab } => self.activate(tab),
            ActivateNextTab => self.activate_neighbour(1),
            ActivatePreviousTab => self.activate_neighbour(-1),
            ActivateTabAt { index } => self.activate_at(index),
            ActivateLastTab => self.activate_at(self.tabs.len().saturating_sub(1)),
            MoveTab { tab, index } => {
                self.tabs.move_to(tab, index);
                Ok(())
            }
            TogglePinned { tab } => {
                self.tabs.toggle_pinned(tab);
                Ok(())
            }
            DuplicateTab { tab } => self.duplicate_tab(tab),
            SuspendTab { tab } => self.request_suspend(tab),
            SuspendBackgroundTabs => self.suspend_background_tabs(),
            CloseWindow => {
                self.effects.push(Effect::Quit);
                Ok(())
            }

            Navigate { input } => self.navigate_input(&input),
            OpenUrl { url, disposition } => self.open_url(&url, disposition),
            OpenPage { page } => self.open_page(page),
            GoBack => self.with_active_view(|engine, view| engine.go_back(view)),
            GoForward => self.with_active_view(|engine, view| engine.go_forward(view)),
            Reload { tab, bypass_cache } => self.reload(tab, bypass_cache),
            Stop => self.with_active_view(|engine, view| engine.stop(view)),
            FocusOmnibox => {
                self.effects.push(Effect::FocusOmnibox);
                Ok(())
            }
            ZoomIn => self.step_zoom(1),
            ZoomOut => self.step_zoom(-1),
            ResetZoom => self.set_zoom(1.0),
            ToggleFullscreen => {
                self.window_fullscreen = !self.window_fullscreen;
                self.effects
                    .push(Effect::SetFullscreen(self.window_fullscreen));
                Ok(())
            }
            ToggleDevtools => self.with_active_view(|engine, view| engine.toggle_devtools(view)),
            Print => self.with_active_view(|engine, view| engine.print(view)),

            ToggleBookmark => self.toggle_bookmark(),
            ToggleBookmarksBar => {
                let show_bookmarks_bar = !self.settings.show_bookmarks_bar;
                self.save_settings(Settings {
                    show_bookmarks_bar,
                    ..self.settings.clone()
                })
            }
            AddBookmarkFolder { parent, title } => {
                self.profile
                    .store
                    .add_bookmark(parent, &title, None, now_ms())?;
                self.bookmarks_changed()
            }
            UpdateBookmark { id, title, url } => {
                self.profile
                    .store
                    .update_bookmark(id, &title, url.as_deref())?;
                self.bookmarks_changed()
            }
            MoveBookmark { id, parent, index } => {
                self.profile.store.move_bookmark(id, parent, index)?;
                self.bookmarks_changed()
            }
            RemoveBookmark { id } => {
                self.profile.store.remove_bookmark(id)?;
                self.bookmarks_changed()
            }
            OpenBookmarkFolder { id } => self.open_bookmark_folder(id),

            DeleteVisit { id } => {
                self.profile.store.delete_visit(id)?;
                self.revisions.history += 1;
                Ok(())
            }
            ClearHistory => {
                self.profile.store.clear_history()?;
                self.tabs.forget_closed();
                self.revisions.history += 1;
                Ok(())
            }

            PauseDownload { id } => {
                self.transfers.stop(id);
                Ok(())
            }
            ResumeDownload { id } => self.resume_download(id),
            CancelDownload { id } => self.cancel_download(id),
            RemoveDownload { id } => self.remove_download(id),
            OpenDownload { id } => self.open_download(id),
            RevealDownload { id } => self.reveal_download(id),

            SaveOfferedLogin => self.save_offered_login(),
            DismissOfferedLogin => {
                self.login_offer = None;
                Ok(())
            }
            NeverSaveOfferedLogin => self.never_save_offered_login(),
            FillLogin { id } => self.fill_login(id),
            RemoveLogin { id } => {
                self.profile.store.remove_login(id)?;
                self.revisions.logins += 1;
                Ok(())
            }
            FillAddress { guid } => self.fill_address(&guid),
            RemoveAddress { guid } => {
                self.profile.store.remove_address_profile(&guid)?;
                self.revisions.addresses += 1;
                Ok(())
            }
            ClearAutofill => {
                self.profile.store.clear_autofill()?;
                self.revisions.addresses += 1;
                Ok(())
            }

            SaveSettings { settings } => self.save_settings(settings),
            ToggleSiteAds => self.toggle_site_ads(),
            UpdateFilterLists => {
                self.update_filter_lists(true);
                Ok(())
            }

            InstallExtension { data } => self.install_extension(&data),
            SetExtensionEnabled { id, enabled } => self.set_extension_enabled(&id, enabled),
            RemoveExtension { id } => self.remove_extension(&id),

            ImportFromChrome {
                profile,
                categories,
            } => self.import_from_chrome(profile.as_deref(), categories),
            ImportPasswordsCsv { text } => self.import_passwords_csv(&text),
            ImportCookies { text } => self.import_cookies(&text),
        }
    }

    /// Xử lý một sự kiện đã được xếp hàng.
    pub fn handle(&mut self, event: CoreEvent) {
        if let Err(error) = self.try_handle(event) {
            tracing::warn!(%error, "không xử lý được sự kiện");
        }
    }

    fn try_handle(&mut self, event: CoreEvent) -> Result {
        match event {
            CoreEvent::Engine(event) => self.handle_engine(event),
            CoreEvent::Tick => {
                self.tick(std::time::Instant::now());
                Ok(())
            }
            CoreEvent::MemorySampled(sample) => {
                self.apply_memory_sample(&sample);
                Ok(())
            }
            CoreEvent::BlockRulesReady(rules) => self.apply_block_rules(*rules),
            CoreEvent::BlockerTimedOut => self.release_waiting_tabs(),
            CoreEvent::FilterListsUpdated { failed } => {
                self.filter_lists_updated(failed);
                Ok(())
            }
            CoreEvent::FaviconFetched {
                view,
                icon_url,
                page_url,
                icon,
            } => {
                self.cache_icon(icon_url, icon.clone());
                self.apply_favicon(view, &page_url, icon)
            }
            CoreEvent::DownloadRequested(request) => self.start_download(request),
            CoreEvent::NativeDownloadStarted { url, path } => {
                self.native_download_started(&url, &path)
            }
            CoreEvent::DownloadProgress(id) => {
                self.download_progressed(id);
                Ok(())
            }
            CoreEvent::DownloadEnded { id, result } => self.download_ended(id, result),
            CoreEvent::ExtensionsSettled => {
                self.refresh_user_scripts();
                Ok(())
            }
            CoreEvent::ImportProgress(category) => {
                self.import.current = Some(category);
                Ok(())
            }
            CoreEvent::ImportFinished(result) => self.import_finished(result),
            CoreEvent::OpenRequested(urls) => {
                for url in &urls {
                    self.open_from_outside(url);
                }
                self.effects.push(Effect::FocusWindow);
                Ok(())
            }
        }
    }

    fn handle_engine(&mut self, event: EngineEvent) -> Result {
        match event {
            EngineEvent::LoadStarted { view } => self.load_started(view),
            EngineEvent::LoadFinished { view } => self.load_finished(view),
            EngineEvent::NavigationStateChanged { view } => self.navigation_changed(view),
            EngineEvent::TitleChanged { view, title } => self.title_changed(view, title),
            EngineEvent::FaviconChanged { view, url } => self.favicon_changed(view, url),
            EngineEvent::PageStateCaptured { view, state } => self.page_captured(view, state),
            EngineEvent::NewTabRequested {
                opener,
                url,
                foreground,
            } => self.page_opened_tab(opener, &url, foreground),
            EngineEvent::FullscreenChanged { view, fullscreen } => {
                if self.active_view() == Some(view) {
                    self.page_fullscreen = fullscreen;
                    self.effects
                        .push(Effect::SetFullscreen(fullscreen || self.window_fullscreen));
                }
                Ok(())
            }
            EngineEvent::ProcessGone { view } => self.process_gone(view),
            EngineEvent::RequestBlocked { view } => {
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.blocked_requests = tab.blocked_requests.saturating_add(1);
                }
                Ok(())
            }
            EngineEvent::WorkScheduled => {
                self.engine.run_scheduled_work();
                Ok(())
            }
            EngineEvent::ContentBlockerReady => {
                self.release_waiting_tabs()?;
                match self.reload_when_filtered.take() {
                    Some(tab) => self.reload(Some(tab), false),
                    None => Ok(()),
                }
            }
            EngineEvent::CredentialsSubmitted {
                page_url,
                username,
                password,
                ..
            } => self.offer_login(&page_url, username, password),
            EngineEvent::UserScriptMessage { world, body } => self.extension_message(&world, &body),
            EngineEvent::DownloadFinished { url, path, success } => {
                self.native_download_finished(&url, path, success)
            }
        }
    }

    fn save_settings(&mut self, settings: Settings) -> Result {
        let settings = Settings {
            suspend_after_minutes: settings.suspend_after_minutes.clamp(1, 24 * 60),
            ..settings
        };
        self.profile.store.save_settings(&settings)?;
        let previous = std::mem::replace(&mut self.settings, settings);
        self.search
            .default_keyword
            .clone_from(&self.settings.search_engine);
        self.revisions.settings += 1;
        if previous.download_directory != self.settings.download_directory {
            self.apply_download_directory();
        }
        if previous.block_ads != self.settings.block_ads
            || previous.ad_block_exceptions != self.settings.ad_block_exceptions
        {
            self.rebuild_block_rules();
        }
        if self.settings.block_ads && !previous.block_ads {
            self.update_filter_lists(false);
        }
        // Đã tắt chặn thì không còn gì để chờ.
        if !self.settings.block_ads {
            self.release_waiting_tabs()?;
        }
        Ok(())
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn toast(&mut self, message: impl Into<String>) {
        self.effects.push(Effect::Toast(message.into()));
    }

    /// Xem [`browser_engine::WebEngineTrait::import_cookie`].
    pub fn import_cookie(
        &mut self,
        cookie: &EngineCookie,
    ) -> Option<std::result::Result<(), EngineError>> {
        self.engine.import_cookie(cookie)
    }

    pub fn is_incognito(&self) -> bool {
        self.profile.incognito
    }

    pub fn engine_kind(&self) -> EngineKind {
        self.engine.kind()
    }

    pub fn tabs(&self) -> &TabManager {
        &self.tabs
    }

    fn active_view(&self) -> Option<ViewId> {
        self.tabs.active()?.view
    }

    pub fn content_area(&self) -> ContentArea {
        match (
            self.active_view(),
            self.page_fullscreen || self.window_fullscreen,
        ) {
            (None, _) => ContentArea::Interface,
            (Some(_), true) => ContentArea::Fullscreen,
            (Some(_), false) => ContentArea::Page,
        }
    }

    pub fn shows_bookmarks_bar(&self) -> bool {
        self.settings.show_bookmarks_bar
    }

    pub fn shows_infobar(&self) -> bool {
        self.login_offer.is_some()
    }

    /// Đặt vùng hiển thị trang web. Chỉ view đang hiện được đổi; các view khác nhận kích
    /// thước mới khi được mở ra, nhờ đó kéo giãn cửa sổ không bắt mọi tab vẽ lại.
    pub fn set_content_bounds(&mut self, bounds: Bounds) {
        if self.content_bounds == bounds {
            return;
        }
        self.content_bounds = bounds;
        if let Some(view) = self.active_view()
            && let Err(error) = self.engine.set_bounds(view, bounds)
        {
            tracing::warn!(%error, "không đổi được kích thước trang");
        }
    }

    /// Xem [`browser_engine::WebEngineTrait::set_covered`].
    pub fn set_content_covered(&mut self, height: f64) {
        if let Err(error) = self.engine.set_covered(height) {
            tracing::warn!(%error, "không chừa được chỗ cho giao diện");
        }
    }

    /// Trả bàn phím cho trang web. `false` nếu tab hiện tại do giao diện vẽ.
    pub fn focus_page(&mut self) -> bool {
        self.active_view()
            .is_some_and(|view| self.engine.focus(view).is_ok())
    }

    fn save_session(&self) {
        if let Some(session) = &self.session {
            session.schedule(Session::capture(&self.tabs));
        }
    }

    /// Ghi nốt dữ liệu và dừng các luồng nền trước khi thoát.
    pub fn shut_down(&mut self) {
        if let Some(session) = &self.session {
            session.flush(&Session::capture(&self.tabs));
        }
        self.persist_running_downloads();
        if let Some(runtime) = self.runtime.take() {
            // Không chờ các kết nối mạng còn dở.
            runtime.shutdown_timeout(Duration::from_millis(500));
        }
    }

    fn cache_icon(&mut self, url: String, icon: Arc<str>) {
        if self.icons.len() >= MAX_CACHED_ICONS {
            self.icons.clear();
        }
        self.icons.insert(url, icon);
    }
}
