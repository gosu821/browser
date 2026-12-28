use std::{collections::HashMap, fs, path::Path};

use serde::Deserialize;
use serde_json::Value;

use crate::{ExtensionError, Result};

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub manifest_version: i64,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_locale: Option<String>,
    #[serde(default)]
    pub content_scripts: Vec<ContentScript>,
    #[serde(default)]
    pub permissions: Vec<Value>,
    #[serde(default)]
    pub background: Option<Value>,
    #[serde(default, alias = "browser_action", alias = "page_action")]
    pub action: Option<Value>,
    #[serde(default)]
    pub options_page: Option<String>,
    #[serde(default)]
    pub options_ui: Option<Value>,
    #[serde(default)]
    pub declarative_net_request: Option<Value>,
    #[serde(default)]
    pub chrome_url_overrides: Option<Value>,
    #[serde(default)]
    pub devtools_page: Option<String>,
    #[serde(default)]
    pub side_panel: Option<Value>,
    #[serde(default)]
    pub theme: Option<Value>,
    #[serde(default)]
    pub app: Option<Value>,

    /// Bảng chuỗi dịch, khóa viết thường.
    #[serde(skip)]
    pub messages: HashMap<String, String>,
    /// Nội dung gốc, trả lại nguyên vẹn cho `chrome.runtime.getManifest()`.
    #[serde(skip)]
    pub raw: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ContentScript {
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
    pub run_at: Option<String>,
    pub all_frames: bool,
    pub world: Option<String>,
}

#[derive(Deserialize)]
struct LocaleMessage {
    message: String,
}

impl Manifest {
    /// Đọc `manifest.json` trong thư mục tiện ích và thay các chuỗi `__MSG_*__`.
    pub fn load(directory: &Path) -> Result<Self> {
        let path = directory.join("manifest.json");
        let text = fs::read_to_string(&path).map_err(ExtensionError::io(&path))?;
        let raw: Value = serde_json::from_str(&strip_comments(&text))?;
        let mut manifest: Self = serde_json::from_value(raw.clone())?;
        manifest.raw = raw;
        manifest.messages = manifest.load_messages(directory);
        manifest.name = manifest.localize(&manifest.name);
        manifest.description = manifest.localize(&manifest.description);
        Ok(manifest)
    }

    /// Ưu tiên tiếng Việt, rồi tới ngôn ngữ mặc định của tiện ích.
    fn load_messages(&self, directory: &Path) -> HashMap<String, String> {
        let default = self.default_locale.as_deref().unwrap_or("en");
        let mut messages = HashMap::new();
        for locale in [default, "vi"] {
            // Tên ngôn ngữ đến từ manifest, không được phép trỏ ra ngoài thư mục tiện ích.
            if !locale
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            {
                continue;
            }
            let path = directory
                .join("_locales")
                .join(locale)
                .join("messages.json");
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            let Ok(entries) =
                serde_json::from_str::<HashMap<String, LocaleMessage>>(&strip_comments(&text))
            else {
                continue;
            };
            messages.extend(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.to_lowercase(), v.message)),
            );
        }
        messages
    }

    fn localize(&self, text: &str) -> String {
        text.strip_prefix("__MSG_")
            .and_then(|rest| rest.strip_suffix("__"))
            .and_then(|key| self.messages.get(&key.to_lowercase()))
            .cloned()
            .unwrap_or_else(|| text.to_owned())
    }

    /// Theme và ứng dụng Chrome kiểu cũ không phải tiện ích.
    pub fn is_extension(&self) -> bool {
        self.theme.is_none() && self.app.is_none()
    }

    pub fn has_permission(&self, name: &str) -> bool {
        self.permissions
            .iter()
            .any(|permission| permission.as_str() == Some(name))
    }
}

/// Chrome chấp nhận BOM và chú thích `//`, `/* */` trong JSON; `serde_json` thì không.
fn strip_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_string => {
                output.push(c);
                output.extend(chars.next());
            }
            '"' => {
                in_string = !in_string;
                output.push(c);
            }
            '/' if !in_string && chars.peek() == Some(&'/') => {
                while chars.next_if(|next| *next != '\n').is_some() {}
            }
            '/' if !in_string && chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
            }
            _ => output.push(c),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_are_removed_but_strings_survive() {
        let source = "\u{feff}{ // ghi chú\n \"u\": \"https://a/*b*/\\\"//c\", /* x **/ \"n\": 1 }";
        let value: Value = serde_json::from_str(&strip_comments(source)).unwrap();
        assert_eq!(value["u"], "https://a/*b*/\"//c");
        assert_eq!(value["n"], 1);
    }

    #[test]
    fn localized_names_prefer_vietnamese() {
        let directory = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = directory.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "manifest.json",
            r#"{"manifest_version":3,"name":"__MSG_appName__","version":"1","description":"__MSG_desc__","default_locale":"en"}"#,
        );
        write(
            "_locales/en/messages.json",
            r#"{"appname":{"message":"Hi"},"desc":{"message":"D"}}"#,
        );
        write(
            "_locales/vi/messages.json",
            r#"{"appName":{"message":"Chào"}}"#,
        );
        let manifest = Manifest::load(directory.path()).unwrap();
        assert_eq!(
            (manifest.name.as_str(), manifest.description.as_str()),
            ("Chào", "D")
        );
    }
}
