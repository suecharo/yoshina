//! 入力先 1 つぶんの入力の状態と、key の動き。

use crate::composition::Composition;
use crate::key::{Key, KeyEvent};

/// key を 1 つ処理した結果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    /// yoshina が key を処理したか。処理しなかった key は、入力先の app に渡す。
    pub handled: bool,
    /// 確定する文字。確定しないときは空である。
    pub commit: String,
    /// 下線付きで表示する文字。
    pub preedit: String,
    /// `preedit` の中の cursor の位置。先頭から数えた文字の数である。
    pub cursor: usize,
}

/// 入力先 1 つぶんの入力の状態。
#[derive(Debug, Clone, Default)]
pub struct Session {
    composition: Composition,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// key を 1 つ処理する。
    pub fn handle_key(&mut self, event: KeyEvent) -> Response {
        let modifiers = event.modifiers;
        if modifiers.command {
            return self.response(false, String::new());
        }
        // 文字を入れる key のほかは、修飾 key を押すと、表に無い key になる。
        let key = match event.key {
            Key::Char(c) if c.is_ascii_graphic() && !modifiers.control && !modifiers.option => {
                Key::Char(c)
            }
            Key::Char(_) => Key::Other,
            _ if modifiers.shift || modifiers.control || modifiers.option => Key::Other,
            key => key,
        };

        if self.composition.is_empty() {
            return match key {
                Key::Char(c) => {
                    self.composition.insert(c);
                    self.response(true, String::new())
                }
                _ => self.response(false, String::new()),
            };
        }

        let mut commit = String::new();
        match key {
            Key::Char(c) => self.composition.insert(c),
            Key::Enter => {
                commit = self.composition.committed();
                self.composition.clear();
            }
            Key::Escape => self.composition.clear(),
            Key::Backspace => self.composition.backspace(),
            Key::Left => self.composition.move_left(),
            Key::Right => self.composition.move_right(),
            Key::Space | Key::Other => {}
        }
        self.response(true, commit)
    }

    /// 入力中の読みを確定する。入力先が変わるときと、入力ソースが切り替わるときに呼ぶ。
    pub fn commit(&mut self) -> Response {
        let commit = self.composition.committed();
        self.composition.clear();
        self.response(true, commit)
    }

    fn response(&self, handled: bool, commit: String) -> Response {
        Response {
            handled,
            commit,
            preedit: self.composition.text(),
            cursor: self.composition.cursor(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Modifiers;
    use proptest::prelude::*;

    const SPECIAL_KEYS: [Key; 7] = [
        Key::Space,
        Key::Enter,
        Key::Escape,
        Key::Backspace,
        Key::Left,
        Key::Right,
        Key::Other,
    ];

    fn press(session: &mut Session, key: Key) -> Response {
        session.handle_key(KeyEvent::plain(key))
    }

    fn type_keys(session: &mut Session, keys: &str) -> Response {
        let mut last = Response::default();
        for c in keys.chars() {
            last = press(session, Key::Char(c));
        }
        last
    }

    fn typed(keys: &str) -> Session {
        let mut session = Session::new();
        type_keys(&mut session, keys);
        session
    }

    fn with(key: Key, change: impl FnOnce(&mut Modifiers)) -> KeyEvent {
        let mut modifiers = Modifiers::default();
        change(&mut modifiers);
        KeyEvent { key, modifiers }
    }

    fn shown(preedit: &str, cursor: usize) -> Response {
        Response {
            handled: true,
            commit: String::new(),
            preedit: preedit.to_string(),
            cursor,
        }
    }

    #[test]
    fn empty_reading_passes_special_keys_to_the_app() {
        let mut session = Session::new();
        for key in SPECIAL_KEYS {
            assert_eq!(press(&mut session, key), Response::default(), "{key:?}");
        }
    }

    #[test]
    fn empty_reading_starts_with_letters_digits_and_symbols() {
        assert_eq!(type_keys(&mut Session::new(), "k"), shown("ｋ", 1));
        assert_eq!(type_keys(&mut Session::new(), "1"), shown("1", 1));
        assert_eq!(type_keys(&mut Session::new(), ","), shown("、", 1));
        assert_eq!(type_keys(&mut Session::new(), "("), shown("（", 1));
        assert_eq!(type_keys(&mut Session::new(), "S"), shown("S", 1));
    }

    #[test]
    fn letters_become_underlined_hiragana() {
        assert_eq!(type_keys(&mut Session::new(), "kyou"), shown("きょう", 3));
    }

    #[test]
    fn enter_commits_the_reading() {
        let mut session = typed("kyouhakan");
        assert_eq!(
            press(&mut session, Key::Enter),
            Response {
                handled: true,
                commit: "きょうはかん".to_string(),
                preedit: String::new(),
                cursor: 0,
            }
        );
        // 確定した後は、読みが空に戻る。
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    #[test]
    fn escape_discards_the_reading() {
        let mut session = typed("kyou");
        assert_eq!(press(&mut session, Key::Escape), shown("", 0));
        assert_eq!(press(&mut session, Key::Escape), Response::default());
    }

    #[test]
    fn backspace_removes_one_character_and_ends_at_empty() {
        let mut session = typed("ka");
        assert_eq!(press(&mut session, Key::Backspace), shown("", 0));
        assert_eq!(press(&mut session, Key::Backspace), Response::default());

        let mut session = typed("kyo");
        assert_eq!(press(&mut session, Key::Backspace), shown("き", 1));
    }

    #[test]
    fn arrows_move_the_cursor_inside_the_reading() {
        let mut session = typed("aiu");
        assert_eq!(press(&mut session, Key::Left), shown("あいう", 2));
        assert_eq!(press(&mut session, Key::Left), shown("あいう", 1));
        assert_eq!(type_keys(&mut session, "ka"), shown("あかいう", 2));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 3));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 4));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 4));
    }

    #[test]
    fn keys_outside_the_table_do_nothing_while_typing() {
        let mut session = typed("ka");
        let unchanged = shown("か", 1);
        assert_eq!(press(&mut session, Key::Space), unchanged);
        assert_eq!(press(&mut session, Key::Other), unchanged);
        for key in SPECIAL_KEYS {
            for event in [
                with(key, |m| m.shift = true),
                with(key, |m| m.control = true),
                with(key, |m| m.option = true),
            ] {
                assert_eq!(session.handle_key(event), unchanged, "{event:?}");
            }
        }
        assert_eq!(
            session.handle_key(with(Key::Char('h'), |m| m.control = true)),
            unchanged
        );
        assert_eq!(
            session.handle_key(with(Key::Char('a'), |m| m.option = true)),
            unchanged
        );
        assert_eq!(press(&mut session, Key::Char('å')), unchanged);
        assert_eq!(press(&mut session, Key::Char('あ')), unchanged);
        assert_eq!(press(&mut session, Key::Char('\u{8}')), unchanged);
    }

    #[test]
    fn modified_keys_pass_to_the_app_when_the_reading_is_empty() {
        let mut session = Session::new();
        for event in [
            with(Key::Char('h'), |m| m.control = true),
            with(Key::Char('a'), |m| m.option = true),
            with(Key::Space, |m| m.shift = true),
            with(Key::Enter, |m| m.shift = true),
            KeyEvent::plain(Key::Char('å')),
            KeyEvent::plain(Key::Char('\u{8}')),
            KeyEvent::plain(Key::Char(' ')),
        ] {
            assert_eq!(session.handle_key(event), Response::default(), "{event:?}");
        }
    }

    #[test]
    fn command_keys_always_pass_to_the_app() {
        let mut session = Session::new();
        let event = with(Key::Char('v'), |m| m.command = true);
        assert_eq!(session.handle_key(event), Response::default());

        let mut session = typed("ka");
        let unhandled = Response {
            handled: false,
            ..shown("か", 1)
        };
        for key in SPECIAL_KEYS
            .into_iter()
            .chain([Key::Char('v'), Key::Char('A')])
        {
            assert_eq!(
                session.handle_key(with(key, |m| m.command = true)),
                unhandled
            );
            let event = with(key, |m| {
                m.command = true;
                m.shift = true;
            });
            assert_eq!(session.handle_key(event), unhandled);
        }
    }

    #[test]
    fn shifted_letters_are_typed_halfwidth() {
        let mut session = Session::new();
        // shift を押しながら打った英字と記号は、大文字と記号の文字として届く。
        for c in "PCwo".chars() {
            let event = with(Key::Char(c), |m| m.shift = c.is_ascii_uppercase());
            session.handle_key(event);
        }
        assert_eq!(
            session.handle_key(with(Key::Char('!'), |m| m.shift = true)),
            shown("PCを！", 4)
        );
    }

    #[test]
    fn commit_commits_the_reading_and_empties_it() {
        let mut session = typed("kan");
        assert_eq!(
            session.commit(),
            Response {
                handled: true,
                commit: "かん".to_string(),
                preedit: String::new(),
                cursor: 0,
            }
        );
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    fn any_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            8 => any::<char>().prop_map(Key::Char),
            20 => proptest::char::range('!', '~').prop_map(Key::Char),
            1 => Just(Key::Space),
            2 => Just(Key::Enter),
            1 => Just(Key::Escape),
            3 => Just(Key::Backspace),
            2 => Just(Key::Left),
            2 => Just(Key::Right),
            1 => Just(Key::Other),
        ]
    }

    fn any_event() -> impl Strategy<Value = KeyEvent> {
        (any_key(), 0u8..16, any::<bool>()).prop_map(|(key, bits, modified)| KeyEvent {
            key,
            modifiers: if modified {
                Modifiers {
                    shift: bits & 1 != 0,
                    control: bits & 2 != 0,
                    option: bits & 4 != 0,
                    command: bits & 8 != 0,
                }
            } else {
                Modifiers::default()
            },
        })
    }

    proptest! {
        #[test]
        fn any_keys_keep_the_response_consistent(
            events in proptest::collection::vec(any_event(), 0..80)
        ) {
            let mut session = Session::new();
            let mut before = Response::default();
            for event in events {
                let response = session.handle_key(event);
                prop_assert!(response.cursor <= response.preedit.chars().count());
                if !response.handled {
                    // 処理しなかった key は、表示も確定も変えない。
                    prop_assert_eq!(&response.commit, "");
                    prop_assert_eq!(&response.preedit, &before.preedit);
                    prop_assert_eq!(response.cursor, before.cursor);
                }
                if before.preedit.is_empty() {
                    // 読みが空のときは、文字を入れる key だけを処理する。
                    prop_assert_eq!(response.handled, !response.preedit.is_empty());
                    prop_assert_eq!(&response.commit, "");
                } else {
                    prop_assert_eq!(response.handled, !event.modifiers.command);
                }
                if !response.commit.is_empty() {
                    prop_assert_eq!(&response.preedit, "");
                    prop_assert_eq!(
                        response.commit.chars().count(),
                        before.preedit.chars().count()
                    );
                }
                before = response;
            }
        }

        #[test]
        fn enter_commits_what_was_shown_when_nothing_is_pending(keys in "[a-z]{0,20}") {
            let mut session = Session::new();
            let shown = type_keys(&mut session, &keys).preedit;
            let committed = press(&mut session, Key::Enter).commit;
            if !shown.chars().any(|c| ('ａ'..='ｚ').contains(&c)) {
                prop_assert_eq!(committed, shown);
            }
        }
    }
}
