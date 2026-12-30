//! ローマ字の表と、打った英字をひらがなにする計算。
//!
//! 表の中身は、Google 日本語入力の既定のローマ字の表と、同じ動きになるように書いてある。

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// 子音の並びに「a i u e o」を続けたときに入る文字。空の文字列は、その行が無いことを表す。
const VOWEL_ROWS: &[(&str, [&str; 5])] = &[
    ("", ["あ", "い", "う", "え", "お"]),
    ("k", ["か", "き", "く", "け", "こ"]),
    ("g", ["が", "ぎ", "ぐ", "げ", "ご"]),
    ("s", ["さ", "し", "す", "せ", "そ"]),
    ("z", ["ざ", "じ", "ず", "ぜ", "ぞ"]),
    ("t", ["た", "ち", "つ", "て", "と"]),
    ("d", ["だ", "ぢ", "づ", "で", "ど"]),
    ("n", ["な", "に", "ぬ", "ね", "の"]),
    ("h", ["は", "ひ", "ふ", "へ", "ほ"]),
    ("b", ["ば", "び", "ぶ", "べ", "ぼ"]),
    ("p", ["ぱ", "ぴ", "ぷ", "ぺ", "ぽ"]),
    ("m", ["ま", "み", "む", "め", "も"]),
    ("y", ["や", "", "ゆ", "いぇ", "よ"]),
    ("r", ["ら", "り", "る", "れ", "ろ"]),
    ("w", ["わ", "うぃ", "う", "うぇ", "を"]),
    ("c", ["か", "し", "く", "せ", "こ"]),
    ("q", ["くぁ", "くぃ", "く", "くぇ", "くぉ"]),
    ("f", ["ふぁ", "ふぃ", "ふ", "ふぇ", "ふぉ"]),
    ("j", ["じゃ", "じ", "じゅ", "じぇ", "じょ"]),
    ("v", ["ゔぁ", "ゔぃ", "ゔ", "ゔぇ", "ゔぉ"]),
    ("x", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("l", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("ky", ["きゃ", "きぃ", "きゅ", "きぇ", "きょ"]),
    ("gy", ["ぎゃ", "ぎぃ", "ぎゅ", "ぎぇ", "ぎょ"]),
    ("sy", ["しゃ", "しぃ", "しゅ", "しぇ", "しょ"]),
    ("sh", ["しゃ", "し", "しゅ", "しぇ", "しょ"]),
    ("zy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("jy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("ty", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("ch", ["ちゃ", "ち", "ちゅ", "ちぇ", "ちょ"]),
    ("cy", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("dy", ["ぢゃ", "ぢぃ", "ぢゅ", "ぢぇ", "ぢょ"]),
    ("ny", ["にゃ", "にぃ", "にゅ", "にぇ", "にょ"]),
    ("hy", ["ひゃ", "ひぃ", "ひゅ", "ひぇ", "ひょ"]),
    ("by", ["びゃ", "びぃ", "びゅ", "びぇ", "びょ"]),
    ("py", ["ぴゃ", "ぴぃ", "ぴゅ", "ぴぇ", "ぴょ"]),
    ("my", ["みゃ", "みぃ", "みゅ", "みぇ", "みょ"]),
    ("ry", ["りゃ", "りぃ", "りゅ", "りぇ", "りょ"]),
    ("vy", ["ゔゃ", "ゔぃ", "ゔゅ", "ゔぇ", "ゔょ"]),
    ("fy", ["ふゃ", "", "ふゅ", "", "ふょ"]),
    ("ts", ["つぁ", "つぃ", "つ", "つぇ", "つぉ"]),
    ("th", ["てゃ", "てぃ", "てゅ", "てぇ", "てょ"]),
    ("dh", ["でゃ", "でぃ", "でゅ", "でぇ", "でょ"]),
    ("tw", ["とぁ", "とぃ", "とぅ", "とぇ", "とぉ"]),
    ("dw", ["どぁ", "どぃ", "どぅ", "どぇ", "どぉ"]),
    ("kw", ["くぁ", "くぃ", "くぅ", "くぇ", "くぉ"]),
    ("gw", ["ぐぁ", "ぐぃ", "ぐぅ", "ぐぇ", "ぐぉ"]),
    ("sw", ["すぁ", "すぃ", "すぅ", "すぇ", "すぉ"]),
    ("zw", ["ずぁ", "ずぃ", "ずぅ", "ずぇ", "ずぉ"]),
    ("hw", ["ふぁ", "ふぃ", "", "ふぇ", "ふぉ"]),
    ("wh", ["うぁ", "うぃ", "う", "うぇ", "うぉ"]),
    ("wy", ["", "ゐ", "", "ゑ", ""]),
    ("xy", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("ly", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("xk", ["ヵ", "", "", "ヶ", ""]),
    ("lk", ["ヵ", "", "", "ヶ", ""]),
    ("xt", ["", "", "っ", "", ""]),
    ("lt", ["", "", "っ", "", ""]),
    ("xts", ["", "", "っ", "", ""]),
    ("lts", ["", "", "っ", "", ""]),
    ("xw", ["ゎ", "", "", "", ""]),
    ("lw", ["ゎ", "", "", "", ""]),
    ("t'", ["", "てぃ", "とぅ", "", ""]),
    ("d'", ["", "でぃ", "どぅ", "", ""]),
    ("t'y", ["", "", "てゅ", "", ""]),
    ("d'y", ["", "", "でゅ", "", ""]),
    ("hwy", ["", "", "ふゅ", "", ""]),
];

/// 母音で終わらない行。打つ文字、入る文字、次の入力の先頭に残す文字の順に書く。
const OTHER_ROWS: &[(&str, &str, &str)] = &[
    ("n", "ん", ""),
    ("nn", "ん", ""),
    ("n'", "ん", ""),
    ("xn", "ん", ""),
    ("tch", "っ", "ch"),
    ("www", "w", "ww"),
    ("-", "ー", ""),
    ("~", "〜", ""),
    (",", "、", ""),
    (".", "。", ""),
    ("[", "「", ""),
    ("]", "」", ""),
    ("/", "・", ""),
    ("z/", "・", ""),
    ("z.", "…", ""),
    ("z,", "‥", ""),
    ("zh", "←", ""),
    ("zj", "↓", ""),
    ("zk", "↑", ""),
    ("zl", "→", ""),
    ("z-", "〜", ""),
    ("z[", "『", ""),
    ("z]", "』", ""),
];

/// 2 つ続けて打つと「っ」が入り、1 つが次の入力の先頭に残る子音。
const DOUBLED_CONSONANTS: &str = "bcdfghjklmpqrstvwxyz";

const VOWELS: [char; 5] = ['a', 'i', 'u', 'e', 'o'];

/// 表の 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 打つ文字。
    pub key: String,
    /// 入る文字。
    pub output: String,
    /// 次の入力の先頭に残す文字。
    pub pending: String,
}

struct Table {
    rows: Vec<Row>,
    index: HashMap<String, usize>,
    /// どれかの行の `key` の先頭に当たり、その `key` より短い文字列。
    prefixes: HashSet<String>,
}

impl Table {
    fn build() -> Self {
        let mut rows = Vec::new();
        for (consonants, outputs) in VOWEL_ROWS {
            for (vowel, output) in VOWELS.iter().zip(outputs) {
                if !output.is_empty() {
                    rows.push(Row {
                        key: format!("{consonants}{vowel}"),
                        output: (*output).to_string(),
                        pending: String::new(),
                    });
                }
            }
        }
        for (key, output, pending) in OTHER_ROWS {
            rows.push(Row {
                key: (*key).to_string(),
                output: (*output).to_string(),
                pending: (*pending).to_string(),
            });
        }
        for consonant in DOUBLED_CONSONANTS.chars() {
            rows.push(Row {
                key: format!("{consonant}{consonant}"),
                output: "っ".to_string(),
                pending: consonant.to_string(),
            });
        }

        let mut index = HashMap::new();
        let mut prefixes = HashSet::new();
        for (position, row) in rows.iter().enumerate() {
            let previous = index.insert(row.key.clone(), position);
            assert!(
                previous.is_none(),
                "ローマ字の表に同じ行が 2 つある: {}",
                row.key
            );
            for (end, _) in row.key.char_indices().skip(1) {
                prefixes.insert(row.key[..end].to_string());
            }
        }
        Table {
            rows,
            index,
            prefixes,
        }
    }

    /// `text` の先頭に当たる行のうち、`key` が一番長い行を返す。
    fn longest_row(&self, text: &str) -> Option<&Row> {
        let ends = text
            .char_indices()
            .map(|(start, c)| start + c.len_utf8())
            .collect::<Vec<_>>();
        ends.into_iter()
            .rev()
            .find_map(|end| self.index.get(&text[..end]))
            .map(|&position| &self.rows[position])
    }

    /// `text` の先頭から、文字を決められるだけ決める。決めた文字を `fixed` に足し、残りを返す。
    ///
    /// `wait` が真のときは、続きを打つと別の行になる所で止める。
    /// 偽のときは、次の入力の先頭に英字を残す行（「ww」の「っ」と「w」）を使わない。続きのかなが打たれないためである。
    fn resolve(&self, mut text: String, wait: bool, fixed: &mut String) -> String {
        while !text.is_empty() {
            if wait && self.prefixes.contains(&text) {
                break;
            }
            let row = self.longest_row(&text);
            match row.filter(|row| wait || row.pending.is_empty()) {
                Some(row) => {
                    fixed.extend(row.output.chars().map(to_fullwidth));
                    text = format!("{}{}", row.pending, &text[row.key.len()..]);
                }
                None => {
                    let first = text.remove(0);
                    fixed.push(to_fullwidth(first));
                }
            }
        }
        text
    }
}

static TABLE: LazyLock<Table> = LazyLock::new(Table::build);

/// ローマ字の表のすべての行を返す。
pub fn rows() -> &'static [Row] {
    &TABLE.rows
}

/// 半角の英字と記号を、全角の文字にする。数字と、ほかの文字は変えない。
///
/// 全角の文字は、Google 日本語入力が入力中に表示する文字に合わせてある。
pub fn to_fullwidth(c: char) -> char {
    match c {
        '\'' => '’',
        '"' => '”',
        '\\' => '￥',
        '~' => '〜',
        '0'..='9' => c,
        '!'..='}' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 全角の英字を、半角の英字にする。ほかの文字は変えない。
pub fn letters_to_halfwidth(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ａ'..='ｚ' | 'Ａ'..='Ｚ' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// ひらがなになる前の英字 `pending` の後ろに、打った文字 `input` を足す。
///
/// 決まった文字と、ひらがなになる前の英字を返す。表に無い英字と記号は、全角の文字に決まる。数字は、半角のまま決まる。
pub fn push(pending: &str, input: char) -> (String, String) {
    let mut fixed = String::new();
    let rest = TABLE.resolve(format!("{pending}{input}"), true, &mut fixed);
    (fixed, rest)
}

/// ひらがなになる前の英字 `pending` を、続きが打たれないものとして決める。
///
/// 「n」は「ん」に決まる。ほかの英字と記号は、全角の文字に決まる。
pub fn finish(pending: &str) -> String {
    let mut fixed = String::new();
    TABLE.resolve(pending.to_string(), false, &mut fixed);
    fixed
}

/// ひらがなになる前の英字 `pending` に続けて英字を打ったときに、入りうる文字の並びを、すべて返す。
///
/// 「k」は「か」「き」「きゃ」「っか」など、「n」は「な」「に」「ん」などである。
/// 入力中の予測の候補を探すときに、打っている途中のかなを決めるために使う。
pub fn continuations(pending: &str) -> Vec<String> {
    let output = |row: &Row| -> String { row.output.chars().map(to_fullwidth).collect() };
    let mut found = Vec::new();
    for row in &TABLE.rows {
        if !row.key.starts_with(pending) {
            continue;
        }
        if row.pending.is_empty() {
            found.push(output(row));
            continue;
        }
        // 次の入力の先頭に英字を残す行（「kk」の「っ」と「k」）は、残した英字から入る文字を続ける。
        for next in &TABLE.rows {
            if next.pending.is_empty() && next.key.starts_with(&row.pending) {
                found.push(format!("{}{}", output(row), output(next)));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuations_are_the_kana_that_the_pending_letters_can_become() {
        let k = continuations("k");
        for kana in [
            "か",
            "き",
            "く",
            "け",
            "こ",
            "きゃ",
            "きょ",
            "っか",
            "っきゃ",
        ] {
            assert!(k.contains(&kana.to_owned()), "{kana}");
        }
        assert!(!k.contains(&"さ".to_owned()));
        assert!(!k.contains(&"っ".to_owned()));
        assert!(!k.contains(&"った".to_owned()));

        let n = continuations("n");
        for kana in ["な", "に", "の", "ん", "にゃ"] {
            assert!(n.contains(&kana.to_owned()), "{kana}");
        }
        assert_eq!(
            continuations("ky"),
            ["きぃ", "きぇ", "きゃ", "きゅ", "きょ"]
        );
        assert_eq!(continuations("sh"), ["し", "しぇ", "しゃ", "しゅ", "しょ"]);
        assert_eq!(continuations("kq"), Vec::<String>::new());
    }

    #[test]
    fn continuations_agree_with_typing_one_more_row() {
        // 表のどの行も、行の途中まで打った英字の続きに入っている。
        for row in rows() {
            if !row.pending.is_empty() {
                continue;
            }
            for (end, _) in row.key.char_indices().skip(1) {
                let expected: String = row.output.chars().map(to_fullwidth).collect();
                assert!(
                    continuations(&row.key[..end]).contains(&expected),
                    "{} {}",
                    row.key,
                    &row.key[..end]
                );
            }
        }
    }
    use proptest::prelude::*;

    /// 英字を順に打って、決まった文字と、ひらがなになる前の英字を返す。
    fn type_keys(keys: &str) -> (String, String) {
        let mut fixed = String::new();
        let mut pending = String::new();
        for c in keys.chars() {
            let (newly_fixed, rest) = push(&pending, c);
            fixed.push_str(&newly_fixed);
            pending = rest;
        }
        (fixed, pending)
    }

    fn typed(keys: &str) -> String {
        let (fixed, pending) = type_keys(keys);
        assert_eq!(
            pending, "",
            "「{keys}」の後に、ひらがなになる前の英字が残った"
        );
        fixed
    }

    /// 打ち終わると、ひらがなになる前の英字が残らない行。
    fn complete_rows() -> Vec<&'static Row> {
        rows()
            .iter()
            .filter(|row| row.pending.is_empty() && !TABLE.prefixes.contains(&row.key))
            .collect()
    }

    #[test]
    fn push_basic_syllables_become_hiragana() {
        assert_eq!(typed("aiueo"), "あいうえお");
        assert_eq!(typed("kakikukeko"), "かきくけこ");
        assert_eq!(typed("yoshina"), "よしな");
        assert_eq!(typed("tuzuki"), "つずき");
        assert_eq!(typed("wowawi"), "をわうぃ");
    }

    #[test]
    fn push_contracted_sounds_become_two_characters() {
        assert_eq!(typed("kyou"), "きょう");
        assert_eq!(typed("shashinsyuu"), "しゃしんしゅう");
        assert_eq!(typed("chazyaja"), "ちゃじゃじゃ");
        assert_eq!(typed("fairu"), "ふぁいる");
        assert_eq!(typed("thi"), "てぃ");
        assert_eq!(typed("t'id'u"), "てぃどぅ");
        assert_eq!(typed("hwyu"), "ふゅ");
    }

    #[test]
    fn push_doubled_consonant_becomes_small_tsu() {
        assert_eq!(typed("kitte"), "きって");
        assert_eq!(typed("gakkou"), "がっこう");
        assert_eq!(typed("zasshi"), "ざっし");
        assert_eq!(typed("matcha"), "まっちゃ");
        assert_eq!(typed("acchi"), "あっち");
        assert_eq!(type_keys("att"), ("あっ".to_string(), "t".to_string()));
    }

    #[test]
    fn push_n_becomes_hiragana_n_when_no_vowel_follows() {
        assert_eq!(typed("kanji"), "かんじ");
        assert_eq!(typed("kannji"), "かんじ");
        assert_eq!(typed("kan'i"), "かんい");
        assert_eq!(typed("kanna"), "かんあ");
        assert_eq!(typed("kannna"), "かんな");
        assert_eq!(typed("kani"), "かに");
        assert_eq!(typed("konnyaku"), "こんやく");
        assert_eq!(typed("konnnyaku"), "こんにゃく");
        assert_eq!(typed("sinbunnwo"), "しんぶんを");
        assert_eq!(typed("xn"), "ん");
    }

    #[test]
    fn push_trailing_n_stays_pending() {
        assert_eq!(type_keys("kan"), ("か".to_string(), "n".to_string()));
        assert_eq!(type_keys("kany"), ("か".to_string(), "ny".to_string()));
        assert_eq!(finish("n"), "ん");
    }

    #[test]
    fn push_long_vowel_mark_and_punctuation_become_fullwidth() {
        assert_eq!(typed("ra-menn"), "らーめん");
        assert_eq!(typed(",.[]/?!~"), "、。「」・？！〜");
    }

    #[test]
    fn push_z_sequences_become_symbols() {
        assert_eq!(typed("zhzjzkzl"), "←↓↑→");
        assert_eq!(typed("z/z.z,z-z[z]"), "・…‥〜『』");
        assert_eq!(typed("zazenzu"), "ざぜんず");
    }

    #[test]
    fn push_small_characters() {
        assert_eq!(typed("xalilyaxtultsuxwaxkalke"), "ぁぃゃっっゎヵヶ");
    }

    #[test]
    fn push_digits_stay_halfwidth() {
        assert_eq!(typed("2026nenn"), "2026ねん");
        assert_eq!(typed("a1ka"), "あ1か");
        assert_eq!(typed("0123456789"), "0123456789");
    }

    #[test]
    fn push_symbols_become_the_same_characters_as_google_japanese_input() {
        // 期待する文字は、Google 日本語入力で同じ key を打って確かめた。
        assert_eq!(
            typed(",./<>?;':\"[]{}!@#$%^&*()-=_+`~"),
            "、。・＜＞？；’：”「」｛｝！＠＃＄％＾＆＊（）ー＝＿＋｀〜"
        );
        assert_eq!(typed("\\|"), "￥｜");
        assert_eq!(typed("(a):;@#"), "（あ）：；＠＃");
    }

    #[test]
    fn push_letters_that_never_become_hiragana_become_fullwidth() {
        assert_eq!(type_keys("kz"), ("ｋ".to_string(), "z".to_string()));
        assert_eq!(typed("kza"), "ｋざ");
        assert_eq!(type_keys("nyk"), ("んｙ".to_string(), "k".to_string()));
        assert_eq!(typed("k1"), "ｋ1");
    }

    #[test]
    fn push_www_keeps_three_letters() {
        assert_eq!(type_keys("ww"), (String::new(), "ww".to_string()));
        assert_eq!(type_keys("www"), ("ｗ".to_string(), "ww".to_string()));
        assert_eq!(type_keys("wwww"), ("ｗｗ".to_string(), "ww".to_string()));
        assert_eq!(typed("wwa"), "っわ");
    }

    #[test]
    fn finish_pending_letters_become_fullwidth() {
        assert_eq!(finish(""), "");
        assert_eq!(finish("k"), "ｋ");
        assert_eq!(finish("ky"), "ｋｙ");
        assert_eq!(finish("ny"), "んｙ");
        // 続きのかなが打たれなかった子音は、表示のとおりの英字にする。
        assert_eq!(finish("ww"), "ｗｗ");
        assert_eq!(finish("kk"), "ｋｋ");
        assert_eq!(finish("tc"), "ｔｃ");
        assert_eq!(finish("t'"), "ｔ’");
    }

    #[test]
    fn letters_to_halfwidth_changes_only_fullwidth_letters() {
        assert_eq!(letters_to_halfwidth("5ｋｇ"), "5kg");
        assert_eq!(letters_to_halfwidth("ａｚＡＺ"), "azAZ");
        assert_eq!(letters_to_halfwidth("ｋｍはしる"), "kmはしる");
        for text in [
            "",
            "きょう",
            "100％",
            "（１）！？",
            "PCを",
            "3.5",
            "、。ー・",
        ] {
            assert_eq!(letters_to_halfwidth(text), text);
        }
    }

    proptest! {
        #[test]
        fn letters_to_halfwidth_is_the_inverse_of_to_fullwidth_for_letters(text in "[a-zA-Z]{0,20}") {
            let fullwidth: String = text.chars().map(to_fullwidth).collect();
            prop_assert_eq!(letters_to_halfwidth(&fullwidth), text);
        }
    }

    #[test]
    fn to_fullwidth_changes_letters_and_symbols_but_not_digits() {
        assert_eq!(to_fullwidth('a'), 'ａ');
        assert_eq!(to_fullwidth('z'), 'ｚ');
        assert_eq!(to_fullwidth('A'), 'Ａ');
        assert_eq!(to_fullwidth('Z'), 'Ｚ');
        assert_eq!(to_fullwidth('!'), '！');
        assert_eq!(to_fullwidth('@'), '＠');
        assert_eq!(to_fullwidth('`'), '｀');
        assert_eq!(to_fullwidth('{'), '｛');
        assert_eq!(to_fullwidth('|'), '｜');
        assert_eq!(to_fullwidth('}'), '｝');
        assert_eq!(to_fullwidth('\''), '’');
        assert_eq!(to_fullwidth('"'), '”');
        assert_eq!(to_fullwidth('\\'), '￥');
        assert_eq!(to_fullwidth('~'), '〜');
        for c in ['0', '9', ' ', '\n', '\u{7f}', 'あ', 'ａ', '！', '漢'] {
            assert_eq!(to_fullwidth(c), c);
        }
    }

    #[test]
    fn table_pending_is_shorter_than_key_and_waits_for_input() {
        for row in rows() {
            assert!(!row.key.is_empty());
            assert!(!row.output.is_empty(), "{} の入る文字が空である", row.key);
            assert!(row.pending.len() < row.key.len(), "{}", row.key);
            if !row.pending.is_empty() {
                assert!(TABLE.prefixes.contains(&row.pending), "{}", row.key);
            }
        }
    }

    #[test]
    fn table_every_row_is_typed_as_written() {
        for row in rows() {
            let (fixed, pending) = type_keys(&row.key);
            if TABLE.prefixes.contains(&row.key) {
                assert_eq!((fixed.as_str(), pending.as_str()), ("", row.key.as_str()));
            } else {
                let output: String = row.output.chars().map(to_fullwidth).collect();
                assert_eq!(
                    (fixed, pending),
                    (output, row.pending.clone()),
                    "{}",
                    row.key
                );
            }
        }
    }

    proptest! {
        #[test]
        fn push_complete_rows_in_any_order_give_their_outputs(
            picks in proptest::collection::vec(any::<proptest::sample::Index>(), 0..20)
        ) {
            let candidates = complete_rows();
            let mut keys = String::new();
            let mut expected = String::new();
            for pick in picks {
                let row = candidates[pick.index(candidates.len())];
                keys.push_str(&row.key);
                expected.push_str(&row.output);
            }
            prop_assert_eq!(type_keys(&keys), (expected, String::new()));
        }

        #[test]
        fn push_pending_always_waits_for_a_longer_row(keys in "[ -~]{0,30}") {
            let (fixed, pending) = type_keys(&keys);
            prop_assert!(pending.is_empty() || TABLE.prefixes.contains(&pending));
            prop_assert!(pending.len() <= 3);
            prop_assert!(!fixed.chars().any(|c| c.is_ascii_graphic() && !c.is_ascii_digit()));
        }

        #[test]
        fn push_digits_are_fixed_as_typed(keys in "[0-9]{0,30}") {
            prop_assert_eq!(type_keys(&keys), (keys.clone(), String::new()));
        }

        #[test]
        fn push_symbols_outside_the_table_become_one_fullwidth_character_each(
            keys in "[(){}@#$%^&*_+=|;:\"<>`\\\\?!]{0,30}"
        ) {
            let (fixed, pending) = type_keys(&keys);
            prop_assert_eq!(pending, "");
            prop_assert_eq!(fixed.chars().count(), keys.chars().count());
            prop_assert!(!fixed.chars().any(|c| c.is_ascii()));
        }

        #[test]
        fn finish_leaves_no_halfwidth_letters(keys in "[ -~]{0,30}") {
            let (_, pending) = type_keys(&keys);
            let fixed = finish(&pending);
            prop_assert!(!fixed.chars().any(|c| c.is_ascii_graphic() && !c.is_ascii_digit()));
            prop_assert!(!fixed.is_empty() || pending.is_empty());
        }
    }
}
