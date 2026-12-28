use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    sync::{Mutex, mpsc},
    time::Instant,
};

use browser_engine::{
    ContentBlocker, DownloadRequest, NavigationState, PageState, UserScript, ViewOptions,
};
use browser_store::{DownloadState, NewLogin};
use memory_guard::{FILTER_LISTS, FilterLists};
use tempfile::TempDir;

use super::*;
use crate::{Disposition, Location, Query, TabId};

/// Nhân hiển thị giả: nhớ các view đang sống và script đã chạy.
#[derive(Default)]
struct FakeState {
    views: HashMap<ViewId, FakeView>,
    next: u64,
    scripts: Vec<String>,
    capture_requests: Vec<ViewId>,
    /// View được gán tiến trình riêng, để giả lập nhiều tab chung một tiến trình.
    pids: HashMap<ViewId, u32>,
}

struct FakeView {
    url: String,
    visible: bool,
}

#[derive(Clone, Default)]
struct FakeEngine(Rc<RefCell<FakeState>>);

impl FakeEngine {
    fn view(&self, view: ViewId, change: impl FnOnce(&mut FakeView)) -> Result<(), EngineError> {
        let mut state = self.0.borrow_mut();
        change(
            state
                .views
                .get_mut(&view)
                .ok_or(EngineError::UnknownView(view))?,
        );
        Ok(())
    }

    fn live_views(&self) -> usize {
        self.0.borrow().views.len()
    }

    fn visible_urls(&self) -> Vec<String> {
        let state = self.0.borrow();
        state
            .views
            .values()
            .filter(|view| view.visible)
            .map(|view| view.url.clone())
            .collect()
    }
}

impl WebEngineTrait for FakeEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::SystemWebView
    }
    fn runs_extensions_natively(&self) -> bool {
        false
    }
    fn create_view(&mut self, options: ViewOptions) -> Result<ViewId, EngineError> {
        let mut state = self.0.borrow_mut();
        state.next += 1;
        let id = ViewId(state.next);
        state.views.insert(
            id,
            FakeView {
                url: options.url,
                visible: false,
            },
        );
        Ok(id)
    }
    fn destroy_view(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.0
            .borrow_mut()
            .views
            .remove(&view)
            .map(drop)
            .ok_or(EngineError::UnknownView(view))
    }
    fn navigate(&mut self, view: ViewId, url: &str) -> Result<(), EngineError> {
        self.view(view, |view| view.url = url.to_owned())
    }
    fn reload(&mut self, view: ViewId, _bypass_cache: bool) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn stop(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn go_back(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn go_forward(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn navigation_state(&self, view: ViewId) -> Result<NavigationState, EngineError> {
        let state = self.0.borrow();
        let view = state
            .views
            .get(&view)
            .ok_or(EngineError::UnknownView(view))?;
        Ok(NavigationState {
            url: Some(view.url.clone()),
            ..NavigationState::default()
        })
    }
    fn request_favicon(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn capture_page_state(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.0.borrow_mut().capture_requests.push(view);
        Ok(())
    }
    fn run_script(&mut self, _view: ViewId, script: &str) -> Result<(), EngineError> {
        self.0.borrow_mut().scripts.push(script.to_owned());
        Ok(())
    }
    fn set_bounds(&mut self, view: ViewId, _bounds: Bounds) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn set_visible(&mut self, view: ViewId, visible: bool) -> Result<(), EngineError> {
        self.view(view, |view| view.visible = visible)
    }
    fn focus(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn set_zoom(&mut self, view: ViewId, _factor: f64) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn toggle_devtools(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn print(&mut self, view: ViewId) -> Result<(), EngineError> {
        self.view(view, |_| {})
    }
    fn set_content_blocker(&mut self, _: Option<ContentBlocker>) -> Result<(), EngineError> {
        Ok(())
    }
    fn set_user_scripts(&mut self, _scripts: Vec<UserScript>) {}
    fn cookie_header(&self, _view: ViewId, _url: &str) -> Result<Option<String>, EngineError> {
        Ok(Some("sid=1".into()))
    }
    fn user_agent(&self) -> Option<String> {
        Some("Oxide-Test".into())
    }
    fn process_id(&self, view: ViewId) -> Option<u32> {
        // Số rất lớn để không trùng tiến trình thật nào khi đo RAM.
        let own = u32::MAX - view.0 as u32;
        Some(self.0.borrow().pids.get(&view).copied().unwrap_or(own))
    }
    fn refresh_process_ids(&mut self) {}
}

struct Fixture {
    browser: Browser,
    engine: FakeEngine,
    events: mpsc::Receiver<CoreEvent>,
    root: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self::at(tempfile::tempdir().unwrap())
    }

    fn at(root: TempDir) -> Self {
        let profile = Profile::open(root.path().join("profile")).unwrap();
        // Không để bài test tải danh sách bộ lọc từ Internet.
        Self::with_profile(root, profile, false)
    }

    /// Bật chặn quảng cáo, với các danh sách giả còn mới để không phải ra mạng.
    fn blocking_ads() -> Self {
        let root = tempfile::tempdir().unwrap();
        let profile = Profile::open(root.path().join("profile")).unwrap();
        let lists = FilterLists::new(&profile.paths.filter_lists());
        let text = format!("[Adblock Plus 2.0]\n{}", "! đệm\n".repeat(20_000));
        for list in &FILTER_LISTS {
            lists.save(list, &text).unwrap();
        }
        Self::with_profile(root, profile, true)
    }

    fn with_profile(root: TempDir, profile: Profile, block_ads: bool) -> Self {
        let settings = Settings {
            block_ads,
            download_directory: Some(root.path().join("tai-ve").to_string_lossy().into()),
            ..Settings::default()
        };
        profile.store.save_settings(&settings).unwrap();
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let sink: CoreSink = Arc::new(move |event| {
            let _ = sender.lock().unwrap().send(event);
        });
        let engine = FakeEngine::default();
        let browser = Browser::new(BrowserParts {
            engine: Box::new(engine.clone()),
            profile,
            router: DownloadRouter::new(sink.clone()),
            sink,
            runtime: Runtime::new().unwrap(),
            http: Http::new().unwrap(),
        })
        .unwrap();
        Self {
            browser,
            engine,
            events,
            root,
        }
    }

    fn open(&mut self, url: &str) -> TabId {
        self.browser.execute(Command::OpenUrl {
            url: url.into(),
            disposition: Disposition::ForegroundTab,
        });
        self.finish_loading()
    }

    fn finish_loading(&mut self) -> TabId {
        let tab = self.browser.tabs.active().unwrap();
        let (id, view) = (tab.id, tab.view.unwrap());
        self.browser
            .handle(CoreEvent::Engine(EngineEvent::LoadFinished { view }));
        id
    }

    fn view_of(&self, tab: TabId) -> Option<ViewId> {
        self.browser.tabs.get(tab).unwrap().view
    }

    /// Đưa một mẫu đo, trong đó tiến trình của `tab` dùng `bytes`.
    fn sample(&mut self, tab: TabId, bytes: u64) {
        let view = self.view_of(tab).unwrap();
        let pid = self.engine.process_id(view).unwrap();
        self.browser
            .apply_memory_sample(&memory_guard::MemorySample {
                processes: [(pid, bytes)].into(),
                browser_total: 200_000_000,
            });
    }

    /// Phần `tabs` mà giao diện nhận cho một tab.
    fn shown(&self, tab: TabId) -> serde_json::Value {
        let sections = self.browser.sections();
        let (_, tabs) = sections.iter().find(|(name, _)| *name == "tabs").unwrap();
        tabs["items"][self.browser.tabs.index_of(tab).unwrap()].clone()
    }

    /// Cho tab ngủ theo yêu cầu, trang báo đang cuộn tới `scroll_y`.
    fn suspend(&mut self, tab: TabId, scroll_y: f64) {
        self.browser.execute(Command::SuspendTab { tab });
        self.capture(
            tab,
            PageState {
                scroll_y,
                ..PageState::default()
            },
        );
    }

    fn capture(&mut self, tab: TabId, state: PageState) {
        let view = self.view_of(tab).unwrap();
        self.browser
            .handle(CoreEvent::Engine(EngineEvent::PageStateCaptured {
                view,
                state,
            }));
    }

    /// Xử lý sự kiện nền cho tới khi điều kiện thỏa mãn.
    fn pump_until(&mut self, done: impl Fn(&Browser) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(&self.browser) {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = self.events.recv_timeout(left).expect("quá thời gian chờ");
            self.browser.handle(event);
        }
    }
}

#[test]
fn internal_pages_use_no_engine_view() {
    let mut fixture = Fixture::new();
    fixture.browser.start(&[]);
    assert_eq!(fixture.engine.live_views(), 0);
    assert_eq!(fixture.browser.content_area(), ContentArea::Interface);
    assert!(
        fixture
            .browser
            .take_effects()
            .contains(&Effect::FocusOmnibox)
    );

    fixture.browser.execute(Command::Navigate {
        input: "example.com".into(),
    });
    assert_eq!(fixture.engine.visible_urls(), ["https://example.com/"]);
    assert_eq!(fixture.browser.content_area(), ContentArea::Page);

    fixture.browser.execute(Command::Navigate {
        input: "oxide://settings".into(),
    });
    assert_eq!(fixture.engine.live_views(), 0);
}

#[test]
fn only_the_active_tab_is_visible() {
    let mut fixture = Fixture::new();
    let first = fixture.open("https://a.vn/");
    fixture.open("https://b.vn/");
    assert_eq!(fixture.engine.visible_urls(), ["https://b.vn/"]);
    fixture.browser.execute(Command::ActivateTab { tab: first });
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
    fixture.browser.execute(Command::CloseTab { tab: None });
    assert_eq!(fixture.engine.visible_urls(), ["https://b.vn/"]);
    fixture.browser.execute(Command::ReopenClosedTab);
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
    assert_eq!(
        fixture.browser.tabs.active().unwrap().location.to_string(),
        "https://a.vn/"
    );
}

#[test]
fn closing_the_last_tab_quits() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/");
    fixture.browser.take_effects();
    fixture.browser.execute(Command::CloseTab { tab: None });
    assert_eq!(fixture.browser.take_effects(), [Effect::Quit]);
}

#[test]
fn closing_other_tabs_keeps_pinned_ones() {
    let mut fixture = Fixture::new();
    let pinned = fixture.open("https://ghim.vn/");
    fixture
        .browser
        .execute(Command::TogglePinned { tab: pinned });
    let kept = fixture.open("https://giu.vn/");
    fixture.open("https://dong.vn/");
    fixture
        .browser
        .execute(Command::CloseOtherTabs { tab: kept });
    let left: Vec<_> = fixture.browser.tabs.iter().map(|tab| tab.id).collect();
    assert_eq!(left, [pinned, kept]);
    assert_eq!(fixture.browser.tabs.active_id(), Some(kept));
    assert_eq!(fixture.engine.live_views(), 2);
}

#[test]
fn idle_tabs_sleep_and_wake_at_the_same_scroll_position() {
    let mut fixture = Fixture::new();
    let sleeper = fixture.open("https://a.vn/");
    fixture.open("https://b.vn/");
    let later = Instant::now() + Duration::from_secs(5 * 60 + 1);

    fixture.browser.tick(Instant::now());
    assert!(fixture.engine.0.borrow().capture_requests.is_empty());
    fixture.sample(sleeper, 80_000_000);
    assert_eq!(fixture.shown(sleeper)["memory"], 80_000_000);
    assert_eq!(fixture.shown(sleeper)["suspended"], false);
    fixture.browser.tick(later);
    fixture.capture(
        sleeper,
        PageState {
            scroll_y: 900.0,
            ..PageState::default()
        },
    );
    assert_eq!(fixture.engine.live_views(), 1);
    let tab = fixture.browser.tabs.get(sleeper).unwrap();
    assert!(tab.is_asleep());
    assert_eq!(tab.saved_bytes, 80_000_000);
    assert_eq!(fixture.shown(sleeper)["saved"], 80_000_000);
    assert_eq!(fixture.shown(sleeper)["suspended"], true);

    fixture
        .browser
        .execute(Command::ActivateTab { tab: sleeper });
    fixture.finish_loading();
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
    assert!(
        fixture
            .engine
            .0
            .borrow()
            .scripts
            .last()
            .unwrap()
            .contains("top: 900")
    );
    assert_eq!(fixture.shown(sleeper)["saved"], 0);
    assert_eq!(fixture.shown(sleeper)["suspended"], false);
}

#[test]
fn a_tab_suspended_before_any_sample_is_still_marked_suspended() {
    let mut fixture = Fixture::new();
    let sleeper = fixture.open("https://a.vn/");
    fixture.open("https://b.vn/");
    fixture.suspend(sleeper, 0.0);
    assert_eq!(fixture.shown(sleeper)["suspended"], true);
    assert_eq!(fixture.shown(sleeper)["saved"], 0);
}

#[test]
fn tabs_sharing_a_process_split_its_memory() {
    let mut fixture = Fixture::new();
    let first = fixture.open("https://a.vn/1");
    let second = fixture.open("https://a.vn/2");
    fixture.open("https://b.vn/");
    for tab in [first, second] {
        let view = fixture.view_of(tab).unwrap();
        fixture.engine.0.borrow_mut().pids.insert(view, u32::MAX);
    }
    fixture.sample(first, 80_000_000);
    fixture.suspend(first, 0.0);
    fixture.suspend(second, 0.0);
    let saved: u64 = fixture.browser.tabs.iter().map(|tab| tab.saved_bytes).sum();
    assert_eq!(saved, 80_000_000);
}

#[test]
fn suspending_a_page_that_is_still_loading_keeps_its_scroll_position() {
    let mut fixture = Fixture::new();
    let sleeper = fixture.open("https://a.vn/");
    let other = fixture.open("https://b.vn/");
    fixture.suspend(sleeper, 900.0);
    // Thức dậy rồi bị cho ngủ lại trước khi tải xong.
    fixture
        .browser
        .execute(Command::ActivateTab { tab: sleeper });
    fixture.browser.execute(Command::ActivateTab { tab: other });
    fixture.suspend(sleeper, 0.0);

    fixture
        .browser
        .execute(Command::ActivateTab { tab: sleeper });
    fixture.finish_loading();
    let state = fixture.engine.0.borrow();
    assert!(state.scripts.last().unwrap().contains("top: 900"));
}

#[test]
fn pages_wait_for_the_ad_blocker_at_startup() {
    let mut fixture = Fixture::blocking_ads();
    fixture.browser.start(&["https://a.vn/".into()]);
    assert_eq!(fixture.engine.live_views(), 0);
    let tab = fixture.browser.tabs.active().unwrap();
    assert!(tab.loading && !tab.is_asleep());

    fixture
        .browser
        .handle(CoreEvent::Engine(EngineEvent::ContentBlockerReady));
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
}

#[test]
fn pages_load_anyway_when_the_ad_blocker_takes_too_long() {
    let mut fixture = Fixture::blocking_ads();
    for (url, disposition) in [
        ("https://a.vn/", Disposition::ForegroundTab),
        ("https://nen.vn/", Disposition::BackgroundTab),
        ("https://dong.vn/", Disposition::BackgroundTab),
    ] {
        fixture.browser.execute(Command::OpenUrl {
            url: url.into(),
            disposition,
        });
    }
    let closed = fixture.browser.tabs.at(2).map(|tab| tab.id);
    fixture.browser.execute(Command::CloseTab { tab: closed });
    assert_eq!(fixture.engine.live_views(), 0);

    fixture.pump_until(|browser| browser.active_view().is_some());
    assert_eq!(fixture.engine.live_views(), 2);
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
}

#[test]
fn turning_the_ad_blocker_off_stops_the_waiting() {
    let mut fixture = Fixture::blocking_ads();
    fixture.browser.execute(Command::Navigate {
        input: "https://a.vn/".into(),
    });
    assert_eq!(fixture.engine.live_views(), 0);
    let settings = Settings {
        block_ads: false,
        ..fixture.browser.settings.clone()
    };
    fixture.browser.execute(Command::SaveSettings { settings });
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
}

#[test]
fn incognito_windows_cannot_touch_the_main_profile() {
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join("profile");
    let profile = Profile::open_incognito(main.clone()).unwrap();
    let mut fixture = Fixture::with_profile(root, profile, false);
    let refused = Effect::Toast(CoreError::IncognitoUnavailable.to_string());
    for command in [
        Command::InstallExtension {
            data: "AAAA".into(),
        },
        Command::ImportFromChrome {
            profile: None,
            categories: None,
        },
    ] {
        fixture.browser.execute(command);
        assert_eq!(
            fixture.browser.take_effects(),
            std::slice::from_ref(&refused)
        );
    }
    assert!(!main.join("extensions").exists());
    let answer = fixture.browser.query(Query::Extensions).unwrap();
    assert_eq!(answer["engine"], "webview");
}

#[test]
fn tabs_with_unsaved_input_or_reactivated_stay_awake() {
    let mut fixture = Fixture::new();
    let typing = fixture.open("https://a.vn/");
    let returned = fixture.open("https://b.vn/");
    fixture.open("https://c.vn/");
    fixture
        .browser
        .tick(Instant::now() + Duration::from_secs(3600));

    fixture.capture(
        typing,
        PageState {
            has_unsaved_input: true,
            ..PageState::default()
        },
    );
    fixture
        .browser
        .execute(Command::ActivateTab { tab: returned });
    fixture.capture(returned, PageState::default());
    assert_eq!(fixture.engine.live_views(), 3);

    // Người dùng chủ động yêu cầu thì vẫn ngủ.
    fixture.browser.execute(Command::SuspendTab { tab: typing });
    fixture.capture(
        typing,
        PageState {
            has_unsaved_input: true,
            ..PageState::default()
        },
    );
    assert_eq!(fixture.view_of(typing), None);
}

#[test]
fn session_survives_a_restart_without_loading_background_tabs() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/");
    fixture.open("https://b.vn/");
    fixture.browser.shut_down();
    let Fixture {
        browser,
        engine,
        root,
        ..
    } = fixture;
    drop((browser, engine));

    let mut fixture = Fixture::at(root);
    fixture.browser.start(&["vnexpress.net".into()]);
    let urls: Vec<_> = fixture
        .browser
        .tabs
        .iter()
        .map(|tab| tab.location.to_string())
        .collect();
    assert_eq!(
        urls,
        ["https://a.vn/", "https://b.vn/", "https://vnexpress.net/"]
    );
    assert_eq!(fixture.engine.visible_urls(), ["https://vnexpress.net/"]);
    assert_eq!(fixture.engine.live_views(), 1);
    // Tab khôi phục từ phiên chưa từng tải, không phải tab bị cho ngủ đông.
    let restored = fixture.browser.tabs.at(0).unwrap();
    assert!(restored.is_asleep() && !restored.suspended);
}

#[test]
fn pages_may_only_open_web_urls() {
    let mut fixture = Fixture::new();
    let opener = fixture.open("https://a.vn/");
    let view = fixture.view_of(opener).unwrap();
    for url in [
        "file:///etc/passwd",
        "oxide://passwords",
        "javascript:alert(1)",
        "",
    ] {
        fixture
            .browser
            .handle(CoreEvent::Engine(EngineEvent::NewTabRequested {
                opener: view,
                url: url.into(),
                foreground: true,
            }));
    }
    assert_eq!(fixture.browser.tabs.len(), 1);
    fixture
        .browser
        .handle(CoreEvent::Engine(EngineEvent::NewTabRequested {
            opener: view,
            url: "https://b.vn/".into(),
            foreground: false,
        }));
    assert_eq!(fixture.browser.tabs.len(), 2);
    assert_eq!(fixture.browser.tabs.active_id(), Some(opener));
}

#[test]
fn crashed_tabs_are_replaced_by_the_interface_and_can_reload() {
    let mut fixture = Fixture::new();
    let tab = fixture.open("https://a.vn/");
    let view = fixture.view_of(tab).unwrap();
    fixture
        .browser
        .handle(CoreEvent::Engine(EngineEvent::ProcessGone { view }));
    assert_eq!(fixture.browser.content_area(), ContentArea::Interface);
    assert!(!fixture.browser.tabs.get(tab).unwrap().is_asleep());
    fixture.browser.execute(Command::Reload {
        tab: None,
        bypass_cache: false,
    });
    assert_eq!(fixture.engine.visible_urls(), ["https://a.vn/"]);
}

fn submit(fixture: &mut Fixture, password: &str) {
    let view = fixture.browser.active_view().unwrap();
    fixture
        .browser
        .handle(CoreEvent::Engine(EngineEvent::CredentialsSubmitted {
            view,
            page_url: "https://a.vn/login".into(),
            username: "an".into(),
            password: password.into(),
        }));
}

#[test]
fn logins_are_offered_saved_and_filled_only_on_their_origin() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/login");
    submit(&mut fixture, "mat-khau-1");
    assert!(fixture.browser.shows_infobar());
    fixture.browser.execute(Command::SaveOfferedLogin);
    submit(&mut fixture, "mat-khau-1");
    assert!(!fixture.browser.shows_infobar());
    submit(&mut fixture, "mat-khau-2");
    assert!(fixture.browser.login_offer.as_ref().unwrap().is_update);
    fixture.browser.execute(Command::DismissOfferedLogin);

    let id = fixture.browser.profile.store.logins("").unwrap()[0].id;
    fixture.browser.execute(Command::FillLogin { id });
    assert!(
        fixture
            .engine
            .0
            .borrow()
            .scripts
            .last()
            .unwrap()
            .contains("mat-khau-1")
    );

    fixture.engine.0.borrow_mut().scripts.clear();
    fixture.open("https://gia-mao.vn/");
    fixture.browser.execute(Command::FillLogin { id });
    assert!(
        fixture
            .engine
            .0
            .borrow()
            .scripts
            .iter()
            .all(|script| !script.contains("mat-khau"))
    );

    fixture.browser.execute(Command::ActivatePreviousTab);
    submit(&mut fixture, "mat-khau-3");
    fixture.browser.execute(Command::NeverSaveOfferedLogin);
    submit(&mut fixture, "mat-khau-4");
    assert!(!fixture.browser.shows_infobar());
}

#[test]
fn page_reports_addresses_until_autofill_is_cleared() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/");
    let has_addresses = |fixture: &Fixture| {
        let sections = fixture.browser.sections();
        let (_, page) = sections.iter().find(|(name, _)| *name == "page").unwrap();
        page["hasAddresses"] == true
    };
    assert!(!has_addresses(&fixture));

    fixture
        .browser
        .profile
        .store
        .save_address_profile(&browser_store::AddressProfile {
            guid: "g".into(),
            fields: [("name".into(), "An".into())].into(),
        })
        .unwrap();
    assert!(has_addresses(&fixture));

    fixture.browser.execute(Command::ClearAutofill);
    assert!(!has_addresses(&fixture));
}

#[test]
fn history_records_each_page_once_with_its_title() {
    let mut fixture = Fixture::new();
    let tab = fixture.open("https://a.vn/#dau-trang");
    let view = fixture.view_of(tab).unwrap();
    fixture
        .browser
        .handle(CoreEvent::Engine(EngineEvent::TitleChanged {
            view,
            title: "Trang A".into(),
        }));
    fixture.finish_loading();
    let found = fixture
        .browser
        .query(Query::History {
            query: String::new(),
            before_ms: None,
        })
        .unwrap();
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    assert_eq!(found["entries"][0]["title"], "Trang A");
    assert_eq!(found["entries"][0]["url"], "https://a.vn/");
}

#[test]
fn site_ads_can_be_toggled() {
    let mut fixture = Fixture::new();
    fixture.open("https://www.bao.vn/tin");
    fixture.browser.execute(Command::ToggleSiteAds);
    assert_eq!(fixture.browser.settings.ad_block_exceptions, ["bao.vn"]);
    fixture.browser.execute(Command::ToggleSiteAds);
    assert!(fixture.browser.settings.ad_block_exceptions.is_empty());
}

#[test]
fn bookmarking_toggles_and_opens_folders_in_background() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/");
    fixture.browser.execute(Command::ToggleBookmark);
    assert_eq!(fixture.browser.bookmarks_bar.len(), 1);
    let bar = browser_store::RootFolder::Bar.id();
    fixture
        .browser
        .execute(Command::OpenBookmarkFolder { id: bar });
    assert_eq!(
        (fixture.browser.tabs.len(), fixture.engine.live_views()),
        (2, 2)
    );
    fixture.browser.execute(Command::ToggleBookmark);
    assert!(fixture.browser.bookmarks_bar.is_empty());
}

#[test]
fn passwords_never_appear_in_the_pushed_state() {
    let mut fixture = Fixture::new();
    fixture.open("https://a.vn/login");
    let login = NewLogin {
        url: "https://a.vn/",
        username: "an",
        password: "sieu-mat",
        created_ms: 1,
    };
    fixture
        .browser
        .profile
        .store
        .save_login(&fixture.browser.profile.vault, &login)
        .unwrap();
    submit(&mut fixture, "sieu-mat-2");
    let state = serde_json::json!(fixture.browser.sections()).to_string();
    assert!(state.contains("https://a.vn") && !state.contains("sieu-mat"));
    assert_eq!(
        fixture.browser.tabs.active().unwrap().location.web_url(),
        Some("https://a.vn/login")
    );
    assert_eq!(
        Location::parse("https://a.vn/login").to_string(),
        "https://a.vn/login"
    );
}

mod downloads {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        thread,
    };

    use super::*;

    /// Máy chủ HTTP tối thiểu, có hỗ trợ `Range`.
    struct Server {
        address: String,
        ranges: Arc<AtomicUsize>,
        slow: Arc<AtomicBool>,
    }

    fn body() -> Vec<u8> {
        (0..9_000_000u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect()
    }

    fn serve() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let ranges = Arc::new(AtomicUsize::new(0));
        let slow = Arc::new(AtomicBool::new(false));
        let (counter, throttle) = (ranges.clone(), slow.clone());
        thread::spawn(move || {
            let body = Arc::new(body());
            for stream in listener.incoming().flatten() {
                let (body, counter, throttle) = (body.clone(), counter.clone(), throttle.clone());
                thread::spawn(move || {
                    let _ = respond(stream, &body, &counter, &throttle);
                });
            }
        });
        Server {
            address,
            ranges,
            slow,
        }
    }

    fn respond(
        mut stream: TcpStream,
        body: &[u8],
        ranges: &AtomicUsize,
        slow: &AtomicBool,
    ) -> std::io::Result<()> {
        let mut lines = BufReader::new(stream.try_clone()?).lines();
        let path = lines.next().unwrap()?.split(' ').nth(1).unwrap().to_owned();
        let headers: Vec<String> = lines
            .map_while(|line| line.ok().filter(|line| !line.is_empty()))
            .collect();
        let header = |name: &str| {
            headers.iter().find_map(|line| {
                let (key, value) = line.split_once(": ")?;
                key.eq_ignore_ascii_case(name).then(|| value.to_owned())
            })
        };
        if path == "/html" {
            return stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
            );
        }
        if header("cookie").as_deref() != Some("sid=1") {
            return stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        }
        let range = header("range").filter(|_| path == "/file");
        let (status, slice) = match range {
            Some(range) => {
                ranges.fetch_add(1, Ordering::SeqCst);
                let (start, end) = range.trim_start_matches("bytes=").split_once('-').unwrap();
                let start: usize = start.parse().unwrap();
                let end = end.parse::<usize>().map_or(body.len(), |end| end + 1);
                let head = format!(
                    "206 Partial Content\r\nETag: \"v1\"\r\nContent-Range: bytes {start}-{}/{}",
                    end - 1,
                    body.len()
                );
                (head, &body[start..end])
            }
            None => ("200 OK".to_owned(), body),
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            slice.len()
        )?;
        for chunk in slice.chunks(64 * 1024) {
            if slow.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(40));
            }
            stream.write_all(chunk)?;
        }
        Ok(())
    }

    fn request(server: &Server, path: &str) -> CoreEvent {
        CoreEvent::DownloadRequested(DownloadRequest {
            view: None,
            url: format!("{}{path}", server.address),
            suggested_name: "du-lieu.bin".into(),
        })
    }

    fn state(browser: &Browser) -> Option<DownloadState> {
        browser.downloads.first().map(|record| record.state)
    }

    fn assert_complete(fixture: &Fixture) {
        let record = &fixture.browser.downloads[0];
        assert_eq!(record.state, DownloadState::Completed, "{:?}", record.error);
        assert!(
            std::fs::read(&record.path).unwrap() == body(),
            "nội dung tệp bị sai"
        );
        assert_eq!(record.received_bytes, 9_000_000);
        let directory = Path::new(&record.path).parent().unwrap();
        assert_eq!(
            std::fs::read_dir(directory).unwrap().count(),
            1,
            "còn sót tệp tạm"
        );
    }

    #[test]
    fn large_files_use_several_connections() {
        let server = serve();
        let mut fixture = Fixture::new();
        fixture.open("https://a.vn/");
        fixture.browser.handle(request(&server, "/file"));
        fixture.pump_until(|browser| state(browser) != Some(DownloadState::Running));
        assert_complete(&fixture);
        assert_eq!(server.ranges.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn servers_without_ranges_still_work() {
        let server = serve();
        let mut fixture = Fixture::new();
        fixture.open("https://a.vn/");
        fixture.browser.handle(request(&server, "/plain"));
        fixture.pump_until(|browser| state(browser) != Some(DownloadState::Running));
        assert_complete(&fixture);
    }

    #[test]
    fn paused_downloads_continue_after_a_restart() {
        let server = serve();
        server.slow.store(true, Ordering::SeqCst);
        let mut fixture = Fixture::new();
        fixture.open("https://a.vn/");
        fixture.browser.handle(request(&server, "/file"));
        fixture.pump_until(|browser| browser.downloads[0].received_bytes > 500_000);
        let id = fixture.browser.downloads[0].id;
        fixture.browser.execute(Command::PauseDownload { id });
        fixture.pump_until(|browser| state(browser) == Some(DownloadState::Paused));
        let paused_at = fixture.browser.downloads[0].received_bytes;
        assert!(paused_at < 9_000_000);
        fixture.browser.shut_down();
        let Fixture { browser, root, .. } = fixture;
        drop(browser);

        server.slow.store(false, Ordering::SeqCst);
        let mut fixture = Fixture::at(root);
        fixture.open("https://a.vn/");
        assert_eq!(fixture.browser.downloads[0].received_bytes, paused_at);
        fixture.browser.execute(Command::ResumeDownload { id });
        fixture.pump_until(|browser| state(browser) != Some(DownloadState::Running));
        assert_complete(&fixture);
    }

    #[test]
    fn cancelling_removes_partial_files() {
        let server = serve();
        server.slow.store(true, Ordering::SeqCst);
        let mut fixture = Fixture::new();
        fixture.open("https://a.vn/");
        fixture.browser.handle(request(&server, "/file"));
        fixture.pump_until(|browser| browser.downloads[0].received_bytes > 0);
        let id = fixture.browser.downloads[0].id;
        fixture.browser.execute(Command::CancelDownload { id });
        fixture.pump_until(|browser| !browser.transfers.is_active(id));
        assert_eq!(state(&fixture.browser), Some(DownloadState::Cancelled));
        let directory = fixture.root.path().join("tai-ve");
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);
    }

    #[test]
    fn web_pages_instead_of_files_go_back_to_the_engine() {
        let server = serve();
        let mut fixture = Fixture::new();
        let tab = fixture.open("https://a.vn/");
        let event = request(&server, "/html");
        let CoreEvent::DownloadRequested(download) = &event else {
            unreachable!()
        };
        let download = download.clone();
        fixture.browser.handle(event);
        fixture.pump_until(|browser| browser.downloads.is_empty());
        let view = fixture.view_of(tab).unwrap();
        assert_eq!(fixture.engine.0.borrow().views[&view].url, download.url);
        // Lần này nhân hiển thị được tự tải.
        let decision = fixture.browser.router.policy()(&download);
        assert!(matches!(
            decision,
            browser_engine::DownloadDecision::Native(_)
        ));
    }
}
