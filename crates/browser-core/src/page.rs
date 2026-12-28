use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

const SCHEME: &str = "oxide://";

/// Trang do chính trình duyệt vẽ. Chúng nằm trong WebView của thanh công cụ nên một tab đang
/// mở trang nội bộ không tốn thêm tiến trình nào.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InternalPage {
    NewTab,
    History,
    Downloads,
    Bookmarks,
    Passwords,
    Settings,
    Extensions,
    Memory,
    Import,
}

const PAGES: [(InternalPage, &str, &str); 9] = [
    (InternalPage::NewTab, "newtab", "Thẻ mới"),
    (InternalPage::History, "history", "Lịch sử"),
    (InternalPage::Downloads, "downloads", "Tệp tải xuống"),
    (InternalPage::Bookmarks, "bookmarks", "Dấu trang"),
    (
        InternalPage::Passwords,
        "passwords",
        "Mật khẩu và tự động điền",
    ),
    (InternalPage::Settings, "settings", "Cài đặt"),
    (InternalPage::Extensions, "extensions", "Tiện ích"),
    (InternalPage::Memory, "memory", "Bộ nhớ"),
    (InternalPage::Import, "import", "Chuyển từ Chrome"),
];

impl InternalPage {
    fn entry(self) -> (&'static str, &'static str) {
        PAGES
            .iter()
            .find(|(page, ..)| *page == self)
            .map_or(("newtab", "Thẻ mới"), |(_, name, title)| (name, title))
    }

    pub fn title(self) -> &'static str {
        self.entry().1
    }
}

impl fmt::Display for InternalPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SCHEME}{}", self.entry().0)
    }
}

impl FromStr for InternalPage {
    type Err = ();

    fn from_str(url: &str) -> Result<Self, ()> {
        let name = url.trim().to_ascii_lowercase();
        let name = name.strip_prefix(SCHEME).ok_or(())?.trim_end_matches('/');
        PAGES
            .iter()
            .find(|(_, known, _)| *known == name)
            .map(|(page, ..)| *page)
            .ok_or(())
    }
}

/// Nội dung của một tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Internal(InternalPage),
    Web(String),
}

impl Location {
    pub fn parse(url: &str) -> Self {
        url.parse()
            .map_or_else(|()| Self::Web(url.to_owned()), Self::Internal)
    }

    pub fn web_url(&self) -> Option<&str> {
        match self {
            Self::Web(url) => Some(url),
            Self::Internal(_) => None,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Internal(page) => page.fmt(f),
            Self::Web(url) => f.write_str(url),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_pages_round_trip_through_urls() {
        for (page, ..) in PAGES {
            assert_eq!(page.to_string().parse(), Ok(page));
        }
        assert_eq!(
            Location::parse("OXIDE://History/"),
            Location::Internal(InternalPage::History)
        );
        assert_eq!(Location::parse("oxide://la").web_url(), Some("oxide://la"));
    }
}
