use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Danh sách nhỏ đi kèm chương trình, để chặn được ngay từ lần chạy đầu tiên.
const BUILTIN: &str = include_str!("builtin.txt");

/// Danh sách thật nặng vài MB; tệp ngắn hơn nhiều là trang lỗi hoặc bản tải dở.
const MIN_LIST_BYTES: usize = 100 * 1024;
const REFRESH_AFTER: Duration = Duration::from_secs(4 * 24 * 60 * 60);

pub struct FilterList {
    pub name: &'static str,
    file: &'static str,
    /// Nguồn chính rồi tới nguồn dự phòng.
    pub urls: [&'static str; 2],
}

pub const FILTER_LISTS: [FilterList; 2] = [
    FilterList {
        name: "EasyList",
        file: "easylist.txt",
        urls: [
            "https://easylist.to/easylist/easylist.txt",
            "https://raw.githubusercontent.com/uBlockOrigin/uAssetsCDN/main/thirdparties/easylist.txt",
        ],
    },
    FilterList {
        name: "EasyPrivacy",
        file: "easyprivacy.txt",
        urls: [
            "https://easylist.to/easylist/easyprivacy.txt",
            "https://raw.githubusercontent.com/uBlockOrigin/uAssetsCDN/main/thirdparties/easyprivacy.txt",
        ],
    },
];

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("nội dung tải về không phải danh sách bộ lọc")]
    NotAFilterList,
    #[error("không lưu được danh sách bộ lọc: {0}")]
    Io(#[from] io::Error),
}

/// Bản sao trên đĩa của các danh sách bộ lọc.
#[derive(Debug, Clone)]
pub struct FilterLists {
    directory: PathBuf,
}

impl FilterLists {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
        }
    }

    pub fn is_stale(&self, list: &FilterList) -> bool {
        fs::metadata(self.directory.join(list.file))
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_none_or(|age| age > REFRESH_AFTER)
    }

    pub fn save(&self, list: &FilterList, text: &str) -> Result<(), ListError> {
        if text.len() < MIN_LIST_BYTES || !text.starts_with("[Adblock") {
            return Err(ListError::NotAFilterList);
        }
        fs::create_dir_all(&self.directory)?;
        // Đổi tên là thao tác nguyên tử nên không bao giờ đọc phải tệp ghi dở.
        let staging = self.directory.join(format!("{}.new", list.file));
        fs::write(&staging, text)?;
        fs::rename(&staging, self.directory.join(list.file))?;
        Ok(())
    }

    /// Nội dung các danh sách đang có, luôn gồm danh sách đi kèm.
    pub fn load(&self) -> Vec<String> {
        let downloaded = FILTER_LISTS
            .iter()
            .filter_map(|list| fs::read_to_string(self.directory.join(list.file)).ok());
        std::iter::once(BUILTIN.to_owned())
            .chain(downloaded)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_validated_and_become_fresh() {
        let directory = tempfile::tempdir().unwrap();
        let lists = FilterLists::new(directory.path());
        let list = &FILTER_LISTS[0];
        assert!(lists.is_stale(list));
        assert_eq!(lists.load().len(), 1);
        assert!(matches!(
            lists.save(list, "<html>"),
            Err(ListError::NotAFilterList)
        ));

        let text = format!("[Adblock Plus 2.0]\n{}", "||ads.example^\n".repeat(10_000));
        lists.save(list, &text).unwrap();
        assert!(!lists.is_stale(list));
        assert_eq!(lists.load().len(), 2);
    }
}
