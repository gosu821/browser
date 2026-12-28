use std::net::Ipv6Addr;

use browser_store::{SearchEngine, Store, now_ms};
use serde::Serialize;
use url::Url;

use crate::{InternalPage, Location, Tab, TabId, TabManager};

/// Người dùng định làm gì với những gì họ gõ?
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    Go(Location),
    Search(String),
}

pub fn parse(input: &str) -> Intent {
    let input = input.trim();
    if let Ok(page) = input.parse::<InternalPage>() {
        return Intent::Go(Location::Internal(page));
    }
    match parse_url(input) {
        Some(url) => Intent::Go(Location::Web(url)),
        None => Intent::Search(input.trim_start_matches('?').trim().to_owned()),
    }
}

fn parse_url(input: &str) -> Option<String> {
    if input.is_empty() || input.starts_with('?') {
        return None;
    }
    // `javascript:` và `data:` dán vào thanh địa chỉ là mánh lừa người dùng tự chạy mã.
    if let Some((scheme, _)) = input.split_once("://") {
        let allowed = ["http", "https", "file", "ftp"].contains(&scheme.to_lowercase().as_str());
        return allowed
            .then(|| Url::parse(input).ok())
            .flatten()
            .map(Into::into);
    }
    if input.eq_ignore_ascii_case("about:blank") {
        return Some("about:blank".into());
    }
    if input.contains(char::is_whitespace) {
        return None;
    }
    let authority = input.split(['/', '?', '#']).next()?;
    if authority.contains('@') && !input.contains('/') {
        // Địa chỉ email.
        return None;
    }
    let host = host_of(authority)?;
    let is_local = host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host.parse::<std::net::Ipv4Addr>().is_ok()
        || host.starts_with('[');
    let scheme = if is_local {
        "http"
    } else if has_known_suffix(host) {
        "https"
    } else {
        return None;
    };
    Url::parse(&format!("{scheme}://{input}"))
        .ok()
        .map(Into::into)
}

/// Bỏ cổng khỏi `host:port`; `None` nếu phần sau dấu hai chấm không phải cổng.
fn host_of(authority: &str) -> Option<&str> {
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        authority[1..end].parse::<Ipv6Addr>().ok()?;
        return Some(&authority[..=end]);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => port.parse::<u16>().ok().map(|_| host),
        None => Some(authority),
    }
}

/// `main.cpp` hay `v1.2` không phải tên miền, còn `vnexpress.net` thì phải.
fn has_known_suffix(host: &str) -> bool {
    let ascii = match Url::parse(&format!("https://{host}")) {
        Ok(url) => url.host_str().unwrap_or_default().to_owned(),
        Err(_) => return false,
    };
    psl::domain(ascii.as_bytes()).is_some_and(|domain| domain.suffix().is_known())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestionKind {
    Search,
    Url,
    Bookmark,
    History,
    OpenTab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub url: String,
    pub favicon: Option<String>,
    /// Có khi chọn gợi ý sẽ chuyển sang một tab đang mở.
    pub tab: Option<TabId>,
}

const MAX_SUGGESTIONS: usize = 8;
/// Chừa chỗ cho lịch sử khi người dùng có nhiều dấu trang khớp.
const MAX_BOOKMARKS: usize = 3;

/// Các công cụ tìm kiếm đang có và công cụ mặc định.
pub struct SearchContext {
    pub engines: Vec<SearchEngine>,
    pub default_keyword: String,
}

impl SearchContext {
    pub fn default_engine(&self) -> Option<&SearchEngine> {
        self.engines
            .iter()
            .find(|engine| engine.keyword == self.default_keyword)
            .or_else(|| self.engines.first())
    }

    /// `wiki phở bò` tìm "phở bò" bằng công cụ có từ khóa `wiki`.
    fn resolve<'a>(&self, terms: &'a str) -> Option<(&SearchEngine, &'a str)> {
        let by_keyword = terms.split_once(' ').and_then(|(keyword, rest)| {
            let engine = self
                .engines
                .iter()
                .find(|engine| engine.keyword == keyword)?;
            Some((engine, rest.trim()))
        });
        by_keyword.or_else(|| Some((self.default_engine()?, terms)))
    }

    /// Đổi những gì người dùng gõ thành nơi cần tới.
    pub fn destination(&self, input: &str) -> Option<Location> {
        match parse(input) {
            Intent::Go(location) => Some(location),
            Intent::Search(terms) if terms.is_empty() => None,
            Intent::Search(terms) => {
                let (engine, terms) = self.resolve(&terms)?;
                Some(Location::Web(engine.search_url(terms)))
            }
        }
    }
}

/// Gợi ý khi đang gõ. Dòng đầu tiên luôn là việc sẽ xảy ra nếu nhấn Enter.
pub fn suggest(
    input: &str,
    search: &SearchContext,
    tabs: &TabManager,
    store: &Store,
) -> browser_store::Result<Vec<Suggestion>> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut suggestions = Vec::with_capacity(MAX_SUGGESTIONS);
    match parse(input) {
        Intent::Go(location) => suggestions.push(Suggestion {
            kind: SuggestionKind::Url,
            title: input.to_owned(),
            favicon: store.favicon(&location.to_string())?,
            url: location.to_string(),
            tab: None,
        }),
        Intent::Search(terms) => {
            if let Some((engine, terms)) = search.resolve(&terms) {
                suggestions.push(Suggestion {
                    kind: SuggestionKind::Search,
                    title: format!("{terms} — Tìm bằng {}", engine.name),
                    url: engine.search_url(terms),
                    favicon: None,
                    tab: None,
                });
            }
        }
    }

    let words: Vec<String> = input.split_whitespace().map(str::to_lowercase).collect();
    let is_match = |tab: &&Tab| {
        let text = format!("{} {}", tab.title, tab.location).to_lowercase();
        Some(tab.id) != tabs.active_id()
            && tab.location.web_url().is_some()
            && words.iter().all(|word| text.contains(word))
    };
    for tab in tabs.iter().filter(is_match).take(2) {
        suggestions.push(Suggestion {
            kind: SuggestionKind::OpenTab,
            title: tab.title.clone(),
            url: tab.location.to_string(),
            favicon: tab.favicon.as_deref().map(str::to_owned),
            tab: Some(tab.id),
        });
    }

    let mut bookmarks = 0;
    for bookmark in store.search_bookmarks(input, MAX_SUGGESTIONS)? {
        if bookmarks >= MAX_BOOKMARKS || suggestions.len() >= MAX_SUGGESTIONS {
            break;
        }
        let Some(url) = bookmark.url else {
            continue;
        };
        if suggestions.iter().any(|known| known.url == url) {
            continue;
        }
        bookmarks += 1;
        suggestions.push(Suggestion {
            kind: SuggestionKind::Bookmark,
            title: if bookmark.title.is_empty() {
                url.clone()
            } else {
                bookmark.title
            },
            favicon: store.favicon(&url)?,
            url,
            tab: None,
        });
    }

    for entry in store.search_history(input, now_ms(), MAX_SUGGESTIONS)? {
        if suggestions.len() >= MAX_SUGGESTIONS {
            break;
        }
        if suggestions.iter().any(|known| known.url == entry.url) {
            continue;
        }
        suggestions.push(Suggestion {
            kind: SuggestionKind::History,
            title: if entry.title.is_empty() {
                entry.url.clone()
            } else {
                entry.title
            },
            favicon: store.favicon(&entry.url)?,
            url: entry.url,
            tab: None,
        });
    }
    Ok(suggestions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::Position;

    fn go(input: &str) -> String {
        match parse(input) {
            Intent::Go(location) => location.to_string(),
            Intent::Search(terms) => format!("tìm:{terms}"),
        }
    }

    #[test]
    fn urls_are_recognised() {
        assert_eq!(go("vnexpress.net"), "https://vnexpress.net/");
        assert_eq!(go(" https://a.vn/x?y=1 "), "https://a.vn/x?y=1");
        assert_eq!(go("localhost:3000/a"), "http://localhost:3000/a");
        assert_eq!(go("192.168.1.1"), "http://192.168.1.1/");
        assert_eq!(go("[::1]:80/x"), "http://[::1]/x");
        assert_eq!(
            go("github.com/rust-lang/rust#readme"),
            "https://github.com/rust-lang/rust#readme"
        );
        assert_eq!(go("OXIDE://settings"), "oxide://settings");
        assert_eq!(go("file:///tmp/a.html"), "file:///tmp/a.html");
    }

    #[test]
    fn everything_else_is_a_search() {
        for input in [
            "phở bò",
            "main.cpp",
            "1.2.3",
            "rust",
            "an@a.vn",
            "a:b",
            "what is a.vn",
        ] {
            assert_eq!(go(input), format!("tìm:{input}"));
        }
        assert_eq!(go("?vnexpress.net"), "tìm:vnexpress.net");
        assert!(go("javascript:alert(1)").starts_with("tìm:"));
        assert!(go("data:text/html,<b>").starts_with("tìm:"));
    }

    fn context(store: &Store) -> SearchContext {
        let engine = SearchEngine {
            name: "Wiki".into(),
            keyword: "wiki".into(),
            url_template: "https://w.org/?s={searchTerms}".into(),
        };
        store.import_search_engine(&engine).unwrap();
        SearchContext {
            engines: store.search_engines().unwrap(),
            default_keyword: "duckduckgo.com".into(),
        }
    }

    #[test]
    fn searches_use_the_default_engine_or_a_keyword() {
        let search = context(&Store::open_in_memory().unwrap());
        let destination = |input| {
            search
                .destination(input)
                .map(|location| location.to_string())
        };
        assert_eq!(
            destination("rust").unwrap(),
            "https://duckduckgo.com/?q=rust"
        );
        assert_eq!(
            destination("wiki phở").unwrap(),
            "https://w.org/?s=ph%E1%BB%9F"
        );
        assert_eq!(destination("  "), None);
    }

    #[test]
    fn suggestions_start_with_the_default_action() {
        let store = Store::open_in_memory().unwrap();
        store
            .record_visit("https://www.rust-lang.org/", "Rust", 1, false)
            .unwrap();
        let mut tabs = TabManager::default();
        let mut tab = Tab::new(Location::parse("https://doc.rust-lang.org/"));
        tab.title = "Tài liệu Rust".into();
        tabs.insert(tab, Position::End);

        let found = suggest("rust", &context(&store), &tabs, &store).unwrap();
        let kinds: Vec<_> = found.iter().map(|suggestion| &suggestion.kind).collect();
        assert_eq!(
            kinds,
            [
                &SuggestionKind::Search,
                &SuggestionKind::OpenTab,
                &SuggestionKind::History
            ]
        );
        assert_eq!(found[1].tab, Some(TabId(1)));
    }

    #[test]
    fn bookmarks_are_suggested_once_even_without_visits() {
        let store = Store::open_in_memory().unwrap();
        let bar = browser_store::RootFolder::Bar.id();
        store
            .add_bookmark(bar, "Rust chưa xem", Some("https://a.vn/"), 1)
            .unwrap();
        store
            .add_bookmark(bar, "Rust đã xem", Some("https://b.vn/"), 2)
            .unwrap();
        store
            .record_visit("https://b.vn/", "Rust đã xem", 1, false)
            .unwrap();

        let found = suggest("rust", &context(&store), &TabManager::default(), &store).unwrap();
        let listed: Vec<_> = found
            .iter()
            .skip(1)
            .map(|suggestion| (&suggestion.kind, suggestion.url.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                (&SuggestionKind::Bookmark, "https://b.vn/"),
                (&SuggestionKind::Bookmark, "https://a.vn/")
            ]
        );
    }
}
