use std::{path::PathBuf, sync::Arc};

use browser_engine::{DownloadRequest, EngineCookie, EngineEvent, ViewId};
use browser_store::DownloadId;
use chrome_migrator::{Category, ImportReport, MigrateError};
use memory_guard::{BlockRules, MemorySample};

use crate::downloads::{Outcome, TransferError};

/// Mọi thứ xảy ra ngoài luồng giao diện, hoặc trong callback native. Tất cả được xếp hàng
/// vào event loop rồi xử lý tuần tự bởi [`Browser::handle`](crate::Browser::handle).
pub enum CoreEvent {
    Engine(EngineEvent),
    Tick,
    MemorySampled(MemorySample),
    BlockRulesReady(Box<BlockRules>),
    /// Hết thời gian chờ bộ chặn quảng cáo lúc khởi động: cứ tải trang.
    BlockerTimedOut,
    FilterListsUpdated {
        failed: usize,
    },
    FaviconFetched {
        view: ViewId,
        icon_url: String,
        page_url: String,
        icon: Arc<str>,
    },
    DownloadRequested(DownloadRequest),
    NativeDownloadStarted {
        url: String,
        path: PathBuf,
    },
    DownloadProgress(DownloadId),
    DownloadEnded {
        id: DownloadId,
        result: Result<Outcome, TransferError>,
    },
    /// Tiện ích đã ghi dữ liệu và đã lặng đi một lúc.
    ExtensionsSettled,
    ImportProgress(Category),
    ImportFinished(Result<Box<ImportReport>, MigrateError>),
    /// Một tiến trình khác được mở với các URL này và nhường lại cho cửa sổ đang chạy.
    OpenRequested(Vec<String>),
}

pub type CoreSink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Việc lõi nhờ lớp giao diện làm vì cần tới cửa sổ hoặc hệ điều hành.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    FocusOmnibox,
    FocusWindow,
    SetFullscreen(bool),
    OpenIncognitoWindow,
    OpenPath(PathBuf),
    /// Nạp vào kho cookie của nhân hiển thị; phải làm trên luồng giao diện.
    ImportCookies(Vec<EngineCookie>),
    Toast(String),
    Quit,
}
