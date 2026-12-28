use std::path::{Path, PathBuf};

const MAX_NAME_BYTES: usize = 200;

/// Tên thiết bị mà Windows không cho đặt làm tên tệp.
const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "COM", "LPT"];

/// Tên tệp do máy chủ đề nghị là dữ liệu không đáng tin: nó có thể chứa `../` hoặc ký tự
/// điều khiển.
pub fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        return "tai-xuong".into();
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let is_reserved = RESERVED.contains(&stem.trim_end_matches(|c: char| c.is_ascii_digit()));
    let name = if is_reserved {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    };
    shorten(&name)
}

fn shorten(name: &str) -> String {
    if name.len() <= MAX_NAME_BYTES {
        return name.to_owned();
    }
    let (stem, extension) = split_extension(name);
    let mut end = MAX_NAME_BYTES.saturating_sub(extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &stem[..end])
}

/// Phần mở rộng gồm cả dấu chấm; phần quá dài không phải phần mở rộng thật.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 12 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Tệp đang tải dở nằm cạnh tệp đích với đuôi này.
pub fn partial_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

/// Đường dẫn chưa ai dùng trong thư mục: `a.zip`, `a (1).zip`...
pub fn unique_path(directory: &Path, name: &str) -> PathBuf {
    let name = sanitize(name);
    let is_free = |path: &PathBuf| !path.exists() && !partial_path(path).exists();
    let (stem, extension) = split_extension(&name);
    std::iter::once(directory.join(&name))
        .chain((1..10_000).map(|n| directory.join(format!("{stem} ({n}){extension}"))))
        .find(is_free)
        .unwrap_or_else(|| directory.join(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous_names_are_neutralised() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize(r"C:\Windows\a.exe"), "a.exe");
        assert_eq!(sanitize("báo cáo: \"1\"?.pdf"), "báo cáo_ _1__.pdf");
        assert_eq!(sanitize(".bashrc"), "bashrc");
        assert_eq!(sanitize("com1.txt"), "_com1.txt");
        assert_eq!(sanitize("..\u{0}"), "tai-xuong");
        let long = sanitize(&format!("{}.tar", "ệ".repeat(300)));
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with(".tar"));
    }

    #[test]
    fn existing_and_partial_files_are_never_overwritten() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a.zip"), "").unwrap();
        std::fs::write(directory.path().join("a (1).zip.part"), "").unwrap();
        assert_eq!(
            unique_path(directory.path(), "a.zip"),
            directory.path().join("a (2).zip")
        );
    }
}
