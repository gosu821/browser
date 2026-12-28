use anyhow::{Context, bail};
use browser_engine::EngineKind;

pub const ENGINE_VARIABLE: &str = "OXIDE_ENGINE";

pub const HELP: &str = "\
Cách dùng: oxide [TÙY CHỌN] [URL]...

  --incognito       Mở cửa sổ ẩn danh, tách biệt hoàn toàn với hồ sơ chính
  --engine <TÊN>    Nhân hiển thị: webview (mặc định) hoặc cef
  -h, --help        Hiện trợ giúp
  -V, --version     Hiện phiên bản

Biến môi trường:
  OXIDE_DATA_DIR    Thư mục dữ liệu, thay cho vị trí mặc định
  OXIDE_ENGINE      Tương đương --engine
  OXIDE_LOG         Mức ghi nhật ký, ví dụ: debug";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Run(Options),
    ShowHelp,
    ShowVersion,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub incognito: bool,
    pub engine: EngineKind,
    pub urls: Vec<String>,
}

/// `engine` là giá trị của biến môi trường, có độ ưu tiên thấp hơn dòng lệnh.
pub fn parse(
    arguments: impl IntoIterator<Item = String>,
    engine: Option<String>,
) -> anyhow::Result<Action> {
    let mut options = Options::default();
    if let Some(engine) = engine.filter(|engine| !engine.is_empty()) {
        options.engine = engine.parse()?;
    }
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--incognito" => options.incognito = true,
            "--engine" => {
                options.engine = arguments
                    .next()
                    .context("--engine cần một giá trị")?
                    .parse()?;
            }
            "-h" | "--help" => return Ok(Action::ShowHelp),
            "-V" | "--version" => return Ok(Action::ShowVersion),
            _ => match argument.strip_prefix("--engine=") {
                Some(engine) => options.engine = engine.parse()?,
                None if argument.starts_with('-') => bail!("tùy chọn không hợp lệ: {argument}"),
                None => options.urls.push(argument),
            },
        }
    }
    Ok(Action::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(arguments: &[&str], engine: Option<&str>) -> anyhow::Result<Action> {
        parse(
            arguments.iter().map(|argument| (*argument).to_owned()),
            engine.map(str::to_owned),
        )
    }

    #[test]
    fn options_and_urls_can_be_mixed() {
        let action = run(
            &["a.vn", "--incognito", "--engine=webview", "b.vn"],
            Some("cef"),
        );
        let expected = Options {
            incognito: true,
            engine: EngineKind::SystemWebView,
            urls: vec!["a.vn".into(), "b.vn".into()],
        };
        assert_eq!(action.unwrap(), Action::Run(expected));
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(run(&["--incognitoo"], None).is_err());
        assert!(run(&["--engine"], None).is_err());
        assert!(run(&["--engine", "gecko"], None).is_err());
    }
}
