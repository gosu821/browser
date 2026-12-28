use std::time::Duration;

use browser_engine::PageState;

/// Khi nào một tab nền được ngủ đông: WebView của nó bị hủy hẳn, chỉ còn URL, tiêu đề và vị
/// trí cuộn nằm trong RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspensionPolicy {
    pub enabled: bool,
    pub idle_limit: Duration,
}

/// Những gì trình duyệt tự biết về một tab mà không cần hỏi trang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabActivity {
    /// Thời gian từ lần cuối tab được hiển thị.
    pub idle: Duration,
    pub is_active: bool,
    pub is_pinned: bool,
    pub is_loading: bool,
}

impl SuspensionPolicy {
    /// Lọc nhanh trước khi hỏi trang. Tab ghim thường là thư hoặc chat cần nhận thông báo.
    pub fn is_candidate(&self, tab: &TabActivity) -> bool {
        self.enabled
            && !tab.is_active
            && !tab.is_pinned
            && !tab.is_loading
            && tab.idle >= self.idle_limit
    }

    /// Ngủ đông bây giờ có làm người dùng mất gì không?
    pub fn is_safe(page: &PageState) -> bool {
        !page.has_unsaved_input && !page.is_playing_media
    }
}

/// Script đưa trang về vị trí cuộn cũ sau khi thức dậy.
///
/// Trang tải dần nên có thể chưa đủ cao ngay lúc tải xong; script thử lại trong vài giây và
/// dừng ngay khi người dùng tự cuộn.
pub fn restore_scroll_script(page: &PageState) -> Option<String> {
    let (x, y) = (page.scroll_x, page.scroll_y);
    if !(x.is_finite() && y.is_finite()) || (x <= 0.0 && y <= 0.0) {
        return None;
    }
    Some(format!(
        "(() => {{
  let tries = 25;
  const stop = () => {{ tries = 0; }};
  for (const type of ['wheel', 'touchstart', 'keydown', 'mousedown']) addEventListener(type, stop, {{ once: true, passive: true }});
  const step = () => {{
    if (tries-- <= 0) return;
    scrollTo({{ left: {x}, top: {y}, behavior: 'instant' }});
    if (Math.abs(scrollY - {y}) > 2 || Math.abs(scrollX - {x}) > 2) setTimeout(step, 200);
  }};
  step();
}})();"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: SuspensionPolicy = SuspensionPolicy {
        enabled: true,
        idle_limit: Duration::from_secs(300),
    };
    const IDLE: TabActivity = TabActivity {
        idle: Duration::from_secs(301),
        is_active: false,
        is_pinned: false,
        is_loading: false,
    };

    #[test]
    fn only_idle_background_tabs_are_candidates() {
        assert!(POLICY.is_candidate(&IDLE));
        assert!(!POLICY.is_candidate(&TabActivity {
            idle: Duration::from_secs(299),
            ..IDLE
        }));
        assert!(!POLICY.is_candidate(&TabActivity {
            is_active: true,
            ..IDLE
        }));
        assert!(!POLICY.is_candidate(&TabActivity {
            is_pinned: true,
            ..IDLE
        }));
        assert!(!POLICY.is_candidate(&TabActivity {
            is_loading: true,
            ..IDLE
        }));
        assert!(
            !SuspensionPolicy {
                enabled: false,
                ..POLICY
            }
            .is_candidate(&IDLE)
        );
    }

    #[test]
    fn pages_with_something_to_lose_stay_awake() {
        assert!(SuspensionPolicy::is_safe(&PageState {
            scroll_y: 9.0,
            ..PageState::default()
        }));
        let typing = PageState {
            has_unsaved_input: true,
            ..PageState::default()
        };
        let playing = PageState {
            is_playing_media: true,
            ..PageState::default()
        };
        assert!(!SuspensionPolicy::is_safe(&typing) && !SuspensionPolicy::is_safe(&playing));
    }

    #[test]
    fn scroll_is_restored_only_when_it_moved() {
        assert!(restore_scroll_script(&PageState::default()).is_none());
        let broken = PageState {
            scroll_y: f64::NAN,
            ..PageState::default()
        };
        assert!(restore_scroll_script(&broken).is_none());
        let scrolled = PageState {
            scroll_y: 1200.5,
            ..PageState::default()
        };
        assert!(
            restore_scroll_script(&scrolled)
                .unwrap()
                .contains("top: 1200.5")
        );
    }
}
