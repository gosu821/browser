use std::{
    fs,
    path::{Path, PathBuf},
};

use cef::{
    App, Browser, BrowserProcessHandler, CefString, CommandLine, Frame, ImplApp,
    ImplBrowserProcessHandler, ImplCommandLine, ImplFrame, ImplListValue, ImplProcessMessage,
    ImplRenderProcessHandler, ProcessId, RenderProcessHandler, V8Context, WrapApp,
    WrapBrowserProcessHandler, WrapRenderProcessHandler, process_message_create, rc::Rc as _,
    wrap_app, wrap_browser_process_handler, wrap_render_process_handler,
};

use super::pump::Scheduler;

/// Tên tin nhắn mà tiến trình hiển thị trang dùng để báo PID của nó.
pub const PROCESS_ID_MESSAGE: &str = "oxide.process-id";

const DISABLED_FEATURES: [&str; 2] = [
    // Chromium 137 trở đi mặc định bỏ qua `--load-extension`.
    "DisableLoadExtensionCommandLineSwitch",
    // Lớp phủ cho trợ lý AI của Chrome đòi trang phải thuộc một thẻ của Chrome; với trang
    // nhúng vào cửa sổ khác, CEF 158 sập ngay khi tạo trang.
    "GlicActorUi",
];

wrap_browser_process_handler! {
    struct ProcessHandler {
        scheduler: Scheduler,
    }

    impl BrowserProcessHandler {
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            self.scheduler.schedule(delay_ms);
        }
    }
}

// Chạy trong tiến trình hiển thị trang. CEF không cho tiến trình chính biết trang nào nằm ở
// tiến trình nào, nên chính tiến trình đó phải báo về. Chromium đổi tiến trình khi sang website
// khác, và ngữ cảnh mới của khung chính sẽ báo lại.
wrap_render_process_handler! {
    struct Renderer;

    impl RenderProcessHandler {
        fn on_context_created(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _context: Option<&mut V8Context>,
        ) {
            if let Some(frame) = frame.filter(|frame| frame.is_main() == 1) {
                report_process_id(frame);
            }
        }
    }
}

fn report_process_id(frame: &Frame) {
    let Ok(pid) = i32::try_from(std::process::id()) else {
        return;
    };
    let Some(mut message) = process_message_create(Some(&PROCESS_ID_MESSAGE.into())) else {
        return;
    };
    let Some(arguments) = message.argument_list() else {
        return;
    };
    arguments.set_int(0, pid);
    frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
}

wrap_app! {
    struct EngineApp {
        extensions: Vec<PathBuf>,
        scheduler: Option<Scheduler>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Các tiến trình con thừa hưởng tham số từ tiến trình chính.
            let is_main = process_type.is_none_or(|kind| kind.to_string().is_empty());
            let Some(command_line) = command_line.filter(|_| is_main) else { return };
            let set = |name: &str, value: &str| {
                command_line.append_switch_with_value(Some(&name.into()), Some(&value.into()));
            };
            if cfg!(target_os = "linux") {
                // Trang phải nằm trong cửa sổ X11 của ta kể cả khi phiên làm việc là Wayland.
                set("ozone-platform", "x11");
            }
            // Tham số ghi sau thay hẳn tham số trước, nên phải giữ lại phần CEF đã đặt.
            let mut disabled = DISABLED_FEATURES.join(",");
            let preset = command_line.switch_value(Some(&"disable-features".into()));
            let preset = CefString::from(&preset).to_string();
            if !preset.is_empty() {
                disabled = format!("{preset},{disabled}");
            }
            set("disable-features", &disabled);
            if let Some(list) = extension_list(&self.extensions) {
                set("load-extension", &list);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            self.scheduler.clone().map(ProcessHandler::new)
        }

        // Tiến trình con nhận cùng `App` này qua `execute_process`.
        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(Renderer::new())
        }
    }
}

pub fn new(extensions: Vec<PathBuf>, scheduler: Option<Scheduler>) -> App {
    EngineApp::new(extensions, scheduler)
}

/// Các thư mục con có `manifest.json`.
pub fn unpacked_extensions(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("manifest.json").is_file())
        .collect();
    found.sort();
    found
}

/// Chromium ngăn các đường dẫn bằng dấu phẩy và không có cách nào để thoát nó.
fn extension_list(extensions: &[PathBuf]) -> Option<String> {
    let paths: Vec<_> = extensions
        .iter()
        .filter_map(|path| path.to_str().filter(|path| !path.contains(',')))
        .collect();
    (!paths.is_empty()).then(|| paths.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_would_break_the_switch_are_skipped() {
        let paths = ["/a/x", "/a/y,z", "/a/w"].map(PathBuf::from);
        assert_eq!(extension_list(&paths).as_deref(), Some("/a/x,/a/w"));
        assert_eq!(extension_list(&paths[1..2]), None);
    }
}
