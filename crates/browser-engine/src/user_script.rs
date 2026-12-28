/// Thời điểm chạy script so với quá trình tải trang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAt {
    DocumentStart,
    DocumentEnd,
}

/// Một content script của tiện ích, chạy trong JavaScript world tách biệt với trang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserScript {
    /// Tên world; các script cùng tiện ích dùng chung một world.
    pub world: String,
    pub source: String,
    pub run_at: RunAt,
    pub all_frames: bool,
}
