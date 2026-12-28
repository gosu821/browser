use browser_store::{BookmarkId, DownloadId, Settings};
use chrome_migrator::Category;
use serde::Deserialize;

use crate::{InternalPage, TabId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Disposition {
    #[default]
    CurrentTab,
    ForegroundTab,
    BackgroundTab,
}

/// Mọi việc người dùng có thể yêu cầu, dù bằng phím tắt, menu hay giao diện.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    NewTab,
    NewIncognitoWindow,
    CloseTab {
        tab: Option<TabId>,
    },
    CloseOtherTabs {
        tab: TabId,
    },
    CloseTabsToRight {
        tab: TabId,
    },
    ReopenClosedTab,
    ActivateTab {
        tab: TabId,
    },
    ActivateNextTab,
    ActivatePreviousTab,
    ActivateTabAt {
        index: usize,
    },
    ActivateLastTab,
    MoveTab {
        tab: TabId,
        index: usize,
    },
    TogglePinned {
        tab: TabId,
    },
    DuplicateTab {
        tab: TabId,
    },
    SuspendTab {
        tab: TabId,
    },
    SuspendBackgroundTabs,
    CloseWindow,

    /// Nội dung người dùng gõ trong omnibox.
    Navigate {
        input: String,
    },
    OpenUrl {
        url: String,
        #[serde(default)]
        disposition: Disposition,
    },
    OpenPage {
        page: InternalPage,
    },
    GoBack,
    GoForward,
    Reload {
        #[serde(default)]
        tab: Option<TabId>,
        #[serde(default)]
        bypass_cache: bool,
    },
    Stop,
    FocusOmnibox,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    ToggleFullscreen,
    ToggleDevtools,
    Print,

    ToggleBookmark,
    ToggleBookmarksBar,
    AddBookmarkFolder {
        parent: BookmarkId,
        title: String,
    },
    UpdateBookmark {
        id: BookmarkId,
        title: String,
        url: Option<String>,
    },
    MoveBookmark {
        id: BookmarkId,
        parent: BookmarkId,
        index: usize,
    },
    RemoveBookmark {
        id: BookmarkId,
    },
    OpenBookmarkFolder {
        id: BookmarkId,
    },

    DeleteVisit {
        id: i64,
    },
    ClearHistory,

    PauseDownload {
        id: DownloadId,
    },
    ResumeDownload {
        id: DownloadId,
    },
    CancelDownload {
        id: DownloadId,
    },
    RemoveDownload {
        id: DownloadId,
    },
    OpenDownload {
        id: DownloadId,
    },
    RevealDownload {
        id: DownloadId,
    },

    SaveOfferedLogin,
    DismissOfferedLogin,
    NeverSaveOfferedLogin,
    FillLogin {
        id: i64,
    },
    RemoveLogin {
        id: i64,
    },
    FillAddress {
        guid: String,
    },
    RemoveAddress {
        guid: String,
    },
    ClearAutofill,

    SaveSettings {
        settings: Settings,
    },
    /// Bật/tắt chặn quảng cáo trên website của tab hiện tại.
    ToggleSiteAds,
    UpdateFilterLists,

    /// Tệp `.crx` mã hóa base64.
    InstallExtension {
        data: String,
    },
    SetExtensionEnabled {
        id: String,
        enabled: bool,
    },
    RemoveExtension {
        id: String,
    },

    /// Không có `profile` thì lấy hồ sơ dùng gần nhất; không có `categories` thì lấy tất cả.
    ImportFromChrome {
        #[serde(default)]
        profile: Option<String>,
        #[serde(default)]
        categories: Option<Vec<Category>>,
    },
    ImportPasswordsCsv {
        text: String,
    },
    ImportCookies {
        text: String,
    },
}
