/// Dịch match pattern của Chrome (`*://*.a.vn/*`) thành biểu thức chính quy JavaScript.
/// Trả về `None` nếu mẫu không hợp lệ.
pub fn to_regex(pattern: &str) -> Option<String> {
    if pattern == "<all_urls>" {
        return Some("^(https?|file|ftp)://".into());
    }
    let (scheme, rest) = pattern.split_once("://")?;
    let scheme = match scheme {
        "*" => "https?",
        "http" | "https" | "file" | "ftp" => scheme,
        _ => return None,
    };
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    let host = match host {
        "" if scheme == "file" => String::new(),
        "" => return None,
        "*" => "[^/]*".into(),
        _ => match host.strip_prefix("*.") {
            Some(domain) => format!("([^/]+\\.)?{}(:\\d+)?", escape(domain)?),
            None if host.contains(':') => escape(host)?,
            None => format!("{}(:\\d+)?", escape(host)?),
        },
    };
    let path = path
        .split('*')
        .map(escape_any)
        .collect::<Vec<_>>()
        .join(".*");
    Some(format!("^{scheme}://{host}{path}$"))
}

fn escape(host: &str) -> Option<String> {
    (!host.contains('*')).then(|| escape_any(host))
}

fn escape_any(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\^$.|?*+()[]{}/".contains(c) {
            output.push('\\');
        }
        output.push(c);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::to_regex;

    #[test]
    fn converts_common_patterns() {
        assert_eq!(
            to_regex("*://*.a.vn/x/*").as_deref(),
            Some(r"^https?://([^/]+\.)?a\.vn(:\d+)?\/x\/.*$")
        );
        assert_eq!(
            to_regex("https://a.vn/").as_deref(),
            Some(r"^https://a\.vn(:\d+)?\/$")
        );
        assert_eq!(to_regex("file:///*").as_deref(), Some(r"^file://\/.*$"));
    }

    #[test]
    fn rejects_malformed_patterns() {
        for bad in [
            "a.vn",
            "https://a.vn",
            "chrome://x/*",
            "https://a.*.vn/*",
            "https:///x",
        ] {
            assert_eq!(to_regex(bad), None, "{bad}");
        }
    }
}
