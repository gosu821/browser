//! Oxide: trình duyệt web nhẹ RAM, chuyển nhà từ Chrome bằng một cú bấm.

// Bản phát hành trên Windows không mở kèm cửa sổ console.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod args;
mod interface;
mod layout;
mod menu;
mod message;
mod presenter;
mod window;

use std::{
    env,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context;
use browser_core::{CoreError, CoreEvent, PRODUCT_NAME, Profile, ProfilePaths, hand_over};
use muda::MenuEvent;
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
};
use tokio::runtime::Runtime;
use tracing_subscriber::EnvFilter;

use app::{App, UserEvent};
use args::{Action, Options};

fn main() -> anyhow::Result<()> {
    if let Some(code) = browser_engine::run_subprocess() {
        std::process::exit(code);
    }
    let options = match args::parse(env::args().skip(1), env::var(args::ENGINE_VARIABLE).ok())? {
        Action::Run(options) => options,
        Action::ShowHelp => {
            println!("{}", args::HELP);
            return Ok(());
        }
        Action::ShowVersion => {
            println!("{PRODUCT_NAME} {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
    };
    let filter = EnvFilter::try_from_env("OXIDE_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let root = ProfilePaths::default_root()?;
    let profile = if options.incognito {
        Profile::open_incognito(root)
    } else {
        match Profile::open(root.clone()) {
            // Trình duyệt đang chạy: nhờ nó mở giúp rồi thoát.
            Err(CoreError::ProfileInUse) => return Ok(hand_over(&root, &options.urls)?),
            profile => profile,
        }
    };
    run(profile.context("không mở được hồ sơ")?, &options)
}

fn runtime() -> std::io::Result<Runtime> {
    // Phần lớn việc nền là chờ mạng, nên hai luồng là đủ và ngăn xếp nhỏ thì đỡ tốn RAM.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .thread_stack_size(1024 * 1024)
        .thread_keep_alive(Duration::from_secs(5))
        .enable_all()
        .build()
}

fn run(profile: Profile, options: &Options) -> anyhow::Result<()> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new({
        let proxy = Mutex::new(proxy.clone());
        move |event: MenuEvent| {
            let proxy = proxy
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = proxy.send_event(UserEvent::Menu(event.id));
        }
    })));
    let app = App::new(
        &event_loop,
        proxy,
        profile,
        runtime()?,
        options.engine,
        &options.urls,
    )?;
    let mut app = Some(app);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let Some(running) = app.as_mut() else {
            *control_flow = ControlFlow::Exit;
            return;
        };
        match event {
            Event::UserEvent(event) => running.handle(event),
            Event::Opened { urls } => running.handle(UserEvent::Core(CoreEvent::OpenRequested(
                urls.into_iter().map(String::from).collect(),
            ))),
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => {
                    running.handle(UserEvent::Execute(browser_core::Command::CloseWindow));
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    running.resized();
                }
                WindowEvent::Focused(true) => running.focused(),
                _ => {}
            },
            Event::MainEventsCleared if !running.settle() => {
                running.shut_down();
                // `run` không bao giờ trả về nên phải hủy ở đây: WebView được đóng tử tế và
                // thư mục tạm của cửa sổ ẩn danh được xóa.
                app = None;
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}
