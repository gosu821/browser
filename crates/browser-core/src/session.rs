use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::{runtime::Handle, sync::watch, time};

use crate::{SavedTab, TabManager};

/// Gộp nhiều thay đổi liên tiếp thành một lần ghi đĩa.
const DEBOUNCE: Duration = Duration::from_millis(800);

/// Các tab đang mở, để khôi phục ở lần chạy sau.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

impl Session {
    pub fn capture(tabs: &TabManager) -> Self {
        Self {
            tabs: tabs.iter().map(SavedTab::from).collect(),
            active: tabs
                .active_id()
                .and_then(|id| tabs.index_of(id))
                .unwrap_or_default(),
        }
    }

    /// Tệp thiếu hoặc hỏng cho ra phiên trống: không đáng để trình duyệt từ chối khởi động.
    pub fn load(path: &Path) -> Self {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(%error, "tệp phiên làm việc bị hỏng, bắt đầu phiên mới");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Ghi ra tệp tạm rồi đổi tên, để mất điện giữa chừng không làm hỏng phiên cũ.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let staging = path.with_extension("json.new");
        fs::write(&staging, serde_json::to_vec(self)?)?;
        fs::rename(&staging, path)
    }
}

/// Ghi phiên làm việc ở luồng nền mỗi khi nó thay đổi.
pub struct SessionWriter {
    path: PathBuf,
    pending: watch::Sender<Session>,
}

impl SessionWriter {
    pub fn new(path: PathBuf, runtime: &Handle) -> Self {
        let (pending, mut changes) = watch::channel(Session::default());
        let target = path.clone();
        runtime.spawn(async move {
            while changes.changed().await.is_ok() {
                time::sleep(DEBOUNCE).await;
                let session = changes.borrow_and_update().clone();
                let target = target.clone();
                let saved = tokio::task::spawn_blocking(move || session.save(&target)).await;
                if let Ok(Err(error)) = saved {
                    tracing::error!(%error, "không lưu được phiên làm việc");
                }
            }
        });
        Self { path, pending }
    }

    pub fn schedule(&self, session: Session) {
        self.pending.send_if_modified(|current| {
            let changed = *current != session;
            *current = session;
            changed
        });
    }

    /// Ghi ngay, dùng khi thoát.
    pub fn flush(&self, session: &Session) {
        if let Err(error) = session.save(&self.path) {
            tracing::error!(%error, "không lưu được phiên làm việc");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Location, Tab, tabs::Position};

    #[test]
    fn session_round_trips() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("session.json");
        assert_eq!(Session::load(&path), Session::default());

        let mut tabs = TabManager::default();
        for url in ["https://a.vn/", "oxide://settings"] {
            tabs.insert(Tab::new(Location::parse(url)), Position::End);
        }
        tabs.set_active(crate::TabId(2));
        let session = Session::capture(&tabs);
        session.save(&path).unwrap();
        assert_eq!(Session::load(&path), session);
        assert_eq!(session.active, 1);

        fs::write(&path, "{hỏng").unwrap();
        assert_eq!(Session::load(&path), Session::default());
    }
}
