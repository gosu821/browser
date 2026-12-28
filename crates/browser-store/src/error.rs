#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("lỗi cơ sở dữ liệu: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("cơ sở dữ liệu thuộc phiên bản mới hơn ({found}); bản này chỉ hiểu tới {supported}")]
    NewerSchema { found: i64, supported: i64 },

    #[error("dữ liệu JSON trong kho bị hỏng: {0}")]
    Json(#[from] serde_json::Error),

    #[error("không giải mã được dữ liệu bí mật: sai khóa hoặc dữ liệu bị sửa đổi")]
    Decrypt,

    #[error("không tạo được khóa mã hóa")]
    Encrypt,

    #[error("khóa chính trong kho khóa hệ thống có định dạng không hợp lệ")]
    InvalidKey,

    #[error("không truy cập được tệp khóa: {0}")]
    KeyFile(#[from] std::io::Error),

    #[error("không tìm thấy mục yêu cầu")]
    NotFound,

    #[error("không thể thực hiện với thư mục gốc của dấu trang")]
    RootFolder,

    #[error("không thể chuyển thư mục vào bên trong chính nó")]
    FolderCycle,
}
