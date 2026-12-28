mod file_name;
mod transfer;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use browser_engine::{DownloadDecision, DownloadPolicy, DownloadRequest};
use browser_store::DownloadId;
use tokio::{runtime::Handle, sync::watch, time};

pub use file_name::unique_path;
pub use transfer::{Outcome, TransferError, TransferRequest, discard_partial};

use crate::{CoreEvent, CoreSink, Http};

const REPORT_INTERVAL: Duration = Duration::from_millis(500);

/// Quyết định ai tải tệp: trình tải đa luồng hay nhân hiển thị.
///
/// Được hỏi đồng bộ trong callback native, nên chỉ đọc trạng thái của chính nó và báo phần
/// còn lại qua [`CoreSink`].
#[derive(Clone)]
pub struct DownloadRouter {
    state: Rc<RouterState>,
}

struct RouterState {
    directory: RefCell<PathBuf>,
    /// URL mà trình tải đa luồng đã thử và không tải được.
    native_only: RefCell<HashSet<String>>,
    sink: CoreSink,
}

impl DownloadRouter {
    pub fn new(sink: CoreSink) -> Self {
        let state = RouterState {
            directory: RefCell::new(crate::Profile::default_download_directory()),
            native_only: RefCell::default(),
            sink,
        };
        Self {
            state: Rc::new(state),
        }
    }

    pub fn set_directory(&self, directory: PathBuf) {
        *self.state.directory.borrow_mut() = directory;
    }

    pub fn directory(&self) -> PathBuf {
        self.state.directory.borrow().clone()
    }

    pub fn use_native_once(&self, url: &str) {
        self.state.native_only.borrow_mut().insert(url.to_owned());
    }

    pub fn policy(&self) -> DownloadPolicy {
        let state = self.state.clone();
        Rc::new(move |request: &DownloadRequest| {
            let is_http = request.url.starts_with("http://") || request.url.starts_with("https://");
            let must_be_native = state.native_only.borrow_mut().remove(&request.url);
            if is_http && !must_be_native {
                (state.sink)(CoreEvent::DownloadRequested(request.clone()));
                return DownloadDecision::TakeOver;
            }
            let directory = state.directory.borrow();
            if let Err(error) = std::fs::create_dir_all(&*directory) {
                tracing::error!(%error, "không tạo được thư mục tải xuống");
            }
            let path = unique_path(&directory, &request.suggested_name);
            (state.sink)(CoreEvent::NativeDownloadStarted {
                url: request.url.clone(),
                path: path.clone(),
            });
            DownloadDecision::Native(path)
        })
    }
}

struct Active {
    progress: Arc<transfer::Progress>,
    stop: watch::Sender<bool>,
    measured: (Instant, u64),
    speed: u64,
}

/// Các bản tải đang chạy.
pub struct Transfers {
    http: Http,
    runtime: Handle,
    sink: CoreSink,
    active: HashMap<DownloadId, Active>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgressReport {
    pub received: u64,
    pub total: Option<u64>,
    pub bytes_per_second: u64,
}

impl Transfers {
    pub fn new(http: Http, runtime: Handle, sink: CoreSink) -> Self {
        Self {
            http,
            runtime,
            sink,
            active: HashMap::new(),
        }
    }

    /// Bắt đầu tải, hoặc tải tiếp nếu cạnh tệp đích còn phần tải dở hợp lệ.
    pub fn start(&mut self, id: DownloadId, request: TransferRequest) {
        let progress = Arc::new(transfer::Progress::default());
        let (stop, stopped) = watch::channel(false);
        let sink = self.sink.clone();
        let client = self.http.client.clone();
        let shared = progress.clone();
        self.runtime.spawn(async move {
            let transfer = transfer::run(&client, &request, &shared, stopped);
            tokio::pin!(transfer);
            let mut report = time::interval(REPORT_INTERVAL);
            loop {
                tokio::select! {
                    result = &mut transfer => {
                        sink(CoreEvent::DownloadEnded { id, result });
                        return;
                    }
                    _ = report.tick() => sink(CoreEvent::DownloadProgress(id)),
                }
            }
        });
        self.active.insert(
            id,
            Active {
                progress,
                stop,
                measured: (Instant::now(), 0),
                speed: 0,
            },
        );
    }

    /// Yêu cầu dừng; kết quả tới qua [`CoreEvent::DownloadEnded`].
    pub fn stop(&self, id: DownloadId) {
        if let Some(active) = self.active.get(&id) {
            active.stop.send_replace(true);
        }
    }

    pub fn is_active(&self, id: DownloadId) -> bool {
        self.active.contains_key(&id)
    }

    pub fn finish(&mut self, id: DownloadId) -> Option<ProgressReport> {
        let active = self.active.remove(&id)?;
        Some(ProgressReport {
            received: active.progress.received(),
            total: active.progress.total(),
            bytes_per_second: 0,
        })
    }

    pub fn measure(&mut self, id: DownloadId) -> Option<ProgressReport> {
        let active = self.active.get_mut(&id)?;
        let received = active.progress.received();
        let (since, before) = active.measured;
        let elapsed = since.elapsed();
        if elapsed >= REPORT_INTERVAL / 2 {
            // Lần đo đầu của bản tải tiếp gồm cả phần cũ, không phải tốc độ thật.
            let is_first = before == 0;
            active.speed = if is_first {
                0
            } else {
                (received.saturating_sub(before) as f64 / elapsed.as_secs_f64()) as u64
            };
            active.measured = (Instant::now(), received);
        }
        Some(ProgressReport {
            received,
            total: active.progress.total(),
            bytes_per_second: active.speed,
        })
    }
}

/// Đường dẫn tới thư mục chứa một tệp đã tải.
pub fn containing_directory(path: &Path) -> PathBuf {
    path.parent().unwrap_or(path).to_owned()
}
