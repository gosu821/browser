use std::rc::Rc;

/// Phím chính của một tổ hợp phím tắt, đã chuẩn hóa giữa các hệ điều hành.
///
/// Chữ cái luôn viết hoa; phím `+`/`=` (kể cả trên bàn phím số) đều là `Char('=')`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Function(u8),
    Tab,
    Left,
    Right,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    /// Ctrl trên Windows/Linux, Cmd trên macOS.
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

/// Được gọi trước khi trang web nhận phím; trả về `true` để nuốt phím.
pub type AcceleratorHandler = Rc<dyn Fn(KeyChord) -> bool>;
