use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
};

use browser_store::{ExtensionRecord, ExtensionSupport, Store};
use extension_bridge::{Manifest, Support, analyze, install_directory, is_extension_id};
use serde_json::Value;

use crate::{MigrateError, Result, migrate::Outcome};

struct ScannedExtension {
    id: String,
    source: PathBuf,
    manifest: Manifest,
    enabled: bool,
}

/// Chép các tiện ích đã cài trong Chrome sang trình duyệt này và ghi lại mức độ tương thích.
pub fn import(
    profile: &Path,
    preferences: &[Value],
    extensions_dir: &Path,
    native: bool,
    store: &Store,
) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    for extension in scan(profile, preferences)? {
        let compatibility = analyze(&extension.manifest, native);
        let installed = install_directory(&extension.source, &extension.id, extensions_dir);
        let path = match installed {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(id = extension.id, %error, "bỏ qua tiện ích không chép được");
                outcome.failed += 1;
                continue;
            }
        };
        store.save_extension(&ExtensionRecord {
            id: extension.id,
            name: extension.manifest.name,
            version: extension.manifest.version,
            description: extension.manifest.description,
            manifest_version: extension.manifest.manifest_version,
            path: path.to_string_lossy().into_owned(),
            enabled: extension.enabled && compatibility.support != Support::Unsupported,
            support: match compatibility.support {
                Support::Full => ExtensionSupport::Full,
                Support::Partial => ExtensionSupport::Partial,
                Support::Unsupported => ExtensionSupport::Unsupported,
            },
            limitations: compatibility.limitations,
        })?;
        outcome.imported += 1;
    }
    Ok(outcome)
}

/// Cấu trúc trên đĩa: `Extensions/<id>/<phiên bản>_<số>/manifest.json`.
fn scan(profile: &Path, preferences: &[Value]) -> Result<Vec<ScannedExtension>> {
    let root = profile.join("Extensions");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut extensions = Vec::new();
    for entry in fs::read_dir(&root).map_err(MigrateError::io(&root))? {
        let entry = entry.map_err(MigrateError::io(&root))?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if !is_extension_id(&id) {
            continue;
        }
        let settings = preferences
            .iter()
            .map(|preferences| &preferences["extensions"]["settings"][&id])
            .find(|settings| settings.is_object())
            .unwrap_or(&Value::Null);
        // Tiện ích thành phần của Chrome (vị trí 5 và 10) không phải do người dùng cài.
        if matches!(settings["location"].as_i64(), Some(5 | 10)) {
            continue;
        }
        let Some((source, manifest)) = latest_version(&entry.path()) else {
            continue;
        };
        if manifest.is_extension() {
            let enabled = is_enabled(settings);
            extensions.push(ScannedExtension {
                id,
                source,
                manifest,
                enabled,
            });
        }
    }
    extensions.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    Ok(extensions)
}

/// `disable_reasons` là số ở Chrome cũ và mảng ở Chrome mới; `state` chỉ có ở bản cũ.
fn is_enabled(settings: &Value) -> bool {
    let disabled = match &settings["disable_reasons"] {
        Value::Number(reasons) => reasons.as_i64() != Some(0),
        Value::Array(reasons) => !reasons.is_empty(),
        _ => false,
    };
    !disabled && settings["state"].as_i64() != Some(0)
}

fn latest_version(directory: &Path) -> Option<(PathBuf, Manifest)> {
    let mut versions: Vec<PathBuf> = fs::read_dir(directory)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    versions.sort_by_key(|path| Reverse(version_key(path)));
    versions
        .into_iter()
        .find_map(|path| Manifest::load(&path).ok().map(|manifest| (path, manifest)))
}

/// So sánh theo số để `1.10` mới hơn `1.9`.
fn version_key(path: &Path) -> Vec<u32> {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .split(['.', '_'])
        .map(|part| part.parse().unwrap_or_default())
        .collect()
}
