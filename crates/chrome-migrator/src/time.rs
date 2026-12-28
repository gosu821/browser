/// Số mili giây giữa 1601-01-01 (gốc thời gian của WebKit/Chrome) và 1970-01-01.
const WEBKIT_TO_UNIX_MS: i64 = 11_644_473_600_000;

/// Đổi micro giây kể từ 1601 sang mili giây Unix. Giá trị 0 nghĩa là "không có".
pub fn webkit_to_unix_ms(webkit_us: i64) -> Option<i64> {
    (webkit_us > 0).then(|| webkit_us / 1000 - WEBKIT_TO_UNIX_MS)
}

#[cfg(test)]
mod tests {
    use super::webkit_to_unix_ms;

    #[test]
    fn converts_known_timestamps() {
        // 2024-01-01T00:00:00Z
        assert_eq!(
            webkit_to_unix_ms(13_348_540_800_000_000),
            Some(1_704_067_200_000)
        );
        assert_eq!(webkit_to_unix_ms(11_644_473_600_000_000), Some(0));
        assert_eq!(webkit_to_unix_ms(0), None);
    }
}
