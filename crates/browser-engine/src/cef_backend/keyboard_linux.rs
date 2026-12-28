use std::{
    cell::{Cell, RefCell},
    os::raw::{c_int, c_long, c_ulong},
    rc::Rc,
};

use gtk::{glib, prelude::*};
use x11_dl::xlib::{
    AnyModifier, ButtonPress, ButtonPressMask, ClientMessage, ClientMessageData, CurrentTime,
    Display, FocusChangeMask, FocusIn, FocusOut, GrabModeAsync, GrabModeSync, MapNotify,
    NotifyNormal, ReplayPointer, RevertToParent, SubstructureNotifyMask, XClientMessageEvent,
    XEvent, Xlib,
};

struct Page {
    frame: u64,
    window: u64,
}

/// Chia bàn phím giữa giao diện (GTK) và các trang (cửa sổ X11 của Chromium).
///
/// Trình quản lý cửa sổ chỉ biết cửa sổ ngoài cùng: mỗi lần người dùng bấm chuột hay quay lại
/// từ ứng dụng khác, nó trả bàn phím cho GTK. Lớp này nhớ ai đang giữ bàn phím và đưa lại cho
/// trang khi cần.
pub struct Keyboard {
    window: gtk::ApplicationWindow,
    id: u64,
    xlib: Rc<Xlib>,
    display: *mut Display,
    pages: RefCell<Vec<Page>>,
    /// Trang đang giữ bàn phím; `None` nếu là giao diện.
    owner: Cell<Option<u64>>,
}

impl Keyboard {
    /// # Safety
    /// `display` phải còn mở cho tới sau khi nguồn sự kiện trả về bị gỡ.
    pub unsafe fn watch(
        window: gtk::ApplicationWindow,
        id: u64,
        xlib: Rc<Xlib>,
        display: *mut Display,
    ) -> (Rc<Self>, glib::SourceId) {
        // SAFETY: theo cam kết của nơi gọi.
        let connection = unsafe {
            (xlib.XSelectInput)(display, id, FocusChangeMask);
            (xlib.XFlush)(display);
            (xlib.XConnectionNumber)(display)
        };
        let keyboard = Rc::new(Self {
            window,
            id,
            xlib,
            display,
            pages: RefCell::default(),
            owner: Cell::new(None),
        });
        let watcher = keyboard.clone();
        let source =
            glib_unix::unix_fd_add_local(connection, glib::IOCondition::IN, move |_, _| {
                watcher.process_events();
                glib::ControlFlow::Continue
            });
        (keyboard, source)
    }

    pub fn add_page(&self, frame: u64, window: u64) {
        // SAFETY: `display` còn mở; `frame` do kết nối này tạo.
        unsafe {
            // Biết lúc Chromium hiện cửa sổ của nó, vì trước đó chưa giao bàn phím được.
            (self.xlib.XSelectInput)(self.display, frame, SubstructureNotifyMask);
            for button in 1..=3 {
                (self.xlib.XGrabButton)(
                    self.display,
                    button,
                    AnyModifier,
                    frame,
                    0,
                    ButtonPressMask as u32,
                    GrabModeSync,
                    GrabModeAsync,
                    0,
                    0,
                );
            }
            (self.xlib.XFlush)(self.display);
        }
        self.pages.borrow_mut().push(Page { frame, window });
    }

    pub fn remove_page(&self, frame: u64) {
        self.pages.borrow_mut().retain(|page| page.frame != frame);
    }

    pub fn give_to_page(&self, window: u64) {
        self.owner.set(Some(window));
        // Để thanh địa chỉ biết là nó không còn được nhập nữa.
        self.window.set_focus(None::<&gtk::Widget>);
        self.enforce();
        self.process_events();
    }

    pub fn is_owned_by(&self, window: u64) -> bool {
        self.owner.get() == Some(window)
    }

    pub fn give_to_interface(&self) {
        if self.owner.take().is_none() {
            return;
        }
        let focused = self.focused();
        let held_by_page = self
            .pages
            .borrow()
            .iter()
            .any(|page| page.window == focused || page.frame == focused);
        if held_by_page {
            self.ask_gtk_to_take_focus();
        }
        self.process_events();
    }

    /// Gửi đúng thông điệp mà trình quản lý cửa sổ vẫn gửi. Không thể trỏ thẳng bàn phím vào
    /// cửa sổ GTK: X11 sẽ chuyển phím cho trang nào nằm dưới con trỏ chuột.
    fn ask_gtk_to_take_focus(&self) {
        // SAFETY: `display` còn mở, các chuỗi kết thúc bằng NUL, sự kiện được khởi tạo đủ.
        unsafe {
            let atom = |name: &std::ffi::CStr| {
                (self.xlib.XInternAtom)(self.display, name.as_ptr(), 0) as c_ulong
            };
            let mut data = ClientMessageData::new();
            data.set_long(0, atom(c"WM_TAKE_FOCUS") as c_long);
            data.set_long(1, CurrentTime as c_long);
            let mut event = XEvent {
                client_message: XClientMessageEvent {
                    type_: ClientMessage,
                    serial: 0,
                    send_event: 1,
                    display: self.display,
                    window: self.id,
                    message_type: atom(c"WM_PROTOCOLS"),
                    format: 32,
                    data,
                },
            };
            (self.xlib.XSendEvent)(self.display, self.id, 0, 0, &mut event);
            (self.xlib.XFlush)(self.display);
        }
    }

    fn process_events(&self) {
        // SAFETY: `display` còn mở; mỗi trường của `XEvent` chỉ được đọc đúng theo loại.
        unsafe {
            while (self.xlib.XPending)(self.display) > 0 {
                let mut event: XEvent = std::mem::zeroed();
                (self.xlib.XNextEvent)(self.display, &mut event);
                #[allow(non_upper_case_globals, reason = "tên hằng của Xlib")]
                match event.get_type() {
                    ButtonPress => {
                        // Trả cú bấm lại cho trang, như thể ta chưa từng chặn nó.
                        (self.xlib.XAllowEvents)(self.display, ReplayPointer, event.button.time);
                        (self.xlib.XFlush)(self.display);
                        self.clicked(event.button.window);
                    }
                    FocusIn | FocusOut if event.focus_change.mode == NotifyNormal => self.enforce(),
                    MapNotify => self.enforce(),
                    _ => {}
                }
            }
        }
    }

    fn clicked(&self, frame: u64) {
        let page = self
            .pages
            .borrow()
            .iter()
            .find(|page| page.frame == frame)
            .map(|page| page.window);
        if let Some(page) = page {
            self.owner.set(Some(page));
            self.window.set_focus(None::<&gtk::Widget>);
            self.enforce();
        }
    }

    /// Đưa bàn phím về cho trang đang giữ nó, nhưng không giành của ứng dụng khác.
    fn enforce(&self) {
        let Some(page) = self.owner.get() else {
            return;
        };
        let focused = self.focused();
        if focused == page || !(focused == self.id || self.parent_of(focused) == Some(self.id)) {
            return;
        }
        // SAFETY: `display` còn mở. Trang chưa hiện chỉ gây lỗi X11 được GDK bỏ qua.
        unsafe {
            (self.xlib.XSelectInput)(self.display, page, FocusChangeMask);
            (self.xlib.XSetInputFocus)(self.display, page, RevertToParent, CurrentTime);
            (self.xlib.XFlush)(self.display);
        }
    }

    fn focused(&self) -> u64 {
        let (mut window, mut revert) = (0, 0 as c_int);
        // SAFETY: `display` còn mở và hai con trỏ còn hiệu lực trong lúc gọi.
        unsafe { (self.xlib.XGetInputFocus)(self.display, &mut window, &mut revert) };
        window
    }

    fn parent_of(&self, window: u64) -> Option<u64> {
        // 0 và 1 là "không ai" và "cửa sổ dưới con trỏ", không phải cửa sổ thật.
        if window <= 1 {
            return None;
        }
        let (mut root, mut parent) = (0, 0);
        let (mut children, mut count) = (std::ptr::null_mut(), 0);
        // SAFETY: các con trỏ còn hiệu lực trong lúc gọi; `children` do Xlib cấp nên phải trả.
        unsafe {
            let found = (self.xlib.XQueryTree)(
                self.display,
                window,
                &mut root,
                &mut parent,
                &mut children,
                &mut count,
            );
            if !children.is_null() {
                (self.xlib.XFree)(children.cast());
            }
            (found != 0).then_some(parent)
        }
    }
}
