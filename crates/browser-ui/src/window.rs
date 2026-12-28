use browser_core::PRODUCT_NAME;
use tao::{
    dpi::LogicalSize,
    event_loop::EventLoopWindowTarget,
    window::{Icon, Theme, Window, WindowBuilder},
};

/// Ảnh RGBA thô, xuất từ `packaging/icon.svg` bằng `packaging/icons.sh`.
const ICON: &[u8] = include_bytes!("../assets/icon-64.rgba");
const ICON_SIZE: u32 = 64;

pub fn create<T: 'static>(
    target: &EventLoopWindowTarget<T>,
    incognito: bool,
) -> anyhow::Result<Window> {
    let icon = Icon::from_rgba(ICON.to_vec(), ICON_SIZE, ICON_SIZE)?;
    let builder = WindowBuilder::new()
        .with_title(PRODUCT_NAME)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(480.0, 320.0))
        .with_theme(incognito.then_some(Theme::Dark))
        .with_window_icon(Some(icon));
    Ok(builder.build(target)?)
}
