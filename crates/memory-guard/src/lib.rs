//! Ba cơ chế giữ mức dùng RAM thấp:
//!
//! - [`SuspensionPolicy`] quyết định tab nào được ngủ đông để giải phóng tiến trình của nó.
//! - [`BlockRules`] chặn quảng cáo và mã theo dõi trước khi chúng kịp tải vào bộ nhớ.
//! - [`sample_memory`] đo RAM thật của từng tab và của cả trình duyệt.

mod lists;
mod memory;
mod rules;
mod suspension;

pub use lists::{FILTER_LISTS, FilterList, FilterLists, ListError};
pub use memory::{MemorySample, sample_memory};
pub use rules::{BlockRules, RuleFormat};
pub use suspension::{SuspensionPolicy, TabActivity, restore_scroll_script};
