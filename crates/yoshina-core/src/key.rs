//! 変換の本体が受け取る key。OS の key の値は扱わない。

/// key の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// 文字を入れる key。
    Char(char),
    Space,
    Tab,
    Enter,
    Escape,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    /// 上のどれでもない key。
    Other,
}

/// key と一緒に押されていた修飾 key。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub option: bool,
    pub command: bool,
}

/// key を 1 回打ったこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    /// 修飾 key を押さずに打った key。
    pub fn plain(key: Key) -> Self {
        KeyEvent {
            key,
            modifiers: Modifiers::default(),
        }
    }
}
