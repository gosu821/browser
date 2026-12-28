use std::path::PathBuf;

use browser_store::{Settings, Store, Vault, now_ms};
use serde::{Deserialize, Serialize};

use crate::{
    ChromeProfile, ImportedCookie, ImportedTab, Result, bookmarks, cookies,
    crypto::{DecryptError, Decryptor},
    database, extensions, history,
    locate::read_json,
    logins, sessions,
    snapshot::Snapshot,
    web_data,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Bookmarks,
    History,
    Passwords,
    Cookies,
    Autofill,
    SearchEngines,
    Tabs,
    Extensions,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Bookmarks,
        Self::History,
        Self::Passwords,
        Self::Cookies,
        Self::Autofill,
        Self::SearchEngines,
        Self::Tabs,
        Self::Extensions,
    ];
}

pub struct ImportOptions {
    pub categories: Vec<Category>,
    pub extensions_dir: PathBuf,
    /// Nhân hiển thị tự chạy được tiện ích Chromium.
    pub native_extensions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryReport {
    pub category: Category,
    pub imported: usize,
    pub failed: usize,
    /// Người dùng cần nhập mục này từ tệp vì Chrome không cho đọc trực tiếp.
    pub needs_file_import: bool,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub profile_name: String,
    pub categories: Vec<CategoryReport>,
    pub tabs: Vec<ImportedTab>,
    /// Chưa được nạp: chỉ nhân hiển thị mới ghi được cookie vào kho của nó.
    #[serde(skip)]
    pub cookies: Vec<ImportedCookie>,
}

/// Kết quả nhập một loại dữ liệu.
#[derive(Debug, Default)]
pub struct Outcome {
    pub imported: usize,
    pub failed: usize,
    pub app_bound: usize,
    pub missing_key: usize,
    /// Đọc được nhưng cố ý không nạp: đã có sẵn, không hợp lệ hoặc nhân không hỗ trợ.
    pub skipped: usize,
}

impl Outcome {
    pub fn fail(&mut self, error: DecryptError) {
        self.failed += 1;
        match error {
            DecryptError::AppBound => self.app_bound += 1,
            DecryptError::MissingKey => self.missing_key += 1,
            DecryptError::Corrupt => {}
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            imported: self.imported + other.imported,
            failed: self.failed + other.failed,
            app_bound: self.app_bound + other.app_bound,
            missing_key: self.missing_key + other.missing_key,
            skipped: self.skipped + other.skipped,
        }
    }
}

impl From<usize> for Outcome {
    fn from(imported: usize) -> Self {
        Self {
            imported,
            ..Self::default()
        }
    }
}

/// Chuyển dữ liệu của một hồ sơ Chrome.
///
/// Mỗi loại dữ liệu nằm trong giao dịch riêng: một tệp hỏng hay bị khóa chỉ làm mất đúng loại
/// đó, và lý do được ghi vào báo cáo. `on_progress` được gọi trước khi xử lý từng loại.
pub fn migrate(
    profile: &ChromeProfile,
    options: &ImportOptions,
    store: &Store,
    vault: &Vault,
    mut on_progress: impl FnMut(Category),
) -> Result<ImportReport> {
    let snapshot = Snapshot::new(&profile.path)?;
    let decryptor = Decryptor::load(&profile.user_data_dir);
    // Thiếu hay không chép được thì coi như rỗng: chỉ mất thiết lập phụ.
    let preferences = ["Preferences", "Secure Preferences"].map(|name| {
        snapshot
            .file(name)
            .ok()
            .flatten()
            .map(|file| read_json(&file))
            .unwrap_or_default()
    });
    let now = now_ms();

    let mut report = ImportReport {
        profile_name: profile.name.clone(),
        categories: Vec::new(),
        tabs: Vec::new(),
        cookies: Vec::new(),
    };
    for &category in &options.categories {
        on_progress(category);
        let result: Result<Outcome> = store.transaction(|store| {
            Ok(match category {
                Category::Bookmarks => {
                    // Chrome đăng nhập tài khoản Google giữ dấu trang tài khoản ở tệp riêng.
                    let mut files = Vec::new();
                    for name in ["Bookmarks", "AccountBookmarks"] {
                        files.extend(snapshot.file(name)?);
                    }
                    let mut imported = 0;
                    if !files.is_empty() {
                        let favicons = snapshot.database("Favicons")?;
                        let favicons = favicons.as_deref().map(database::open).transpose()?;
                        for file in files {
                            imported += bookmarks::import(&file, favicons.as_ref(), store)?;
                        }
                    }
                    imported.into()
                }
                Category::History => {
                    let mut imported = 0;
                    if let Some(file) = snapshot.database("History")? {
                        imported += history::import(&file, store)?;
                    }
                    if let Some(file) = snapshot.database("Top Sites")? {
                        history::import_top_sites(&file, store, now)?;
                    }
                    imported.into()
                }
                Category::Passwords => {
                    let mut outcome = Outcome::default();
                    for name in ["Login Data", "Login Data For Account"] {
                        if let Some(file) = snapshot.database(name)? {
                            outcome =
                                outcome.merge(logins::import(&file, &decryptor, store, vault)?);
                        }
                    }
                    outcome
                }
                Category::Cookies => {
                    // Trước Chrome 96, tệp nằm ngay trong thư mục hồ sơ.
                    let file = match snapshot.database("Network/Cookies")? {
                        Some(file) => Some(file),
                        None => snapshot.database("Cookies")?,
                    };
                    match file {
                        Some(file) => {
                            let (cookies, outcome) = cookies::read(&file, &decryptor, now)?;
                            report.cookies = cookies;
                            outcome
                        }
                        None => Outcome::default(),
                    }
                }
                Category::Autofill => match snapshot.database("Web Data")? {
                    Some(file) => web_data::import_autofill(&file, store)?.into(),
                    None => Outcome::default(),
                },
                Category::SearchEngines => {
                    let mut imported = 0;
                    if let Some(file) = snapshot.database("Web Data")? {
                        imported += web_data::import_search_engines(&file, store)?;
                    }
                    if let Some(engine) = web_data::default_search_engine(&preferences) {
                        imported += usize::from(store.import_search_engine(&engine)?);
                        let settings = store.settings()?;
                        store.save_settings(&Settings {
                            search_engine: engine.keyword,
                            ..settings
                        })?;
                    }
                    imported.into()
                }
                Category::Tabs => {
                    report.tabs = sessions::read(&profile.path, &snapshot)?;
                    report.tabs.len().into()
                }
                Category::Extensions => extensions::import(
                    &profile.path,
                    &preferences,
                    &options.extensions_dir,
                    options.native_extensions,
                    store,
                )?,
            })
        });
        report.categories.push(describe(category, result));
    }
    Ok(report)
}

fn describe(category: Category, result: Result<Outcome>) -> CategoryReport {
    let has_file_fallback = matches!(category, Category::Passwords | Category::Cookies);
    match result {
        Ok(outcome) => {
            let mut notes = Vec::new();
            if outcome.app_bound > 0 {
                notes.push(format!(
                    "{} mục được Chrome khóa bằng App-Bound Encryption nên chỉ Chrome mở được. \
                     Hãy xuất ra tệp từ Chrome rồi nhập tệp đó.",
                    outcome.app_bound
                ));
            }
            if outcome.missing_key > 0 {
                notes.push(format!(
                    "Không lấy được khóa giải mã từ hệ điều hành cho {} mục.",
                    outcome.missing_key
                ));
            }
            // `failed` gồm cả hai loại lỗi khóa ở trên.
            let broken = outcome.failed - outcome.app_bound - outcome.missing_key;
            if broken > 0 {
                notes.push(format!("{broken} mục bị hỏng nên đã bỏ qua."));
            }
            if outcome.skipped > 0 {
                let skipped = outcome.skipped;
                match category {
                    Category::Passwords => notes.push(format!(
                        "{skipped} tài khoản đã có sẵn hoặc có địa chỉ không hợp lệ."
                    )),
                    Category::Cookies => notes.push(format!(
                        "{skipped} cookie phân vùng không nạp được vào nhân này."
                    )),
                    _ => {}
                }
            }
            let message = (!notes.is_empty()).then(|| notes.join(" "));
            CategoryReport {
                category,
                imported: outcome.imported,
                failed: outcome.failed,
                needs_file_import: has_file_fallback && outcome.app_bound + outcome.missing_key > 0,
                message,
            }
        }
        Err(error) => {
            tracing::warn!(?category, %error, "không chuyển được một loại dữ liệu");
            CategoryReport {
                category,
                imported: 0,
                failed: 0,
                needs_file_import: has_file_fallback,
                message: Some(error.to_string()),
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{fs, path::Path};

    use browser_store::RootFolder;
    use rusqlite::{Connection, params};
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{crypto::tests::encrypt_v10_linux, find_profiles_in, sessions};

    const VISIT: i64 = 13_348_540_800_000_000;
    const FAR_FUTURE: i64 = 20_000_000_000_000_000;
    const EXTENSION: &str = "abcdefghijklmnopabcdefghijklmnop";

    fn database(path: &Path, schema: &str) -> Connection {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let connection = Connection::open(path).unwrap();
        connection.execute_batch(schema).unwrap();
        connection
    }

    /// Dựng một hồ sơ có cấu trúc bảng rút gọn từ Chrome thật.
    fn build_profile(root: &Path) {
        let profile = root.join("Default");
        fs::create_dir_all(profile.join("Sessions")).unwrap();
        fs::write(
            profile.join("Preferences"),
            r#"{"default_search_provider_data":{"template_url_data":{
                "short_name":"Tìm","keyword":"tim.vn","url":"https://tim.vn/?q={searchTerms}"}}}"#,
        )
        .unwrap();
        fs::write(
            profile.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"name":"Bar","children":[
                {"type":"url","name":"A","url":"https://a.vn/","date_added":"13348540800000000"},
                {"type":"folder","name":"Thư mục","date_added":"0","children":[
                    {"type":"url","name":"B","url":"https://b.vn/","date_added":"0"}]}]},
                "other":{"name":"Other","children":[]},"synced":{"name":"M","children":[]}}}"#,
        )
        .unwrap();

        database(
            &profile.join("Favicons"),
            "CREATE TABLE icon_mapping (id INTEGER PRIMARY KEY, page_url TEXT, icon_id INTEGER);
             CREATE TABLE favicon_bitmaps (icon_id INTEGER, image_data BLOB, width INTEGER);
             INSERT INTO icon_mapping VALUES (1, 'https://a.vn/', 5);
             INSERT INTO favicon_bitmaps VALUES (5, x'89504E47', 32);",
        );
        database(
            &profile.join("History"),
            &format!(
                "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER,
                     typed_count INTEGER, last_visit_time INTEGER, hidden INTEGER);
                 CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER);
                 INSERT INTO urls VALUES (1, 'https://a.vn/', 'A', 9, 2, {VISIT}, 0),
                                         (2, 'chrome://settings/', 'S', 1, 0, {VISIT}, 0);
                 INSERT INTO visits VALUES (1, 1, {VISIT}), (2, 2, {VISIT});"
            ),
        );

        let logins = database(
            &profile.join("Login Data"),
            "CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT,
                 password_value BLOB, date_created INTEGER, blacklisted_by_user INTEGER);",
        );
        for (url, password, excluded) in [
            (
                "https://a.vn/login",
                encrypt_v10_linux("bí mật".as_bytes()),
                false,
            ),
            ("https://khoa.vn/", b"v20khong-doc-duoc".to_vec(), false),
            ("https://khong-luu.vn/", Vec::new(), true),
        ] {
            logins
                .execute(
                    "INSERT INTO logins VALUES (?1, ?1, 'an', ?2, ?3, ?4)",
                    params![url, password, VISIT, excluded],
                )
                .unwrap();
        }

        let cookies = database(
            &profile.join("Network/Cookies"),
            "CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB,
                 path TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER,
                 samesite INTEGER, top_frame_site_key TEXT);",
        );
        let hashed = [Sha256::digest(b".a.vn").as_slice(), b"gia-tri"].concat();
        for (name, expires, partition) in [
            ("sid", FAR_FUTURE, ""),
            ("cu", VISIT, ""),
            ("chips", FAR_FUTURE, "https://x.vn"),
        ] {
            cookies
                .execute(
                    "INSERT INTO cookies VALUES ('.a.vn', ?1, '', ?2, '/', ?3, 1, 1, 1, ?4)",
                    params![name, encrypt_v10_linux(&hashed), expires, partition],
                )
                .unwrap();
        }

        database(
            &profile.join("Web Data"),
            "CREATE TABLE autofill (name TEXT, value TEXT, count INTEGER, date_last_used INTEGER);
             INSERT INTO autofill VALUES ('email', 'an@a.vn', 4, 1700000000);
             CREATE TABLE address_type_tokens (guid TEXT, type INTEGER, value TEXT);
             INSERT INTO address_type_tokens VALUES ('g', 7, 'Nguyễn An'), ('g', 33, 'Huế'), ('g', 999, 'x');
             CREATE TABLE keywords (short_name TEXT, keyword TEXT, url TEXT);
             INSERT INTO keywords VALUES ('Wiki', 'wiki', 'https://vi.wikipedia.org/?s={searchTerms}');",
        );
        fs::write(
            profile.join("Sessions/Session_1"),
            sessions::tests::sample(),
        )
        .unwrap();
        fs::write(
            profile.join("Sessions/Session_2"),
            sessions::tests::build(&[]),
        )
        .unwrap();

        for version in ["1.9_0", "1.10_0"] {
            let directory = profile.join("Extensions").join(EXTENSION).join(version);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("a.js"), "1").unwrap();
            let number = version.trim_end_matches("_0");
            fs::write(
                directory.join("manifest.json"),
                format!(
                    r#"{{"manifest_version":3,"name":"Tiện ích","version":"{number}","background":{{}},
                        "content_scripts":[{{"matches":["<all_urls>"],"js":["a.js"]}}]}}"#
                ),
            )
            .unwrap();
        }
    }

    fn run(root: &Path, store: &Store, vault: &Vault) -> ImportReport {
        let profile = find_profiles_in(root).remove(0);
        let options = ImportOptions {
            categories: Category::ALL.to_vec(),
            extensions_dir: root.join("oxide/extensions"),
            native_extensions: false,
        };
        migrate(&profile, &options, store, vault, |_| {}).unwrap()
    }

    fn category(report: &ImportReport, category: Category) -> &CategoryReport {
        report
            .categories
            .iter()
            .find(|entry| entry.category == category)
            .unwrap()
    }

    #[test]
    fn migrates_every_category() {
        let root = tempfile::tempdir().unwrap();
        build_profile(root.path());
        // Giữ khóa ghi như thể Chrome đang mở.
        let running_chrome = Connection::open(root.path().join("Default/History")).unwrap();
        running_chrome.execute_batch("BEGIN EXCLUSIVE").unwrap();

        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();
        let report = run(root.path(), &store, &vault);

        let bar = store.bookmarks_in(RootFolder::Bar.id()).unwrap();
        assert_eq!(bar[0].added_ms, 1_704_067_200_000);
        assert!(
            bar[0]
                .favicon
                .as_deref()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert_eq!(store.bookmarks_in(bar[1].id).unwrap()[0].title, "B");

        let history = store.history("", i64::MAX, 10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].visit_ms, 1_704_067_200_000);

        let login = store.logins_for("https://a.vn/").unwrap().remove(0);
        assert_eq!(
            store
                .reveal_login(&vault, login.id)
                .unwrap()
                .password
                .as_str(),
            "bí mật"
        );
        assert!(store.is_login_excluded("https://khong-luu.vn/").unwrap());
        let passwords = category(&report, Category::Passwords);
        assert_eq!((passwords.imported, passwords.failed), (1, 1));
        assert!(passwords.needs_file_import);
        let cookie_message = category(&report, Category::Cookies).message.as_deref();
        assert!(cookie_message.unwrap().contains("1 cookie phân vùng"));

        assert_eq!(report.cookies.len(), 1);
        assert_eq!(
            (
                report.cookies[0].name.as_str(),
                report.cookies[0].value.as_str()
            ),
            ("sid", "gia-tri")
        );

        let address = store.address_profiles().unwrap().remove(0);
        assert_eq!(address.fields["name"], "Nguyễn An");
        assert_eq!(address.fields.len(), 2);
        assert_eq!(store.settings().unwrap().search_engine, "tim.vn");
        assert!(
            store
                .search_engines()
                .unwrap()
                .iter()
                .any(|engine| engine.keyword == "wiki")
        );

        assert_eq!(report.tabs.len(), 2);
        let extension = store.extensions().unwrap().remove(0);
        assert_eq!(
            (extension.version.as_str(), extension.enabled),
            ("1.10", true)
        );
        assert_eq!(extension.support, ExtensionSupport::Partial);
        assert!(Path::new(&extension.path).join("a.js").exists());
    }

    use browser_store::ExtensionSupport;

    #[test]
    fn running_twice_creates_no_duplicates() {
        let root = tempfile::tempdir().unwrap();
        build_profile(root.path());
        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();
        run(root.path(), &store, &vault);
        let tree = store.bookmark_tree().unwrap();
        let second = run(root.path(), &store, &vault);
        assert_eq!(store.bookmark_tree().unwrap(), tree);
        assert_eq!(store.history("", i64::MAX, 10).unwrap().len(), 1);
        assert_eq!(store.logins("").unwrap().len(), 1);
        let passwords = category(&second, Category::Passwords);
        assert_eq!(passwords.imported, 0);
        let message = passwords.message.as_deref().unwrap();
        // Số mục đã có sẵn không được che mất cảnh báo App-Bound.
        assert!(message.contains("App-Bound") && message.contains("1 tài khoản đã có sẵn"));
    }

    fn write_account_bookmarks(profile: &Path) {
        fs::write(
            profile.join("AccountBookmarks"),
            r#"{"roots":{"bookmark_bar":{"name":"Bar","children":[
                {"type":"url","name":"A","url":"https://a.vn/","date_added":"0"},
                {"type":"url","name":"C","url":"https://c.vn/","date_added":"0"}]}}}"#,
        )
        .unwrap();
    }

    fn bar_urls(store: &Store) -> Vec<String> {
        store
            .bookmarks_in(RootFolder::Bar.id())
            .unwrap()
            .into_iter()
            .filter_map(|bookmark| bookmark.url)
            .collect()
    }

    #[test]
    fn merges_account_bookmarks_without_duplicates() {
        let root = tempfile::tempdir().unwrap();
        build_profile(root.path());
        write_account_bookmarks(&root.path().join("Default"));
        let store = Store::open_in_memory().unwrap();
        let vault = Vault::ephemeral();

        let report = run(root.path(), &store, &vault);
        assert_eq!(category(&report, Category::Bookmarks).imported, 3);
        assert_eq!(bar_urls(&store), ["https://a.vn/", "https://c.vn/"]);

        let report = run(root.path(), &store, &vault);
        assert_eq!(category(&report, Category::Bookmarks).imported, 0);
        assert_eq!(bar_urls(&store), ["https://a.vn/", "https://c.vn/"]);
    }

    #[test]
    fn reads_a_profile_with_only_account_bookmarks() {
        let root = tempfile::tempdir().unwrap();
        build_profile(root.path());
        let profile = root.path().join("Default");
        fs::remove_file(profile.join("Bookmarks")).unwrap();
        write_account_bookmarks(&profile);
        let store = Store::open_in_memory().unwrap();

        let report = run(root.path(), &store, &Vault::ephemeral());
        assert_eq!(category(&report, Category::Bookmarks).imported, 2);
        assert_eq!(bar_urls(&store), ["https://a.vn/", "https://c.vn/"]);
    }

    #[test]
    fn one_corrupt_file_does_not_stop_the_rest() {
        let root = tempfile::tempdir().unwrap();
        build_profile(root.path());
        fs::write(root.path().join("Default/History"), "hỏng".repeat(500)).unwrap();
        let store = Store::open_in_memory().unwrap();
        let report = run(root.path(), &store, &Vault::ephemeral());
        assert!(category(&report, Category::History).message.is_some());
        assert_eq!(category(&report, Category::Bookmarks).imported, 2);
        assert_eq!(category(&report, Category::Extensions).imported, 1);
    }
}
