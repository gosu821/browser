use std::{fs, path::Path};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{ExtensionError, Manifest, Result, manifest::ContentScript, match_pattern};

const RUNTIME: &str = include_str!("runtime.js");

/// Đoạn mã sẵn sàng tiêm vào trang, đã gồm điều kiện khớp URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectedScript {
    pub extension_id: String,
    pub source: String,
    pub at_document_start: bool,
    pub all_frames: bool,
}

/// Lệnh ghi `chrome.storage` do content script gửi về.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum StorageCommand {
    Set {
        area: String,
        items: Map<String, Value>,
    },
    Remove {
        area: String,
        keys: Vec<String>,
    },
    Clear {
        area: String,
    },
}

impl StorageCommand {
    pub fn area(&self) -> &str {
        match self {
            Self::Set { area, .. } | Self::Remove { area, .. } | Self::Clear { area } => area,
        }
    }
}

pub fn parse_storage_message(body: &str) -> Option<StorageCommand> {
    let command: StorageCommand = serde_json::from_str(body).ok()?;
    matches!(command.area(), "local" | "sync").then_some(command)
}

/// Dịch mọi content script của tiện ích. `storage` là nội dung hiện có của
/// `chrome.storage`, dạng `{"local": {...}, "sync": {...}}`.
pub fn content_scripts(
    id: &str,
    directory: &Path,
    manifest: &Manifest,
    storage: &Value,
) -> Result<Vec<InjectedScript>> {
    manifest
        .content_scripts
        .iter()
        .filter(|script| !(script.js.is_empty() && script.css.is_empty()))
        .map(|script| {
            Ok(InjectedScript {
                extension_id: id.to_owned(),
                source: wrap(id, directory, manifest, script, storage)?,
                at_document_start: script.run_at.as_deref() == Some("document_start"),
                all_frames: script.all_frames,
            })
        })
        .collect()
}

fn wrap(
    id: &str,
    directory: &Path,
    manifest: &Manifest,
    script: &ContentScript,
    storage: &Value,
) -> Result<String> {
    let regexes = |patterns: &[String]| -> Vec<String> {
        patterns
            .iter()
            .filter_map(|pattern| match_pattern::to_regex(pattern))
            .collect()
    };
    let config = json!({
        "id": id,
        "manifest": manifest.raw,
        "messages": manifest.messages,
        "storage": storage,
    });
    let css = read_all(directory, &script.css, "\n")?;
    let js = read_all(directory, &script.js, "\n;\n")?;

    // Các tệp trong cùng một mục dùng chung phạm vi hàm, giống như dùng chung phạm vi toàn
    // cục trong Chrome.
    Ok(format!(
        "(() => {{\n\
         const matches = (list) => list.some((source) => new RegExp(source).test(location.href));\n\
         if (!matches({include}) || matches({exclude})) return;\n\
         {RUNTIME}\n\
         const chrome = globalThis.chrome = globalThis.browser = installRuntime({config});\n\
         applyStyles({css});\n\
         (function () {{\n{js}\n}}).call(globalThis);\n\
         }})();",
        include = json!(regexes(&script.matches)),
        exclude = json!(regexes(&script.exclude_matches)),
        css = json!(css),
    ))
}

fn read_all(directory: &Path, files: &[String], separator: &str) -> Result<String> {
    let root = directory
        .canonicalize()
        .map_err(ExtensionError::io(directory))?;
    let mut contents = Vec::with_capacity(files.len());
    for file in files {
        let path = root.join(file.trim_start_matches('/'));
        let resolved = path.canonicalize().map_err(ExtensionError::io(&path))?;
        if !resolved.starts_with(&root) {
            return Err(ExtensionError::io(path)(
                std::io::ErrorKind::PermissionDenied.into(),
            ));
        }
        contents.push(fs::read_to_string(&resolved).map_err(ExtensionError::io(&resolved))?);
    }
    Ok(contents.join(separator))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_files_with_url_conditions() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a.js"), "var shared = 1;").unwrap();
        fs::write(directory.path().join("b.js"), "document.title = shared;").unwrap();
        fs::write(
            directory.path().join("manifest.json"),
            r#"{"manifest_version":3,"name":"x","version":"1","content_scripts":[
                {"matches":["https://a.vn/*"],"js":["a.js","/b.js"],"run_at":"document_start"}]}"#,
        )
        .unwrap();
        let manifest = Manifest::load(directory.path()).unwrap();
        let scripts = content_scripts("id", directory.path(), &manifest, &json!({})).unwrap();
        assert_eq!(scripts.len(), 1);
        assert!(scripts[0].at_document_start);
        assert!(
            scripts[0]
                .source
                .contains("var shared = 1;\n;\ndocument.title = shared;")
        );
        assert!(scripts[0].source.contains(r"a\\.vn"));
    }

    #[test]
    fn files_outside_the_extension_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("ext");
        fs::create_dir(&directory).unwrap();
        fs::write(root.path().join("secret"), "x").unwrap();
        assert!(read_all(&directory, &["../secret".into()], "").is_err());
    }

    #[test]
    fn storage_messages_are_validated() {
        let message = r#"{"type":"set","area":"local","items":{"a":1}}"#;
        assert!(matches!(
            parse_storage_message(message),
            Some(StorageCommand::Set { .. })
        ));
        assert!(parse_storage_message(r#"{"type":"clear","area":"managed"}"#).is_none());
        assert!(parse_storage_message("rác").is_none());
    }
}
