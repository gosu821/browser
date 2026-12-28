use browser_engine::{ViewId, ViewOptions};

use super::{Browser, Result};
use crate::{
    Disposition, Effect, InternalPage, Location, SavedTab, Session, Tab, TabId, tabs::Position,
};

impl Browser {
    pub(super) fn open_tab(
        &mut self,
        location: Location,
        opener: Option<TabId>,
        foreground: bool,
    ) -> Result<TabId> {
        let mut tab = Tab::new(location);
        tab.opener = opener;
        tab.favicon = self.stored_favicon(&tab.location);
        let position = opener.map_or(Position::End, Position::NextTo);
        let id = self.tabs.insert(tab, position);
        if foreground {
            self.activate(id)?;
        } else {
            self.ensure_view(id)?;
        }
        Ok(id)
    }

    pub(super) fn open_url(&mut self, url: &str, disposition: Disposition) -> Result {
        let location = Location::parse(url);
        match disposition {
            Disposition::CurrentTab => self.go_to(location),
            Disposition::ForegroundTab | Disposition::BackgroundTab => {
                let foreground = disposition == Disposition::ForegroundTab;
                self.open_tab(location, self.tabs.active_id(), foreground)
                    .map(drop)
            }
        }
    }

    /// URL từ dòng lệnh hoặc ứng dụng khác.
    pub(super) fn open_from_outside(&mut self, input: &str) {
        let Some(location) = self.search.destination(input) else {
            return;
        };
        if let Err(error) = self.open_tab(location, None, true) {
            self.toast(error.to_string());
        }
    }

    /// Trang web xin mở tab mới. Nó chỉ được mở địa chỉ web: `file:` hay trang nội bộ thì
    /// không.
    pub(super) fn page_opened_tab(
        &mut self,
        opener: ViewId,
        url: &str,
        foreground: bool,
    ) -> Result {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        let Some(opener) = self.tabs.by_view(opener).map(|tab| tab.id) else {
            return Ok(());
        };
        self.open_tab(Location::Web(url.to_owned()), Some(opener), foreground)?;
        self.save_session();
        Ok(())
    }

    /// Mở trang nội bộ, dùng lại tab đang có trang đó hoặc trang thẻ mới đang trống.
    pub(super) fn open_page(&mut self, page: InternalPage) -> Result {
        let location = Location::Internal(page);
        let existing = self
            .tabs
            .iter()
            .find(|tab| tab.location == location)
            .map(|tab| tab.id);
        if let Some(tab) = existing {
            return self.activate(tab);
        }
        if self.tabs.active().is_some_and(Tab::is_new_tab_page) {
            return self.go_to(location);
        }
        self.open_tab(location, self.tabs.active_id(), true)
            .map(drop)
    }

    /// Tạo WebView cho tab web chưa có, tức là đánh thức nó.
    pub(super) fn ensure_view(&mut self, id: TabId) -> Result<Option<ViewId>> {
        self.refresh_user_scripts();
        let Some(tab) = self.tabs.get_mut(id) else {
            return Ok(None);
        };
        if tab.view.is_some() {
            return Ok(tab.view);
        }
        let Some(url) = tab.location.web_url() else {
            return Ok(None);
        };
        // Lúc mới khởi động, chưa tải gì cho tới khi bộ chặn quảng cáo sẵn sàng.
        if self.waiting_for_rules {
            tab.loading = true;
            tab.crashed = false;
            tab.suspended = false;
            tab.saved_bytes = 0;
            if !self.waiting_tabs.contains(&id) {
                self.waiting_tabs.push(id);
            }
            return Ok(None);
        }
        let view = self.engine.create_view(ViewOptions {
            url: url.to_owned(),
            bounds: self.content_bounds,
            zoom: tab.zoom,
        })?;
        tab.view = Some(view);
        tab.loading = true;
        tab.crashed = false;
        tab.suspended = false;
        tab.saved_bytes = 0;
        Ok(Some(view))
    }

    /// Tải các tab đã hoãn để chờ bộ chặn quảng cáo (đã sẵn sàng, đã tắt hoặc hết giờ chờ).
    pub(super) fn release_waiting_tabs(&mut self) -> Result {
        if !std::mem::take(&mut self.waiting_for_rules) {
            return Ok(());
        }
        let waiting = std::mem::take(&mut self.waiting_tabs);
        for &id in &waiting {
            // Tab đã đóng thì bỏ qua.
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            tab.loading = false;
            if let Err(error) = self.ensure_view(id) {
                self.toast(error.to_string());
            }
        }
        match self.tabs.active_id().filter(|id| waiting.contains(id)) {
            Some(active) => self.activate(active),
            None => Ok(()),
        }
    }

    pub(super) fn activate(&mut self, id: TabId) -> Result {
        if self.tabs.get(id).is_none() {
            return Ok(());
        }
        let previous = self.active_view();
        self.leave_page_fullscreen();
        self.tabs.set_active(id);
        let view = self.ensure_view(id)?;
        if let Some(view) = view {
            self.engine.set_bounds(view, self.content_bounds)?;
            // Hiện tab mới trước rồi mới ẩn tab cũ, để không nháy nền trắng.
            self.engine.set_visible(view, true)?;
            self.engine.focus(view)?;
        }
        if let Some(previous) = previous.filter(|previous| Some(*previous) != view) {
            self.engine.set_visible(previous, false)?;
        }
        Ok(())
    }

    fn leave_page_fullscreen(&mut self) {
        if std::mem::take(&mut self.page_fullscreen) {
            self.effects
                .push(Effect::SetFullscreen(self.window_fullscreen));
        }
    }

    pub(super) fn activate_neighbour(&mut self, offset: isize) -> Result {
        match self.tabs.neighbour(offset) {
            Some(tab) => self.activate(tab),
            None => Ok(()),
        }
    }

    pub(super) fn activate_at(&mut self, index: usize) -> Result {
        match self.tabs.at(index).map(|tab| tab.id) {
            Some(tab) => self.activate(tab),
            None => Ok(()),
        }
    }

    pub(super) fn close_tab(&mut self, id: TabId) -> Result {
        if self.tabs.active_id() == Some(id) {
            match self.tabs.successor(id) {
                Some(successor) => self.activate(successor)?,
                // Đóng tab cuối cùng là đóng cửa sổ, như Chrome.
                None => self.effects.push(Effect::Quit),
            }
        }
        if let Some(view) = self.tabs.remove(id).and_then(|tab| tab.view) {
            self.engine.destroy_view(view)?;
        }
        Ok(())
    }

    /// Tab ghim được giữ lại, như Chrome.
    pub(super) fn close_tabs_where(
        &mut self,
        should_close: impl Fn(usize, TabId) -> bool,
    ) -> Result {
        let closing: Vec<TabId> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| !tab.pinned && should_close(*index, tab.id))
            .map(|(_, tab)| tab.id)
            .collect();
        let survivor = self
            .tabs
            .iter()
            .rev()
            .map(|tab| tab.id)
            .find(|id| !closing.contains(id));
        if let Some(survivor) = survivor
            && self
                .tabs
                .active_id()
                .is_some_and(|active| closing.contains(&active))
        {
            self.activate(survivor)?;
        }
        closing
            .into_iter()
            .rev()
            .try_for_each(|tab| self.close_tab(tab))
    }

    pub(super) fn reopen_closed_tab(&mut self) -> Result {
        let Some((index, saved)) = self.tabs.take_closed() else {
            return Ok(());
        };
        let id = self.insert_saved(saved, Position::Index(index));
        self.activate(id)
    }

    pub(super) fn duplicate_tab(&mut self, id: TabId) -> Result {
        let Some(tab) = self.tabs.get(id) else {
            return Ok(());
        };
        let saved = SavedTab {
            pinned: false,
            ..SavedTab::from(tab)
        };
        let index = self.tabs.index_of(id).map_or(usize::MAX, |index| index + 1);
        let copy = self.insert_saved(saved, Position::Index(index));
        self.activate(copy)
    }

    /// Thêm một tab ở trạng thái ngủ: nó chỉ tải khi người dùng mở ra.
    pub(super) fn insert_saved(&mut self, saved: SavedTab, position: Position) -> TabId {
        let mut tab = Tab::from(saved);
        tab.favicon = self.stored_favicon(&tab.location);
        self.tabs.insert(tab, position)
    }

    /// Mở lại các tab của phiên trước ở trạng thái ngủ. Trả về tab đang xem lúc đó.
    pub(super) fn restore(&mut self, session: Session) -> Option<TabId> {
        let ids: Vec<TabId> = session
            .tabs
            .into_iter()
            .map(|saved| self.insert_saved(saved, Position::End))
            .collect();
        ids.get(session.active).or(ids.first()).copied()
    }
}
