use serde::Deserialize;

/// Dữ liệu mà các trang nội bộ hỏi khi cần, thay vì được đẩy liên tục.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Query {
    Suggest {
        input: String,
    },
    TopSites,
    History {
        query: String,
        /// Mốc của lượt cuối đã hiển thị, để tải trang kế tiếp.
        #[serde(default)]
        before_ms: Option<i64>,
    },
    Bookmarks,
    Downloads,
    Logins {
        query: String,
    },
    RevealLogin {
        id: i64,
    },
    /// Tài khoản và địa chỉ điền được vào trang đang mở.
    FillOptions,
    Addresses,
    Settings,
    Extensions,
    ChromeProfiles,
}
