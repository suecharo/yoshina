//! 入力中の読みと cursor。

use crate::romaji;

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

    /// 表示する文字。ひらがなになる前の英字は、全角の文字にする。
    pub fn text(&self) -> String {
        self.cells
            .iter()
            .map(|cell| match *cell {
                Cell::Fixed(c) | Cell::Halfwidth(c) => c,
                Cell::Pending(c) => romaji::to_fullwidth(c),
            })
            .collect()
    }

    /// cursor の位置。`text` の先頭から数えた文字の数である。
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// 確定する文字。ひらがなになる前の英字は、続きが打たれないものとして決める。
    pub fn committed(&self) -> String {
        let mut text = String::new();
        let mut pending = String::new();
        for cell in &self.cells {
            match *cell {
                Cell::Pending(c) => pending.push(c),
                Cell::Fixed(c) | Cell::Halfwidth(c) => {
                    text.push_str(&romaji::finish(&pending));
                    pending.clear();
                    text.push(c);
                }
            }
        }
        text.push_str(&romaji::finish(&pending));
        text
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
    fn insert_in_the_middle_goes_to_the_cursor() {
        let mut composition = typed("ka");
        composition.move_left();
        type_keys(&mut composition, "ki");
        assert_eq!(view(&composition), "き|か");
        composition.move_right();
        type_keys(&mut composition, "1,");
        assert_eq!(view(&composition), "きか1、|");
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
        fn without_uppercase_letters_only_digits_stay_halfwidth(
            operations in proptest::collection::vec(operation("[!-@\\[-~]"), 0..60)
        ) {
            let mut composition = Composition::new();
            for operation in &operations {
                apply(&mut composition, operation);
                let halfwidth = |c: char| c.is_ascii_graphic() && !c.is_ascii_digit();
                prop_assert!(!composition.text().chars().any(halfwidth));
                prop_assert!(!composition.committed().chars().any(halfwidth));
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
