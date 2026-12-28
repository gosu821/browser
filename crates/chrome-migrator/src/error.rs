use std::{io, path::PathBuf};

use browser_store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("không đọc được {path}: {source}")]
    Io { path: PathBuf, source: io::Error },

    #[error("Chrome đang khóa {0}; hãy đóng Chrome hoàn toàn rồi thử lại")]
    Locked(PathBuf),

    #[error("lỗi đọc cơ sở dữ liệu của Chrome: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("lỗi ghi vào kho của trình duyệt: {0}")]
    Store(#[from] StoreError),

    #[error("tệp JSON của Chrome không hợp lệ: {0}")]
    Json(#[from] serde_json::Error),

    #[error("tệp CSV không hợp lệ: {0}")]
    Csv(#[from] csv::Error),

    #[error("tệp CSV thiếu cột `{0}`")]
    MissingColumn(&'static str),

    #[error("tệp cookie không đúng định dạng JSON hoặc Netscape")]
    UnknownCookieFormat,

    #[error("tệp phiên làm việc của Chrome không đọc được: {0}")]
    Session(&'static str),
}

impl MigrateError {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
