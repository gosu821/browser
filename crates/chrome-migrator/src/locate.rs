use std::{
    fs,
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use serde::Serialize;
use serde_json::Value;

/// Một hồ sơ người dùng của Chrome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChromeProfile {
    /// Tên thư mục: `Default`, `Profile 1`...
    pub directory: String,
    /// Tên hiển thị trong Chrome.
    pub name: String,
    pub email: Option<String>,
    /// Hồ sơ dùng gần nhất, được chọn sẵn khi chuyển nhà một chạm.
    pub is_last_used: bool,
    pub path: PathBuf,
    pub user_data_dir: PathBuf,
}

/// Tìm mọi hồ sơ Chrome trên máy; hồ sơ dùng gần nhất đứng đầu.
pub fn find_profiles() -> Vec<ChromeProfile> {
    let mut profiles: Vec<_> = user_data_dirs()
        .iter()
        .flat_map(|root| find_profiles_in(root))
        .collect();
    profiles.sort_by_key(|profile| !profile.is_last_used);
    profiles
}

/// Tìm hồ sơ trong một thư mục `User Data` cụ thể.
pub fn find_profiles_in(user_data_dir: &Path) -> Vec<ChromeProfile> {
    let local_state = read_json(&user_data_dir.join("Local State"));
    let last_used = local_state["profile"]["last_used"]
        .as_str()
        .unwrap_or("Default");
    let info = &local_state["profile"]["info_cache"];

    let mut directories: Vec<String> = fs::read_dir(user_data_dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name == "Default" || name.starts_with("Profile "))
        .filter(|name| user_data_dir.join(name).join("Preferences").is_file())
        .collect();
    directories.sort_by_key(|name| profile_order(name));

    directories
        .into_iter()
        .map(|directory| {
            let details = &info[&directory];
            let text = |key: &str| {
                details[key]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            ChromeProfile {
                name: text("name").unwrap_or_else(|| directory.clone()),
                email: text("user_name"),
                is_last_used: directory == last_used,
                path: user_data_dir.join(&directory),
                user_data_dir: user_data_dir.to_owned(),
                directory,
            }
        })
        .collect()
}

/// `Default` đứng đầu, sau đó theo số thứ tự (để `Profile 10` nằm sau `Profile 2`).
fn profile_order(directory: &str) -> u32 {
    directory
        .strip_prefix("Profile ")
        .map_or(0, |number| number.parse().unwrap_or(u32::MAX))
}

fn user_data_dirs() -> Vec<PathBuf> {
    let Some(base) = BaseDirs::new() else {
        return Vec::new();
    };
    let candidates = if cfg!(windows) {
        vec![base.data_local_dir().join("Google/Chrome/User Data")]
    } else if cfg!(target_os = "macos") {
        vec![base.data_dir().join("Google/Chrome")]
    } else {
        vec![
            base.config_dir().join("google-chrome"),
            base.home_dir()
                .join(".var/app/com.google.Chrome/config/google-chrome"),
            base.config_dir().join("chromium"),
            base.home_dir().join("snap/chromium/common/chromium"),
        ]
    };
    candidates
        .into_iter()
        .filter(|path| path.is_dir())
        .collect()
}

pub fn read_json(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_profiles_with_names_in_order() {
        let root = tempfile::tempdir().unwrap();
        for directory in [
            "Default",
            "Profile 10",
            "Profile 2",
            "System Profile",
            "Profile 3",
        ] {
            fs::create_dir(root.path().join(directory)).unwrap();
        }
        for directory in ["Default", "Profile 10", "Profile 2"] {
            fs::write(root.path().join(directory).join("Preferences"), "{}").unwrap();
        }
        fs::write(
            root.path().join("Local State"),
            r#"{"profile":{"last_used":"Profile 2","info_cache":{"Profile 2":{"name":"Công việc","user_name":"an@a.vn"}}}}"#,
        )
        .unwrap();

        let profiles = find_profiles_in(root.path());
        let names: Vec<_> = profiles.iter().map(|p| p.directory.as_str()).collect();
        assert_eq!(names, ["Default", "Profile 2", "Profile 10"]);
        assert_eq!(profiles[1].name, "Công việc");
        assert!(profiles[1].is_last_used && !profiles[0].is_last_used);
    }
}
