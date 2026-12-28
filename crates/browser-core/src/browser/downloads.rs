use std::path::{Path, PathBuf};

use browser_engine::DownloadRequest;
use browser_store::{DownloadId, DownloadRecord, DownloadState, StoreError, now_ms};
use reqwest::header::{COOKIE, HeaderMap, HeaderName, HeaderValue, REFERER, USER_AGENT};

use super::{Browser, Result};
use crate::{
    Effect, Profile,
    downloads::{
        Outcome, TransferError, TransferRequest, containing_directory, discard_partial, unique_path,
    },
};

impl Browser {
    pub(super) fn apply_download_directory(&mut self) {
        let directory = self
            .settings
            .download_directory
            .as_deref()
            .filter(|path| !path.is_empty());
        self.router.set_directory(
            directory.map_or_else(Profile::default_download_directory, PathBuf::from),
        );
    }

    fn record(&self, id: DownloadId) -> Result<&DownloadRecord> {
        Ok(self
            .downloads
            .iter()
            .find(|record| record.id == id)
            .ok_or(StoreError::NotFound)?)
    }

    fn update_record(
        &mut self,
        id: DownloadId,
        change: impl FnOnce(&mut DownloadRecord),
    ) -> Result {
        if let Some(record) = self.downloads.iter_mut().find(|record| record.id == id) {
            change(record);
            self.profile.store.update_download(record)?;
            self.revisions.downloads += 1;
        }
        Ok(())
    }

    fn add_record(&mut self, url: &str, path: &Path) -> Result<DownloadId> {
        let path = path.to_string_lossy().into_owned();
        let started_ms = now_ms();
        let id = self.profile.store.add_download(url, &path, started_ms)?;
        self.downloads.insert(
            0,
            DownloadRecord {
                id,
                url: url.to_owned(),
                path,
                state: DownloadState::Running,
                received_bytes: 0,
                total_bytes: None,
                error: None,
                started_ms,
            },
        );
        self.revisions.downloads += 1;
        Ok(id)
    }

    pub(super) fn start_download(&mut self, request: DownloadRequest) -> Result {
        let target = unique_path(&self.router.directory(), &request.suggested_name);
        let id = self.add_record(&request.url, &target)?;
        let headers = self.download_headers(&request)?;
        self.transfers.start(
            id,
            TransferRequest {
                url: request.url,
                headers,
                target,
            },
        );
        Ok(())
    }

    /// Giả lập đúng yêu cầu mà trang sẽ gửi: cùng cookie, cùng trình duyệt, cùng nơi đến.
    fn download_headers(&self, request: &DownloadRequest) -> Result<HeaderMap> {
        let view = request
            .view
            .filter(|view| self.tabs.by_view(*view).is_some())
            .or_else(|| self.tabs.iter().find_map(|tab| tab.view));
        let mut headers = HeaderMap::new();
        let mut set = |name: HeaderName, value: Option<String>| {
            if let Some(value) = value.and_then(|value| HeaderValue::from_str(&value).ok()) {
                headers.insert(name, value);
            }
        };
        set(USER_AGENT, self.engine.user_agent());
        if let Some(view) = view {
            set(COOKIE, self.engine.cookie_header(view, &request.url)?);
        }
        let page = request
            .view
            .and_then(|view| self.tabs.by_view(view)?.location.web_url());
        // Chỉ gửi nguồn gốc, theo chính sách `strict-origin-when-cross-origin` của trình duyệt.
        set(
            REFERER,
            page.and_then(browser_store::login_origin)
                .map(|origin| origin + "/"),
        );
        Ok(headers)
    }

    pub(super) fn resume_download(&mut self, id: DownloadId) -> Result {
        let record = self.record(id)?;
        if self.transfers.is_active(id) || record.state == DownloadState::Completed {
            return Ok(());
        }
        let target = PathBuf::from(&record.path);
        let request = DownloadRequest {
            view: None,
            url: record.url.clone(),
            suggested_name: String::new(),
        };
        let headers = self.download_headers(&request)?;
        self.update_record(id, |record| {
            record.state = DownloadState::Running;
            record.error = None;
        })?;
        self.transfers.start(
            id,
            TransferRequest {
                url: request.url,
                headers,
                target,
            },
        );
        Ok(())
    }

    pub(super) fn cancel_download(&mut self, id: DownloadId) -> Result {
        let is_running = self.transfers.is_active(id);
        self.update_record(id, |record| record.state = DownloadState::Cancelled)?;
        if is_running {
            // Phần tải dở được xóa khi các kết nối đã thật sự dừng ghi.
            self.transfers.stop(id);
        } else {
            discard_partial(Path::new(&self.record(id)?.path));
        }
        Ok(())
    }

    pub(super) fn remove_download(&mut self, id: DownloadId) -> Result {
        if self.record(id)?.state != DownloadState::Completed {
            self.cancel_download(id)?;
        }
        self.profile.store.remove_download(id)?;
        self.downloads.retain(|record| record.id != id);
        self.revisions.downloads += 1;
        Ok(())
    }

    pub(super) fn open_download(&mut self, id: DownloadId) -> Result {
        let path = self.record(id)?.path.clone();
        self.effects.push(Effect::OpenPath(path.into()));
        Ok(())
    }

    pub(super) fn reveal_download(&mut self, id: DownloadId) -> Result {
        let directory = containing_directory(Path::new(&self.record(id)?.path));
        self.effects.push(Effect::OpenPath(directory));
        Ok(())
    }

    pub(super) fn download_progressed(&mut self, id: DownloadId) {
        let Some(report) = self.transfers.measure(id) else {
            return;
        };
        self.speeds.insert(id, report.bytes_per_second);
        if let Some(record) = self.downloads.iter_mut().find(|record| record.id == id) {
            record.received_bytes = clamp_i64(report.received);
            record.total_bytes = report.total.map(clamp_i64);
            self.revisions.downloads += 1;
        }
    }

    pub(super) fn download_ended(
        &mut self,
        id: DownloadId,
        result: Result<Outcome, TransferError>,
    ) -> Result {
        let report = self.transfers.finish(id);
        self.speeds.remove(&id);
        let Ok(record) = self.record(id) else {
            return Ok(());
        };
        let (url, target) = (record.url.clone(), PathBuf::from(&record.path));
        if record.state == DownloadState::Cancelled {
            discard_partial(&target);
            return Ok(());
        }
        if let Err(error) = &result
            && error.suggests_native_retry()
            && let Some(view) = self.active_view()
        {
            // Để nhân hiển thị tự tải: nó có đủ ngữ cảnh mà trình tải riêng không có.
            tracing::info!(%error, "chuyển bản tải sang nhân hiển thị");
            discard_partial(&target);
            self.router.use_native_once(&url);
            self.engine.navigate(view, &url)?;
            return self.remove_download(id);
        }
        let name = target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match &result {
            Ok(Outcome::Completed) => self.toast(format!("Đã tải xong {name}")),
            Ok(Outcome::Stopped) => {}
            Err(error) => self.toast(format!("Tải {name} thất bại: {error}")),
        }
        self.update_record(id, |record| {
            if let Some(report) = report {
                record.received_bytes = clamp_i64(report.received);
                record.total_bytes = report.total.map(clamp_i64);
            }
            (record.state, record.error) = match result {
                Ok(Outcome::Completed) => (DownloadState::Completed, None),
                Ok(Outcome::Stopped) => (DownloadState::Paused, None),
                Err(error) => (DownloadState::Failed, Some(error.to_string())),
            };
        })
    }

    pub(super) fn native_download_started(&mut self, url: &str, path: &Path) -> Result {
        // URL `data:` có thể nặng cả MB; không cần lưu nguyên văn vào lịch sử tải.
        let shown = if url.starts_with("data:") {
            "data:"
        } else {
            url
        };
        self.add_record(shown, path).map(drop)
    }

    pub(super) fn native_download_finished(
        &mut self,
        url: &str,
        path: Option<PathBuf>,
        success: bool,
    ) -> Result {
        let found = self
            .downloads
            .iter()
            .filter(|record| record.state == DownloadState::Running)
            .find(|record| match &path {
                Some(path) => Path::new(&record.path) == path,
                None => record.url == url,
            });
        let Some((id, target)) = found.map(|record| (record.id, record.path.clone())) else {
            return Ok(());
        };
        let size = std::fs::metadata(&target)
            .map(|metadata| clamp_i64(metadata.len()))
            .ok();
        self.update_record(id, |record| {
            record.received_bytes = size.unwrap_or_default();
            record.total_bytes = size;
            (record.state, record.error) = if success {
                (DownloadState::Completed, None)
            } else {
                (
                    DownloadState::Failed,
                    Some("nhân hiển thị báo tải thất bại".into()),
                )
            };
        })
    }

    /// Ghi lại tiến độ khi thoát; phần dở nằm cạnh tệp nên lần sau tải tiếp được.
    pub(super) fn persist_running_downloads(&mut self) {
        for record in &mut self.downloads {
            if record.state == DownloadState::Running {
                record.state = DownloadState::Paused;
                self.transfers.stop(record.id);
                if let Err(error) = self.profile.store.update_download(record) {
                    tracing::error!(%error, "không lưu được trạng thái tải xuống");
                }
            }
        }
    }
}

fn clamp_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
