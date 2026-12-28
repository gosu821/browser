use crate::Manifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Full,
    Partial,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compatibility {
    pub support: Support,
    /// Các phần không chạy được, viết cho người dùng đọc.
    pub limitations: Vec<String>,
}

/// Đánh giá tiện ích chạy được tới đâu.
///
/// `native` cho biết nhân hiển thị có hệ thống tiện ích Chromium thật sự hay không.
pub fn analyze(manifest: &Manifest, native: bool) -> Compatibility {
    if native {
        return if manifest.manifest_version >= 3 {
            Compatibility {
                support: Support::Full,
                limitations: Vec::new(),
            }
        } else {
            Compatibility {
                support: Support::Unsupported,
                limitations: vec!["Chromium đã ngừng chạy tiện ích Manifest V2".into()],
            }
        };
    }

    let mut limitations = Vec::new();
    let mut lacks = |missing: bool, what: &str| {
        if missing {
            limitations.push(what.to_owned());
        }
    };
    lacks(
        manifest.background.is_some(),
        "Phần chạy nền (service worker/background)",
    );
    lacks(
        manifest.action.is_some(),
        "Nút và cửa sổ popup trên thanh công cụ",
    );
    lacks(
        manifest.options_page.is_some() || manifest.options_ui.is_some(),
        "Trang tùy chọn của tiện ích",
    );
    lacks(
        manifest.declarative_net_request.is_some()
            || manifest.has_permission("webRequest")
            || manifest.has_permission("declarativeNetRequest"),
        "Chặn hoặc sửa yêu cầu mạng",
    );
    lacks(
        manifest.chrome_url_overrides.is_some(),
        "Thay trang thẻ mới",
    );
    lacks(manifest.devtools_page.is_some(), "Bảng trong DevTools");
    lacks(manifest.side_panel.is_some(), "Bảng điều khiển bên cạnh");

    let support = match (manifest.content_scripts.is_empty(), limitations.is_empty()) {
        (true, _) => Support::Unsupported,
        (false, true) => Support::Full,
        (false, false) => Support::Partial,
    };
    Compatibility {
        support,
        limitations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(extra: &str) -> Manifest {
        serde_json::from_str(&format!(
            r#"{{"manifest_version":3,"name":"x","version":"1"{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn bridge_support_depends_on_what_the_extension_uses() {
        let scripts = r#","content_scripts":[{"matches":["<all_urls>"],"js":["a.js"]}]"#;
        assert_eq!(analyze(&manifest(scripts), false).support, Support::Full);

        let mixed = format!(r#"{scripts},"background":{{"service_worker":"b.js"}}"#);
        let result = analyze(&manifest(&mixed), false);
        assert_eq!(
            (result.support, result.limitations.len()),
            (Support::Partial, 1)
        );

        assert_eq!(
            analyze(&manifest(r#","action":{}"#), false).support,
            Support::Unsupported
        );
        assert_eq!(analyze(&manifest(&mixed), true).support, Support::Full);
    }
}
