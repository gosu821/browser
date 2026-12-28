use browser_engine::{EngineCookie, SameSite};
use browser_store::{Settings, Store, Vault, now_ms};
use chrome_migrator::{
    Category, ChromeProfile, CookieSameSite, ImportOptions, ImportReport, ImportedCookie,
    MigrateError, find_profiles, import_password_csv, migrate, parse_cookies,
};
use serde::Serialize;

use super::{Browser, Result};
use crate::{CoreError, CoreEvent, Effect, ProfilePaths, SavedTab, tabs::Position};

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportStatus {
    pub running: bool,
    pub current: Option<Category>,
    pub report: Option<ImportReport>,
}

impl Browser {
    pub(super) fn import_from_chrome(
        &mut self,
        path: Option<&str>,
        categories: Option<Vec<Category>>,
    ) -> Result {
        // Luồng nhập mở thẳng cơ sở dữ liệu trên đĩa, tức là của hồ sơ chính.
        self.ensure_not_incognito()?;
        if self.import.running {
            return Err(CoreError::ImportRunning);
        }
        // Hồ sơ dùng gần nhất đứng đầu danh sách.
        let profile = find_profiles()
            .into_iter()
            .find(|profile| path.is_none_or(|path| profile.path.to_string_lossy() == path))
            .ok_or(CoreError::NoChromeProfile)?;
        let options = ImportOptions {
            categories: categories.unwrap_or_else(|| Category::ALL.to_vec()),
            extensions_dir: self.profile.paths.extensions(),
            native_extensions: self.engine.runs_extensions_natively(),
        };
        self.import = ImportStatus {
            running: true,
            ..ImportStatus::default()
        };
        let (paths, sink) = (self.profile.paths.clone(), self.sink.clone());
        self.spawn_blocking(move || {
            let progress = sink.clone();
            let report = run_import(&paths, &profile, &options, &move |category| {
                progress(CoreEvent::ImportProgress(category));
            });
            sink(CoreEvent::ImportFinished(report.map(Box::new)));
        });
        Ok(())
    }

    pub(super) fn import_finished(
        &mut self,
        result: Result<Box<ImportReport>, MigrateError>,
    ) -> Result {
        self.import.running = false;
        self.import.current = None;
        let mut report = match result {
            Ok(report) => *report,
            Err(error) => {
                self.toast(format!("Không chuyển được dữ liệu: {error}"));
                return Ok(());
            }
        };
        for tab in std::mem::take(&mut report.tabs) {
            // Tab ở trạng thái ngủ: chuyển 100 tab cũng không tốn thêm tiến trình nào.
            let saved = SavedTab {
                url: tab.url,
                title: tab.title,
                pinned: tab.pinned,
                zoom: 1.0,
                scroll: (0.0, 0.0),
            };
            self.insert_saved(saved, Position::End);
        }
        self.queue_cookies(std::mem::take(&mut report.cookies));
        self.import.report = Some(report);

        // Luồng nhập đã ghi thẳng vào cơ sở dữ liệu, kể cả công cụ tìm kiếm mặc định.
        let settings = Settings {
            imported_from_chrome: true,
            ..self.profile.store.settings()?
        };
        self.save_settings(settings)?;
        self.search.engines = self.profile.store.search_engines()?;
        self.extensions_changed();
        self.revisions.history += 1;
        self.revisions.logins += 1;
        self.revisions.addresses += 1;
        self.bookmarks_changed()?;
        self.save_session();
        Ok(())
    }

    pub(super) fn import_passwords_csv(&mut self, text: &str) -> Result {
        let result = import_password_csv(
            text.as_bytes(),
            &self.profile.store,
            &self.profile.vault,
            now_ms(),
        )?;
        self.revisions.logins += 1;
        self.toast(format!(
            "Đã nhập {} mật khẩu, bỏ qua {} dòng trùng hoặc không hợp lệ",
            result.imported, result.skipped
        ));
        Ok(())
    }

    pub(super) fn import_cookies(&mut self, text: &str) -> Result {
        let cookies = parse_cookies(text, now_ms())?;
        self.toast(format!("Đang nạp {} cookie", cookies.len()));
        self.queue_cookies(cookies);
        Ok(())
    }

    fn queue_cookies(&mut self, cookies: Vec<ImportedCookie>) {
        if !cookies.is_empty() {
            self.effects.push(Effect::ImportCookies(
                cookies.into_iter().map(to_engine_cookie).collect(),
            ));
        }
    }
}

/// Chạy ở luồng nền với kết nối SQLite riêng.
fn run_import(
    paths: &ProfilePaths,
    profile: &ChromeProfile,
    options: &ImportOptions,
    on_progress: &dyn Fn(Category),
) -> Result<ImportReport, MigrateError> {
    let store = Store::open(&paths.database())?;
    let vault = Vault::open(&paths.root().to_string_lossy(), &paths.vault_key())?;
    migrate(profile, options, &store, &vault, on_progress)
}

fn to_engine_cookie(cookie: ImportedCookie) -> EngineCookie {
    EngineCookie {
        name: cookie.name,
        value: cookie.value,
        domain: cookie.domain,
        path: cookie.path,
        expires_at: cookie.expires_at,
        secure: cookie.secure,
        http_only: cookie.http_only,
        same_site: cookie.same_site.map(|same_site| match same_site {
            CookieSameSite::None => SameSite::None,
            CookieSameSite::Lax => SameSite::Lax,
            CookieSameSite::Strict => SameSite::Strict,
        }),
    }
}
