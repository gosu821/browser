use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ExtensionError {
    #[error("không đọc được {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("manifest.json không hợp lệ: {0}")]
    Manifest(#[from] serde_json::Error),

    #[error("tệp .crx không hợp lệ: {0}")]
    InvalidCrx(&'static str),

    #[error("chữ ký của tệp .crx không khớp")]
    BadSignature,

    #[error("gói tiện ích bị hỏng: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("gói tiện ích quá lớn")]
    TooLarge,

    #[error("ID tiện ích không hợp lệ: {0}")]
    InvalidId(String),
}

impl ExtensionError {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
