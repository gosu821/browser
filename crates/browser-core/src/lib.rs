//! Lõi trình duyệt, không phụ thuộc vào cách vẽ giao diện.
//!
//! [`Browser`] giữ toàn bộ trạng thái và chỉ chạy trên luồng giao diện. Nó nhận
//! [`Command`] (việc người dùng yêu cầu) cùng [`CoreEvent`] (việc xảy ra ở nơi khác), rồi
//! trả ra trạng thái để vẽ qua [`Browser::sections`] và các [`Effect`] cần tới cửa sổ.

mod browser;
mod command;
mod downloads;
mod error;
mod event;
mod http;
mod omnibox;
mod page;
mod profile;
mod query;
mod session;
mod shortcuts;
mod single_instance;
mod tabs;

pub use browser_store::{AddressProfile, BookmarkId, BookmarkNode, LoginSummary};

pub use browser::{Browser, BrowserParts, ContentArea};
pub use command::{Command, Disposition};
pub use downloads::DownloadRouter;
pub use error::CoreError;
pub use event::{CoreEvent, CoreSink, Effect};
pub use http::Http;
pub use omnibox::{SearchContext, Suggestion, SuggestionKind};
pub use page::{InternalPage, Location};
pub use profile::{DATA_DIR_VARIABLE, Profile, ProfilePaths};
pub use query::Query;
pub use session::Session;
pub use shortcuts::command_for;
pub use single_instance::hand_over;
pub use tabs::{SavedTab, Tab, TabId, TabManager};

/// Tên hiển thị; cũng là tên thư mục dữ liệu.
pub const PRODUCT_NAME: &str = "Oxide";
