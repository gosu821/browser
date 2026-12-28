use std::{
    fs, io,
    path::{Path, PathBuf},
};

use tempfile::TempDir;

use crate::{MigrateError, Result};

/// Lỗi Windows khi tệp đang bị tiến trình khác mở độc quyền.
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

/// Bản sao tạm của các tệp hồ sơ, tự xóa khi không còn dùng.
///
/// Đọc trực tiếp hồ sơ đang mở sẽ vướng khóa của SQLite, và mở nó ở chế độ ghi còn có thể
/// làm hỏng dữ liệu của Chrome.
pub struct Snapshot {
    source: PathBuf,
    directory: TempDir,
}

impl Snapshot {
    pub fn new(profile: &Path) -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("oxide-migrate-")
            .tempdir()
            .map_err(MigrateError::io(std::env::temp_dir()))?;
        Ok(Self {
            source: profile.to_owned(),
            directory,
        })
    }

    /// Chép một tệp ra thư mục tạm; `None` nếu hồ sơ không có tệp đó.
    pub fn file(&self, relative: &str) -> Result<Option<PathBuf>> {
        let source = self.source.join(relative);
        let target = self.directory.path().join(relative.replace('/', "_"));
        Ok(copy_if_exists(&source, &target)?.then_some(target))
    }

    /// Chép một cơ sở dữ liệu SQLite cùng nhật ký của nó, để không mất các giao dịch Chrome
    /// chưa kịp gộp vào tệp chính.
    pub fn database(&self, relative: &str) -> Result<Option<PathBuf>> {
        let Some(target) = self.file(relative)? else {
            return Ok(None);
        };
        for suffix in ["-wal", "-journal"] {
            let with_suffix = |path: &Path| {
                let mut name = path.as_os_str().to_owned();
                name.push(suffix);
                PathBuf::from(name)
            };
            copy_if_exists(
                &with_suffix(&self.source.join(relative)),
                &with_suffix(&target),
            )?;
        }
        Ok(Some(target))
    }
}

fn copy_if_exists(source: &Path, target: &Path) -> Result<bool> {
    match fs::copy(source, target) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error)
            if cfg!(windows)
                && matches!(
                    error.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                ) =>
        {
            Err(MigrateError::Locked(source.to_owned()))
        }
        Err(error) => Err(MigrateError::io(source)(error)),
    }
}
