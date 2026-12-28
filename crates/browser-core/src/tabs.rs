use std::{sync::Arc, time::Instant};

use browser_engine::{PageState, ViewId};
use serde::{Deserialize, Serialize};

use crate::{InternalPage, Location};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

/// Vì sao ta đang chờ trang báo trạng thái.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendReason {
    Idle,
    /// Người dùng yêu cầu, nên bỏ qua các điều kiện an toàn.
    Manual,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub id: TabId,
    pub location: Location,
    pub title: String,
    /// Dạng `data:` URL.
    pub favicon: Option<Arc<str>>,
    pub pinned: bool,
    pub zoom: f64,
    pub opener: Option<TabId>,
    /// `None` khi tab ở trang nội bộ, đang ngủ đông, hoặc chưa từng được mở.
    pub view: Option<ViewId>,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub crashed: bool,
    /// Lần cuối tab được hiển thị.
    pub last_active: Instant,
    /// Trạng thái cần phục hồi khi tab thức dậy.
    pub restore: Option<PageState>,
    pub pending_suspend: Option<SuspendReason>,
    pub memory_bytes: Option<u64>,
    /// RAM thu hồi được nhờ cho tab này ngủ đông.
    pub saved_bytes: u64,
    /// Tab đã bị cho ngủ đông, khác với tab chưa từng tải (cả hai đều không có view).
    pub suspended: bool,
    pub blocked_requests: u32,
    /// URL được gõ tay xếp hạng cao hơn trong gợi ý.
    pub was_typed: bool,
    pub recorded_url: Option<String>,
}

impl Tab {
    pub fn new(location: Location) -> Self {
        let title = match &location {
            Location::Internal(page) => page.title().to_owned(),
            Location::Web(url) => url.clone(),
        };
        Self {
            id: TabId(0),
            location,
            title,
            favicon: None,
            pinned: false,
            zoom: 1.0,
            opener: None,
            view: None,
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            crashed: false,
            last_active: Instant::now(),
            restore: None,
            pending_suspend: None,
            memory_bytes: None,
            saved_bytes: 0,
            suspended: false,
            blocked_requests: 0,
            was_typed: false,
            recorded_url: None,
        }
    }

    pub fn is_new_tab_page(&self) -> bool {
        self.location == Location::Internal(InternalPage::NewTab)
    }

    /// Tab web không chiếm tiến trình nào. Tab đang chờ bộ chặn để tải thì không tính là ngủ.
    pub fn is_asleep(&self) -> bool {
        self.view.is_none() && !self.loading && !self.crashed && self.location.web_url().is_some()
    }

    /// Quên mọi thứ gắn với tiến trình vừa bị hủy.
    pub fn detach_view(&mut self) -> Option<ViewId> {
        self.loading = false;
        self.can_go_back = false;
        self.can_go_forward = false;
        self.pending_suspend = None;
        self.memory_bytes = None;
        self.view.take()
    }
}

/// Đủ để mở lại một tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    #[serde(default)]
    pub scroll: (f64, f64),
}

fn default_zoom() -> f64 {
    1.0
}

impl From<&Tab> for SavedTab {
    fn from(tab: &Tab) -> Self {
        Self {
            url: tab.location.to_string(),
            title: tab.title.clone(),
            pinned: tab.pinned,
            zoom: tab.zoom,
            scroll: tab
                .restore
                .map_or((0.0, 0.0), |page| (page.scroll_x, page.scroll_y)),
        }
    }
}

impl From<SavedTab> for Tab {
    fn from(saved: SavedTab) -> Self {
        let (scroll_x, scroll_y) = saved.scroll;
        let mut tab = Self::new(Location::parse(&saved.url));
        if !saved.title.is_empty() {
            tab.title = saved.title;
        }
        tab.pinned = saved.pinned;
        tab.zoom = saved.zoom;
        tab.restore = (scroll_x != 0.0 || scroll_y != 0.0).then(|| PageState {
            scroll_x,
            scroll_y,
            ..PageState::default()
        });
        tab
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    End,
    /// Ngay sau tab này và các tab nó đã mở, như Chrome.
    NextTo(TabId),
    Index(usize),
}

const MAX_CLOSED: usize = 25;

/// Danh sách tab của cửa sổ. Tab ghim luôn đứng trước các tab khác.
#[derive(Debug, Default)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    closed: Vec<(usize, SavedTab)>,
    next_id: u64,
}

impl TabManager {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Tab> + ExactSizeIterator {
        self.tabs.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.tabs.iter_mut()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn by_view_mut(&mut self, view: ViewId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.view == Some(view))
    }

    pub fn by_view(&self, view: ViewId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.view == Some(view))
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub fn at(&self, index: usize) -> Option<&Tab> {
        self.tabs.get(index)
    }

    pub fn active(&self) -> Option<&Tab> {
        self.get(self.active?)
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        self.get_mut(self.active?)
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn set_active(&mut self, id: TabId) {
        if let Some(previous) = self.active_mut() {
            previous.last_active = Instant::now();
        }
        if let Some(tab) = self.get_mut(id) {
            tab.last_active = Instant::now();
            self.active = Some(id);
        }
    }

    pub fn insert(&mut self, mut tab: Tab, position: Position) -> TabId {
        self.next_id += 1;
        let id = TabId(self.next_id);
        tab.id = id;
        let index = match position {
            Position::End => self.tabs.len(),
            Position::Index(index) => index,
            Position::NextTo(opener) => match self.index_of(opener) {
                Some(index) => {
                    let children = self.tabs[index + 1..]
                        .iter()
                        .take_while(|tab| tab.opener == Some(opener))
                        .count();
                    index + 1 + children
                }
                None => self.tabs.len(),
            },
        };
        let index = self.clamp(index, tab.pinned);
        self.tabs.insert(index, tab);
        id
    }

    fn pinned_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.pinned).count()
    }

    fn clamp(&self, index: usize, pinned: bool) -> usize {
        let boundary = self.pinned_count();
        if pinned {
            index.min(boundary)
        } else {
            index.clamp(boundary, self.tabs.len())
        }
    }

    /// Di chuyển tab, nhưng không cho vượt ra khỏi nhóm ghim/không ghim của nó.
    pub fn move_to(&mut self, id: TabId, index: usize) {
        let Some(from) = self.index_of(id) else {
            return;
        };
        let tab = self.tabs.remove(from);
        let index = self.clamp(index, tab.pinned);
        self.tabs.insert(index, tab);
    }

    pub fn toggle_pinned(&mut self, id: TabId) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let mut tab = self.tabs.remove(index);
        tab.pinned = !tab.pinned;
        let boundary = self.pinned_count();
        self.tabs.insert(boundary, tab);
    }

    /// Gỡ tab khỏi danh sách. Nếu nó đang được hiển thị thì chưa có tab nào thay thế: hãy hỏi
    /// [`TabManager::successor`] trước khi gọi.
    pub fn remove(&mut self, id: TabId) -> Option<Tab> {
        let index = self.index_of(id)?;
        let tab = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = None;
        }
        if !tab.is_new_tab_page() {
            self.closed.push((index, SavedTab::from(&tab)));
            if self.closed.len() > MAX_CLOSED {
                self.closed.remove(0);
            }
        }
        Some(tab)
    }

    /// Tab sẽ được hiển thị nếu đóng `id`: tab anh em bên phải, rồi tab đã mở ra nó, rồi hàng
    /// xóm bên phải, rồi bên trái.
    pub fn successor(&self, id: TabId) -> Option<TabId> {
        let index = self.index_of(id)?;
        let right = self.tabs.get(index + 1);
        let opener = self.tabs[index].opener;
        right
            .filter(|tab| opener.is_some() && tab.opener == opener)
            .or_else(|| self.get(opener?))
            .or(right)
            .or_else(|| self.tabs.get(index.checked_sub(1)?))
            .map(|tab| tab.id)
    }

    pub fn take_closed(&mut self) -> Option<(usize, SavedTab)> {
        self.closed.pop()
    }

    pub fn has_closed(&self) -> bool {
        !self.closed.is_empty()
    }

    pub fn forget_closed(&mut self) {
        self.closed.clear();
    }

    /// Tab cách tab hiện tại `offset` vị trí, quay vòng ở hai đầu.
    pub fn neighbour(&self, offset: isize) -> Option<TabId> {
        let index = self.index_of(self.active?)?;
        let index = index.checked_add_signed(offset.rem_euclid(self.tabs.len() as isize))?;
        self.tabs.get(index % self.tabs.len()).map(|tab| tab.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager(urls: &[&str]) -> TabManager {
        let mut tabs = TabManager::default();
        for url in urls {
            tabs.insert(Tab::new(Location::parse(url)), Position::End);
        }
        tabs.set_active(TabId(1));
        tabs
    }

    fn order(tabs: &TabManager) -> Vec<u64> {
        tabs.iter().map(|tab| tab.id.0).collect()
    }

    fn child(tabs: &mut TabManager, opener: u64) -> TabId {
        let mut tab = Tab::new(Location::parse("https://con.vn/"));
        tab.opener = Some(TabId(opener));
        tabs.insert(tab, Position::NextTo(TabId(opener)))
    }

    #[test]
    fn links_open_next_to_their_opener_in_order() {
        let mut tabs = manager(&["https://a.vn", "https://b.vn"]);
        child(&mut tabs, 1);
        child(&mut tabs, 1);
        assert_eq!(order(&tabs), [1, 3, 4, 2]);
    }

    #[test]
    fn closing_walks_siblings_then_returns_to_the_opener() {
        let mut tabs = manager(&["https://a.vn", "https://b.vn"]);
        let (first, second) = (child(&mut tabs, 1), child(&mut tabs, 1));
        assert_eq!(tabs.successor(first), Some(second));
        tabs.remove(first);
        assert_eq!(tabs.successor(second), Some(TabId(1)));
        tabs.remove(second);
        assert_eq!(tabs.successor(TabId(1)), Some(TabId(2)));
        assert_eq!(tabs.successor(TabId(2)), Some(TabId(1)));
    }

    #[test]
    fn pinned_tabs_stay_in_front() {
        let mut tabs = manager(&["https://a.vn", "https://b.vn", "https://c.vn"]);
        tabs.toggle_pinned(TabId(3));
        assert_eq!(order(&tabs), [3, 1, 2]);
        tabs.move_to(TabId(1), 0);
        assert_eq!(order(&tabs), [3, 1, 2]);
        tabs.move_to(TabId(3), 2);
        assert_eq!(order(&tabs), [3, 1, 2]);
        tabs.move_to(TabId(1), 2);
        assert_eq!(order(&tabs), [3, 2, 1]);
        tabs.toggle_pinned(TabId(3));
        assert!(!tabs.at(0).unwrap().pinned);
    }

    #[test]
    fn closed_tabs_are_remembered_except_new_tab_pages() {
        let mut tabs = manager(&["https://a.vn", "oxide://newtab"]);
        tabs.remove(TabId(2));
        assert!(!tabs.has_closed());
        tabs.remove(TabId(1));
        let (index, saved) = tabs.take_closed().unwrap();
        assert_eq!((index, saved.url.as_str()), (0, "https://a.vn"));
    }

    #[test]
    fn neighbours_wrap_around() {
        let mut tabs = manager(&["https://a.vn", "https://b.vn", "https://c.vn"]);
        assert_eq!(tabs.neighbour(-1), Some(TabId(3)));
        tabs.set_active(TabId(3));
        assert_eq!(tabs.neighbour(1), Some(TabId(1)));
    }
}
