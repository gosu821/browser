use cef::{
    Rect,
    sys::{HWND as CefHwnd, tagMSG},
};
use tao::{platform::windows::WindowExtWindows, window::Window};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
        },
    },
};

use crate::{Bounds, EngineError};

pub type OsKeyEvent<'a> = Option<&'a mut tagMSG>;

/// Cửa sổ Win32 của trình duyệt, nơi các trang CEF được gắn vào.
pub struct ParentWindow(HWND);

impl ParentWindow {
    pub fn of(window: &Window) -> Result<Self, EngineError> {
        Ok(Self(HWND(window.hwnd() as *mut _)))
    }

    pub fn handle(&self) -> CefHwnd {
        CefHwnd(self.0.0.cast())
    }

    pub fn to_physical(&self, bounds: Bounds) -> Rect {
        // SAFETY: cửa sổ sống lâu hơn nhân hiển thị.
        let dpi = unsafe { GetDpiForWindow(self.0) };
        super::scale(bounds, f64::from(dpi) / 96.0)
    }

    pub fn move_resize(&self, window: CefHwnd, bounds: &Rect) {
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

    pub fn set_visible(&self, window: CefHwnd, visible: bool) {
        // SAFETY: như trong `move_resize`. Giá trị trả về là trạng thái cũ, không phải lỗi.
        unsafe {
            let _ = ShowWindow(
                HWND(window.0.cast()),
                if visible { SW_SHOWNA } else { SW_HIDE },
            );
        }
    }
}
