use std::{cell::RefCell, rc::Rc};

use cef::{Rect, sys::XEvent};
use gtk::{glib, prelude::*};
use tao::platform::unix::WindowExtUnix;
use x11_dl::xlib::{CWBorderPixel, CWColormap, Display, InputOutput, XSetWindowAttributes, Xlib};

use super::keyboard::Keyboard;
use crate::{Bounds, EngineError, wry_backend::WebViewHost};

pub type OsKeyEvent<'a> = Option<&'a mut XEvent>;

/// Cửa sổ X11 của trình duyệt, nơi các trang CEF được gắn vào.
pub struct ParentWindow {
    window: gtk::ApplicationWindow,
    id: u64,
    xlib: Rc<Xlib>,
    display: *mut Display,
    keyboard: Rc<Keyboard>,
    events: RefCell<Option<glib::SourceId>>,
}

impl ParentWindow {
    pub fn of(host: &WebViewHost) -> Result<Self, EngineError> {
        let window = host.window().gtk_window().clone();
        let id = window
            .window()
            .and_then(|surface| surface.downcast::<gdkx11::X11Window>().ok())
            .ok_or(EngineError::CefStartup(
                "cần X11; trên Wayland hãy đặt GDK_BACKEND=x11",
            ))?
            .xid();
        // CEF nói chuyện với máy chủ X11 qua kết nối riêng. Nếu lệnh tạo cửa sổ của GTK còn nằm
        // trong bộ đệm thì máy chủ từ chối gắn trang vào một cửa sổ nó chưa biết.
        window.display().sync();
        let xlib =
            Xlib::open().map_err(|_| EngineError::CefStartup("không nạp được thư viện X11"))?;
        // SAFETY: con trỏ rỗng nghĩa là dùng màn hình trong biến môi trường DISPLAY.
        let display = unsafe { (xlib.XOpenDisplay)(std::ptr::null()) };
        if display.is_null() {
            return Err(EngineError::CefStartup("không kết nối được máy chủ X11"));
        }
        let xlib = Rc::new(xlib);
        // SAFETY: `Drop` gỡ nguồn sự kiện trước khi đóng `display`.
        let (keyboard, events) =
            unsafe { Keyboard::watch(window.clone(), id, xlib.clone(), display) };
        let interface = Rc::downgrade(&keyboard);
        host.on_webview_focus(move || {
            if let Some(keyboard) = interface.upgrade() {
                keyboard.give_to_interface();
            }
        });
        Ok(Self {
            window,
            id,
            xlib,
            display,
            keyboard,
            events: RefCell::new(Some(events)),
        })
    }

    /// Khung chứa một trang. Cửa sổ của GTK thường có "visual" khác mặc định, còn CEF tạo cửa
    /// sổ của nó theo visual mặc định và bị máy chủ X11 từ chối nếu gắn thẳng vào đó.
    ///
    /// Trả về khung và vùng của trang bên trong khung.
    pub fn create_frame(&self, bounds: &Rect) -> (u64, Rect) {
        // SAFETY: `display` còn mở và mọi con trỏ chỉ được dùng trong lúc gọi.
        let frame = unsafe {
            let (xlib, display) = (&self.xlib, self.display);
            let screen = (xlib.XDefaultScreen)(display);
            let mut attributes: XSetWindowAttributes = std::mem::zeroed();
            attributes.colormap = (xlib.XDefaultColormap)(display, screen);
            let frame = (xlib.XCreateWindow)(
                display,
                self.id,
                bounds.x,
                bounds.y,
                bounds.width.unsigned_abs(),
                bounds.height.unsigned_abs(),
                0,
                (xlib.XDefaultDepth)(display, screen),
                InputOutput as u32,
                (xlib.XDefaultVisual)(display, screen),
                CWBorderPixel | CWColormap,
                &mut attributes,
            );
            // CEF dùng kết nối riêng, nên khung phải có thật trước khi giao cho nó.
            (xlib.XSync)(display, 0);
            frame
        };
        (
            frame,
            Rect {
                x: 0,
                y: 0,
                ..*bounds
            },
        )
    }

    pub fn add_page(&self, frame: u64, page: u64) {
        self.keyboard.add_page(frame, page);
    }

    pub fn focus(&self, page: u64) {
        self.keyboard.give_to_page(page);
    }

    pub fn destroy_frame(&self, frame: u64) {
        self.keyboard.remove_page(frame);
        // SAFETY: như trong `create_frame`.
        unsafe {
            (self.xlib.XDestroyWindow)(self.display, frame);
            (self.xlib.XFlush)(self.display);
        }
    }

    pub fn to_physical(&self, bounds: Bounds) -> Rect {
        super::scale(bounds, self.scale_factor())
    }

    pub fn scale_factor(&self) -> f64 {
        f64::from(self.window.scale_factor())
    }

    /// Cửa sổ X11 luôn nằm trên những gì GTK vẽ, nên phần bị che được cắt khỏi khung. Trang
    /// bên trong giữ nguyên kích thước và vị trí để không phải dàn trang lại.
    pub fn place(&self, frame: u64, page: u64, bounds: &Rect, covered: i32) {
        let covered = covered.clamp(0, bounds.height - 1);
        let visible = Rect {
            y: bounds.y + covered,
            height: bounds.height - covered,
            ..*bounds
        };
        self.move_resize(frame, &visible);
        let whole = Rect {
            x: 0,
            y: -covered,
            ..*bounds
        };
        self.move_resize(page, &whole);
    }

    fn move_resize(&self, window: u64, bounds: &Rect) {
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

    pub fn set_visible(&self, frame: u64, page: u64, visible: bool) {
        if !visible && self.keyboard.is_owned_by(page) {
            self.keyboard.give_to_interface();
        }
        // SAFETY: như trong `move_resize`.
        unsafe {
            if visible {
                (self.xlib.XMapWindow)(self.display, frame);
            } else {
                (self.xlib.XUnmapWindow)(self.display, frame);
            }
            (self.xlib.XFlush)(self.display);
        }
    }
}

impl Drop for ParentWindow {
    fn drop(&mut self) {
        if let Some(events) = self.events.take() {
            events.remove();
        }
        // SAFETY: `display` do ta mở; nguồn sự kiện, nơi duy nhất còn dùng nó, vừa bị gỡ.
        unsafe { (self.xlib.XCloseDisplay)(self.display) };
    }
}
