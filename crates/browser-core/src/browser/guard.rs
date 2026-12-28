//! Điều phối `memory-guard` với vòng đời của tab.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use browser_engine::{PageState, ViewId};
use browser_store::Settings;
use memory_guard::{
    BlockRules, FILTER_LISTS, FilterLists, MemorySample, RuleFormat, SuspensionPolicy, TabActivity,
    sample_memory,
};
use tokio::time;
use url::Url;

use super::{Browser, Result};
use crate::{CoreEvent, TabId, tabs::SuspendReason};

/// Chờ hệ điều hành thu hồi tiến trình rồi mới đo lại, để số RAM hiện ra phản ánh ngay việc
/// tab vừa ngủ.
const PROCESS_EXIT_TIME: Duration = Duration::from_secs(1);

impl Browser {
    fn suspension_policy(&self) -> SuspensionPolicy {
        SuspensionPolicy {
            enabled: self.settings.suspend_tabs,
            idle_limit: Duration::from_secs(u64::from(self.settings.suspend_after_minutes) * 60),
        }
    }

    pub(super) fn tick(&mut self, now: Instant) {
        let policy = self.suspension_policy();
        let active = self.tabs.active_id();
        let candidates: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|tab| tab.view.is_some())
            .filter(|tab| {
                policy.is_candidate(&TabActivity {
                    idle: now.saturating_duration_since(tab.last_active),
                    is_active: active == Some(tab.id),
                    is_pinned: tab.pinned,
                    is_loading: tab.loading,
                })
            })
            .map(|tab| tab.id)
            .collect();
        for tab in candidates {
            if let Err(error) = self.capture_before_suspend(tab, SuspendReason::Idle) {
                tracing::warn!(%error, "không đọc được trạng thái tab để ngủ đông");
            }
        }
        self.sample_memory();
    }

    pub(super) fn sample_memory(&mut self) {
        self.engine.refresh_process_ids();
        let pids: Vec<u32> = self
            .tabs
            .iter()
            .filter_map(|tab| self.engine.process_id(tab.view?))
            .collect();
        let sink = self.sink.clone();
        self.spawn_blocking(move || sink(CoreEvent::MemorySampled(sample_memory(&pids))));
    }

    pub(super) fn apply_memory_sample(&mut self, sample: &MemorySample) {
        self.memory_total = sample.browser_total;
        let pids: Vec<Option<u32>> = self
            .tabs
            .iter()
            .map(|tab| self.engine.process_id(tab.view?))
            .collect();
        // Các tab chung tiến trình chia đều RAM của nó, để tổng "đã tiết kiệm" không đếm trùng.
        let mut sharers: HashMap<u32, u64> = HashMap::new();
        for pid in pids.iter().flatten() {
            *sharers.entry(*pid).or_default() += 1;
        }
        for (tab, pid) in self.tabs.iter_mut().zip(pids) {
            tab.memory_bytes =
                pid.and_then(|pid| Some(sample.processes.get(&pid)? / sharers[&pid]));
        }
    }

    pub(super) fn request_suspend(&mut self, id: TabId) -> Result {
        if self.tabs.active_id() == Some(id) {
            return Ok(());
        }
        self.capture_before_suspend(id, SuspendReason::Manual)
    }

    pub(super) fn suspend_background_tabs(&mut self) -> Result {
        let active = self.tabs.active_id();
        let background: Vec<TabId> = self
            .tabs
            .iter()
            .map(|tab| tab.id)
            .filter(|id| Some(*id) != active)
            .collect();
        background
            .into_iter()
            .try_for_each(|tab| self.capture_before_suspend(tab, SuspendReason::Idle))
    }

    /// Bước một của việc ngủ đông: hỏi trang vị trí cuộn và xem có gì dang dở không. Bước
    /// hai nằm ở [`Browser::page_captured`].
    fn capture_before_suspend(&mut self, id: TabId, reason: SuspendReason) -> Result {
        let Some(tab) = self.tabs.get_mut(id) else {
            return Ok(());
        };
        let Some(view) = tab.view else { return Ok(()) };
        tab.pending_suspend = Some(reason);
        Ok(self.engine.capture_page_state(view)?)
    }

    pub(super) fn page_captured(&mut self, view: ViewId, state: PageState) -> Result {
        let active = self.tabs.active_id();
        let Some(tab) = self.tabs.by_view_mut(view) else {
            return Ok(());
        };
        let Some(reason) = tab.pending_suspend.take() else {
            return Ok(());
        };
        // Người dùng có thể đã quay lại tab trong lúc chờ trang trả lời.
        let is_wanted = reason == SuspendReason::Manual || SuspensionPolicy::is_safe(&state);
        if active == Some(tab.id) || !is_wanted {
            return Ok(());
        }
        tab.saved_bytes = tab.memory_bytes.unwrap_or_default();
        tab.suspended = true;
        // Trang đang tải lại chưa cuộn tới chỗ cũ, nên giữ vị trí đang chờ khôi phục.
        if !(tab.loading && tab.restore.is_some()) {
            tab.restore = Some(state);
        }
        tab.detach_view();
        tracing::info!(tab = tab.id.0, saved = tab.saved_bytes, "tab đã ngủ đông");
        self.engine.destroy_view(view)?;
        self.save_session();
        if !self.tabs.iter().any(|tab| tab.pending_suspend.is_some()) {
            let sink = self.sink.clone();
            self.spawn(async move {
                time::sleep(PROCESS_EXIT_TIME).await;
                sink(CoreEvent::Tick);
            });
        }
        Ok(())
    }

    /// Dựng lại bộ luật chặn ở luồng nền rồi giao cho nhân hiển thị.
    pub(super) fn rebuild_block_rules(&mut self) {
        if !self.settings.block_ads {
            if let Err(error) = self.engine.set_content_blocker(None) {
                tracing::warn!(%error, "không tắt được bộ chặn quảng cáo");
            }
            return;
        }
        let lists = FilterLists::new(&self.profile.paths.filter_lists());
        let exceptions = self.settings.ad_block_exceptions.clone();
        let format = RuleFormat::for_engine(self.engine.kind());
        let sink = self.sink.clone();
        self.spawn_blocking(move || {
            let rules = BlockRules::load(&lists, &exceptions, format);
            sink(CoreEvent::BlockRulesReady(Box::new(rules)));
        });
    }

    pub(super) fn apply_block_rules(&mut self, rules: BlockRules) -> Result {
        // Người dùng có thể đã tắt trong lúc luật đang được dựng.
        if self.settings.block_ads {
            self.engine
                .set_content_blocker(Some(rules.into_content_blocker()))?;
        }
        Ok(())
    }

    /// Tải các danh sách bộ lọc đã cũ, hoặc tất cả nếu `force`.
    pub(super) fn update_filter_lists(&mut self, force: bool) {
        let lists = FilterLists::new(&self.profile.paths.filter_lists());
        let outdated: Vec<_> = FILTER_LISTS
            .iter()
            .filter(|list| force || lists.is_stale(list))
            .collect();
        if outdated.is_empty() {
            return;
        }
        let (http, sink) = (self.http.clone(), self.sink.clone());
        self.spawn(async move {
            let mut failed = 0;
            for list in outdated {
                let mut saved = false;
                for url in list.urls {
                    match http.fetch_text(url).await {
                        Ok(text) => match lists.save(list, &text) {
                            Ok(()) => {
                                saved = true;
                                break;
                            }
                            Err(error) => tracing::warn!(%error, url, "danh sách bộ lọc bị hỏng"),
                        },
                        Err(error) => {
                            tracing::warn!(%error, url, "không tải được danh sách bộ lọc");
                        }
                    }
                }
                failed += usize::from(!saved);
            }
            sink(CoreEvent::FilterListsUpdated { failed });
        });
    }

    pub(super) fn filter_lists_updated(&mut self, failed: usize) {
        if failed == FILTER_LISTS.len() {
            self.toast("Không tải được danh sách chặn quảng cáo, đang dùng bản có sẵn");
        }
        self.rebuild_block_rules();
        self.revisions.settings += 1;
    }

    /// Website của tab hiện tại, không gồm `www.`.
    pub(super) fn active_site(&self) -> Option<String> {
        let url = Url::parse(self.tabs.active()?.location.web_url()?).ok()?;
        let host = url.host_str()?;
        Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
    }

    pub(super) fn toggle_site_ads(&mut self) -> Result {
        let Some(site) = self.active_site() else {
            return Ok(());
        };
        let mut settings: Settings = self.settings.clone();
        match settings
            .ad_block_exceptions
            .iter()
            .position(|known| *known == site)
        {
            Some(index) => {
                settings.ad_block_exceptions.remove(index);
            }
            None => settings.ad_block_exceptions.push(site),
        }
        self.reload_when_filtered = self.tabs.active_id();
        self.save_settings(settings)
    }
}
