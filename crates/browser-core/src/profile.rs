use std::{
    env,
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
};

use browser_store::{BookmarkNode, RootFolder, Store, Vault};
use directories::ProjectDirs;
use tempfile::TempDir;

use crate::CoreError;

/// Ghi đè thư mục dữ liệu mặc định; hữu ích để chạy nhiều hồ sơ tách biệt.
pub const DATA_DIR_VARIABLE: &str = "OXIDE_DATA_DIR";

/// Dữ liệu của một cửa sổ trình duyệt.
pub struct Profile {
    pub store: Store,
    pub vault: Vault,
    pub paths: ProfilePaths,
    pub incognito: bool,
    /// Giữ khóa để hai tiến trình không cùng ghi một hồ sơ.
    _lock: Option<File>,
    /// Tự xóa khi thoát.
    _temporary: Option<TempDir>,
}

#[derive(Debug, Clone)]
pub struct ProfilePaths {
    root: PathBuf,
    /// Cookie, bộ nhớ đệm, localStorage... của nhân hiển thị.
    pub web_data: PathBuf,
}

impl ProfilePaths {
    pub fn default_root() -> Result<PathBuf, CoreError> {
        if let Some(path) = env::var_os(DATA_DIR_VARIABLE) {
            return Ok(path.into());
        }
        let directories =
            ProjectDirs::from("", "", crate::PRODUCT_NAME).ok_or(CoreError::NoDataDirectory)?;
        Ok(directories.data_local_dir().to_owned())
    }

    fn new(root: PathBuf) -> Self {
        Self {
            web_data: root.join("web"),
            root,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("profile.db")
    }

    pub fn vault_key(&self) -> PathBuf {
        self.root.join("vault.key")
    }

    pub fn session(&self) -> PathBuf {
        self.root.join("session.json")
    }

    pub fn filter_lists(&self) -> PathBuf {
        self.root.join("filters")
    }

    pub fn filter_cache(&self) -> PathBuf {
        self.root.join("filters").join("compiled")
    }

    pub fn extensions(&self) -> PathBuf {
        self.root.join("extensions")
    }

    /// WebView2 nạp mọi thư mục trong `extensions`, nên tiện ích bị tắt phải nằm chỗ khác.
    pub fn disabled_extensions(&self) -> PathBuf {
        self.root.join("extensions-disabled")
    }
}

impl Profile {
    pub fn open(root: PathBuf) -> Result<Self, CoreError> {
        create_private_dir(&root)?;
        let paths = ProfilePaths::new(root);
        let lock = File::create(paths.root.join("lock")).map_err(CoreError::io(&paths.root))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(CoreError::ProfileInUse),
            Err(TryLockError::Error(error)) => return Err(CoreError::io(&paths.root)(error)),
        }
        let store = Store::open(&paths.database())?;
        store.pause_interrupted_downloads()?;
        let vault = Vault::open(&paths.root.to_string_lossy(), &paths.vault_key())?;
        Ok(Self {
            store,
            vault,
            paths,
            incognito: false,
            _lock: Some(lock),
            _temporary: None,
        })
    }

    /// Hồ sơ chỉ sống trong RAM. Cài đặt, dấu trang và công cụ tìm kiếm được chép từ hồ sơ
    /// chính; không gì được ghi ngược lại.
    pub fn open_incognito(root: PathBuf) -> Result<Self, CoreError> {
        let mut paths = ProfilePaths::new(root);
        let store = Store::open_in_memory()?;
        if paths.database().exists() {
            copy_preferences(&Store::open(&paths.database())?, &store)?;
        }
        let parent = volatile_dir();
        let temporary = tempfile::Builder::new()
            .prefix("oxide-incognito-")
            .tempdir_in(&parent)
            .map_err(CoreError::io(&parent))?;
        paths.web_data = temporary.path().to_owned();
        Ok(Self {
            store,
            vault: Vault::ephemeral(),
            paths,
            incognito: true,
            _lock: None,
            _temporary: Some(temporary),
        })
    }

    pub fn default_download_directory() -> PathBuf {
        directories::UserDirs::new()
            .and_then(|dirs| {
                dirs.download_dir()
                    .map(Path::to_owned)
                    .or_else(|| Some(dirs.home_dir().join("Downloads")))
            })
            .unwrap_or_else(env::temp_dir)
    }
}

/// Ưu tiên tmpfs để dữ liệu ẩn danh không bao giờ chạm tới đĩa.
fn volatile_dir() -> PathBuf {
    let candidates = [
        env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        Some("/dev/shm".into()),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|path| cfg!(target_os = "linux") && path.is_dir())
        .unwrap_or_else(env::temp_dir)
}

fn create_private_dir(path: &Path) -> Result<(), CoreError> {
    fs::create_dir_all(path).map_err(CoreError::io(path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(CoreError::io(path))?;
    }
    Ok(())
}

fn copy_preferences(from: &Store, to: &Store) -> Result<(), CoreError> {
    to.transaction(|to| {
        to.save_settings(&from.settings()?)?;
        for engine in from.search_engines()? {
            to.import_search_engine(&engine)?;
        }
        for (root, node) in RootFolder::ALL.iter().zip(from.bookmark_tree()?) {
            copy_bookmarks(&node.children, root.id(), to)?;
        }
        Ok(())
    })
}

fn copy_bookmarks(
    nodes: &[BookmarkNode],
    parent: browser_store::BookmarkId,
    to: &Store,
) -> Result<(), CoreError> {
    for BookmarkNode { bookmark, children } in nodes {
        let id = to.add_bookmark(
            parent,
            &bookmark.title,
            bookmark.url.as_deref(),
            bookmark.added_ms,
        )?;
        if let (Some(url), Some(favicon)) = (&bookmark.url, &bookmark.favicon) {
            to.save_favicon(url, favicon)?;
        }
        copy_bookmarks(children, id, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_can_only_be_opened_once() {
        let root = tempfile::tempdir().unwrap();
        let _first = Profile::open(root.path().join("p")).unwrap();
        assert!(matches!(
            Profile::open(root.path().join("p")),
            Err(CoreError::ProfileInUse)
        ));
    }

    #[test]
    fn incognito_sees_bookmarks_but_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let main = Profile::open(root.path().into()).unwrap();
        let folder = main
            .store
            .add_bookmark(RootFolder::Bar.id(), "Thư mục", None, 1)
            .unwrap();
        main.store
            .add_bookmark(folder, "A", Some("https://a.vn/"), 1)
            .unwrap();
        main.store
            .record_visit("https://bi-mat.vn/", "", 1, false)
            .unwrap();

        let incognito = Profile::open_incognito(root.path().into()).unwrap();
        let folder = incognito
            .store
            .bookmarks_in(RootFolder::Bar.id())
            .unwrap()
            .remove(0)
            .id;
        assert_eq!(incognito.store.bookmarks_in(folder).unwrap()[0].title, "A");
        assert!(
            incognito
                .store
                .history("", i64::MAX, 10)
                .unwrap()
                .is_empty()
        );

        incognito
            .store
            .record_visit("https://rieng-tu.vn/", "", 1, false)
            .unwrap();
        let web_data = incognito.paths.web_data.clone();
        assert!(web_data.is_dir() && !web_data.starts_with(root.path()));
        drop(incognito);
        assert!(!web_data.exists());
        assert_eq!(main.store.history("", i64::MAX, 10).unwrap().len(), 1);
    }
}
