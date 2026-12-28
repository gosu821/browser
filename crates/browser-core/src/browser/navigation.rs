use std::sync::Arc;

use browser_engine::{EngineError, ViewId, WebEngineTrait};
use browser_store::now_ms;

use super::{Browser, Result};
use crate::{CoreEvent, Disposition, Effect, Location, TabId};

/// Các mức phóng to của Chrome.
const ZOOM_LEVELS: [f64; 16] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 5.0,
];

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

fn is_web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

impl Browser {
    pub(super) fn with_active_view(
        &mut self,
        action: impl FnOnce(&mut dyn WebEngineTrait, ViewId) -> Result<(), EngineError>,
    ) -> Result {
        match self.active_view() {
            Some(view) => Ok(action(self.engine.as_mut(), view)?),
            None => Ok(()),
        }
    }

    pub(super) fn navigate_input(&mut self, input: &str) -> Result {
        let Some(location) = self.search.destination(input) else {
            return Ok(());
        };
        self.go_to(location)?;
        if let Some(tab) = self.tabs.active_mut() {
            tab.was_typed = true;
        }
        Ok(())
    }

    /// Mở `location` trong tab hiện tại.
    pub(super) fn go_to(&mut self, location: Location) -> Result {
        let Some(tab) = self.tabs.active_mut() else {
            return self.open_tab(location, None, true).map(drop);
        };
        let id = tab.id;
        tab.restore = None;
        tab.recorded_url = None;
        tab.was_typed = false;
        tab.crashed = false;
        tab.blocked_requests = 0;
        match (&location, tab.view) {
            (Location::Web(url), Some(view)) => {
                self.engine.navigate(view, url)?;
                tab.loading = true;
                tab.location = location;
                self.engine.focus(view)?;
                Ok(())
            }
            (Location::Web(url), None) => {
                tab.title = url.clone();
                tab.location = location;
                tab.favicon = None;
                self.activate(id)
            }
            (Location::Internal(page), _) => {
                // Trang nội bộ không cần tiến trình nào, nên trả lại tiến trình của trang cũ.
                let old = tab.detach_view();
                tab.title = page.title().to_owned();
                tab.location = location;
                tab.favicon = None;
                if let Some(view) = old {
                    self.engine.destroy_view(view)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn reload(&mut self, tab: Option<TabId>, bypass_cache: bool) -> Result {
        let Some(id) = tab.or(self.tabs.active_id()) else {
            return Ok(());
        };
        let is_active = self.tabs.active_id() == Some(id);
        let Some(tab) = self.tabs.get_mut(id) else {
            return Ok(());
        };
        tab.blocked_requests = 0;
        match tab.view {
            Some(view) => Ok(self.engine.reload(view, bypass_cache)?),
            // Tab bị crash: tạo lại từ đầu. Tab ngủ ở nền thì cứ để nó ngủ.
            None if is_active => {
                tab.crashed = false;
                self.activate(id)
            }
            None => Ok(()),
        }
    }

    pub(super) fn step_zoom(&mut self, direction: i32) -> Result {
        let Some(current) = self.tabs.active().map(|tab| tab.zoom) else {
            return Ok(());
        };
        let next = if direction > 0 {
            ZOOM_LEVELS
                .into_iter()
                .find(|level| *level > current + 0.005)
        } else {
            ZOOM_LEVELS
                .into_iter()
                .rev()
                .find(|level| *level < current - 0.005)
        };
        next.map_or(Ok(()), |level| self.set_zoom(level))
    }

    pub(super) fn set_zoom(&mut self, zoom: f64) -> Result {
        if let Some(tab) = self.tabs.active_mut() {
            tab.zoom = zoom;
        }
        self.with_active_view(|engine, view| engine.set_zoom(view, zoom))
    }

    pub(super) fn load_started(&mut self, view: ViewId) -> Result {
        if let Some(tab) = self.tabs.by_view_mut(view) {
            tab.loading = true;
            tab.blocked_requests = 0;
        }
        self.sync_navigation(view)
    }

    pub(super) fn load_finished(&mut self, view: ViewId) -> Result {
        if self.tabs.by_view(view).is_none() {
            return Ok(());
        }
        // Trang trống mà nhân mở trước khi tải (CEF) không được làm mất vị trí cuộn đang chờ.
        let has_url = self.engine.navigation_state(view)?.url.is_some();
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        tab.loading = false;
        let restore = if has_url { tab.restore.take() } else { None };
        if let Some(script) = restore
            .as_ref()
            .and_then(memory_guard::restore_scroll_script)
        {
            self.engine.run_script(view, &script)?;
        }
        self.engine.request_favicon(view)?;
        self.sync_navigation(view)?;
        self.record_visit(view)?;
        self.save_session();
        // Đo ngay để thẻ vừa tải xong hiện số RAM, không phải chờ nhịp kế tiếp.
        self.sample_memory();
        Ok(())
    }

    pub(super) fn navigation_changed(&mut self, view: ViewId) -> Result {
        self.sync_navigation(view)?;
        // Đang tải thì URL có thể còn chuyển hướng; khi đứng yên thì đây là ứng dụng một
        // trang vừa đổi URL bằng `history.pushState`.
        if self.tabs.by_view(view).is_some_and(|tab| !tab.loading) {
            self.record_visit(view)?;
            self.save_session();
        }
        Ok(())
    }

    /// Đọc lại URL và khả năng tiến/lùi từ nhân hiển thị.
    fn sync_navigation(&mut self, view: ViewId) -> Result {
        // Sự kiện có thể tới muộn, khi view đã bị hủy do ngủ đông hoặc trang sập.
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        let state = self.engine.navigation_state(view)?;
        tab.can_go_back = state.can_go_back;
        tab.can_go_forward = state.can_go_forward;
        if let Some(url) = state.url {
            tab.location = Location::Web(url);
        }
        Ok(())
    }

    fn record_visit(&mut self, view: ViewId) -> Result {
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        let Some(url) = tab.location.web_url().filter(|url| is_web(url)) else {
            return Ok(());
        };
        let url = without_fragment(url).to_owned();
        if tab.recorded_url.as_ref() == Some(&url) {
            return Ok(());
        }
        let typed = std::mem::take(&mut tab.was_typed);
        let title = if tab.title.contains("://") {
            String::new()
        } else {
            tab.title.clone()
        };
        self.profile
            .store
            .record_visit(&url, &title, now_ms(), typed)?;
        tab.recorded_url = Some(url);
        self.revisions.history += 1;
        Ok(())
    }

    pub(super) fn title_changed(&mut self, view: ViewId, title: String) -> Result {
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        if title.is_empty() {
            return Ok(());
        }
        if let Some(url) = &tab.recorded_url {
            self.profile.store.update_history_title(url, &title)?;
        }
        tab.title = title;
        Ok(())
    }

    pub(super) fn favicon_changed(&mut self, view: ViewId, icon_url: String) -> Result {
        let Some(page_url) = self.tabs.by_view(view).map(|tab| tab.location.to_string()) else {
            return Ok(());
        };
        if icon_url.starts_with("data:") {
            return self.apply_favicon(view, &page_url, icon_url.into());
        }
        if let Some(icon) = self.icons.get(&icon_url).cloned() {
            return self.apply_favicon(view, &page_url, icon);
        }
        let (http, sink) = (self.http.clone(), self.sink.clone());
        let user_agent = self.engine.user_agent();
        self.spawn(async move {
            if let Some(icon) = http.fetch_icon(&icon_url, user_agent).await {
                sink(CoreEvent::FaviconFetched {
                    view,
                    icon_url,
                    page_url,
                    icon,
                });
            }
        });
        Ok(())
    }

    pub(super) fn apply_favicon(&mut self, view: ViewId, page_url: &str, icon: Arc<str>) -> Result {
        self.profile.store.save_site_favicon(page_url, &icon)?;
        if self
            .bookmarks_bar
            .iter()
            .any(|bookmark| bookmark.url.as_deref() == Some(page_url))
        {
            self.reload_bookmarks_bar()?;
        }
        // Người dùng có thể đã sang trang khác trong lúc chờ biểu tượng.
        if let Some(tab) = self.tabs.by_view_mut(view)
            && tab.location.web_url() == Some(page_url)
        {
            tab.favicon = Some(icon);
        }
        Ok(())
    }

    pub(super) fn stored_favicon(&self, location: &Location) -> Option<Arc<str>> {
        self.profile
            .store
            .favicon(location.web_url()?)
            .ok()?
            .map(Into::into)
    }

    /// Tiến trình của trang đã chết: giao diện sẽ vẽ trang báo lỗi thay cho nó.
    pub(super) fn process_gone(&mut self, view: ViewId) -> Result {
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        tab.detach_view();
        tab.crashed = true;
        if std::mem::take(&mut self.page_fullscreen) {
            self.effects
                .push(Effect::SetFullscreen(self.window_fullscreen));
        }
        Ok(self.engine.destroy_view(view)?)
    }

    /// Mở mọi liên kết trong một thư mục dấu trang ở các tab nền.
    pub(super) fn open_all(&mut self, urls: impl IntoIterator<Item = String>) -> Result {
        urls.into_iter()
            .try_for_each(|url| self.open_url(&url, Disposition::BackgroundTab))
    }
}
