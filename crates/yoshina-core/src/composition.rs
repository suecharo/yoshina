//! 入力中の読みと cursor。

use crate::romaji;
use crate::symbol::{halfwidth_beside_digits, shown_after_digits, to_fullwidth_digit};

/// 読みの中の 1 文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// ローマ字として打って、決まった文字。
    Fixed(char),
    /// ローマ字として打って、ひらがなになる前の英字。
    Pending(char),
    /// 半角のまま入れた文字。
    Halfwidth(char),
}

/// 次に打つ文字の入れ方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    /// ローマ字として扱う。
    #[default]
    Romaji,
    /// 半角のまま入れる。
    Halfwidth,
}

/// 入力中に表示する文字にする。ローマ字として打った数字を全角にして、数字のすぐ右の記号を替える。
///
/// `typed` は、文字と、半角のまま入れた文字かの組である。
fn shown(typed: &[(char, bool)]) -> String {
    let text: String = typed
        .iter()
        .map(|&(c, halfwidth)| if halfwidth { c } else { to_fullwidth_digit(c) })
        .collect();
    shown_after_digits(&text)
}

/// 入力中の読みと cursor。
#[derive(Debug, Clone, Default)]
pub struct Composition {
    cells: Vec<Cell>,
    /// cursor の左にある文字の数。
    cursor: usize,
    mode: Mode,
    /// 直前まで続けて打った大文字の数。
    uppercase_run: u32,
}

impl Composition {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// 表示する文字。ひらがなになる前の英字と、ローマ字として打った数字は、全角の文字にする。
    pub fn text(&self) -> String {
        shown(&self.typed(false))
    }

    /// cursor の位置。`text` の先頭から数えた文字の数である。
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// 変換せずに確定する文字。`text` と同じ文字で、ひらがなになる前の英字だけを、続きが打たれないものとして決める。
    pub fn committed(&self) -> String {
        shown(&self.typed(true))
    }

    /// 変換に渡す読み。数字、数字の一部になる記号、ひらがなにならなかった英字を、半角にする。
    pub fn reading(&self) -> String {
        let text: String = self.typed(true).iter().map(|&(c, _)| c).collect();
        romaji::letters_to_halfwidth(&halfwidth_beside_digits(&text))
    }

    /// 入力中の予測の候補を探すために、読みを 2 つに分けて返す。
    ///
    /// 返すのは、末尾に並ぶ、ひらがなになる前の英字より左の読みと、その英字である。左の読みは、`reading` と同じ形にする。
    /// cursor が読みの末尾に無いときは、`None` を返す。予測の候補は、読みの続きだからである。
    pub fn typed_for_prediction(&self) -> Option<(String, String)> {
        if self.cursor != self.cells.len() {
            return None;
        }
        let start = self
            .cells
            .iter()
            .rposition(|cell| !matches!(cell, Cell::Pending(_)))
            .map_or(0, |position| position + 1);
        let head = Composition {
            cells: self.cells[..start].to_vec(),
            ..Self::default()
        };
        let letters = self.cells[start..]
            .iter()
            .map(|cell| match *cell {
                Cell::Fixed(c) | Cell::Pending(c) | Cell::Halfwidth(c) => c,
            })
            .collect();
        Some((head.reading(), letters))
    }

    /// 読みの文字と、半角のまま入れた文字かの組を並べる。数字は、どちらも半角の文字で持つ。
    ///
    /// `finish` が真のときは、ひらがなになる前の英字を、続きが打たれないものとして決める。
    /// 偽のときは、全角の英字にする。
    fn typed(&self, finish: bool) -> Vec<(char, bool)> {
        let mut typed = Vec::with_capacity(self.cells.len());
        let mut pending = String::new();
        let flush = |pending: &mut String, typed: &mut Vec<(char, bool)>| {
            let mut fixed = romaji::finish(pending);
            if fixed.chars().count() != pending.chars().count() {
                // cursor を動かして入れた英字が、続けて打つと 1 文字になる並び（「xn」）を作ることがある。
                // 表示している文字と数が変わらないように、1 文字ずつ決める。
                fixed = pending
                    .chars()
                    .map(|c| romaji::finish(c.encode_utf8(&mut [0; 4])))
                    .collect();
            }
            typed.extend(fixed.chars().map(|c| (c, false)));
            pending.clear();
        };
        for cell in &self.cells {
            match *cell {
                Cell::Pending(c) if finish => pending.push(c),
                Cell::Pending(c) => typed.push((romaji::to_fullwidth(c), false)),
                Cell::Fixed(c) => {
                    flush(&mut pending, &mut typed);
                    typed.push((c, false));
                }
                Cell::Halfwidth(c) => {
                    flush(&mut pending, &mut typed);
                    typed.push((c, true));
                }
            }
        }
        flush(&mut pending, &mut typed);
        typed
    }

    /// 英字、数字、記号の 1 文字を、cursor の位置に入れる。ほかの文字は入れない。
    pub fn insert(&mut self, input: char) {
        if !input.is_ascii_graphic() {
            return;
        }
        if input.is_ascii_uppercase() {
            self.mode = Mode::Halfwidth;
            self.uppercase_run += 1;
        } else {
            // 大文字を 2 つ以上続けた後の小文字からは、ローマ字に戻す。
            if input.is_ascii_lowercase() && self.uppercase_run > 1 {
                self.mode = Mode::Romaji;
            }
            self.uppercase_run = 0;
        }
        match self.mode {
            Mode::Halfwidth => {
                self.cells.insert(self.cursor, Cell::Halfwidth(input));
                self.cursor += 1;
            }
            Mode::Romaji => self.insert_romaji(input),
        }
    }

    /// cursor のすぐ左に並ぶ、ひらがなになる前の英字に `input` を続けて、決まった文字に置き換える。
    fn insert_romaji(&mut self, input: char) {
        let start = self.cells[..self.cursor]
            .iter()
            .rposition(|cell| !matches!(cell, Cell::Pending(_)))
            .map_or(0, |position| position + 1);
        let pending: String = self.cells[start..self.cursor]
            .iter()
            .map(|cell| match *cell {
                Cell::Fixed(c) | Cell::Pending(c) | Cell::Halfwidth(c) => c,
            })
            .collect();
        let (fixed, rest) = romaji::push(&pending, input);
        let replacement: Vec<Cell> = fixed
            .chars()
            .map(Cell::Fixed)
            .chain(rest.chars().map(Cell::Pending))
            .collect();
        let end = start + replacement.len();
        self.cells.splice(start..self.cursor, replacement);
        self.cursor = end;
    }

    /// cursor の左の 1 文字を消す。
    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        // 消す文字と、消す文字の左の文字から、次に打つ文字の入れ方を決める。
        self.cursor -= 1;
        self.update_mode();
        self.cells.remove(self.cursor);
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
        self.update_mode();
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.cells.len());
        self.update_mode();
    }

    /// 読みを空にする。
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// cursor の両側が半角のまま入れた文字のときだけ、次に打つ文字を半角のまま入れる。
    ///
    /// cursor が末尾にあるときは、左の文字だけを見る。先頭にあるときは、ローマ字に戻す。
    fn update_mode(&mut self) {
        self.uppercase_run = 0;
        let left = self
            .cursor
            .checked_sub(1)
            .map(|position| self.cells[position]);
        let right = self.cells.get(self.cursor).copied().or(left);
        self.mode = match (left, right) {
            (Some(Cell::Halfwidth(_)), Some(Cell::Halfwidth(_))) => Mode::Halfwidth,
            _ => Mode::Romaji,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn type_keys(composition: &mut Composition, keys: &str) {
        for c in keys.chars() {
            composition.insert(c);
        }
    }

    fn typed(keys: &str) -> Composition {
        let mut composition = Composition::new();
        type_keys(&mut composition, keys);
        composition
    }

    /// 表示する文字の cursor の位置に「|」を入れた文字列。
    fn view(composition: &Composition) -> String {
        let text = composition.text();
        let mut shown: String = text.chars().take(composition.cursor()).collect();
        shown.push('|');
        shown.extend(text.chars().skip(composition.cursor()));
        shown
    }

    #[test]
    fn typed_for_prediction_splits_off_the_pending_letters_at_the_end() {
        let parts = |keys: &str| typed(keys).typed_for_prediction();
        let pair = |head: &str, letters: &str| Some((head.to_owned(), letters.to_owned()));
        assert_eq!(parts(""), pair("", ""));
        assert_eq!(parts("ki"), pair("き", ""));
        assert_eq!(parts("kin"), pair("き", "n"));
        assert_eq!(parts("k"), pair("", "k"));
        assert_eq!(parts("kky"), pair("っ", "ky"));
        assert_eq!(parts("kitt"), pair("きっ", "t"));
        // 左の読みは、変換に渡す読みと同じに、数字と英字を半角にする。
        assert_eq!(parts("5k"), pair("5", "k"));
        assert_eq!(parts("3.5m"), pair("3.5", "m"));
        assert_eq!(parts("Slackd"), pair("Slackd", ""));
        assert_eq!(parts("PCw"), pair("PC", "w"));
    }

    #[test]
    fn typed_for_prediction_is_none_unless_the_cursor_is_at_the_end() {
        let mut composition = typed("kyouh");
        assert!(composition.typed_for_prediction().is_some());
        composition.move_left();
        assert_eq!(composition.typed_for_prediction(), None);
        composition.move_right();
        assert_eq!(
            composition.typed_for_prediction(),
            Some(("きょう".to_owned(), "h".to_owned()))
        );
    }

    #[test]
    fn insert_romaji_becomes_hiragana_at_the_end() {
        let composition = typed("kyouha");
        assert_eq!(view(&composition), "きょうは|");
        assert_eq!(composition.committed(), "きょうは");
        assert!(!composition.is_empty());
    }

    #[test]
    fn insert_pending_letters_are_shown_fullwidth() {
        assert_eq!(view(&typed("k")), "ｋ|");
        assert_eq!(view(&typed("ky")), "ｋｙ|");
        assert_eq!(view(&typed("kak")), "かｋ|");
        assert_eq!(view(&typed("att")), "あっｔ|");
    }

    #[test]
    fn committed_trailing_n_becomes_hiragana_n() {
        let composition = typed("kan");
        assert_eq!(view(&composition), "かｎ|");
        assert_eq!(composition.committed(), "かん");
        assert_eq!(typed("kank").committed(), "かんｋ");
    }

    #[test]
    fn committed_pending_letters_joined_by_moving_the_cursor_keep_their_count() {
        // 「n」の左に「x」を入れると、ひらがなになる前の英字が「xn」と並ぶ。続けて打つと「ん」になる並びである。
        let mut composition = typed("n");
        composition.move_left();
        composition.insert('x');
        assert_eq!(view(&composition), "ｘ|ｎ");
        assert_eq!(composition.committed(), "ｘん");
        assert_eq!(composition.reading(), "xん");

        let mut composition = typed("kan");
        composition.move_left();
        composition.insert('n');
        assert_eq!(view(&composition), "かｎ|ｎ");
        assert_eq!(composition.committed(), "かんん");
        assert_eq!(composition.reading(), "かんん");
    }

    #[test]
    fn insert_in_the_middle_goes_to_the_cursor() {
        let mut composition = typed("ka");
        composition.move_left();
        type_keys(&mut composition, "ki");
        assert_eq!(view(&composition), "き|か");
        composition.move_right();
        type_keys(&mut composition, "1,");
        assert_eq!(view(&composition), "きか１，|");
    }

    #[test]
    fn insert_pending_letters_continue_after_the_cursor_returns() {
        let mut composition = typed("k");
        composition.move_left();
        composition.move_right();
        composition.insert('a');
        assert_eq!(view(&composition), "か|");
    }

    #[test]
    fn insert_inside_pending_letters_uses_only_the_left_part() {
        let mut composition = typed("ky");
        composition.move_left();
        composition.insert('a');
        assert_eq!(view(&composition), "か|ｙ");
        assert_eq!(composition.committed(), "かｙ");
        // 右に残った英字は、cursor が後ろに来ると、また続きを待つ。
        composition.move_right();
        composition.insert('o');
        assert_eq!(view(&composition), "かよ|");
    }

    #[test]
    fn backspace_removes_one_character() {
        let mut composition = typed("kyo");
        composition.backspace();
        assert_eq!(view(&composition), "き|");
        composition.backspace();
        assert_eq!(view(&composition), "|");
        assert!(composition.is_empty());
        composition.backspace();
        assert!(composition.is_empty());
    }

    #[test]
    fn backspace_on_pending_letters_keeps_the_rest_pending() {
        let mut composition = typed("ky");
        composition.backspace();
        assert_eq!(view(&composition), "ｋ|");
        composition.insert('a');
        assert_eq!(view(&composition), "か|");
    }

    #[test]
    fn backspace_in_the_middle_removes_the_left_character() {
        let mut composition = typed("aiu");
        composition.move_left();
        composition.backspace();
        assert_eq!(view(&composition), "あ|う");
        composition.move_left();
        composition.backspace();
        assert_eq!(view(&composition), "|あう");
    }

    #[test]
    fn move_stops_at_both_ends() {
        let mut composition = typed("ai");
        composition.move_right();
        assert_eq!(view(&composition), "あい|");
        composition.move_left();
        composition.move_left();
        composition.move_left();
        assert_eq!(view(&composition), "|あい");
    }

    #[test]
    fn insert_other_characters_are_ignored() {
        let mut composition = typed("a");
        for c in [' ', '\n', '\u{7f}', '\u{8}', 'あ', 'ａ', '　', 'é'] {
            composition.insert(c);
        }
        assert_eq!(view(&composition), "あ|");
    }

    #[test]
    fn clear_empties_the_reading_and_returns_to_romaji() {
        let mut composition = typed("Slack");
        composition.clear();
        assert!(composition.is_empty());
        assert_eq!(view(&composition), "|");
        type_keys(&mut composition, "ka");
        assert_eq!(view(&composition), "か|");
    }

    #[test]
    fn insert_uppercase_letter_keeps_following_characters_halfwidth() {
        assert_eq!(view(&typed("Slack")), "Slack|");
        assert_eq!(typed("Slack").committed(), "Slack");
        assert_eq!(view(&typed("Google")), "Google|");
        assert_eq!(view(&typed("Wi-Fi")), "Wi-Fi|");
        assert_eq!(view(&typed("A1,.-[]/?!~")), "A1,.-[]/?!~|");
        assert_eq!(view(&typed("iPhone")), "いPhone|");
        assert_eq!(view(&typed("kyouhaSlack")), "きょうはSlack|");
    }

    #[test]
    fn insert_symbols_are_fullwidth_until_an_uppercase_letter() {
        assert_eq!(view(&typed("(a)")), "（あ）|");
        assert_eq!(view(&typed("(A)")), "（A)|");
        assert_eq!(view(&typed("t'")), "ｔ’|");
        assert_eq!(typed("t'").committed(), "ｔ’");
    }

    #[test]
    fn insert_digits_and_marks_are_shown_fullwidth() {
        for (keys, shown) in [
            ("3.5", "３．５"),
            ("5,000", "５，０００"),
            ("10:30", "１０：３０"),
            ("2026/12/29", "２０２６・１２・２９"),
            ("090-1234-5678", "０９０−１２３４−５６７８"),
            ("100%", "１００％"),
            ("1+1=2", "１＋１＝２"),
            ("-5do", "ー５ど"),
            ("goukeiha3.", "ごうけいは３．"),
            ("2,3nichi", "２，３にち"),
            ("(1)", "（１）"),
            ("ra-menn", "らーめん"),
            ("a/b", "あ・ｂ"),
        ] {
            let composition = typed(keys);
            assert_eq!(view(&composition), format!("{shown}|"), "{keys}");
            // 変換せずに確定する文字は、表示のとおりである。
            assert_eq!(composition.committed(), shown, "{keys}");
        }
    }

    #[test]
    fn reading_has_halfwidth_digits_and_the_marks_inside_numbers() {
        for (keys, reading) in [
            ("3.5", "3.5"),
            ("5,000", "5,000"),
            ("10:30", "10:30"),
            ("2026/12/29", "2026/12/29"),
            ("090-1234-5678", "090-1234-5678"),
            ("100%", "100%"),
            ("1+1=2", "1+1=2"),
            ("-5do", "-5ど"),
            ("yaku3.5bai", "やく3.5ばい"),
            ("100enn", "100えん"),
        ] {
            assert_eq!(typed(keys).reading(), reading, "{keys}");
        }
    }

    #[test]
    fn reading_keeps_the_marks_outside_numbers_fullwidth() {
        for (keys, reading) in [
            ("goukeiha3.", "ごうけいは3。"),
            ("2,3nichi", "2、3にち"),
            ("1,2,3", "1、2、3"),
            ("(1)", "（1）"),
            ("ra-menn", "らーめん"),
            ("sugoi!", "すごい！"),
        ] {
            assert_eq!(typed(keys).reading(), reading, "{keys}");
        }
    }

    #[test]
    fn reading_has_halfwidth_letters() {
        assert_eq!(typed("5kg").reading(), "5kg");
        assert_eq!(typed("a/b").reading(), "あ・b");
        // 末尾の「n」は「ん」になる。
        assert_eq!(typed("kank").reading(), "かんk");
        assert_eq!(typed("3.5man").reading(), "3.5まん");
        assert_eq!(typed("PCwokau").reading(), "PCをかう");
    }

    #[test]
    fn shown_marks_do_not_change_when_the_next_character_is_typed() {
        let mut composition = typed("3.");
        assert_eq!(view(&composition), "３．|");
        assert_eq!(composition.committed(), "３．");
        composition.insert('5');
        assert_eq!(view(&composition), "３．５|");

        assert_eq!(view(&typed("5,00")), "５，００|");
        assert_eq!(view(&typed("5,000")), "５，０００|");
        assert_eq!(view(&typed("5,0000")), "５，００００|");
        assert_eq!(view(&typed("-")), "ー|");
        assert_eq!(view(&typed("-5")), "ー５|");
    }

    #[test]
    fn shown_mark_follows_the_character_on_its_left() {
        let mut composition = typed("35");
        composition.move_left();
        composition.insert('.');
        assert_eq!(view(&composition), "３．|５");
        composition.insert('1');
        assert_eq!(view(&composition), "３．１|５");
        // 左の数字を消すと、数字のすぐ右でなくなる。
        let mut composition = typed("a3.");
        composition.move_left();
        composition.backspace();
        assert_eq!(view(&composition), "あ|。");
    }

    #[test]
    fn committed_trailing_n_keeps_the_shown_digits_and_marks() {
        let composition = typed("3.5man");
        assert_eq!(view(&composition), "３．５まｎ|");
        assert_eq!(composition.committed(), "３．５まん");
    }

    #[test]
    fn digits_typed_after_an_uppercase_letter_stay_halfwidth() {
        for keys in ["A4.", "USB3.0", "Wi-Fi6"] {
            let composition = typed(keys);
            assert_eq!(view(&composition), format!("{keys}|"));
            assert_eq!(composition.committed(), keys);
            assert_eq!(composition.reading(), keys);
        }
        // ローマ字に戻った後の数字は、全角で表示する。
        let composition = typed("PCwo2,");
        assert_eq!(view(&composition), "PCを２，|");
        assert_eq!(composition.reading(), "PCを2、");
    }

    #[test]
    fn insert_lowercase_after_two_uppercase_letters_returns_to_romaji() {
        assert_eq!(view(&typed("PCwo")), "PCを|");
        assert_eq!(view(&typed("USBnoke-buru")), "USBのけーぶる|");
        assert_eq!(view(&typed("ABc")), "ABｃ|");
        assert_eq!(typed("ABc").committed(), "ABｃ");
        // 記号をはさむと、大文字が続いたことにならない。
        assert_eq!(view(&typed("USB-Cde")), "USB-Cde|");
        assert_eq!(view(&typed("A-Bc")), "A-Bc|");
        // ローマ字に戻った後の大文字は、また半角のまま入れる。
        assert_eq!(view(&typed("PCwoMac")), "PCをMac|");
    }

    #[test]
    fn insert_uppercase_after_pending_letter_leaves_the_letter_fullwidth() {
        let composition = typed("kA");
        assert_eq!(view(&composition), "ｋA|");
        assert_eq!(composition.committed(), "ｋA");
    }

    #[test]
    fn backspace_inside_halfwidth_characters_keeps_halfwidth() {
        let mut composition = typed("Slack");
        composition.backspace();
        composition.insert('k');
        assert_eq!(view(&composition), "Slack|");
        for _ in 0..4 {
            composition.backspace();
        }
        composition.insert('a');
        assert_eq!(view(&composition), "Sa|");
    }

    #[test]
    fn backspace_to_the_start_or_to_hiragana_returns_to_romaji() {
        let mut composition = typed("Sa");
        composition.backspace();
        composition.backspace();
        type_keys(&mut composition, "ka");
        assert_eq!(view(&composition), "か|");

        let mut composition = typed("aS");
        composition.backspace();
        type_keys(&mut composition, "ka");
        assert_eq!(view(&composition), "あか|");
    }

    #[test]
    fn move_between_halfwidth_characters_keeps_halfwidth() {
        let mut composition = typed("AB");
        composition.move_left();
        composition.insert('c');
        assert_eq!(view(&composition), "Ac|B");
    }

    #[test]
    fn move_to_a_boundary_returns_to_romaji() {
        let mut composition = typed("aS");
        composition.move_left();
        type_keys(&mut composition, "ka");
        assert_eq!(view(&composition), "あか|S");
        // 末尾では、左の文字だけを見る。
        composition.move_right();
        composition.insert('a');
        assert_eq!(view(&composition), "あかSa|");

        let mut composition = typed("S");
        composition.move_left();
        type_keys(&mut composition, "ka");
        assert_eq!(view(&composition), "か|S");
    }

    #[test]
    fn move_resets_the_count_of_uppercase_letters() {
        let mut composition = typed("AB");
        composition.move_left();
        composition.move_right();
        composition.insert('c');
        assert_eq!(view(&composition), "ABc|");
    }

    #[derive(Debug, Clone)]
    enum Operation {
        Insert(char),
        Backspace,
        Left,
        Right,
    }

    fn operation(letters: &'static str) -> impl Strategy<Value = Operation> {
        prop_oneof![
            6 => proptest::string::string_regex(letters)
                .unwrap()
                .prop_map(|text| Operation::Insert(text.chars().next().unwrap())),
            1 => Just(Operation::Backspace),
            1 => Just(Operation::Left),
            1 => Just(Operation::Right),
        ]
    }

    fn apply(composition: &mut Composition, operation: &Operation) {
        match operation {
            Operation::Insert(c) => composition.insert(*c),
            Operation::Backspace => composition.backspace(),
            Operation::Left => composition.move_left(),
            Operation::Right => composition.move_right(),
        }
    }

    proptest! {
        #[test]
        fn any_operations_keep_the_cursor_inside_the_reading(
            operations in proptest::collection::vec(operation("[!-~]"), 0..60)
        ) {
            let mut composition = Composition::new();
            for operation in &operations {
                let before = composition.clone();
                apply(&mut composition, operation);
                let length = composition.text().chars().count();
                prop_assert!(composition.cursor() <= length);
                prop_assert_eq!(composition.is_empty(), length == 0);
                match operation {
                    Operation::Insert(_) => prop_assert!(length > 0 && composition.cursor() > 0),
                    Operation::Backspace if before.cursor() > 0 => {
                        prop_assert_eq!(length + 1, before.text().chars().count());
                        prop_assert_eq!(composition.cursor() + 1, before.cursor());
                    }
                    Operation::Backspace => prop_assert_eq!(composition.text(), before.text()),
                    Operation::Left => {
                        prop_assert_eq!(composition.text(), before.text());
                        prop_assert_eq!(composition.cursor(), before.cursor().saturating_sub(1));
                    }
                    Operation::Right => {
                        prop_assert_eq!(composition.text(), before.text());
                        prop_assert_eq!(composition.cursor(), (before.cursor() + 1).min(length));
                    }
                }
            }
        }

        #[test]
        fn typed_for_prediction_head_is_the_start_of_the_reading(keys in "[a-z0-9.,-]{0,12}") {
            let composition = typed(&keys);
            let (head, letters) = composition.typed_for_prediction().unwrap();
            // 末尾の英字を決める前の読みは、変換に渡す読みの先頭の部分である。
            prop_assert!(composition.reading().starts_with(head.as_str()), "{} {}", composition.reading(), head);
            prop_assert!(letters.chars().all(|c| c.is_ascii_lowercase()));
            prop_assert_eq!(
                head.chars().count() + letters.chars().count(),
                composition.text().chars().count()
            );
        }

        #[test]
        fn committed_has_as_many_characters_as_the_shown_text(
            operations in proptest::collection::vec(operation("[!-~]"), 0..60)
        ) {
            let mut composition = Composition::new();
            for operation in &operations {
                apply(&mut composition, operation);
            }
            prop_assert_eq!(
                composition.committed().chars().count(),
                composition.text().chars().count()
            );
        }

        #[test]
        fn without_uppercase_letters_nothing_shown_is_halfwidth(
            operations in proptest::collection::vec(operation("[!-@\\[-~]"), 0..60)
        ) {
            let mut composition = Composition::new();
            for operation in &operations {
                apply(&mut composition, operation);
                prop_assert!(!composition.text().chars().any(|c| c.is_ascii_graphic()));
                prop_assert!(!composition.committed().chars().any(|c| c.is_ascii_graphic()));
            }
        }

        #[test]
        fn without_uppercase_letters_reading_has_halfwidth_digits_letters_and_marks_beside_digits(
            operations in proptest::collection::vec(operation("[!-@\\[-~]"), 0..60)
        ) {
            let mut composition = Composition::new();
            for operation in &operations {
                apply(&mut composition, operation);
            }
            let reading = composition.reading();
            let chars: Vec<char> = reading.chars().collect();
            prop_assert_eq!(chars.len(), composition.text().chars().count());
            for (index, &c) in chars.iter().enumerate() {
                if !c.is_ascii_graphic() || c.is_ascii_digit() || c.is_ascii_lowercase() {
                    continue;
                }
                prop_assert!(".,:/-%+=*".contains(c), "{}", reading);
                let left = index > 0 && chars[index - 1].is_ascii_digit();
                let right = chars.get(index + 1).is_some_and(char::is_ascii_digit);
                prop_assert!(left || right, "{}", reading);
            }
            // 全角の数字と、全角の英字は、読みに残らない。
            prop_assert!(!chars.iter().any(|c| matches!(c, '０'..='９' | 'ａ'..='ｚ')));
        }

        #[test]
        fn typing_digits_and_marks_at_the_end_keeps_the_shown_text(keys in "[0-9.,:/%+=*()-]{0,30}") {
            let mut composition = Composition::new();
            let mut before = String::new();
            for c in keys.chars() {
                composition.insert(c);
                let shown = composition.text();
                // 続けて打った文字は、表示してある文字を変えない。
                prop_assert!(shown.starts_with(&before), "{} -> {}", before, shown);
                prop_assert_eq!(composition.committed(), shown.clone());
                before = shown;
            }
        }

        #[test]
        fn after_one_uppercase_letter_lowercase_letters_are_kept_as_typed(
            first in "[A-Z]", rest in "[a-z0-9]{0,20}"
        ) {
            let keys = format!("{first}{rest}");
            let composition = typed(&keys);
            prop_assert_eq!(composition.text(), keys.clone());
            prop_assert_eq!(composition.committed(), keys);
        }
    }
}
