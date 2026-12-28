//! Trạng thái gửi cho giao diện.

use browser_store::{AddressProfile, BookmarkNode, DownloadState, LoginSummary, now_ms};
use chrome_migrator::find_profiles;
use serde_json::{Map, Value, json};

use super::{Browser, Result};
use crate::{InternalPage, Location, Query, omnibox};

const HISTORY_PAGE: usize = 100;
const TOP_SITES: usize = 8;

impl Browser {
    /// Trạng thái chia thành từng phần, để lớp giao diện chỉ gửi những phần thật sự đổi.
    pub fn sections(&self) -> Vec<(&'static str, Value)> {
        vec![
            ("tabs", self.tabs_section()),
            ("icons", self.icons_section()),
            ("page", self.page_section()),
            (
                "bookmarksBar",
                json!({ "visible": self.settings.show_bookmarks_bar, "items": self.bookmarks_bar }),
            ),
            ("infobar", self.infobar_section()),
            ("downloads", self.downloads_section()),
            ("memory", self.memory_section()),
            ("import", json!(self.import)),
            ("revisions", json!(self.revisions)),
            (
                "window",
                json!({ "incognito": self.profile.incognito, "canReopen": self.tabs.has_closed() }),
            ),
        ]
    }

    fn tabs_section(&self) -> Value {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .map(|tab| {
                json!({
                    "id": tab.id,
                    "title": tab.title,
                    "url": tab.location.to_string(),
                    "pinned": tab.pinned,
                    "loading": tab.loading,
                    "asleep": tab.is_asleep(),
                    "memory": tab.memory_bytes,
                    "saved": tab.saved_bytes,
                    "suspended": tab.suspended,
                })
            })
            .collect();
        json!({ "active": self.tabs.active_id(), "items": tabs })
    }

    fn icons_section(&self) -> Value {
        let icons: Map<String, Value> = self
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.id.0.to_string(), json!(tab.favicon.as_deref()?))))
            .collect();
        Value::Object(icons)
    }

    fn page_section(&self) -> Value {
        let Some(tab) = self.tabs.active() else {
            return Value::Null;
        };
        let internal = match &tab.location {
            Location::Internal(page) => Some(*page),
            Location::Web(_) => None,
        };
        let url = tab.location.web_url();
        let site = self.active_site();
        let store = &self.profile.store;
        json!({
            "url": tab.location.to_string(),
            "internal": internal,
            "crashed": tab.crashed,
            "loading": tab.loading,
            "canGoBack": tab.can_go_back,
            "canGoForward": tab.can_go_forward,
            "zoom": tab.zoom,
            "secure": url.is_some_and(|url| url.starts_with("https://")),
            "bookmarked": url.is_some_and(|url| matches!(store.find_bookmark(url), Ok(Some(_)))),
            "logins": url
                .and_then(|url| store.logins_for(url).ok())
                .map_or(0, |logins| logins.len()),
            "hasAddresses": store.has_address_profiles().unwrap_or(false),
            "blocked": tab.blocked_requests,
            "blocksAds": self.settings.block_ads
                && site.as_ref().is_some_and(|site| !self.settings.ad_block_exceptions.contains(site)),
            "site": site,
        })
    }

    fn infobar_section(&self) -> Value {
        match &self.login_offer {
            Some(offer) => json!({
                "origin": offer.origin,
                "username": offer.username,
                "isUpdate": offer.is_update,
            }),
            None => Value::Null,
        }
    }

    fn downloads_section(&self) -> Value {
        let running: Vec<_> = self
            .downloads
            .iter()
            .filter(|record| record.state == DownloadState::Running)
            .collect();
        let received: i64 = running.iter().map(|record| record.received_bytes).sum();
        let total: Option<i64> = running.iter().map(|record| record.total_bytes).sum();
        json!({
            "running": running.len(),
            "progress": total.filter(|total| *total > 0).map(|total| received as f64 / total as f64),
        })
    }

    fn memory_section(&self) -> Value {
        json!({
            "total": self.memory_total,
            "saved": self.tabs.iter().map(|tab| tab.saved_bytes).sum::<u64>(),
            "asleep": self.tabs.iter().filter(|tab| tab.is_asleep()).count(),
        })
    }

    /// Trả lời một câu hỏi của giao diện.
    pub fn query(&self, query: Query) -> Result<Value> {
        let store = &self.profile.store;
        Ok(match query {
            Query::Suggest { input } => {
                json!(omnibox::suggest(&input, &self.search, &self.tabs, store)?)
            }
            Query::TopSites => {
                let sites = store
                    .top_sites(now_ms(), TOP_SITES)?
                    .into_iter()
                    .map(|site| {
                        let favicon = store.favicon(&site.url)?;
                        Ok(json!({ "url": site.url, "title": site.title, "favicon": favicon }))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let offer_import = !self.profile.incognito
                    && !self.settings.imported_from_chrome
                    && !find_profiles().is_empty();
                json!({ "sites": sites, "offerImport": offer_import })
            }
            Query::History { query, before_ms } => {
                let entries = store.history(&query, before_ms.unwrap_or(i64::MAX), HISTORY_PAGE)?;
                let has_more = entries.len() == HISTORY_PAGE;
                let entries = entries
                    .into_iter()
                    .map(|entry| {
                        let mut value = json!(entry);
                        value["favicon"] = json!(store.favicon(&entry.url)?);
                        Ok(value)
                    })
                    .collect::<Result<Vec<_>>>()?;
                json!({ "entries": entries, "hasMore": has_more })
            }
            Query::Bookmarks => json!(store.bookmark_tree()?),
            Query::Downloads => {
                let records: Vec<Value> = self
                    .downloads
                    .iter()
                    .map(|record| {
                        let mut value = json!(record);
                        value["speed"] = json!(self.speeds.get(&record.id));
                        value
                    })
                    .collect();
                json!(records)
            }
            Query::Logins { query } => json!({
                "logins": store.logins(&query)?,
                "osProtected": self.profile.vault.is_os_protected(),
            }),
            Query::RevealLogin { id } => {
                json!(
                    store
                        .reveal_login(&self.profile.vault, id)?
                        .password
                        .as_str()
                )
            }
            Query::Addresses => json!({
                "profiles": store.address_profiles()?,
                "entryCount": store.autofill_entry_count()?,
            }),
            Query::Settings => json!({
                "settings": self.settings,
                "searchEngines": store.search_engines()?,
                "downloadDirectory": self.router.directory(),
                "dataDirectory": self.profile.paths.root(),
                "engine": self.engine.kind().to_string(),
                "version": env!("CARGO_PKG_VERSION"),
            }),
            Query::Extensions => json!({
                "extensions": store.extensions()?,
                "native": self.engine.runs_extensions_natively(),
                "engine": self.engine.kind().to_string(),
            }),
            Query::ChromeProfiles => json!(find_profiles()),
        })
    }

    pub fn bookmark_tree(&self) -> Result<Vec<BookmarkNode>> {
        Ok(self.profile.store.bookmark_tree()?)
    }

    /// Tài khoản và địa chỉ điền được vào trang đang mở.
    pub fn fill_options(&self) -> Result<(Vec<LoginSummary>, Vec<AddressProfile>)> {
        let store = &self.profile.store;
        let url = self.tabs.active().and_then(|tab| tab.location.web_url());
        let logins = url
            .map(|url| store.logins_for(url))
            .transpose()?
            .unwrap_or_default();
        Ok((logins, store.address_profiles()?))
    }

    pub fn window_title(&self) -> String {
        let title = self
            .tabs
            .active()
            .map_or(InternalPage::NewTab.title(), |tab| &tab.title);
        let suffix = if self.profile.incognito {
            " (Ẩn danh)"
        } else {
            ""
        };
        format!("{title} - {}{suffix}", crate::PRODUCT_NAME)
    }
}
