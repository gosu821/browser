use cef::{
    Rect,
    sys::{HWND as CefHwnd, tagMSG},
};
use tao::platform::windows::WindowExtWindows;
use windows::Win32::{
    Foundation::HWND,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
        },
    },
};

use crate::{Bounds, EngineError, wry_backend::WebViewHost};

pub type OsKeyEvent<'a> = Option<&'a mut tagMSG>;

/// Cửa sổ Win32 của trình duyệt, nơi các trang CEF được gắn vào.
pub struct ParentWindow(HWND);

impl ParentWindow {
    pub fn of(host: &WebViewHost) -> Result<Self, EngineError> {
        Ok(Self(HWND(host.window().hwnd() as *mut _)))
    }

    /// Trên Windows trang được gắn thẳng vào cửa sổ, không cần khung trung gian.
    pub fn create_frame(&self, bounds: &Rect) -> (CefHwnd, Rect) {
        (CefHwnd(self.0.0.cast()), Rect { ..*bounds })
    }

    pub fn destroy_frame(&self, _frame: CefHwnd) {}

    pub fn add_page(&self, _frame: CefHwnd, _page: CefHwnd) {}

    /// Windows tự chuyển bàn phím giữa các cửa sổ con; CEF đã lo phần còn lại.
    pub fn focus(&self, _page: CefHwnd) {}

    pub fn to_physical(&self, bounds: Bounds) -> Rect {
        super::scale(bounds, self.scale_factor())
    }

    pub fn scale_factor(&self) -> f64 {
        // SAFETY: cửa sổ sống lâu hơn nhân hiển thị.
        let dpi = unsafe { GetDpiForWindow(self.0) };
        f64::from(dpi) / 96.0
    }

    /// Giao diện là một cửa sổ con khác và tự nằm lên trên, nên không cần cắt phần bị che.
    pub fn place(&self, _frame: CefHwnd, window: CefHwnd, bounds: &Rect, _covered: i32) {
        // SAFETY: Windows kiểm tra tính hợp lệ của `window` và báo lỗi nếu nó đã đóng.
        let result = unsafe {
            SetWindowPos(
                HWND(window.0.cast()),
                None,
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if let Err(error) = result {
            tracing::warn!(%error, "không đổi được kích thước trang CEF");
        }
    }

    pub fn set_visible(&self, _frame: CefHwnd, window: CefHwnd, visible: bool) {
        // SAFETY: như trong `place`. Giá trị trả về là trạng thái cũ, không phải lỗi.
        unsafe {
            let _ = ShowWindow(
                HWND(window.0.cast()),
                if visible { SW_SHOWNA } else { SW_HIDE },
            );
        }
    }
}
