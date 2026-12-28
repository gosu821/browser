use gtk::glib::{self, ffi};

/// Đánh dấu các nguồn sự kiện GLib được thêm vào vòng lặp chính kể từ một thời điểm.
pub struct NewSources {
    first: u32,
}

impl NewSources {
    pub fn watch() -> Self {
        Self { first: next_id() }
    }

    /// Gỡ những nguồn không có việc mà vẫn đòi vòng lặp thức liên tục.
    ///
    /// Vòng lặp riêng của Chromium gắn vào GLib một nguồn như vậy: ngoài lúc Chromium tự chạy
    /// nó luôn trả lời "chờ 0 ms", khiến tiến trình chiếm trọn một nhân CPU. Ở chế độ
    /// `external_message_pump` nguồn đó thừa, vì ta tự gọi `do_message_loop_work`.
    pub fn remove_restless(self) {
        for id in self.first..next_id() {
            // SAFETY: chạy trên luồng của vòng lặp chính, nên không ai gỡ nguồn giữa chừng.
            unsafe {
                let source = ffi::g_main_context_find_source_by_id(std::ptr::null_mut(), id);
                if !source.is_null() && is_restless(source) {
                    ffi::g_source_destroy(source);
                    tracing::debug!(id, "đã gỡ nguồn sự kiện của Chromium");
                }
            }
        }
    }
}

/// # Safety
/// `source` phải là một nguồn còn gắn với vòng lặp của luồng hiện tại.
unsafe fn is_restless(source: *mut ffi::GSource) -> bool {
    // SAFETY: GLib cũng gọi `prepare` đúng như thế này trước mỗi lượt chờ.
    unsafe {
        let Some(prepare) = (*source)
            .source_funcs
            .as_ref()
            .and_then(|table| table.prepare)
        else {
            return false;
        };
        let mut timeout = -1;
        let ready = prepare(source, &mut timeout) != ffi::GFALSE;
        !ready && timeout == 0
    }
}

/// GLib đánh số các nguồn tăng dần, nên một nguồn tạm cho biết đã đếm tới đâu.
fn next_id() -> u32 {
    let probe = glib::idle_add_local_once(|| {});
    // SAFETY: `probe` vừa được tạo và chưa bị gỡ.
    unsafe {
        let id = probe.as_raw();
        ffi::g_source_remove(id);
        id
    }
}
