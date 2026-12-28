use std::{fs, path::Path, time::Duration};

use base64::{Engine, prelude::BASE64_STANDARD};
use browser_engine::{RunAt, UserScript};
use browser_store::{ExtensionRecord, ExtensionSupport, StoreError};
use extension_bridge::{
    Manifest, StorageCommand, Support, analyze, content_scripts, install_crx, parse_storage_message,
};
use serde_json::json;
use tokio::time;

use super::{Browser, Result};
use crate::{CoreError, CoreEvent};

const STORAGE_SETTLE_TIME: Duration = Duration::from_millis(300);

impl Browser {
    /// Nạp lại content script của các tiện ích đang bật. Nội dung `chrome.storage` được
    /// nhúng sẵn vào script nên cũng phải nạp lại sau mỗi lần tiện ích ghi dữ liệu.
    pub(super) fn refresh_user_scripts(&mut self) {
        if !std::mem::take(&mut self.user_scripts_stale)
            || self.engine.runs_extensions_natively()
            || self.profile.incognito
        {
            return;
        }
        let extensions = self.profile.store.extensions().unwrap_or_else(|error| {
            tracing::error!(%error, "không đọc được danh sách tiện ích");
            Vec::new()
        });
        let mut scripts = Vec::new();
        for extension in extensions.iter().filter(|extension| extension.enabled) {
            match self.load_scripts(extension) {
                Ok(loaded) => scripts.extend(loaded),
                Err(error) => {
                    tracing::warn!(id = extension.id, %error, "không nạp được tiện ích");
                }
            }
        }
        self.engine.set_user_scripts(scripts);
    }

    fn load_scripts(&self, extension: &ExtensionRecord) -> Result<Vec<UserScript>> {
        let directory = Path::new(&extension.path);
        let manifest = Manifest::load(directory)?;
        let store = &self.profile.store;
        let storage = json!({
            "local": store.extension_storage(&extension.id, "local")?,
            "sync": store.extension_storage(&extension.id, "sync")?,
        });
        Ok(
            content_scripts(&extension.id, directory, &manifest, &storage)?
                .into_iter()
                .map(|script| UserScript {
                    world: script.extension_id,
                    source: script.source,
                    run_at: if script.at_document_start {
                        RunAt::DocumentStart
                    } else {
                        RunAt::DocumentEnd
                    },
                    all_frames: script.all_frames,
                })
                .collect(),
        )
    }

    pub(super) fn extension_message(&mut self, id: &str, body: &str) -> Result {
        let Some(command) = parse_storage_message(body) else {
            return Ok(());
        };
        let area = command.area().to_owned();
        self.profile.store.transaction(|store| match &command {
            StorageCommand::Set { items, .. } => items
                .iter()
                .try_for_each(|(key, value)| store.set_extension_value(id, &area, key, value)),
            StorageCommand::Remove { keys, .. } => keys
                .iter()
                .try_for_each(|key| store.remove_extension_value(id, &area, key)),
            StorageCommand::Clear { .. } => store.clear_extension_storage(id, &area),
        })?;
        // Tiện ích thường ghi dồn dập; dựng lại script một lần sau khi chúng ghi xong.
        if !std::mem::replace(&mut self.user_scripts_stale, true) {
            let sink = self.sink.clone();
            self.spawn(async move {
                time::sleep(STORAGE_SETTLE_TIME).await;
                sink(CoreEvent::ExtensionsSettled);
            });
        }
        Ok(())
    }

    /// Cửa sổ ẩn danh dùng chung thư mục của hồ sơ chính, nên không được ghi gì vào đó.
    pub(super) fn ensure_not_incognito(&self) -> Result {
        if self.profile.incognito {
            return Err(CoreError::IncognitoUnavailable);
        }
        Ok(())
    }

    pub(super) fn install_extension(&mut self, data: &str) -> Result {
        self.ensure_not_incognito()?;
        let bytes = BASE64_STANDARD
            .decode(data)
            .map_err(|_| CoreError::InvalidUpload)?;
        let (id, path) = install_crx(&bytes, &self.profile.paths.extensions())?;
        let manifest = Manifest::load(&path)?;
        let compatibility = analyze(&manifest, self.engine.runs_extensions_natively());
        let name = manifest.name.clone();
        self.profile.store.save_extension(&ExtensionRecord {
            id,
            name: manifest.name,
            version: manifest.version,
            description: manifest.description,
            manifest_version: manifest.manifest_version,
            path: path.to_string_lossy().into_owned(),
            enabled: compatibility.support != Support::Unsupported,
            support: match compatibility.support {
                Support::Full => ExtensionSupport::Full,
                Support::Partial => ExtensionSupport::Partial,
                Support::Unsupported => ExtensionSupport::Unsupported,
            },
            limitations: compatibility.limitations,
        })?;
        self.extensions_changed();
        self.toast(format!("Đã cài {name}. {}", self.extension_notice()));
        Ok(())
    }

    pub(super) fn extensions_changed(&mut self) {
        self.user_scripts_stale = true;
        self.refresh_user_scripts();
        self.revisions.extensions += 1;
    }

    fn extension_notice(&self) -> &'static str {
        if self.engine.runs_extensions_natively() {
            "Khởi động lại trình duyệt để áp dụng."
        } else {
            "Tải lại trang để áp dụng."
        }
    }

    pub(super) fn set_extension_enabled(&mut self, id: &str, enabled: bool) -> Result {
        self.ensure_not_incognito()?;
        let extension = self.find_extension(id)?;
        if self.engine.runs_extensions_natively() {
            // WebView2 nạp mọi thư mục trong `extensions`, nên tắt nghĩa là chuyển đi nơi khác.
            let paths = &self.profile.paths;
            let home = if enabled {
                paths.extensions()
            } else {
                paths.disabled_extensions()
            };
            let target = home.join(id);
            if Path::new(&extension.path) != target {
                fs::create_dir_all(&home).map_err(CoreError::io(&home))?;
                fs::rename(&extension.path, &target).map_err(CoreError::io(&target))?;
                let path = target.to_string_lossy().into_owned();
                self.profile
                    .store
                    .save_extension(&ExtensionRecord { path, ..extension })?;
            }
        }
        self.profile.store.set_extension_enabled(id, enabled)?;
        self.extensions_changed();
        self.toast(self.extension_notice());
        Ok(())
    }

    fn find_extension(&self, id: &str) -> Result<ExtensionRecord> {
        let mut extensions = self.profile.store.extensions()?.into_iter();
        Ok(extensions
            .find(|extension| extension.id == id)
            .ok_or(StoreError::NotFound)?)
    }

    pub(super) fn remove_extension(&mut self, id: &str) -> Result {
        self.ensure_not_incognito()?;
        let extension = self.find_extension(id)?;
        self.profile.store.remove_extension(id)?;
        self.extensions_changed();
        let path = Path::new(&extension.path);
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(CoreError::io(path)(error))
            }
            _ => Ok(()),
        }
    }
}
