use std::{collections::HashMap, rc::Rc};

use wry::{NewWindowResponse, PageLoadEvent, WebView};

use super::{WebViewHost, platform};
use crate::{
    Bounds, ContentBlocker, DownloadPolicy, EngineError, EngineEvent, EngineKind, EventSink,
    NavigationState, PageState, UserScript, ViewId, ViewOptions, WebEngineTrait, scripts,
};

pub struct WryEngine {
    host: Rc<WebViewHost>,
    sink: EventSink,
    downloads: DownloadPolicy,
    platform: platform::EngineState,
    user_scripts: Vec<UserScript>,
    views: HashMap<ViewId, WebView>,
    next_id: u64,
}

impl WryEngine {
    pub fn new(host: Rc<WebViewHost>, sink: EventSink, downloads: DownloadPolicy) -> Self {
        Self {
            platform: platform::EngineState::new(host.filter_cache_dir(), &sink),
            host,
            sink,
            downloads,
            user_scripts: Vec::new(),
            views: HashMap::new(),
            next_id: 1,
        }
    }

    fn view(&self, id: ViewId) -> Result<&WebView, EngineError> {
        self.views.get(&id).ok_or(EngineError::UnknownView(id))
    }
}

impl WebEngineTrait for WryEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::SystemWebView
    }

    fn runs_extensions_natively(&self) -> bool {
        self.host.loads_extensions()
    }

    fn create_view(&mut self, options: ViewOptions) -> Result<ViewId, EngineError> {
        let id = ViewId(self.next_id);
        self.next_id += 1;

        let sink = &self.sink;
        let webview = self.host.build(|builder| {
            let on_load = sink.clone();
            let on_title = sink.clone();
            let on_new_window = sink.clone();
            let on_message = sink.clone();
            let builder = builder
                .with_bounds(options.bounds.into())
                .with_visible(false)
                .with_focused(false)
                .with_devtools(true)
                .with_hotkeys_zoom(true)
                .with_back_forward_navigation_gestures(true)
                .with_on_page_load_handler(move |event, _url| {
                    on_load(match event {
                        PageLoadEvent::Started => EngineEvent::LoadStarted { view: id },
                        PageLoadEvent::Finished => EngineEvent::LoadFinished { view: id },
                    });
                })
                .with_document_title_changed_handler(move |title| {
                    on_title(EngineEvent::TitleChanged { view: id, title });
                })
                .with_new_window_req_handler(move |url, _features| {
                    on_new_window(EngineEvent::NewTabRequested {
                        opener: id,
                        url,
                        foreground: true,
                    });
                    NewWindowResponse::Deny
                })
                .with_ipc_handler(move |request| {
                    if let Some(credentials) = scripts::decode_credentials(request.body()) {
                        on_message(EngineEvent::CredentialsSubmitted {
                            view: id,
                            page_url: request.uri().to_string(),
                            username: credentials.username,
                            password: credentials.password,
                        });
                    }
                })
                .with_initialization_script_for_main_only(scripts::CREDENTIALS, true);
            platform::configure_downloads(builder, id, &self.downloads, sink)
        })?;

        self.platform
            .attach(id, &webview, sink, &self.downloads, &self.user_scripts)?;
        if options.zoom != 1.0 {
            webview.zoom(options.zoom)?;
        }
        // Chỉ tải trang sau khi bộ chặn và content script đã gắn xong, nếu không trang đầu
        // tiên của mỗi tab sẽ lọt lưới.
        webview.load_url(&options.url)?;
        self.platform.view_loading(id);
        self.views.insert(id, webview);
        Ok(id)
    }

    fn destroy_view(&mut self, view: ViewId) -> Result<(), EngineError> {
        let webview = self
            .views
            .remove(&view)
            .ok_or(EngineError::UnknownView(view))?;
        self.platform.detach(view);
        drop(webview);
        Ok(())
    }

    fn navigate(&mut self, view: ViewId, url: &str) -> Result<(), EngineError> {
        Ok(self.view(view)?.load_url(url)?)
    }

    fn reload(&mut self, view: ViewId, bypass_cache: bool) -> Result<(), EngineError> {
        let webview = self.view(view)?;
        if bypass_cache {
            platform::reload_bypass_cache(webview)
        } else {
            Ok(webview.reload()?)
        }
    }

    fn stop(&mut self, view: ViewId) -> Result<(), EngineError> {
        platform::stop(self.view(view)?)
    }

    fn go_back(&mut self, view: ViewId) -> Result<(), EngineError> {
        Ok(self.view(view)?.go_back()?)
    }

    fn go_forward(&mut self, view: ViewId) -> Result<(), EngineError> {
        Ok(self.view(view)?.go_forward()?)
    }

    fn navigation_state(&self, view: ViewId) -> Result<NavigationState, EngineError> {
        let webview = self.view(view)?;
        Ok(NavigationState {
            url: webview
                .url()
                .ok()
                .filter(|url| !url.is_empty() && url != "about:blank"),
            can_go_back: webview.can_go_back()?,
            can_go_forward: webview.can_go_forward()?,
        })
    }

    fn request_favicon(&mut self, view: ViewId) -> Result<(), EngineError> {
        let sink = self.sink.clone();
        self.view(view)?
            .evaluate_script_with_callback(scripts::FAVICON, move |result| {
                if let Some(url) = scripts::decode_favicon(&result) {
                    sink(EngineEvent::FaviconChanged { view, url });
                }
            })?;
        Ok(())
    }

    fn capture_page_state(&mut self, view: ViewId) -> Result<(), EngineError> {
        let sink = self.sink.clone();
        self.view(view)?
            .evaluate_script_with_callback(scripts::PAGE_STATE, move |result| {
                let state = scripts::decode_string(&result)
                    .and_then(|json| serde_json::from_str::<PageState>(&json).ok());
                if let Some(state) = state {
                    sink(EngineEvent::PageStateCaptured { view, state });
                }
            })?;
        Ok(())
    }

    fn run_script(&mut self, view: ViewId, script: &str) -> Result<(), EngineError> {
        Ok(self.view(view)?.evaluate_script(script)?)
    }

    fn set_bounds(&mut self, view: ViewId, bounds: Bounds) -> Result<(), EngineError> {
        Ok(self.view(view)?.set_bounds(bounds.into())?)
    }

    fn set_visible(&mut self, view: ViewId, visible: bool) -> Result<(), EngineError> {
        Ok(self.view(view)?.set_visible(visible)?)
    }

    fn focus(&mut self, view: ViewId) -> Result<(), EngineError> {
        Ok(self.view(view)?.focus()?)
    }

    fn set_zoom(&mut self, view: ViewId, factor: f64) -> Result<(), EngineError> {
        Ok(self.view(view)?.zoom(factor)?)
    }

    fn toggle_devtools(&mut self, view: ViewId) -> Result<(), EngineError> {
        let webview = self.view(view)?;
        if webview.is_devtools_open() {
            webview.close_devtools()
        } else {
            webview.open_devtools()
        }
        Ok(())
    }

    fn print(&mut self, view: ViewId) -> Result<(), EngineError> {
        Ok(self.view(view)?.print()?)
    }

    fn set_content_blocker(&mut self, blocker: Option<ContentBlocker>) -> Result<(), EngineError> {
        self.platform.set_content_blocker(blocker)
    }

    fn set_user_scripts(&mut self, scripts: Vec<UserScript>) {
        self.platform.set_user_scripts(&scripts);
        self.user_scripts = scripts;
    }

    fn cookie_header(&self, view: ViewId, url: &str) -> Result<Option<String>, EngineError> {
        let cookies = self.view(view)?.cookies_for_url(url)?;
        let header = cookies
            .iter()
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect::<Vec<_>>()
            .join("; ");
        Ok((!header.is_empty()).then_some(header))
    }

    fn user_agent(&self) -> Option<String> {
        self.views.values().next().and_then(platform::user_agent)
    }

    fn process_id(&self, view: ViewId) -> Option<u32> {
        self.platform.process_id(view)
    }

    fn refresh_process_ids(&mut self) {
        self.platform.refresh_process_ids(&self.views);
    }
}
