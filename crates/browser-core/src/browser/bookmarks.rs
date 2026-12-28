use browser_store::{BookmarkId, RootFolder, now_ms};

use super::{Browser, Result};

impl Browser {
    pub(super) fn reload_bookmarks_bar(&mut self) -> Result {
        self.bookmarks_bar = self.profile.store.bookmarks_in(RootFolder::Bar.id())?;
        Ok(())
    }

    pub(super) fn bookmarks_changed(&mut self) -> Result {
        self.revisions.bookmarks += 1;
        self.reload_bookmarks_bar()
    }

    pub(super) fn toggle_bookmark(&mut self) -> Result {
        let Some(tab) = self.tabs.active() else {
            return Ok(());
        };
        let Some(url) = tab.location.web_url() else {
            return Ok(());
        };
        let store = &self.profile.store;
        match store.find_bookmark(url)? {
            Some(id) => store.remove_bookmark(id)?,
            None => {
                store.add_bookmark(RootFolder::Bar.id(), &tab.title, Some(url), now_ms())?;
                if let Some(favicon) = &tab.favicon {
                    store.save_favicon(url, favicon)?;
                }
            }
        }
        self.bookmarks_changed()
    }

    pub(super) fn open_bookmark_folder(&mut self, id: BookmarkId) -> Result {
        let bookmarks = self.profile.store.bookmarks_in(id)?;
        self.open_all(bookmarks.into_iter().filter_map(|bookmark| bookmark.url))
    }
}
