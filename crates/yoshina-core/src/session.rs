//! 入力先 1 つぶんの入力の状態と、key の動き。

use std::ops::Range;

use crate::composition::Composition;
use crate::convert::{CANDIDATE_COUNT, candidates, convert};
use crate::key::{Key, KeyEvent};
use crate::model::{Model, context_tail};

/// key を 1 つ処理した結果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    /// yoshina が key を処理したか。処理しなかった key は、入力先の app に渡す。
    pub handled: bool,
    /// 確定する文字。確定しないときは空である。
    pub commit: String,
    /// 下線付きで表示する文字。入力中は読みで、変換中は表記である。
    pub preedit: String,
    /// `preedit` の中の cursor の位置。先頭から数えた文字の数である。
    pub cursor: usize,
    /// `preedit` の中の、選ばれている文節の範囲。先頭から数えた文字の数である。入力中は `None` である。
    pub selected: Option<Range<usize>>,
    /// 候補の一覧。一覧を表示しないときは空である。
    pub candidates: Vec<String>,
    /// `candidates` の中の、選ばれている候補の位置。
    pub candidate: usize,
}

/// 変換中の表記と候補。
#[derive(Debug, Clone)]
struct Conversion {
    /// 候補。先頭は、変換で最初に表示した表記である。候補の一覧を作る前は、先頭の 1 つだけを持つ。
    candidates: Vec<String>,
    /// 選ばれている候補の位置。
    selected: usize,
    /// 候補の一覧を作って、表示しているか。
    listed: bool,
}

impl Conversion {
    fn surface(&self) -> &str {
        &self.candidates[self.selected]
    }
}

/// 修飾 key と合わせて読んだ key。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Char(char),
    Space,
    ShiftSpace,
    Enter,
    Escape,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    /// key の表に無い key。
    Other,
}

impl Input {
    /// 文字を入れる key と shift+space のほかは、修飾 key を押すと、表に無い key になる。
    fn read(event: KeyEvent) -> Self {
        let modifiers = event.modifiers;
        let control_or_option = modifiers.control || modifiers.option;
        match event.key {
            Key::Char(c) if c.is_ascii_graphic() && !control_or_option => Input::Char(c),
            Key::Space if modifiers.shift && !control_or_option => Input::ShiftSpace,
            _ if modifiers.shift || control_or_option => Input::Other,
            Key::Char(_) | Key::Other => Input::Other,
            Key::Space => Input::Space,
            Key::Enter => Input::Enter,
            Key::Escape => Input::Escape,
            Key::Backspace => Input::Backspace,
            Key::Left => Input::Left,
            Key::Right => Input::Right,
            Key::Up => Input::Up,
            Key::Down => Input::Down,
        }
    }
}

/// 入力先 1 つぶんの入力の状態。
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// 読み。変換中も、変換する前のまま持つ。
    composition: Composition,
    /// 変換中の表記と候補。入力中は `None` である。
    conversion: Option<Conversion>,
    /// 直前の文。同じ入力先に確定した表記をつないだものの、末尾の部分である。
    context: String,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// key を 1 つ処理する。変換するときと、候補を作るときに、`model` に読みを渡す。
    pub fn handle_key(&mut self, event: KeyEvent, model: &mut dyn Model) -> Response {
        if event.modifiers.command {
            self.passed_to_app(event);
            return self.response(false, String::new());
        }
        let input = Input::read(event);

        if self.conversion.is_some() {
            return self.handle_converting(input, model);
        }
        if self.composition.is_empty() {
            return match input {
                Input::Char(c) => {
                    self.composition.insert(c);
                    self.response(true, String::new())
                }
                _ => {
                    self.passed_to_app(event);
                    self.response(false, String::new())
                }
            };
        }

        let mut commit = String::new();
        match input {
            Input::Char(c) => self.composition.insert(c),
            Input::Space => {
                let reading = self.composition.committed();
                self.conversion = Some(Conversion {
                    candidates: vec![convert(model, &self.context, &reading)],
                    selected: 0,
                    listed: false,
                });
            }
            Input::Enter => {
                commit = self.composition.committed();
                self.composition.clear();
                self.add_context(&commit);
            }
            Input::Escape => self.composition.clear(),
            Input::Backspace => self.composition.backspace(),
            Input::Left => self.composition.move_left(),
            Input::Right => self.composition.move_right(),
            Input::ShiftSpace | Input::Up | Input::Down | Input::Other => {}
        }
        self.response(true, commit)
    }

    /// 変換中の key を処理する。
    fn handle_converting(&mut self, input: Input, model: &mut dyn Model) -> Response {
        let mut commit = String::new();
        match input {
            Input::Enter => commit = self.commit_conversion(),
            Input::Escape | Input::Backspace => self.conversion = None,
            Input::Char(c) => {
                commit = self.commit_conversion();
                self.composition.insert(c);
            }
            Input::Space | Input::Down => self.select_candidate(model, true),
            Input::ShiftSpace | Input::Up => self.select_candidate(model, false),
            Input::Left | Input::Right | Input::Other => {}
        }
        self.response(true, commit)
    }

    /// 次の候補か、前の候補を選ぶ。候補の一覧は、最初に選ぶときに作る。
    ///
    /// 末尾の候補の次は、先頭の候補である。先頭の候補の前は、末尾の候補である。
    fn select_candidate(&mut self, model: &mut dyn Model, forward: bool) {
        let Some(conversion) = &mut self.conversion else {
            return;
        };
        if !conversion.listed {
            let reading = self.composition.committed();
            let first = conversion.surface().to_owned();
            conversion.candidates =
                candidates(model, &self.context, &reading, &first, CANDIDATE_COUNT);
            conversion.selected = 0;
            conversion.listed = true;
        }
        let count = conversion.candidates.len();
        let step = if forward { 1 } else { count - 1 };
        conversion.selected = (conversion.selected + step) % count;
    }

    /// 変換中の表記を確定して、読みを空にする。確定した表記を返す。
    fn commit_conversion(&mut self) -> String {
        let surface = match self.conversion.take() {
            Some(conversion) => conversion.surface().to_owned(),
            None => String::new(),
        };
        self.composition.clear();
        self.add_context(&surface);
        surface
    }

    /// 表示されている文字を確定して、直前の文を空にする。入力先が変わるときと、入力ソースが切り替わるときに呼ぶ。
    pub fn commit(&mut self) -> Response {
        let commit = match self.conversion.take() {
            Some(conversion) => conversion.surface().to_owned(),
            None => self.composition.committed(),
        };
        self.composition.clear();
        self.context.clear();
        self.response(true, commit)
    }

    /// 確定した文字を、直前の文の後ろに足す。
    fn add_context(&mut self, text: &str) {
        self.context.push_str(text);
        self.context = context_tail(&self.context).to_owned();
    }

    /// 入力先の app に渡す key に合わせて、直前の文を変える。
    ///
    /// 入力先の cursor の左にある文字が、直前の文と合わなくなる key では、直前の文を空にする。
    fn passed_to_app(&mut self, event: KeyEvent) {
        let modifiers = event.modifiers;
        let modified = modifiers.control || modifiers.option || modifiers.command;
        match event.key {
            Key::Backspace if !modified => {
                self.context.pop();
            }
            Key::Enter | Key::Space if !modified => {}
            _ => self.context.clear(),
        }
    }

    fn response(&self, handled: bool, commit: String) -> Response {
        match &self.conversion {
            Some(conversion) => {
                let surface = conversion.surface();
                let length = surface.chars().count();
                Response {
                    handled,
                    commit,
                    preedit: surface.to_owned(),
                    cursor: length,
                    selected: Some(0..length),
                    candidates: if conversion.listed {
                        conversion.candidates.clone()
                    } else {
                        Vec::new()
                    },
                    candidate: conversion.selected,
                }
            }
            None => Response {
                handled,
                commit,
                preedit: self.composition.text(),
                cursor: self.composition.cursor(),
                ..Response::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::CANDIDATE_COUNT;
    use crate::kana::to_katakana;
    use crate::key::Modifiers;
    use crate::model::testing::{Fake, replace_words};
    use crate::model::{CONTEXT_CHARS, ModelError, NoModel};
    use proptest::prelude::*;

    const SPECIAL_KEYS: [Key; 9] = [
        Key::Space,
        Key::Enter,
        Key::Escape,
        Key::Backspace,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Other,
    ];

    /// 読みをカタカナにして返す test 用の model。
    fn katakana() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| Ok(to_katakana(reading)))
    }

    /// 読みの中の語を、`words` の表記に置き換える test 用の model。
    fn words(
        words: &'static [(&'static str, &'static str)],
    ) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(move |_, reading| Ok(replace_words(reading, words)))
    }

    /// 読みをそのまま返す model で、key を 1 つ処理する。
    fn send(session: &mut Session, event: KeyEvent) -> Response {
        session.handle_key(event, &mut NoModel)
    }

    fn press(session: &mut Session, key: Key) -> Response {
        send(session, KeyEvent::plain(key))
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
            preedit: preedit.to_string(),
            cursor,
            ..Response::default()
        }
    }

    /// 候補の一覧を表示している変換中の表示。`index` の位置の候補が選ばれている。
    fn listed(candidates: &[&str], index: usize) -> Response {
        Response {
            candidates: candidates.iter().map(|&c| c.to_owned()).collect(),
            candidate: index,
            ..converted(candidates[index])
        }
    }

    /// 変換中の表示。表記の全体が選ばれていて、cursor は末尾にある。
    fn converted(surface: &str) -> Response {
        let length = surface.chars().count();
        Response {
            selected: Some(0..length),
            ..shown(surface, length)
        }
    }

    fn committed(commit: &str) -> Response {
        Response {
            commit: commit.to_string(),
            ..shown("", 0)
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
        assert_eq!(press(&mut session, Key::Enter), committed("きょうはかん"));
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
        for key in [Key::Other, Key::Up, Key::Down] {
            assert_eq!(press(&mut session, key), unchanged, "{key:?}");
        }
        for key in SPECIAL_KEYS {
            for event in [
                with(key, |m| m.shift = true),
                with(key, |m| m.control = true),
                with(key, |m| m.option = true),
            ] {
                assert_eq!(send(&mut session, event), unchanged, "{event:?}");
            }
        }
        assert_eq!(
            send(&mut session, with(Key::Char('h'), |m| m.control = true)),
            unchanged
        );
        assert_eq!(
            send(&mut session, with(Key::Char('a'), |m| m.option = true)),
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
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
        }
    }

    #[test]
    fn command_keys_always_pass_to_the_app() {
        let mut session = Session::new();
        let event = with(Key::Char('v'), |m| m.command = true);
        assert_eq!(send(&mut session, event), Response::default());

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
                send(&mut session, with(key, |m| m.command = true)),
                unhandled
            );
            let event = with(key, |m| {
                m.command = true;
                m.shift = true;
            });
            assert_eq!(send(&mut session, event), unhandled);
        }
    }

    #[test]
    fn shifted_letters_are_typed_halfwidth() {
        let mut session = Session::new();
        // shift を押しながら打った英字と記号は、大文字と記号の文字として届く。
        for c in "PCwo".chars() {
            let event = with(Key::Char(c), |m| m.shift = c.is_ascii_uppercase());
            send(&mut session, event);
        }
        assert_eq!(
            send(&mut session, with(Key::Char('!'), |m| m.shift = true)),
            shown("PCを！", 4)
        );
    }

    #[test]
    fn commit_commits_the_reading_and_empties_it() {
        let mut session = typed("kan");
        assert_eq!(session.commit(), committed("かん"));
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    fn any_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            8 => any::<char>().prop_map(Key::Char),
            20 => proptest::char::range('!', '~').prop_map(Key::Char),
            3 => Just(Key::Space),
            1 => Just(Key::Up),
            1 => Just(Key::Down),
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

    #[test]
    fn space_converts_the_whole_reading() {
        let mut session = typed("kyoutodehataraku");
        let mut model = words(&[("きょうと", "京都"), ("はたらく", "働く")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("京都で働く")
        );
        assert_eq!(
            model.calls,
            [(String::new(), "きょうとではたらく".to_owned())]
        );
    }

    #[test]
    fn space_converts_the_trailing_n_as_hiragana_n() {
        let mut session = typed("kan");
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("カン")
        );
        assert_eq!(model.calls[0].1, "かん");
    }

    #[test]
    fn space_without_a_model_shows_the_reading_as_converted() {
        let mut session = typed("kyou100");
        assert_eq!(press(&mut session, Key::Space), converted("きょう100"));
    }

    #[test]
    fn space_on_an_empty_reading_passes_to_the_app() {
        let mut session = Session::new();
        let mut model = katakana();
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response, Response::default());
        assert!(model.calls.is_empty());
    }

    #[test]
    fn shifted_space_does_not_convert_while_typing() {
        let mut session = typed("ka");
        let mut model = katakana();
        let event = with(Key::Space, |m| m.shift = true);
        assert_eq!(session.handle_key(event, &mut model), shown("か", 1));
        assert!(model.calls.is_empty());
    }

    /// 「きょう」を打って、カタカナにする model で変換した状態。
    fn converting() -> Session {
        let mut session = typed("kyou");
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut katakana()),
            converted("キョウ")
        );
        session
    }

    #[test]
    fn converting_enter_commits_the_surface() {
        let mut session = converting();
        assert_eq!(press(&mut session, Key::Enter), committed("キョウ"));
        // 確定した後は、読みが空に戻る。
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    #[test]
    fn converting_escape_and_backspace_return_to_the_reading() {
        for key in [Key::Escape, Key::Backspace] {
            let mut session = converting();
            assert_eq!(press(&mut session, key), shown("きょう", 3), "{key:?}");
            // 入力中に戻った後は、読みを直せる。
            assert_eq!(press(&mut session, Key::Backspace), shown("きょ", 2));
            assert_eq!(type_keys(&mut session, "u"), shown("きょう", 3));
        }
    }

    #[test]
    fn converting_escape_keeps_the_cursor_and_pending_letters() {
        let mut session = typed("aiun");
        press(&mut session, Key::Left);
        press(&mut session, Key::Left);
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("アイウン")
        );
        assert_eq!(press(&mut session, Key::Escape), shown("あいうｎ", 2));
    }

    #[test]
    fn converting_character_commits_the_surface_and_starts_the_next_reading() {
        let mut session = converting();
        assert_eq!(
            press(&mut session, Key::Char('h')),
            Response {
                commit: "キョウ".to_string(),
                ..shown("ｈ", 1)
            }
        );
        assert_eq!(type_keys(&mut session, "a"), shown("は", 1));

        let mut session = converting();
        assert_eq!(
            press(&mut session, Key::Char('1')),
            Response {
                commit: "キョウ".to_string(),
                ..shown("1", 1)
            }
        );
        let mut session = converting();
        assert_eq!(
            send(&mut session, with(Key::Char('S'), |m| m.shift = true)),
            Response {
                commit: "キョウ".to_string(),
                ..shown("S", 1)
            }
        );
    }

    #[test]
    fn converting_other_keys_do_nothing() {
        let mut session = converting();
        let unchanged = converted("キョウ");
        let mut model = katakana();
        for key in [Key::Left, Key::Right, Key::Other] {
            let response = session.handle_key(KeyEvent::plain(key), &mut model);
            assert_eq!(response, unchanged, "{key:?}");
        }
        for key in SPECIAL_KEYS {
            for event in [
                with(key, |m| m.control = true),
                with(key, |m| m.option = true),
                with(key, |m| {
                    m.shift = true;
                    m.control = true;
                }),
            ] {
                assert_eq!(
                    session.handle_key(event, &mut model),
                    unchanged,
                    "{event:?}"
                );
            }
            if key != Key::Space {
                let event = with(key, |m| m.shift = true);
                assert_eq!(
                    session.handle_key(event, &mut model),
                    unchanged,
                    "{event:?}"
                );
            }
        }
        let event = with(Key::Char('h'), |m| m.control = true);
        assert_eq!(session.handle_key(event, &mut model), unchanged);
        assert_eq!(press(&mut session, Key::Char('あ')), unchanged);
        assert!(model.calls.is_empty());
        assert!(model.list_calls.is_empty());
    }

    const KINOU: [&str; 5] = ["昨日", "機能", "帰納", "きのう", "キノウ"];

    /// 「きのう」を「昨日」に変換し、候補に「昨日」「機能」「帰納」を返す test 用の model。
    fn kinou_model() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        words(&[("きのう", "昨日")]).listing(&["昨日", "機能", "帰納"])
    }

    /// 「きのう」を打って、「昨日」に変換した状態。
    fn kinou() -> Session {
        let mut session = typed("kinou");
        let mut model = kinou_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("昨日")
        );
        // 変換のときには、候補を作らない。
        assert!(model.list_calls.is_empty());
        session
    }

    fn next(session: &mut Session) -> Response {
        session.handle_key(KeyEvent::plain(Key::Space), &mut kinou_model())
    }

    fn previous(session: &mut Session) -> Response {
        session.handle_key(with(Key::Space, |m| m.shift = true), &mut kinou_model())
    }

    #[test]
    fn second_space_lists_the_candidates_and_selects_the_second() {
        let mut session = kinou();
        let mut model = kinou_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            listed(&KINOU, 1)
        );
        assert_eq!(
            model.list_calls,
            [(String::new(), "きのう".to_owned(), CANDIDATE_COUNT)]
        );
        assert!(model.calls.is_empty());
    }

    #[test]
    fn space_selects_the_next_candidate_and_returns_to_the_first() {
        let mut session = kinou();
        for index in [1, 2, 3, 4, 0, 1] {
            assert_eq!(next(&mut session), listed(&KINOU, index));
        }
    }

    #[test]
    fn shifted_space_selects_the_previous_candidate_and_returns_to_the_last() {
        let mut session = kinou();
        for index in [4, 3, 2, 1, 0, 4] {
            assert_eq!(previous(&mut session), listed(&KINOU, index));
        }
        assert_eq!(next(&mut session), listed(&KINOU, 0));
    }

    #[test]
    fn down_and_up_arrows_select_candidates_like_space() {
        let mut session = kinou();
        let mut model = kinou_model();
        let mut press_with = |key| session.handle_key(KeyEvent::plain(key), &mut model);
        assert_eq!(press_with(Key::Down), listed(&KINOU, 1));
        assert_eq!(press_with(Key::Down), listed(&KINOU, 2));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 1));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 0));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 4));
        // 候補は、一覧を最初に表示するときに 1 回だけ作る。
        assert_eq!(model.list_calls.len(), 1);
    }

    #[test]
    fn candidates_are_made_with_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kinou");
        let mut model = kinou_model();
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            model.list_calls,
            [(
                "昨日の会議で".to_owned(),
                "きのう".to_owned(),
                CANDIDATE_COUNT
            )]
        );
    }

    #[test]
    fn enter_commits_the_selected_candidate() {
        let mut session = kinou();
        next(&mut session);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
        // 選んで確定した候補が、直前の文に入る。
        assert_eq!(context_seen(&mut session, "ka"), "機能");
    }

    #[test]
    fn character_commits_the_selected_candidate_and_starts_the_next_reading() {
        let mut session = kinou();
        next(&mut session);
        next(&mut session);
        assert_eq!(
            press(&mut session, Key::Char('g')),
            Response {
                commit: "帰納".to_string(),
                ..shown("ｇ", 1)
            }
        );
    }

    #[test]
    fn escape_and_backspace_close_the_candidates_and_return_to_the_reading() {
        for key in [Key::Escape, Key::Backspace] {
            let mut session = kinou();
            next(&mut session);
            next(&mut session);
            assert_eq!(press(&mut session, key), shown("きのう", 3), "{key:?}");
            // 変換し直すと、先頭の候補に戻り、候補を作り直す。
            let mut model = kinou_model();
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                converted("昨日")
            );
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                listed(&KINOU, 1)
            );
            assert_eq!(model.list_calls.len(), 1);
        }
    }

    #[test]
    fn commit_commits_the_selected_candidate() {
        let mut session = kinou();
        next(&mut session);
        assert_eq!(session.commit(), committed("機能"));
        assert_eq!(session.commit(), shown("", 0));
    }

    #[test]
    fn command_keys_keep_the_listed_candidates() {
        let mut session = kinou();
        next(&mut session);
        let unhandled = Response {
            handled: false,
            ..listed(&KINOU, 1)
        };
        assert_eq!(
            send(&mut session, with(Key::Char('v'), |m| m.command = true)),
            unhandled
        );
        assert_eq!(next(&mut session), listed(&KINOU, 2));
    }

    #[test]
    fn keys_that_do_nothing_keep_the_listed_candidates() {
        let mut session = kinou();
        next(&mut session);
        for key in [Key::Left, Key::Right, Key::Other] {
            assert_eq!(press(&mut session, key), listed(&KINOU, 1), "{key:?}");
        }
    }

    #[test]
    fn reading_with_one_candidate_lists_only_that_candidate() {
        let mut session = typed("100");
        let mut model = kinou_model();
        let mut space = || session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(space(), converted("100"));
        assert_eq!(space(), listed(&["100"], 0));
        assert_eq!(space(), listed(&["100"], 0));
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn candidates_without_a_model_are_hiragana_and_katakana() {
        let mut session = typed("kyou");
        assert_eq!(press(&mut session, Key::Space), converted("きょう"));
        assert_eq!(
            press(&mut session, Key::Space),
            listed(&["きょう", "キョウ"], 1)
        );
        assert_eq!(
            press(&mut session, Key::Space),
            listed(&["きょう", "キョウ"], 0)
        );
    }

    #[test]
    fn candidates_model_error_leaves_the_first_surface_and_kana() {
        let mut session = typed("kinou");
        let mut model = words(&[("きのう", "昨日")]).failing_to_list();
        let mut space = || session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(space(), converted("昨日"));
        assert_eq!(space(), listed(&["昨日", "きのう", "キノウ"], 1));
    }

    #[test]
    fn converting_command_keys_pass_to_the_app_and_keep_the_surface() {
        let mut session = converting();
        let unhandled = Response {
            handled: false,
            ..converted("キョウ")
        };
        for key in SPECIAL_KEYS.into_iter().chain([Key::Char('v')]) {
            assert_eq!(
                send(&mut session, with(key, |m| m.command = true)),
                unhandled
            );
        }
        assert_eq!(press(&mut session, Key::Enter), committed("キョウ"));
    }

    #[test]
    fn commit_while_converting_commits_the_surface() {
        let mut session = converting();
        assert_eq!(session.commit(), committed("キョウ"));
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    /// 読みを打って、space で変換する。model が受け取った直前の文を返す。
    fn context_seen(session: &mut Session, keys: &str) -> String {
        type_keys(session, keys);
        let mut model = katakana();
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        let (context, _) = model.calls.pop().expect("model に読みが渡っていない");
        press(session, Key::Escape);
        press(session, Key::Escape);
        context
    }

    /// 「きのうの」「かいぎで」を、変換して確定した状態。
    fn with_context() -> Session {
        let mut session = Session::new();
        let mut model = words(&[("きのうの", "昨日の"), ("かいぎで", "会議で")]);
        type_keys(&mut session, "kinouno");
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        press(&mut session, Key::Enter);
        type_keys(&mut session, "kaigide");
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        // 変換中に次の文字を打って確定した表記も、直前の文に入る。
        assert_eq!(press(&mut session, Key::Char('a')).commit, "会議で");
        press(&mut session, Key::Escape);
        session
    }

    #[test]
    fn context_is_empty_at_first() {
        assert_eq!(context_seen(&mut Session::new(), "ka"), "");
    }

    #[test]
    fn context_joins_the_committed_text_in_order() {
        let mut session = with_context();
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
        // 変換を取り消した読みと、取り消した入力は、直前の文に入らない。
        assert_eq!(context_seen(&mut session, "ki"), "昨日の会議で");
        // enter でそのまま確定した読みも、直前の文に入る。
        type_keys(&mut session, "hanasiTA1,");
        press(&mut session, Key::Enter);
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議ではなしTA1,");
    }

    #[test]
    fn context_keeps_only_the_last_characters() {
        let mut session = Session::new();
        for _ in 0..CONTEXT_CHARS {
            type_keys(&mut session, "a");
            press(&mut session, Key::Enter);
        }
        type_keys(&mut session, "ka");
        press(&mut session, Key::Enter);
        let expected = format!("{}か", "あ".repeat(CONTEXT_CHARS - 1));
        assert_eq!(context_seen(&mut session, "ki"), expected);
    }

    #[test]
    fn context_backspace_passed_to_the_app_removes_the_last_character() {
        let mut session = with_context();
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議");
        for _ in 0..3 {
            press(&mut session, Key::Backspace);
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日");
        for _ in 0..5 {
            press(&mut session, Key::Backspace);
        }
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn context_backspace_inside_the_reading_does_not_change_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kaki");
        press(&mut session, Key::Backspace);
        press(&mut session, Key::Backspace);
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議");
    }

    #[test]
    fn context_enter_and_space_passed_to_the_app_keep_the_context() {
        let mut session = with_context();
        for event in [
            KeyEvent::plain(Key::Enter),
            KeyEvent::plain(Key::Space),
            with(Key::Enter, |m| m.shift = true),
            with(Key::Space, |m| m.shift = true),
        ] {
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
    }

    #[test]
    fn context_other_keys_passed_to_the_app_empty_the_context() {
        for event in [
            KeyEvent::plain(Key::Left),
            KeyEvent::plain(Key::Right),
            KeyEvent::plain(Key::Escape),
            KeyEvent::plain(Key::Other),
            KeyEvent::plain(Key::Char('å')),
            with(Key::Left, |m| m.shift = true),
            with(Key::Backspace, |m| m.option = true),
            with(Key::Backspace, |m| m.control = true),
            with(Key::Enter, |m| m.control = true),
            with(Key::Space, |m| m.option = true),
            with(Key::Char('h'), |m| m.control = true),
            with(Key::Char('v'), |m| m.command = true),
            with(Key::Char('z'), |m| m.command = true),
            with(Key::Enter, |m| m.command = true),
            with(Key::Backspace, |m| m.command = true),
        ] {
            let mut session = with_context();
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
            assert_eq!(context_seen(&mut session, "ka"), "", "{event:?}");
        }
    }

    #[test]
    fn context_command_key_while_typing_empties_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "ki");
        send(&mut session, with(Key::Char('z'), |m| m.command = true));
        press(&mut session, Key::Escape);
        press(&mut session, Key::Escape);
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn context_keys_handled_while_typing_keep_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kaki");
        for key in [
            Key::Left,
            Key::Right,
            Key::Backspace,
            Key::Other,
            Key::Escape,
        ] {
            press(&mut session, key);
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
    }

    #[test]
    fn commit_empties_the_context() {
        let mut session = with_context();
        session.commit();
        assert_eq!(context_seen(&mut session, "ka"), "");

        // 入力中に呼ばれて確定した読みも、直前の文に入らない。
        let mut session = with_context();
        type_keys(&mut session, "ki");
        assert_eq!(session.commit().commit, "き");
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn sessions_do_not_share_the_context() {
        let mut first = with_context();
        let mut second = Session::new();
        assert_eq!(context_seen(&mut second, "ka"), "");
        assert_eq!(context_seen(&mut first, "ka"), "昨日の会議で");
    }

    proptest! {
        #[test]
        fn any_keys_keep_the_response_consistent(
            events in proptest::collection::vec(any_event(), 0..80)
        ) {
            let mut session = Session::new();
            let mut model = katakana().listing(&["一", "二", "三"]);
            let mut before = Response::default();
            for event in events {
                let response = session.handle_key(event, &mut model);
                let length = response.preedit.chars().count();
                prop_assert!(response.cursor <= length);
                if let Some(selected) = &response.selected {
                    // 変換中は、表記の全体が選ばれていて、cursor は末尾にある。
                    prop_assert_eq!(selected, &(0..length));
                    prop_assert_eq!(response.cursor, length);
                    prop_assert!(length > 0);
                }
                if response.candidates.is_empty() {
                    prop_assert_eq!(response.candidate, 0);
                } else {
                    // 候補の一覧を表示している間は、選ばれている候補が表示されている。
                    prop_assert!(response.selected.is_some());
                    prop_assert_eq!(&response.candidates[response.candidate], &response.preedit);
                    for (index, candidate) in response.candidates.iter().enumerate() {
                        prop_assert!(!response.candidates[..index].contains(candidate));
                    }
                }
                if !response.handled {
                    // 処理しなかった key は、表示も確定も変えない。
                    prop_assert_eq!(&response.commit, "");
                    prop_assert_eq!(&response.preedit, &before.preedit);
                    prop_assert_eq!(response.cursor, before.cursor);
                    prop_assert_eq!(&response.selected, &before.selected);
                    prop_assert_eq!(&response.candidates, &before.candidates);
                    prop_assert_eq!(response.candidate, before.candidate);
                }
                if before.preedit.is_empty() {
                    // 読みが空のときは、文字を入れる key だけを処理する。
                    prop_assert_eq!(response.handled, !response.preedit.is_empty());
                    prop_assert_eq!(&response.commit, "");
                    prop_assert_eq!(&response.selected, &None);
                } else {
                    prop_assert_eq!(response.handled, !event.modifiers.command);
                }
                if !response.commit.is_empty() {
                    prop_assert_eq!(&response.selected, &None);
                    prop_assert_eq!(
                        response.commit.chars().count(),
                        before.preedit.chars().count()
                    );
                    if before.selected.is_some() {
                        // 変換中に確定する文字は、表示されていた表記である。
                        prop_assert_eq!(&response.commit, &before.preedit);
                        prop_assert!(length <= 1);
                    } else {
                        prop_assert_eq!(length, 0);
                    }
                }
                before = response;
            }
        }

        #[test]
        fn any_keys_pass_only_the_last_committed_characters_as_the_context(
            events in proptest::collection::vec(any_event(), 0..80)
        ) {
            let mut session = Session::new();
            let mut model = katakana();
            let mut committed = String::new();
            for event in events {
                let response = session.handle_key(event, &mut model);
                committed.push_str(&response.commit);
            }
            for (context, reading) in &model.calls {
                prop_assert!(context.chars().count() <= CONTEXT_CHARS);
                prop_assert!(!reading.is_empty());
                // 直前の文は、確定した文字の中に、同じ順番で並んでいる。
                let mut rest = committed.chars();
                prop_assert!(context.chars().all(|c| rest.any(|d| d == c)));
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
