use std::time::{SystemTime, UNIX_EPOCH};

/// Thời điểm hiện tại, mili giây kể từ Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}
