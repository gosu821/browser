//! Tải một tệp bằng nhiều kết nối song song, có thể tạm dừng và tải tiếp.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use reqwest::{
    Client, Response, StatusCode,
    header::{
        ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE,
        CONTENT_TYPE, ETAG, HeaderMap, IF_RANGE, LAST_MODIFIED, RANGE,
    },
};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinSet, time};

use super::file_name::partial_path;

const MAX_CONNECTIONS: u64 = 6;
/// Đoạn nhỏ hơn mức này không đáng mở thêm kết nối.
const MIN_SEGMENT: u64 = 2 * 1024 * 1024;
const MAX_ATTEMPTS: u32 = 4;
const SAVE_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("máy chủ trả về lỗi {0}")]
    Status(StatusCode),
    /// Thường gặp khi tệp chỉ tải được bằng biểu mẫu POST: tải lại bằng GET ra trang web.
    #[error("máy chủ trả về một trang web thay vì tệp")]
    NotAFile,
    #[error("tệp trên máy chủ đã thay đổi, hãy tải lại từ đầu")]
    Changed,
    #[error("kết nối bị ngắt giữa chừng")]
    Truncated,
    #[error("lỗi mạng: {0}")]
    Network(#[from] reqwest::Error),
    #[error("không ghi được tệp: {0}")]
    Disk(#[from] io::Error),
}

impl TransferError {
    /// Nhân hiển thị có thể tải được tệp mà trình tải riêng không tải được.
    pub fn suggests_native_retry(&self) -> bool {
        matches!(self, Self::Status(_) | Self::NotAFile)
    }

    fn is_transient(&self) -> bool {
        match self {
            Self::Network(_) | Self::Truncated => true,
            Self::Status(status) => {
                status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS
            }
            _ => false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    /// Người dùng tạm dừng; tiến độ đã được lưu cạnh tệp.
    Stopped,
}

#[derive(Debug, Clone)]
pub struct TransferRequest {
    pub url: String,
    pub headers: HeaderMap,
    pub target: PathBuf,
}

/// Tiến độ, đọc được từ luồng giao diện trong khi đang tải.
#[derive(Debug, Default)]
pub struct Progress {
    received: AtomicU64,
    /// 0 nghĩa là máy chủ không cho biết.
    total: AtomicU64,
}

impl Progress {
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> Option<u64> {
        Some(self.total.load(Ordering::Relaxed)).filter(|total| *total > 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Segment {
    start: u64,
    /// Không gồm byte này; `None` khi không biết kích thước tệp.
    end: Option<u64>,
    written: u64,
}

impl Segment {
    fn is_done(&self) -> bool {
        self.end.is_some_and(|end| self.start + self.written >= end)
    }
}

/// Kế hoạch tải, lưu cạnh tệp `.part` để tải tiếp được cả sau khi khởi động lại.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Plan {
    /// `ETag` hoặc `Last-Modified`: chứng minh các đoạn thuộc cùng một phiên bản tệp.
    validator: Option<String>,
    total: Option<u64>,
    segments: Vec<Segment>,
}

fn plan_path(partial: &Path) -> PathBuf {
    partial.with_added_extension("json")
}

/// Xóa phần đang tải dở của một tệp.
pub fn discard_partial(target: &Path) {
    let partial = partial_path(target);
    for path in [plan_path(&partial), partial] {
        if let Err(error) = fs::remove_file(&path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %path.display(), "không xóa được tệp tải dở");
        }
    }
}

pub async fn run(
    client: &Client,
    request: &TransferRequest,
    progress: &Arc<Progress>,
    stop: watch::Receiver<bool>,
) -> Result<Outcome, TransferError> {
    let partial = partial_path(&request.target);
    let (plan, first) = match resume_plan(&partial) {
        Some(plan) => (plan, None),
        None => {
            let (plan, response) = probe(client, request).await?;
            create_partial(&partial, plan.total)?;
            (plan, Some(response))
        }
    };
    progress
        .total
        .store(plan.total.unwrap_or_default(), Ordering::Relaxed);
    progress.received.store(
        plan.segments.iter().map(|s| s.written).sum(),
        Ordering::Relaxed,
    );

    match transfer(client, request, &partial, plan, first, progress, stop).await {
        Ok(Outcome::Completed) => {
            fs::rename(&partial, &request.target)?;
            // Tệp đã tải xong; kế hoạch còn sót lại không ảnh hưởng gì.
            let _ = fs::remove_file(plan_path(&partial));
            mark_as_downloaded(&request.target);
            Ok(Outcome::Completed)
        }
        Err(TransferError::Changed) => {
            discard_partial(&request.target);
            Err(TransferError::Changed)
        }
        other => other,
    }
}

fn resume_plan(partial: &Path) -> Option<Plan> {
    if !partial.is_file() {
        return None;
    }
    let plan: Plan = serde_json::from_slice(&fs::read(plan_path(partial)).ok()?).ok()?;
    plan.validator.is_some().then_some(plan)
}

/// Mở kết nối đầu tiên và tìm hiểu xem máy chủ có cho tải từng đoạn không.
async fn probe(
    client: &Client,
    request: &TransferRequest,
) -> Result<(Plan, Response), TransferError> {
    let response = get(client, request)
        .header(RANGE, "bytes=0-")
        .send()
        .await?;
    let headers = response.headers();
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    // Máy chủ từ chối `bytes=0-` với tệp rỗng.
    let is_empty = response.status() == StatusCode::RANGE_NOT_SATISFIABLE
        && text(CONTENT_RANGE).is_some_and(|range| range.ends_with("/0"));
    if !response.status().is_success() && !is_empty {
        return Err(TransferError::Status(response.status()));
    }
    let is_html = text(CONTENT_TYPE).is_some_and(|kind| kind.starts_with("text/html"));
    let wants_html = request
        .target
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("html") || extension == "htm");
    if is_html && !wants_html && text(CONTENT_DISPOSITION).is_none() {
        return Err(TransferError::NotAFile);
    }

    let is_partial = response.status() == StatusCode::PARTIAL_CONTENT;
    let total = if is_empty {
        Some(0)
    } else if is_partial {
        text(CONTENT_RANGE).and_then(|range| range.rsplit('/').next()?.parse().ok())
    } else {
        text(CONTENT_LENGTH).and_then(|length| length.parse().ok())
    };
    // ETag yếu (`W/`) không đảm bảo từng byte giống nhau.
    let validator = text(ETAG)
        .filter(|etag| !etag.starts_with("W/"))
        .or_else(|| text(LAST_MODIFIED))
        .filter(|_| is_partial || text(ACCEPT_RANGES) == Some("bytes"))
        .map(str::to_owned);
    let connections = match total {
        Some(total) if is_partial && validator.is_some() => {
            (total / MIN_SEGMENT).clamp(1, MAX_CONNECTIONS)
        }
        _ => 1,
    };
    let segments = split(total, connections);
    Ok((
        Plan {
            validator,
            total,
            segments,
        },
        response,
    ))
}

fn split(total: Option<u64>, connections: u64) -> Vec<Segment> {
    let Some(total) = total else {
        return vec![Segment {
            start: 0,
            end: None,
            written: 0,
        }];
    };
    let size = total.div_ceil(connections).max(1);
    (0..connections)
        .map(|index| Segment {
            start: (index * size).min(total),
            end: Some(((index + 1) * size).min(total)),
            written: 0,
        })
        .collect()
}

fn get(client: &Client, request: &TransferRequest) -> reqwest::RequestBuilder {
    client
        .get(&request.url)
        .headers(request.headers.clone())
        .header(ACCEPT_ENCODING, "identity")
}

fn create_partial(partial: &Path, total: Option<u64>) -> io::Result<()> {
    if let Some(directory) = partial.parent() {
        fs::create_dir_all(directory)?;
    }
    let file = File::create(partial)?;
    if let Some(total) = total {
        // Báo hết dung lượng đĩa ngay từ đầu thay vì sau hàng GB.
        file.set_len(total)?;
    }
    Ok(())
}

async fn transfer(
    client: &Client,
    request: &TransferRequest,
    partial: &Path,
    plan: Plan,
    first: Option<Response>,
    progress: &Arc<Progress>,
    mut stop: watch::Receiver<bool>,
) -> Result<Outcome, TransferError> {
    let written: Arc<Vec<AtomicU64>> = Arc::new(
        plan.segments
            .iter()
            .map(|segment| AtomicU64::new(segment.written))
            .collect(),
    );
    let save = || -> io::Result<()> {
        if plan.validator.is_none() {
            return Ok(());
        }
        let segments = plan
            .segments
            .iter()
            .zip(written.iter())
            .map(|(segment, written)| Segment {
                written: written.load(Ordering::Relaxed),
                ..*segment
            })
            .collect();
        let plan = Plan {
            segments,
            ..plan.clone()
        };
        fs::write(plan_path(partial), serde_json::to_vec(&plan)?)
    };

    let mut workers = JoinSet::new();
    let mut first = first;
    for (index, segment) in plan.segments.iter().enumerate() {
        // Kết nối dò đường bắt đầu từ byte 0, chính là đoạn đầu tiên.
        let response = if index == 0 { first.take() } else { None };
        if segment.is_done() {
            continue;
        }
        let worker = Worker {
            client: client.clone(),
            request: request.clone(),
            validator: plan.validator.clone(),
            segment: *segment,
            partial: partial.to_owned(),
            written: written.clone(),
            index,
            progress: progress.clone(),
        };
        workers.spawn(worker.run(response));
    }

    let mut save_timer = time::interval(SAVE_INTERVAL);
    loop {
        tokio::select! {
            finished = workers.join_next() => match finished {
                Some(Ok(Ok(()))) => {}
                Some(Ok(Err(error))) => {
                    save()?;
                    return Err(error);
                }
                // Luồng bị hủy hoặc panic: coi như mất kết nối, có thể tải tiếp.
                Some(Err(_)) => {
                    save()?;
                    return Err(TransferError::Truncated);
                }
                None => return Ok(Outcome::Completed),
            },
            _ = save_timer.tick() => save()?,
            () = stopped(&mut stop) => {
                workers.shutdown().await;
                save()?;
                return Ok(Outcome::Stopped);
            }
        }
    }
}

/// Chờ tới khi có yêu cầu dừng, hoặc khi trình duyệt đang thoát.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

struct Worker {
    client: Client,
    request: TransferRequest,
    validator: Option<String>,
    segment: Segment,
    partial: PathBuf,
    written: Arc<Vec<AtomicU64>>,
    index: usize,
    progress: Arc<Progress>,
}

impl Worker {
    async fn run(self, mut response: Option<Response>) -> Result<(), TransferError> {
        let mut attempt = 1;
        loop {
            let before = self.position();
            let error = match self.download(response.take()).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if self.position() > before {
                attempt = 1;
            }
            // Không có validator thì không chứng minh được phần còn lại khớp phần đã tải.
            if !error.is_transient() || self.validator.is_none() || attempt >= MAX_ATTEMPTS {
                return Err(error);
            }
            tracing::debug!(%error, attempt, "thử tải lại một đoạn");
            time::sleep(Duration::from_millis(500 * 2u64.pow(attempt))).await;
            attempt += 1;
        }
    }

    fn position(&self) -> u64 {
        self.segment.start + self.written[self.index].load(Ordering::Relaxed)
    }

    async fn download(&self, response: Option<Response>) -> Result<(), TransferError> {
        let mut response = match response {
            Some(response) => response,
            None => self.connect().await?,
        };
        let mut file = OpenOptions::new().write(true).open(&self.partial)?;
        let mut position = self.position();
        file.seek(SeekFrom::Start(position))?;
        while self.segment.end.is_none_or(|end| position < end) {
            let Some(chunk) = response.chunk().await? else {
                return match self.segment.end {
                    Some(_) => Err(TransferError::Truncated),
                    None => Ok(()),
                };
            };
            // Kết nối dò đường trả về cả tệp, nên cắt ở cuối đoạn.
            let remaining = self.segment.end.map_or(u64::MAX, |end| end - position);
            let length = usize::try_from(remaining).map_or(chunk.len(), |max| max.min(chunk.len()));
            // Ghi vào bộ đệm trang của hệ điều hành, nhanh hơn việc chuyển sang luồng khác.
            file.write_all(&chunk[..length])?;
            position += length as u64;
            self.written[self.index].fetch_add(length as u64, Ordering::Relaxed);
            self.progress
                .received
                .fetch_add(length as u64, Ordering::Relaxed);
        }
        Ok(())
    }

    async fn connect(&self) -> Result<Response, TransferError> {
        let position = self.position();
        let range = match self.segment.end {
            Some(end) => format!("bytes={position}-{}", end - 1),
            None => format!("bytes={position}-"),
        };
        let mut request = get(&self.client, &self.request).header(RANGE, range);
        if let Some(validator) = &self.validator {
            request = request.header(IF_RANGE, validator);
        }
        let response = request.send().await?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT => Ok(response),
            // `If-Range` không khớp: máy chủ gửi lại toàn bộ phiên bản mới.
            StatusCode::OK if position > 0 => Err(TransferError::Changed),
            StatusCode::OK => Ok(response),
            status => Err(TransferError::Status(status)),
        }
    }
}

/// Windows cảnh báo khi mở tệp thực thi tải từ Internet dựa vào dấu này.
#[cfg(windows)]
fn mark_as_downloaded(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    // Ổ đĩa FAT không hỗ trợ; khi đó không có gì để làm thêm.
    let _ = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(not(windows))]
fn mark_as_downloaded(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_cover_the_file_exactly() {
        for (total, connections) in [(0, 1), (1, 1), (10, 3), (12_345_678, 6)] {
            let segments = split(Some(total), connections);
            assert_eq!(segments[0].start, 0);
            assert_eq!(segments.last().unwrap().end, Some(total));
            assert!(
                segments
                    .windows(2)
                    .all(|pair| pair[0].end == Some(pair[1].start))
            );
        }
        assert_eq!(split(None, 1)[0].end, None);
    }
}
