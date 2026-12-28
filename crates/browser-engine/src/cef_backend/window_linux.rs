use cef::{Rect, sys::XEvent};
use gtk::prelude::*;
use tao::{platform::unix::WindowExtUnix, window::Window};
use x11_dl::xlib::{Display, Xlib};

use crate::{Bounds, EngineError};

pub type OsKeyEvent<'a> = Option<&'a mut XEvent>;

/// Cửa sổ X11 của trình duyệt, nơi các trang CEF được gắn vào.
pub struct ParentWindow {
    window: gtk::ApplicationWindow,
    id: u64,
    xlib: Xlib,
    display: *mut Display,
}

impl ParentWindow {
    pub fn of(window: &Window) -> Result<Self, EngineError> {
        let window = window.gtk_window().clone();
        let id = window
            .window()
            .and_then(|surface| surface.downcast::<gdkx11::X11Window>().ok())
            .ok_or(EngineError::CefStartup(
                "cần X11; trên Wayland hãy đặt GDK_BACKEND=x11",
            ))?
            .xid();
        let xlib =
            Xlib::open().map_err(|_| EngineError::CefStartup("không nạp được thư viện X11"))?;
        // SAFETY: con trỏ rỗng nghĩa là dùng màn hình trong biến môi trường DISPLAY.
        let display = unsafe { (xlib.XOpenDisplay)(std::ptr::null()) };
        if display.is_null() {
            return Err(EngineError::CefStartup("không kết nối được máy chủ X11"));
        }
        Ok(Self {
            window,
            id,
            xlib,
            display,
        })
    }

    pub fn handle(&self) -> u64 {
        self.id
    }

    pub fn to_physical(&self, bounds: Bounds) -> Rect {
        super::scale(bounds, f64::from(self.window.scale_factor()))
    }

    pub fn move_resize(&self, window: u64, bounds: &Rect) {
        // SAFETY: `display` còn mở. Cửa sổ đã đóng chỉ gây lỗi X11 bất đồng bộ, được GDK bỏ qua.
        unsafe {
            (self.xlib.XMoveResizeWindow)(
                self.display,
                window,
                bounds.x,
                bounds.y,
                bounds.width.unsigned_abs(),
                bounds.height.unsigned_abs(),
            );
            (self.xlib.XFlush)(self.display);
        }
    }

    pub fn set_visible(&self, window: u64, visible: bool) {
        // SAFETY: như trong `move_resize`.
        unsafe {
            if visible {
                (self.xlib.XMapWindow)(self.display, window);
            } else {
                (self.xlib.XUnmapWindow)(self.display, window);
            }
            (self.xlib.XFlush)(self.display);
        }
    }
}

impl Drop for ParentWindow {
    fn drop(&mut self) {
        // SAFETY: `display` do ta mở và không ai khác giữ nó.
        unsafe { (self.xlib.XCloseDisplay)(self.display) };
    }
}
