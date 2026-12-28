use std::{collections::HashSet, fmt::Write, sync::Arc};

use adblock::{
    Engine,
    content_blocking::{CbAction, CbRule, CbTrigger, CbType},
    lists::{FilterSet, ParseOptions},
    request::Request,
};
use browser_engine::{ContentBlocker, EngineKind, ResourceRequest};
use sha2::{Digest, Sha256};

use crate::FilterLists;

/// Dạng luật mà nhân hiển thị của nền tảng dùng được; dựng cả hai sẽ tốn RAM vô ích.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleFormat {
    /// Hỏi từng yêu cầu mạng (WebView2, CEF).
    PerRequest,
    /// JSON để WebKit tự biên dịch và áp dụng.
    WebKit,
}

impl RuleFormat {
    pub fn for_engine(kind: EngineKind) -> Self {
        if cfg!(windows) || kind == EngineKind::Cef {
            Self::PerRequest
        } else {
            Self::WebKit
        }
    }
}

/// WebKit từ chối cả tập luật nếu vượt quá số này.
const WEBKIT_RULE_LIMIT: usize = 150_000;

/// Đổi khi cách sinh luật đổi để bộ luật WebKit đã biên dịch trên đĩa bị thay thế.
const FORMAT_VERSION: &str = "1";

/// Tập luật chặn, dựng từ các danh sách bộ lọc trên đĩa.
///
/// Chuyển được giữa các luồng: hãy dựng ở luồng nền vì phải đọc vài MB danh sách.
pub struct BlockRules {
    lists: FilterLists,
    exceptions: Arc<HashSet<String>>,
    engine: Option<Engine>,
    revision: String,
}

impl BlockRules {
    /// `exceptions` là những tên miền được phép hiện quảng cáo.
    pub fn load(lists: &FilterLists, exceptions: &[String], format: RuleFormat) -> Self {
        let exceptions: HashSet<String> = exceptions
            .iter()
            .map(|domain| domain.to_lowercase())
            .collect();
        let texts = lists.load();
        let revision = revision(&texts, &exceptions);
        let engine = (format == RuleFormat::PerRequest)
            .then(|| Engine::new_with_filter_set(filter_set(texts, false)));
        Self {
            lists: lists.clone(),
            exceptions: Arc::new(exceptions),
            engine,
            revision,
        }
    }

    pub fn should_block(&self, request: &ResourceRequest<'_>) -> bool {
        let Some(engine) = &self.engine else {
            return false;
        };
        let kind = request.kind.as_filter_type();
        // Trang chính (nguồn chưa có hoặc chính là nó) không bao giờ bị chặn.
        if request.source_url.is_empty() || request.source_url == request.url {
            return false;
        }
        let Ok(parsed) = Request::new(request.url, request.source_url, kind, "GET") else {
            return false;
        };
        !self.is_exception(request.source_url)
            && engine.check_network_request(&parsed).should_block()
    }

    fn is_exception(&self, source_url: &str) -> bool {
        if self.exceptions.is_empty() {
            return false;
        }
        let host = source_url
            .split_once("://")
            .and_then(|(_, rest)| rest.split(['/', '?', '#', ':']).next())
            .unwrap_or_default()
            .to_lowercase();
        let mut domain = host.as_str();
        loop {
            if self.exceptions.contains(domain) {
                return true;
            }
            match domain.split_once('.') {
                Some((_, parent)) => domain = parent,
                None => return false,
            }
        }
    }

    pub fn into_content_blocker(self) -> ContentBlocker {
        let revision = self.revision.clone();
        let (lists, exceptions) = (self.lists.clone(), self.exceptions.clone());
        ContentBlocker {
            should_block: Arc::new(move |request| self.should_block(request)),
            webkit_rules: Arc::new(move || webkit_rules(lists.load(), &exceptions)),
            revision,
        }
    }
}

fn filter_set(texts: Vec<String>, keep_source: bool) -> FilterSet {
    let mut set = FilterSet::new(keep_source);
    for text in texts {
        set.add_filter_list(text, ParseOptions::default());
    }
    set
}

fn revision(lists: &[String], exceptions: &HashSet<String>) -> String {
    let mut exceptions: Vec<_> = exceptions.iter().collect();
    exceptions.sort();
    let mut hasher = Sha256::new();
    hasher.update(FORMAT_VERSION);
    for text in lists.iter().chain(exceptions) {
        hasher.update(text);
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .take(12)
        .fold(String::new(), |mut hex, byte| {
            // Ghi vào `String` không bao giờ thất bại.
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn webkit_rules(texts: Vec<String>, exceptions: &HashSet<String>) -> String {
    // Chỉ thất bại khi `FilterSet` không giữ lại luật gốc, mà ở đây luôn giữ.
    let (mut rules, _) = filter_set(texts, true)
        .into_content_blocking()
        .unwrap_or_default();
    if rules.len() >= WEBKIT_RULE_LIMIT {
        // Luật ẩn phần tử không tiết kiệm băng thông hay RAM nên bị bỏ trước.
        tracing::warn!(
            rules = rules.len(),
            "quá nhiều luật cho WebKit, bỏ luật ẩn phần tử"
        );
        rules.retain(|rule| rule.action.typ != CbType::CssDisplayNone);
        rules.truncate(WEBKIT_RULE_LIMIT - 1);
    }
    if !exceptions.is_empty() {
        let mut domains: Vec<_> = exceptions
            .iter()
            .filter(|domain| domain.is_ascii())
            .map(|domain| format!("*{domain}"))
            .collect();
        domains.sort();
        rules.push(CbRule {
            action: CbAction {
                typ: CbType::IgnorePreviousRules,
                selector: None,
            },
            trigger: CbTrigger {
                url_filter: ".*".into(),
                if_domain: Some(domains),
                ..CbTrigger::default()
            },
        });
    }
    serde_json::to_string(&rules).unwrap_or_else(|_| "[]".into())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use browser_engine::ResourceKind;
    use serde_json::Value;

    use super::*;
    use crate::FILTER_LISTS;

    fn request<'a>(url: &'a str, source_url: &'a str) -> ResourceRequest<'a> {
        ResourceRequest {
            url,
            source_url,
            kind: ResourceKind::Script,
        }
    }

    const FILTERS: &str = "||ads.example^\n@@||ads.example/ok.js\n##.banner\n";

    fn lists(directory: &Path) -> FilterLists {
        let lists = FilterLists::new(directory);
        let text = format!(
            "[Adblock Plus 2.0]\n{FILTERS}{}",
            "! chú thích\n".repeat(10_000)
        );
        lists.save(&FILTER_LISTS[0], &text).unwrap();
        lists
    }

    #[test]
    fn blocks_requests_except_on_allowed_sites() {
        let directory = tempfile::tempdir().unwrap();
        let rules = BlockRules::load(
            &lists(directory.path()),
            &["Bao.vn".into()],
            RuleFormat::PerRequest,
        );
        assert!(rules.should_block(&request("https://ads.example/a.js", "https://x.vn/")));
        assert!(!rules.should_block(&request("https://ads.example/ok.js", "https://x.vn/")));
        assert!(!rules.should_block(&request("https://x.vn/app.js", "https://x.vn/")));
        assert!(!rules.should_block(&request("https://ads.example/a.js", "https://m.bao.vn/x")));
        assert!(rules.should_block(&request("https://ads.example/a.js", "https://xbao.vn/")));
        assert!(!rules.should_block(&request("https://ads.example/", "")));
    }

    #[test]
    fn webkit_rules_end_with_site_exceptions() {
        let directory = tempfile::tempdir().unwrap();
        let rules = BlockRules::load(
            &lists(directory.path()),
            &["bao.vn".into()],
            RuleFormat::WebKit,
        );
        let json = (rules.into_content_blocker().webkit_rules)();
        let json: Vec<Value> = serde_json::from_str(&json).unwrap();
        assert!(json.iter().any(|rule| rule["action"]["type"] == "block"));
        assert!(
            json.iter()
                .any(|rule| rule["action"]["selector"] == ".banner")
        );
        let last = json.last().unwrap();
        assert_eq!(last["action"]["type"], "ignore-previous-rules");
        assert_eq!(last["trigger"]["if-domain"][0], "*bao.vn");
    }

    #[test]
    fn revision_follows_content() {
        let directory = tempfile::tempdir().unwrap();
        let lists = lists(directory.path());
        let revision = |exceptions: &[String]| {
            BlockRules::load(&lists, exceptions, RuleFormat::WebKit).revision
        };
        assert_eq!(revision(&[]), revision(&[]));
        assert_ne!(revision(&[]), revision(&["a.vn".into()]));
    }

    #[test]
    fn builtin_list_blocks_common_trackers() {
        let lists = FilterLists::new(Path::new("/khong-ton-tai"));
        let rules = BlockRules::load(&lists, &[], RuleFormat::PerRequest);
        assert!(rules.should_block(&request(
            "https://www.google-analytics.com/analytics.js",
            "https://x.vn/"
        )));
    }
}
