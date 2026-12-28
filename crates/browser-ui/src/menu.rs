//! Menu native: menu "⋮", menu chuột phải và, trên macOS, thanh menu của ứng dụng.

use browser_core::{
    BookmarkId, BookmarkNode, Browser, Command, CoreError, Disposition, InternalPage, TabId,
};
use muda::{
    ContextMenu, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu, dpi::LogicalPosition,
};
use tao::window::Window;

use crate::message::MenuRequest;

/// Menu quá dài thì không cuộn được trên mọi hệ điều hành.
const MAX_ITEMS: usize = 60;
const MAX_LABEL: usize = 48;

/// Một menu đang mở. Phải được giữ sống cho tới khi người dùng chọn xong.
pub struct Popup {
    menu: Menu,
    commands: Vec<Command>,
}

enum Item {
    Action(String, Command),
    Folder(String, Vec<Item>),
    Note(String),
    Separator,
}

fn action(label: &str, command: Command) -> Item {
    Item::Action(label.to_owned(), command)
}

fn open_page(label: &str, page: InternalPage) -> Item {
    action(label, Command::OpenPage { page })
}

impl Popup {
    pub fn new(request: &MenuRequest, browser: &Browser) -> Result<Self, CoreError> {
        let items = match request {
            MenuRequest::Main => main_items(browser),
            MenuRequest::Tab { tab } => tab_items(*tab, browser),
            MenuRequest::Fill => fill_items(browser)?,
            MenuRequest::Bookmark { id } => bookmark_items(&browser.bookmark_tree()?, *id),
            MenuRequest::BookmarkFolder { id } => {
                let tree = browser.bookmark_tree()?;
                find(&tree, *id)
                    .map(|node| folder_items(&node.children))
                    .unwrap_or_default()
            }
            MenuRequest::BookmarkOverflow { start } => {
                let tree = browser.bookmark_tree()?;
                let bar = tree.first().map_or(&[][..], |bar| &bar.children);
                folder_items(bar.get(*start..).unwrap_or_default())
            }
        };
        let menu = Menu::new();
        let mut commands = Vec::new();
        for item in items {
            append(&item, &mut commands, &|item| menu.append(item));
        }
        Ok(Self { menu, commands })
    }

    /// Lệnh ứng với mục vừa được chọn.
    pub fn command(&self, id: &MenuId) -> Option<Command> {
        self.commands
            .get(id.0.strip_prefix("popup:")?.parse::<usize>().ok()?)
            .cloned()
    }

    pub fn show(&self, window: &Window, x: f64, y: f64) {
        let position = Some(LogicalPosition::new(x, y).into());
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::Cast;
            use tao::platform::unix::WindowExtUnix;
            self.menu
                .show_context_menu_for_gtk_window(window.gtk_window().upcast_ref(), position);
        }
        #[cfg(windows)]
        {
            use tao::platform::windows::WindowExtWindows;
            // SAFETY: handle thuộc về `window`, còn sống trong suốt lời gọi.
            unsafe {
                self.menu
                    .show_context_menu_for_hwnd(window.hwnd(), position)
            };
        }
        #[cfg(target_os = "macos")]
        {
            use tao::platform::macos::WindowExtMacOS;
            // SAFETY: con trỏ thuộc về `window`, còn sống trong suốt lời gọi.
            unsafe {
                self.menu
                    .show_context_menu_for_nsview(window.ns_view().cast(), position)
            };
        }
    }
}

type Append<'a> = &'a dyn Fn(&dyn muda::IsMenuItem) -> muda::Result<()>;

fn append(item: &Item, commands: &mut Vec<Command>, target: Append<'_>) {
    let result = match item {
        Item::Action(label, command) => {
            let id = format!("popup:{}", commands.len());
            commands.push(command.clone());
            let (label, shortcut) = label.split_once('\t').unwrap_or((label, ""));
            // Chỉ để hiển thị: phím tắt được bắt ở cấp WebView, không phải ở menu.
            let shortcut = shortcut.replace("Ctrl", "CmdOrCtrl").parse().ok();
            target(&MenuItem::with_id(id, escape(label), true, shortcut))
        }
        Item::Folder(label, children) => {
            let submenu = Submenu::new(escape(label), true);
            for child in children {
                append(child, commands, &|item| submenu.append(item));
            }
            target(&submenu)
        }
        Item::Note(label) => target(&MenuItem::new(escape(label), false, None)),
        Item::Separator => target(&PredefinedMenuItem::separator()),
    };
    if let Err(error) = result {
        tracing::warn!(%error, "không thêm được mục menu");
    }
}

/// `&` đánh dấu phím tắt trong menu nên phải được gấp đôi.
fn escape(label: &str) -> String {
    let mut short: String = label.chars().take(MAX_LABEL).collect();
    if short.len() < label.len() {
        short.push('…');
    }
    short.replace('&', "&&")
}

fn main_items(browser: &Browser) -> Vec<Item> {
    let mut items = vec![
        action("Thẻ mới\tCtrl+T", Command::NewTab),
        action(
            "Cửa sổ ẩn danh mới\tCtrl+Shift+N",
            Command::NewIncognitoWindow,
        ),
        action(
            "Mở lại thẻ vừa đóng\tCtrl+Shift+T",
            Command::ReopenClosedTab,
        ),
        Item::Separator,
        open_page("Lịch sử\tCtrl+H", InternalPage::History),
        open_page("Tệp tải xuống\tCtrl+J", InternalPage::Downloads),
        open_page("Dấu trang\tCtrl+Shift+O", InternalPage::Bookmarks),
        open_page("Mật khẩu và tự động điền", InternalPage::Passwords),
    ];
    if !browser.is_incognito() {
        items.push(open_page("Tiện ích", InternalPage::Extensions));
    }
    items.extend([
        Item::Separator,
        open_page("Bộ nhớ", InternalPage::Memory),
        action("Cho mọi thẻ nền ngủ đông", Command::SuspendBackgroundTabs),
        Item::Separator,
        Item::Folder(
            "Thu phóng".into(),
            vec![
                action("Phóng to\tCtrl+=", Command::ZoomIn),
                action("Thu nhỏ\tCtrl+-", Command::ZoomOut),
                action("Kích thước gốc\tCtrl+0", Command::ResetZoom),
                action("Toàn màn hình\tF11", Command::ToggleFullscreen),
            ],
        ),
        action("In…\tCtrl+P", Command::Print),
        action("Công cụ cho nhà phát triển\tF12", Command::ToggleDevtools),
        action(
            "Hiện/ẩn thanh dấu trang\tCtrl+Shift+B",
            Command::ToggleBookmarksBar,
        ),
        Item::Separator,
    ]);
    if !browser.is_incognito() {
        items.push(open_page("Import 1-Click từ Chrome", InternalPage::Import));
    }
    items.push(open_page("Cài đặt\tCtrl+,", InternalPage::Settings));
    items.push(action("Thoát", Command::CloseWindow));
    items
}

fn tab_items(id: TabId, browser: &Browser) -> Vec<Item> {
    let Some(tab) = browser.tabs().get(id) else {
        return Vec::new();
    };
    let mut items = vec![
        action(
            "Tải lại",
            Command::Reload {
                tab: Some(id),
                bypass_cache: false,
            },
        ),
        action("Nhân đôi", Command::DuplicateTab { tab: id }),
        action(
            if tab.pinned { "Bỏ ghim" } else { "Ghim" },
            Command::TogglePinned { tab: id },
        ),
    ];
    if tab.view.is_some() && browser.tabs().active_id() != Some(id) {
        items.push(action("Cho ngủ đông", Command::SuspendTab { tab: id }));
    }
    items.extend([
        Item::Separator,
        action("Đóng", Command::CloseTab { tab: Some(id) }),
        action("Đóng các thẻ khác", Command::CloseOtherTabs { tab: id }),
        action(
            "Đóng các thẻ bên phải",
            Command::CloseTabsToRight { tab: id },
        ),
        Item::Separator,
        action("Mở lại thẻ vừa đóng", Command::ReopenClosedTab),
    ]);
    items
}

fn fill_items(browser: &Browser) -> Result<Vec<Item>, CoreError> {
    let (logins, addresses) = browser.fill_options()?;
    let mut items: Vec<Item> = logins
        .into_iter()
        .take(MAX_ITEMS)
        .map(|login| {
            let name = if login.username.is_empty() {
                "(không có tên)"
            } else {
                &login.username
            };
            action(name, Command::FillLogin { id: login.id })
        })
        .collect();
    if items.is_empty() {
        items.push(Item::Note("Chưa lưu tài khoản nào cho trang này".into()));
    }
    if !addresses.is_empty() {
        items.push(Item::Separator);
    }
    items.extend(addresses.into_iter().take(MAX_ITEMS).map(|address| {
        let field = |name: &str| address.fields.get(name).map(String::as_str);
        let label = ["name", "email", "street-address", "tel"]
            .into_iter()
            .filter_map(field)
            .collect::<Vec<_>>()
            .join(", ");
        action(
            &format!("Địa chỉ: {label}"),
            Command::FillAddress {
                guid: address.guid.clone(),
            },
        )
    }));
    items.push(Item::Separator);
    items.push(open_page("Quản lý mật khẩu…", InternalPage::Passwords));
    Ok(items)
}

fn find(nodes: &[BookmarkNode], id: BookmarkId) -> Option<&BookmarkNode> {
    nodes.iter().find_map(|node| {
        if node.bookmark.id == id {
            Some(node)
        } else {
            find(&node.children, id)
        }
    })
}

fn bookmark_items(tree: &[BookmarkNode], id: BookmarkId) -> Vec<Item> {
    let Some(node) = find(tree, id) else {
        return Vec::new();
    };
    let open = match &node.bookmark.url {
        Some(url) => action(
            "Mở trong thẻ mới",
            Command::OpenUrl {
                url: url.clone(),
                disposition: Disposition::ForegroundTab,
            },
        ),
        None => action("Mở tất cả", Command::OpenBookmarkFolder { id }),
    };
    vec![
        open,
        Item::Separator,
        action("Xóa", Command::RemoveBookmark { id }),
        open_page("Quản lý dấu trang…", InternalPage::Bookmarks),
    ]
}

fn folder_items(nodes: &[BookmarkNode]) -> Vec<Item> {
    if nodes.is_empty() {
        return vec![Item::Note("(trống)".into())];
    }
    let mut items: Vec<Item> = nodes
        .iter()
        .take(MAX_ITEMS)
        .map(|BookmarkNode { bookmark, children }| match &bookmark.url {
            Some(url) => {
                let label = if bookmark.title.is_empty() {
                    url
                } else {
                    &bookmark.title
                };
                action(
                    label,
                    Command::OpenUrl {
                        url: url.clone(),
                        disposition: Disposition::CurrentTab,
                    },
                )
            }
            None => Item::Folder(bookmark.title.clone(), folder_items(children)),
        })
        .collect();
    if nodes.len() > MAX_ITEMS {
        items.push(open_page("Xem tất cả…", InternalPage::Bookmarks));
    }
    items
}

/// Trên macOS phím tắt chỉ hoạt động khi nằm trong thanh menu, và các lệnh sao chép/dán
/// trong WebView cũng cần menu "Sửa".
#[cfg(target_os = "macos")]
pub struct MenuBar {
    _menu: Menu,
    commands: Vec<Command>,
}

#[cfg(target_os = "macos")]
impl MenuBar {
    pub fn install() -> muda::Result<Self> {
        use browser_core::command_for;
        use browser_engine::{Key, KeyChord};
        use muda::accelerator::Accelerator;

        let mut commands = Vec::new();
        let mut item = |label: &str, shortcut: &str, chord: KeyChord| {
            let command = command_for(chord)?;
            let accelerator: Option<Accelerator> = shortcut.parse().ok();
            let item =
                MenuItem::with_id(format!("bar:{}", commands.len()), label, true, accelerator);
            commands.push(command);
            Some(item)
        };
        let chord = |shift, key| KeyChord {
            ctrl: true,
            shift,
            alt: false,
            key,
        };
        let letter = |letter| chord(false, Key::Char(letter));
        let shifted = |letter| chord(true, Key::Char(letter));

        let file = Submenu::new("Tệp", true);
        let view = Submenu::new("Xem", true);
        let go = Submenu::new("Đi tới", true);
        let entries = [
            (&file, "Thẻ mới", "Cmd+T", letter('T')),
            (&file, "Cửa sổ ẩn danh mới", "Cmd+Shift+N", shifted('N')),
            (&file, "Mở lại thẻ vừa đóng", "Cmd+Shift+T", shifted('T')),
            (&file, "Mở địa chỉ", "Cmd+L", letter('L')),
            (&file, "Đóng thẻ", "Cmd+W", letter('W')),
            (&file, "Đóng cửa sổ", "Cmd+Shift+W", shifted('W')),
            (&file, "In…", "Cmd+P", letter('P')),
            (&view, "Tải lại", "Cmd+R", letter('R')),
            (
                &view,
                "Tải lại bỏ qua bộ nhớ đệm",
                "Cmd+Shift+R",
                shifted('R'),
            ),
            (&view, "Phóng to", "Cmd+=", letter('=')),
            (&view, "Thu nhỏ", "Cmd+-", letter('-')),
            (&view, "Kích thước gốc", "Cmd+0", letter('0')),
            (&view, "Thanh dấu trang", "Cmd+Shift+B", shifted('B')),
            (
                &view,
                "Công cụ cho nhà phát triển",
                "Cmd+Shift+I",
                shifted('I'),
            ),
            (&go, "Lịch sử", "Cmd+H", letter('H')),
            (&go, "Tệp tải xuống", "Cmd+J", letter('J')),
            (&go, "Dấu trang", "Cmd+Shift+O", shifted('O')),
            (&go, "Lưu dấu trang", "Cmd+D", letter('D')),
            (&go, "Thẻ kế tiếp", "Ctrl+Tab", chord(false, Key::Tab)),
            (&go, "Thẻ trước", "Ctrl+Shift+Tab", chord(true, Key::Tab)),
            (&go, "Cài đặt", "Cmd+,", letter(',')),
        ];
        for (menu, label, shortcut, chord) in entries {
            if let Some(item) = item(label, shortcut, chord) {
                menu.append(&item)?;
            }
        }
        for digit in '1'..='9' {
            let label = if digit == '9' {
                "Thẻ cuối".into()
            } else {
                format!("Thẻ {digit}")
            };
            if let Some(item) = item(&label, &format!("Cmd+{digit}"), letter(digit)) {
                go.append(&item)?;
            }
        }

        let application = Submenu::with_items(
            browser_core::PRODUCT_NAME,
            true,
            &[
                &PredefinedMenuItem::about(None, None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::quit(None),
            ],
        )?;
        let edit = Submenu::with_items(
            "Sửa",
            true,
            &[
                &PredefinedMenuItem::undo(None),
                &PredefinedMenuItem::redo(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::cut(None),
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
            ],
        )?;
        let menu = Menu::with_items(&[&application, &file, &edit, &view, &go])?;
        menu.init_for_nsapp();
        Ok(Self {
            _menu: menu,
            commands,
        })
    }

    pub fn command(&self, id: &MenuId) -> Option<Command> {
        self.commands
            .get(id.0.strip_prefix("bar:")?.parse::<usize>().ok()?)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_escaped_and_shortened() {
        assert_eq!(escape("Tom & Jerry"), "Tom && Jerry");
        let long = escape(&"ấ".repeat(100));
        assert_eq!(long.chars().count(), MAX_LABEL + 1);
    }
}
