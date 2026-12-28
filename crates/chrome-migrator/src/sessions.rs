//! Đọc tệp phiên làm việc SNSS của Chrome: một chuỗi lệnh ghi nối tiếp mô tả các tab.

use std::{collections::HashMap, fs, path::Path};

use serde::Serialize;

use crate::{MigrateError, Result, snapshot::Snapshot};

const SET_TAB_WINDOW: u8 = 0;
const SET_TAB_INDEX: u8 = 2;
const PRUNED_FROM_BACK: u8 = 5;
const UPDATE_NAVIGATION: u8 = 6;
const SET_SELECTED_NAVIGATION: u8 = 7;
const SET_PINNED: u8 = 12;
const TAB_CLOSED: u8 = 16;
const WINDOW_CLOSED: u8 = 17;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
}

#[derive(Default)]
struct TabState {
    window: i32,
    index: i32,
    pinned: bool,
    selected: Option<i32>,
    navigations: HashMap<i32, (String, String)>,
}

/// Đọc các tab đang mở trong phiên gần nhất có dữ liệu.
///
/// Chrome vừa khởi động sẽ tạo tệp phiên mới gần như trống, nên phải lùi về tệp trước đó.
pub fn read(profile: &Path, snapshot: &Snapshot) -> Result<Vec<ImportedTab>> {
    let mut files: Vec<String> = fs::read_dir(profile.join("Sessions"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("Session_"))
        .map(|name| format!("Sessions/{name}"))
        .collect();
    // Tên tệp chứa thời điểm tạo với số chữ số cố định, nên thứ tự chữ cái là thứ tự thời gian.
    files.sort();
    files.extend(["Last Session", "Current Session"].map(str::to_owned));
    let mut last_error = None;
    for name in files.iter().rev() {
        if !profile.join(name).is_file() {
            continue;
        }
        // Chỉ chép tệp khi cần tới nó; Chrome đang khóa thì báo ngay.
        let Some(file) = snapshot.file(name)? else {
            continue;
        };
        let bytes = fs::read(&file).map_err(MigrateError::io(&file))?;
        match parse(&bytes) {
            Ok(tabs) if !tabs.is_empty() => return Ok(tabs),
            Ok(_) => {}
            Err(error) => last_error = Some(error),
        }
    }
    last_error.map_or(Ok(Vec::new()), Err)
}

fn parse(bytes: &[u8]) -> Result<Vec<ImportedTab>> {
    let mut reader = Reader(bytes);
    if reader.take(4) != Some(b"SNSS") {
        return Err(MigrateError::Session("sai dấu hiệu tệp"));
    }
    match reader.i32() {
        Some(1 | 3) => {}
        _ => return Err(MigrateError::Session("phiên bản không được hỗ trợ")),
    }

    let mut tabs: HashMap<i32, TabState> = HashMap::new();
    // Chrome có thể đang ghi dở lệnh cuối cùng: dừng lại ở đó thay vì báo lỗi.
    while let Some(size) = reader.u16() {
        let Some((id, payload)) = reader.take(size.into()).and_then(<[u8]>::split_first) else {
            break;
        };
        apply(&mut tabs, *id, Reader(payload));
    }

    let mut open: Vec<TabState> = tabs
        .into_values()
        .filter(|tab| !tab.navigations.is_empty())
        .collect();
    open.sort_by_key(|tab| (tab.window, tab.index));
    Ok(open
        .into_iter()
        .filter_map(|mut tab| {
            let current = tab
                .selected
                .filter(|index| tab.navigations.contains_key(index))
                .or_else(|| tab.navigations.keys().max().copied())?;
            let (url, title) = tab.navigations.remove(&current)?;
            let is_web = url.starts_with("http://") || url.starts_with("https://");
            is_web.then_some(ImportedTab {
                url,
                title,
                pinned: tab.pinned,
            })
        })
        .collect())
}

fn apply(tabs: &mut HashMap<i32, TabState>, id: u8, mut payload: Reader<'_>) -> Option<()> {
    match id {
        SET_TAB_WINDOW => {
            let (window, tab) = (payload.i32()?, payload.i32()?);
            tabs.entry(tab).or_default().window = window;
        }
        SET_TAB_INDEX => {
            let (tab, index) = (payload.i32()?, payload.i32()?);
            tabs.entry(tab).or_default().index = index;
        }
        PRUNED_FROM_BACK => {
            let (tab, count) = (payload.i32()?, payload.i32()?);
            tabs.entry(tab)
                .or_default()
                .navigations
                .retain(|index, _| *index < count);
        }
        UPDATE_NAVIGATION => {
            payload.i32()?; // Kích thước pickle.
            let (tab, index) = (payload.i32()?, payload.i32()?);
            let url = payload.string()?;
            let title = payload.string16()?;
            tabs.entry(tab)
                .or_default()
                .navigations
                .insert(index, (url, title));
        }
        SET_SELECTED_NAVIGATION => {
            let (tab, index) = (payload.i32()?, payload.i32()?);
            tabs.entry(tab).or_default().selected = Some(index);
        }
        SET_PINNED => {
            let tab = payload.i32()?;
            tabs.entry(tab).or_default().pinned = *payload.take(1)?.first()? != 0;
        }
        TAB_CLOSED => {
            tabs.remove(&payload.i32()?);
        }
        WINDOW_CLOSED => {
            let window = payload.i32()?;
            tabs.retain(|_, tab| tab.window != window);
        }
        _ => {}
    }
    Some(())
}

/// Đọc tuần tự dữ liệu little-endian; mọi hàm trả về `None` khi hết dữ liệu.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.take(4)?.try_into().ok().map(i32::from_le_bytes)
    }

    /// Pickle căn lề mọi trường theo 4 byte.
    fn padded(&mut self, length: usize) -> Option<&'a [u8]> {
        let value = self.take(length)?;
        let padding = length.next_multiple_of(4) - length;
        self.take(padding.min(self.0.len()))?;
        Some(value)
    }

    fn string(&mut self) -> Option<String> {
        let length = usize::try_from(self.i32()?).ok()?;
        Some(String::from_utf8_lossy(self.padded(length)?).into_owned())
    }

    fn string16(&mut self) -> Option<String> {
        let length = usize::try_from(self.i32()?).ok()?.checked_mul(2)?;
        let units: Vec<u16> = self
            .padded(length)?
            .as_chunks()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn ints(values: &[i32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn navigation(tab: i32, index: i32, url: &str, title: &str) -> Vec<u8> {
        let mut body = ints(&[tab, index, url.len() as i32]);
        body.extend(url.bytes());
        body.resize(body.len().next_multiple_of(4), 0);
        let title: Vec<u16> = title.encode_utf16().collect();
        body.extend((title.len() as i32).to_le_bytes());
        body.extend(title.iter().flat_map(|unit| unit.to_le_bytes()));
        body.resize(body.len().next_multiple_of(4), 0);
        [ints(&[body.len() as i32]), body].concat()
    }

    pub fn build(commands: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut file = b"SNSS\x03\0\0\0".to_vec();
        for (id, payload) in commands {
            file.extend((payload.len() as u16 + 1).to_le_bytes());
            file.push(*id);
            file.extend(payload);
        }
        file
    }

    pub fn sample() -> Vec<u8> {
        build(&[
            (SET_TAB_WINDOW, ints(&[1, 10])),
            (SET_TAB_WINDOW, ints(&[1, 11])),
            (SET_TAB_WINDOW, ints(&[1, 12])),
            (SET_TAB_INDEX, ints(&[10, 1])),
            (SET_TAB_INDEX, ints(&[11, 0])),
            (
                UPDATE_NAVIGATION,
                navigation(10, 0, "https://a.vn/1", "Một"),
            ),
            (
                UPDATE_NAVIGATION,
                navigation(10, 1, "https://a.vn/2", "Hai"),
            ),
            (SET_SELECTED_NAVIGATION, ints(&[10, 0])),
            (
                UPDATE_NAVIGATION,
                navigation(11, 0, "https://b.vn/", "Ghim"),
            ),
            (SET_PINNED, [ints(&[11]), vec![1, 0, 0, 0]].concat()),
            (
                UPDATE_NAVIGATION,
                navigation(12, 0, "https://dong.vn/", "Đã đóng"),
            ),
            (TAB_CLOSED, ints(&[12, 0, 0, 0])),
        ])
    }

    #[test]
    fn restores_open_tabs_in_order() {
        let tabs = parse(&sample()).unwrap();
        let summary: Vec<_> = tabs
            .iter()
            .map(|tab| (tab.url.as_str(), tab.title.as_str(), tab.pinned))
            .collect();
        assert_eq!(
            summary,
            [
                ("https://b.vn/", "Ghim", true),
                ("https://a.vn/1", "Một", false)
            ]
        );
    }

    #[test]
    fn truncated_files_never_panic() {
        let file = sample();
        for length in 0..file.len() {
            let _ = parse(&file[..length]);
        }
        assert!(parse(b"rac").is_err());
    }
}
