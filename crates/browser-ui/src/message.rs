use browser_core::{BookmarkId, Command, Query, TabId};
use serde::Deserialize;

/// Thông điệp từ giao diện HTML.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UiMessage {
    /// Giao diện đã nạp xong và sẵn sàng nhận trạng thái.
    Ready,
    Command {
        command: Command,
    },
    Request {
        id: u64,
        query: Query,
    },
    /// Danh sách gợi ý cần phủ lên trang tới độ cao này; 0 là đã đóng.
    Overlay {
        height: f64,
    },
    /// Trả bàn phím về cho trang web.
    FocusPage,
    Menu {
        menu: MenuRequest,
        x: f64,
        y: f64,
    },
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MenuRequest {
    Main,
    Tab {
        tab: TabId,
    },
    /// Tài khoản và địa chỉ điền được vào trang.
    Fill,
    Bookmark {
        id: BookmarkId,
    },
    BookmarkFolder {
        id: BookmarkId,
    },
    /// Các dấu trang không còn chỗ trên thanh, từ vị trí `start`.
    BookmarkOverflow {
        start: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_from_the_interface_are_understood() {
        let parse = |text| serde_json::from_str::<UiMessage>(text);
        assert!(matches!(
            parse(r#"{"type":"command","command":{"type":"closeTab","tab":3}}"#),
            Ok(UiMessage::Command {
                command: Command::CloseTab {
                    tab: Some(TabId(3))
                }
            })
        ));
        assert!(matches!(
            parse(r#"{"type":"command","command":{"type":"reload"}}"#),
            Ok(UiMessage::Command {
                command: Command::Reload {
                    tab: None,
                    bypass_cache: false
                }
            })
        ));
        assert!(matches!(
            parse(r#"{"type":"request","id":1,"query":{"type":"history","query":"a"}}"#),
            Ok(UiMessage::Request {
                id: 1,
                query: Query::History { .. }
            })
        ));
        assert!(matches!(
            parse(r#"{"type":"menu","x":1,"y":2,"menu":{"type":"bookmarkOverflow","start":4}}"#),
            Ok(UiMessage::Menu {
                menu: MenuRequest::BookmarkOverflow { start: 4 },
                ..
            })
        ));
        assert!(parse(r#"{"type":"command","command":{"type":"formatDisk"}}"#).is_err());
    }
}
