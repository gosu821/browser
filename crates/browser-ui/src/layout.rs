use browser_core::ContentArea;
use browser_engine::Bounds;

/// Chiều cao các phần của thanh công cụ. Phải khớp với `assets/style.css`.
const TOOLBAR: f64 = 84.0;
const BOOKMARKS_BAR: f64 = 34.0;
const INFOBAR: f64 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// `None` khi giao diện bị ẩn hoàn toàn.
    pub interface: Option<Bounds>,
    pub page: Bounds,
}

impl Layout {
    /// Chiều cao phần đầu trang đang bị giao diện vẽ đè lên.
    pub fn covered(&self) -> f64 {
        self.interface.map_or(0.0, |interface| {
            (interface.y + interface.height - self.page.y).clamp(0.0, self.page.height)
        })
    }
}

pub struct LayoutInput {
    pub width: f64,
    pub height: f64,
    pub area: ContentArea,
    pub bookmarks_bar: bool,
    pub infobar: bool,
    /// Chiều cao giao diện cần thêm để vẽ danh sách gợi ý đè lên trang; 0 nếu không có.
    pub overlay: f64,
}

pub fn compute(input: &LayoutInput) -> Layout {
    let &LayoutInput {
        width,
        height,
        area,
        bookmarks_bar,
        infobar,
        overlay,
    } = input;
    let window = Bounds {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    if area == ContentArea::Fullscreen {
        return Layout {
            interface: None,
            page: window,
        };
    }
    let top = TOOLBAR
        + if bookmarks_bar { BOOKMARKS_BAR } else { 0.0 }
        + if infobar { INFOBAR } else { 0.0 };
    let interface = match area {
        ContentArea::Interface => window,
        _ => Bounds {
            height: top.max(overlay).min(height),
            ..window
        },
    };
    Layout {
        interface: Some(interface),
        page: Bounds {
            y: top,
            height: (height - top).max(0.0),
            ..window
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: LayoutInput = LayoutInput {
        width: 1000.0,
        height: 700.0,
        area: ContentArea::Page,
        bookmarks_bar: true,
        infobar: false,
        overlay: 0.0,
    };

    #[test]
    fn page_fills_the_space_below_the_toolbars() {
        let layout = compute(&WINDOW);
        assert_eq!(layout.interface.unwrap().height, 118.0);
        assert_eq!((layout.page.y, layout.page.height), (118.0, 582.0));
    }

    #[test]
    fn suggestions_cover_the_page_without_moving_it() {
        let layout = compute(&LayoutInput {
            overlay: 400.0,
            ..WINDOW
        });
        assert_eq!(layout.interface.unwrap().height, 400.0);
        assert_eq!(layout.page, compute(&WINDOW).page);
        assert_eq!(layout.covered(), 400.0 - layout.page.y);
        assert_eq!(compute(&WINDOW).covered(), 0.0);
    }

    #[test]
    fn fullscreen_hides_the_interface() {
        let layout = compute(&LayoutInput {
            area: ContentArea::Fullscreen,
            ..WINDOW
        });
        assert_eq!(layout.interface, None);
        assert_eq!(layout.covered(), 0.0);
        assert_eq!(layout.page.height, 700.0);
    }

    #[test]
    fn tiny_windows_never_get_negative_sizes() {
        let layout = compute(&LayoutInput {
            height: 50.0,
            ..WINDOW
        });
        assert_eq!(layout.page.height, 0.0);
        assert_eq!(layout.interface.unwrap().height, 50.0);
    }
}
