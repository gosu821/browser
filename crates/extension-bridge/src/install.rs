use std::{
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
};

use zip::ZipArchive;

use crate::{CrxPackage, ExtensionError, Manifest, Result, is_extension_id};

const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

/// Chrome thêm thư mục này sau khi cài; Chromium từ chối nạp tiện ích đã giải nén có tệp bắt
/// đầu bằng dấu gạch dưới, trừ `_locales`.
fn is_reserved(name: &str) -> bool {
    name.starts_with('_') && name != "_locales"
}

/// Chép tiện ích đã giải nén (ví dụ từ hồ sơ Chrome) vào `extensions_dir/<id>`.
pub fn install_directory(source: &Path, id: &str, extensions_dir: &Path) -> Result<PathBuf> {
    install(id, extensions_dir, |staging| {
        copy_directory(source, staging, true, &mut 0)
    })
}

/// Xác minh và giải nén một tệp `.crx` vào `extensions_dir/<id>`.
pub fn install_crx(bytes: &[u8], extensions_dir: &Path) -> Result<(String, PathBuf)> {
    let package = CrxPackage::parse(bytes)?;
    let path = install(&package.id, extensions_dir, |staging| {
        unpack(package.zip, staging)
    })?;
    Ok((package.id, path))
}

/// Chuẩn bị trong thư mục tạm rồi mới đổi tên, để lỗi giữa chừng không phá bản đang dùng.
fn install(
    id: &str,
    extensions_dir: &Path,
    fill: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    if !is_extension_id(id) {
        return Err(ExtensionError::InvalidId(id.to_owned()));
    }
    // Nằm ngoài `extensions_dir` vì WebView2 nạp mọi thư mục con trong đó.
    let staging = extensions_dir.with_file_name(format!("extension-staging-{id}"));
    remove_if_exists(&staging)?;
    fs::create_dir_all(&staging).map_err(ExtensionError::io(&staging))?;
    let prepared = fill(&staging).and_then(|()| Manifest::load(&staging).map(drop));
    if let Err(error) = prepared {
        remove_if_exists(&staging)?;
        return Err(error);
    }
    fs::create_dir_all(extensions_dir).map_err(ExtensionError::io(extensions_dir))?;
    let target = extensions_dir.join(id);
    remove_if_exists(&target)?;
    fs::rename(&staging, &target).map_err(ExtensionError::io(&target))?;
    Ok(target)
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(ExtensionError::io(path)(error))
        }
        _ => Ok(()),
    }
}

fn copy_directory(source: &Path, target: &Path, is_root: bool, copied: &mut u64) -> Result<()> {
    for entry in fs::read_dir(source).map_err(ExtensionError::io(source))? {
        let entry = entry.map_err(ExtensionError::io(source))?;
        let name = entry.file_name();
        if is_root && is_reserved(&name.to_string_lossy()) {
            continue;
        }
        let (from, to) = (entry.path(), target.join(&name));
        // `file_type` không đi theo liên kết tượng trưng, nên liên kết trỏ ra ngoài bị bỏ qua.
        let kind = entry.file_type().map_err(ExtensionError::io(&from))?;
        if kind.is_dir() {
            fs::create_dir(&to).map_err(ExtensionError::io(&to))?;
            copy_directory(&from, &to, false, copied)?;
        } else if kind.is_file() {
            *copied += fs::copy(&from, &to).map_err(ExtensionError::io(&from))?;
            if *copied > MAX_UNPACKED_BYTES {
                return Err(ExtensionError::TooLarge);
            }
        }
    }
    Ok(())
}

fn unpack(bytes: &[u8], target: &Path) -> Result<()> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut remaining = MAX_UNPACKED_BYTES;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        // `enclosed_name` loại đường dẫn tuyệt đối và `..` (zip slip).
        let Some(name) = file.enclosed_name() else {
            continue;
        };
        let reserved = name
            .iter()
            .next()
            .is_some_and(|first| is_reserved(&first.to_string_lossy()));
        if reserved || file.is_symlink() {
            continue;
        }
        let path = target.join(name);
        if file.is_dir() {
            fs::create_dir_all(&path).map_err(ExtensionError::io(&path))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(ExtensionError::io(parent))?;
        }
        let mut output = fs::File::create(&path).map_err(ExtensionError::io(&path))?;
        // Không tin kích thước ghi trong gói: giới hạn theo số byte thật sự giải nén.
        let written = io::copy(&mut (&mut file).take(remaining + 1), &mut output)
            .map_err(ExtensionError::io(&path))?;
        remaining = remaining
            .checked_sub(written)
            .ok_or(ExtensionError::TooLarge)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    const MANIFEST: &str = r#"{"manifest_version":3,"name":"x","version":"1"}"#;
    const ID: &str = "abcdefghijklmnopabcdefghijklmnop";

    #[test]
    fn copies_everything_except_reserved_files() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        for directory in ["_metadata", "_locales/vi", "js/_deep"] {
            fs::create_dir_all(source.join(directory)).unwrap();
        }
        fs::write(source.join("manifest.json"), MANIFEST).unwrap();
        fs::write(source.join("_metadata/hashes.json"), "{}").unwrap();
        fs::write(source.join("js/_deep/a.js"), "1").unwrap();

        let installed = install_directory(&source, ID, &root.path().join("ext")).unwrap();
        assert!(installed.join("js/_deep/a.js").exists());
        assert!(installed.join("_locales/vi").exists());
        assert!(!installed.join("_metadata").exists());
        // Cài đè lên bản cũ vẫn thành công.
        install_directory(&source, ID, &root.path().join("ext")).unwrap();
    }

    #[test]
    fn invalid_sources_leave_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir(&source).unwrap();
        let extensions = root.path().join("ext");
        assert!(install_directory(&source, ID, &extensions).is_err());
        assert!(install_directory(&source, "../../evil", &extensions).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn crx_cannot_escape_its_directory() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            ("manifest.json", MANIFEST),
            ("../evil.txt", "x"),
            ("a/b.js", "1"),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        let crx = crate::crx::tests::build_crx(&zip.finish().unwrap().into_inner());
        let root = tempfile::tempdir().unwrap();
        let extensions = root.path().join("ext");
        let (_, path) = install_crx(&crx, &extensions).unwrap();
        assert!(path.join("a/b.js").exists());
        assert!(!extensions.join("evil.txt").exists() && !root.path().join("evil.txt").exists());
    }
}
