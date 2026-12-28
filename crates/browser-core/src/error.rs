use std::{io, path::PathBuf};

use browser_engine::EngineError;
use browser_store::StoreError;
use chrome_migrator::MigrateError;
use extension_bridge::ExtensionError;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Migrate(#[from] MigrateError),
    #[error(transparent)]
    Extension(#[from] ExtensionError),
    #[error("không truy cập được {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("không tạo được luồng nền: {0}")]
    Runtime(io::Error),
    #[error("lỗi kết nối mạng: {0}")]
    Network(#[from] reqwest::Error),
    #[error("không xác định được thư mục dữ liệu của người dùng")]
    NoDataDirectory,
    #[error("hồ sơ này đang được một cửa sổ khác sử dụng")]
    ProfileInUse,
    #[error("không tìm thấy hồ sơ Chrome nào trên máy này")]
    NoChromeProfile,
    #[error("đang chuyển dữ liệu, hãy chờ xong rồi thử lại")]
    ImportRunning,
    #[error("tài khoản này thuộc về {0}, không phải trang đang mở")]
    WrongOrigin(String),
    #[error("tệp gửi lên không hợp lệ")]
    InvalidUpload,
    #[error("Hãy dùng cửa sổ thường để làm việc này")]
    IncognitoUnavailable,
}

impl CoreError {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
