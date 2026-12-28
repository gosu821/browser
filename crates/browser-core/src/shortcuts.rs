use browser_engine::{Key, KeyChord};

use crate::{Command, InternalPage};

const fn ctrl(key: Key) -> KeyChord {
    KeyChord {
        ctrl: true,
        shift: false,
        alt: false,
        key,
    }
}

const fn ctrl_shift(key: Key) -> KeyChord {
    KeyChord {
        ctrl: true,
        shift: true,
        alt: false,
        key,
    }
}

const fn alt(key: Key) -> KeyChord {
    KeyChord {
        ctrl: false,
        shift: false,
        alt: true,
        key,
    }
}

const fn plain(key: Key) -> KeyChord {
    KeyChord {
        ctrl: false,
        shift: false,
        alt: false,
        key,
    }
}

/// Phím tắt theo Chrome. Trả về `None` thì phím được chuyển cho trang web.
pub fn command_for(chord: KeyChord) -> Option<Command> {
    use Command::*;

    let open = |page| OpenPage { page };
    let command = match chord {
        c if c == ctrl(Key::Char('T')) => NewTab,
        c if c == ctrl_shift(Key::Char('N')) => NewIncognitoWindow,
        c if c == ctrl(Key::Char('W')) || c == ctrl(Key::Function(4)) => CloseTab { tab: None },
        c if c == ctrl_shift(Key::Char('W')) => CloseWindow,
        c if c == ctrl_shift(Key::Char('T')) => ReopenClosedTab,
        c if c == ctrl(Key::Tab) || c == ctrl(Key::PageDown) => ActivateNextTab,
        c if c == ctrl_shift(Key::Tab) || c == ctrl(Key::PageUp) => ActivatePreviousTab,
        c if c == ctrl(Key::Char('9')) => ActivateLastTab,
        KeyChord {
            ctrl: true,
            shift: false,
            alt: false,
            key: Key::Char(digit @ '1'..='8'),
        } => ActivateTabAt {
            index: digit as usize - '1' as usize,
        },
        c if c == ctrl(Key::Char('L'))
            || c == ctrl(Key::Char('K'))
            || c == alt(Key::Char('D'))
            || c == plain(Key::Function(6)) =>
        {
            FocusOmnibox
        }
        c if c == ctrl(Key::Char('R')) || c == plain(Key::Function(5)) => Reload {
            tab: None,
            bypass_cache: false,
        },
        c if c == ctrl_shift(Key::Char('R')) || c == ctrl(Key::Function(5)) => Reload {
            tab: None,
            bypass_cache: true,
        },
        c if c == alt(Key::Left) => GoBack,
        c if c == alt(Key::Right) => GoForward,
        c if c == plain(Key::Function(12)) || c == ctrl_shift(Key::Char('I')) => ToggleDevtools,
        c if c == plain(Key::Function(11)) => ToggleFullscreen,
        c if c == ctrl(Key::Char('P')) => Print,
        c if c == ctrl(Key::Char('=')) || c == ctrl_shift(Key::Char('=')) => ZoomIn,
        c if c == ctrl(Key::Char('-')) || c == ctrl_shift(Key::Char('-')) => ZoomOut,
        c if c == ctrl(Key::Char('0')) => ResetZoom,
        c if c == ctrl(Key::Char('D')) => ToggleBookmark,
        c if c == ctrl_shift(Key::Char('B')) => ToggleBookmarksBar,
        c if c == ctrl_shift(Key::Char('O')) => open(InternalPage::Bookmarks),
        c if c == ctrl(Key::Char('H')) => open(InternalPage::History),
        c if c == ctrl(Key::Char('J')) => open(InternalPage::Downloads),
        c if c == ctrl(Key::Char(',')) => open(InternalPage::Settings),
        _ => return None,
    };
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_shortcuts_map_to_commands() {
        assert_eq!(command_for(ctrl(Key::Char('T'))), Some(Command::NewTab));
        assert_eq!(
            command_for(ctrl(Key::Char('W'))),
            Some(Command::CloseTab { tab: None })
        );
        assert_eq!(
            command_for(plain(Key::Function(12))),
            Some(Command::ToggleDevtools)
        );
        assert_eq!(
            command_for(ctrl_shift(Key::Char('T'))),
            Some(Command::ReopenClosedTab)
        );
        assert_eq!(
            command_for(ctrl(Key::Char('L'))),
            Some(Command::FocusOmnibox)
        );
        assert_eq!(
            command_for(ctrl(Key::Char('3'))),
            Some(Command::ActivateTabAt { index: 2 })
        );
        assert_eq!(
            command_for(ctrl(Key::Char('9'))),
            Some(Command::ActivateLastTab)
        );
    }

    #[test]
    fn page_shortcuts_are_left_alone() {
        for chord in [
            ctrl(Key::Char('C')),
            ctrl(Key::Char('V')),
            plain(Key::Char('T')),
            plain(Key::Left),
            plain(Key::Tab),
        ] {
            assert_eq!(command_for(chord), None);
        }
    }
}
