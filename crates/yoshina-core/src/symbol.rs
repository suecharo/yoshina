//! 数字の隣の記号。
//!
//! 入力中は、数字と記号を全角で表示する。変換するときに、数字を半角にして、小数点、桁の区切り、
//! 時刻と日付の区切りのように、数字の一部になる記号を、数字と同じ半角にする。
//! 記号を半角にするかを変換のときに決めるのは、入力中に表示した文字が、続けて打った文字で変わらないようにするためである。

use crate::romaji;

/// 全角の数字のすぐ右にあるときに、入力中の表示を替える記号。替える前の文字と、替えた後の文字の組である。
///
/// 替えた後の文字は、Google 日本語入力が入力中に表示する文字に合わせてある。
const SHOWN_AFTER_DIGIT: [(char, char); 3] = [('。', '．'), ('、', '，'), ('ー', '−')];

/// 数字と数字の間にあるときに、半角にする記号。全角の文字と、半角の文字の組である。
const BETWEEN_DIGITS: [(char, char); 6] = [
    ('。', '.'),
    ('：', ':'),
    ('・', '/'),
    ('＋', '+'),
    ('＝', '='),
    ('＊', '*'),
];

/// 桁の区切りの「,」の右に続く数字の数。
const GROUP_DIGITS: usize = 3;

/// 半角の英字、数字、記号を、全角の文字にする。ほかの文字は変えない。
///
/// 全角の文字は、Google 日本語入力が半角の文字を全角にするときの文字に合わせてある。「-」は「−」になる。
pub fn fullwidth(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '-' => '−',
            _ => romaji::to_fullwidth(to_fullwidth_digit(c)),
        })
        .collect()
}

/// 半角の数字を、全角の数字にする。ほかの文字は変えない。
pub fn to_fullwidth_digit(c: char) -> char {
    match c {
        '0'..='9' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 全角の数字を、半角の数字にする。ほかの文字は変えない。
pub fn to_halfwidth_digits(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// 入力中に表示する読みの、全角の数字のすぐ右の記号を、`SHOWN_AFTER_DIGIT` の文字にする。文字の数は変えない。
///
/// 左の文字だけを見る。記号を打った時点で表示が決まり、続けて打った文字では変わらない。
pub fn shown_after_digits(text: &str) -> String {
    let mut left_is_digit = false;
    text.chars()
        .map(|c| {
            let shown = SHOWN_AFTER_DIGIT
                .iter()
                .find(|&&(typed, _)| left_is_digit && typed == c)
                .map_or(c, |&(_, shown)| shown);
            left_is_digit = ('０'..='９').contains(&c);
            shown
        })
        .collect()
}

/// 変換に渡す読みの中の、半角の数字の隣の記号を、半角にする。文字の数と、記号のほかの文字は変えない。
///
/// - `BETWEEN_DIGITS` の記号は、数字と数字の間にあるときに、半角にする
/// - 「、」は、数字と数字の間にあり、右に続く数字がちょうど `GROUP_DIGITS` 個のときに、「,」にする。
///   「2、3日」のような数の並びを、桁の区切りにしないためである
/// - 「ー」は、数字のすぐ右にあるときと、先頭にあって右が数字のときに、「-」にする
/// - 「％」は、数字のすぐ右にあるときに、「%」にする
pub fn halfwidth_beside_digits(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_digit = |index: usize| chars.get(index).is_some_and(char::is_ascii_digit);
    chars
        .iter()
        .enumerate()
        .map(|(index, &c)| {
            let left = index > 0 && is_digit(index - 1);
            let right = is_digit(index + 1);
            match c {
                '、' if left && digits_from(&chars, index + 1) == GROUP_DIGITS => ',',
                'ー' if left || (index == 0 && right) => '-',
                '％' if left => '%',
                _ if left && right => BETWEEN_DIGITS
                    .iter()
                    .find(|&&(fullwidth, _)| fullwidth == c)
                    .map_or(c, |&(_, halfwidth)| halfwidth),
                _ => c,
            }
        })
        .collect()
}

/// `start` の位置から続く数字の数。
fn digits_from(chars: &[char], start: usize) -> usize {
    chars[start.min(chars.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn period_between_digits_becomes_a_decimal_point() {
        assert_eq!(halfwidth_beside_digits("3。5"), "3.5");
        assert_eq!(halfwidth_beside_digits("やく3。5ばい"), "やく3.5ばい");
        assert_eq!(halfwidth_beside_digits("ｖ1。2。3"), "ｖ1.2.3");
    }

    #[test]
    fn period_without_a_digit_on_both_sides_stays_fullwidth() {
        assert_eq!(halfwidth_beside_digits("ごうけいは3。"), "ごうけいは3。");
        assert_eq!(halfwidth_beside_digits("3。"), "3。");
        assert_eq!(halfwidth_beside_digits("。5"), "。5");
        assert_eq!(halfwidth_beside_digits("3。ご"), "3。ご");
        assert_eq!(halfwidth_beside_digits("そうです。"), "そうです。");
    }

    #[test]
    fn comma_followed_by_exactly_three_digits_becomes_a_separator() {
        assert_eq!(halfwidth_beside_digits("5、000えん"), "5,000えん");
        assert_eq!(halfwidth_beside_digits("1、234、567"), "1,234,567");
        assert_eq!(halfwidth_beside_digits("12、345"), "12,345");
    }

    #[test]
    fn comma_followed_by_other_counts_of_digits_stays_fullwidth() {
        assert_eq!(halfwidth_beside_digits("2、3にち"), "2、3にち");
        assert_eq!(halfwidth_beside_digits("1、2、3"), "1、2、3");
        assert_eq!(halfwidth_beside_digits("5、00"), "5、00");
        assert_eq!(halfwidth_beside_digits("5、0000"), "5、0000");
        assert_eq!(halfwidth_beside_digits("5、"), "5、");
        assert_eq!(halfwidth_beside_digits("、000"), "、000");
        assert_eq!(halfwidth_beside_digits("あ、000"), "あ、000");
        // 3 桁の右に、別の区切りが続くとき。
        assert_eq!(halfwidth_beside_digits("1、000、5"), "1,000、5");
    }

    #[test]
    fn colon_and_slash_between_digits_become_halfwidth() {
        assert_eq!(halfwidth_beside_digits("10：30"), "10:30");
        assert_eq!(halfwidth_beside_digits("2026・12・29"), "2026/12/29");
        assert_eq!(halfwidth_beside_digits("1・2"), "1/2");
        assert_eq!(halfwidth_beside_digits("れい：1"), "れい：1");
        assert_eq!(
            halfwidth_beside_digits("とうきょう・おおさか"),
            "とうきょう・おおさか"
        );
        assert_eq!(halfwidth_beside_digits("10：ご"), "10：ご");
    }

    #[test]
    fn arithmetic_signs_between_digits_become_halfwidth() {
        assert_eq!(halfwidth_beside_digits("1＋1＝2"), "1+1=2");
        assert_eq!(halfwidth_beside_digits("3＊4"), "3*4");
        assert_eq!(halfwidth_beside_digits("ａ＋ｂ"), "ａ＋ｂ");
        assert_eq!(halfwidth_beside_digits("＋81"), "＋81");
    }

    #[test]
    fn long_vowel_mark_after_a_digit_becomes_a_hyphen() {
        assert_eq!(halfwidth_beside_digits("090ー1234ー5678"), "090-1234-5678");
        assert_eq!(halfwidth_beside_digits("10ー20にん"), "10-20にん");
        assert_eq!(halfwidth_beside_digits("3ー"), "3-");
    }

    #[test]
    fn long_vowel_mark_at_the_start_before_a_digit_becomes_a_hyphen() {
        assert_eq!(halfwidth_beside_digits("ー5ど"), "-5ど");
        assert_eq!(halfwidth_beside_digits("ー"), "ー");
        assert_eq!(halfwidth_beside_digits("ーあ"), "ーあ");
        // 先頭でない所では、左が数字のときだけ変える。
        assert_eq!(halfwidth_beside_digits("きおんはー5ど"), "きおんはー5ど");
        assert_eq!(halfwidth_beside_digits("ーー5"), "ーー5");
    }

    #[test]
    fn long_vowel_mark_in_a_word_stays() {
        assert_eq!(halfwidth_beside_digits("らーめん"), "らーめん");
        assert_eq!(halfwidth_beside_digits("5めーとる"), "5めーとる");
        assert_eq!(halfwidth_beside_digits("さーばー2"), "さーばー2");
    }

    #[test]
    fn percent_after_a_digit_becomes_halfwidth() {
        assert_eq!(halfwidth_beside_digits("100％"), "100%");
        assert_eq!(halfwidth_beside_digits("3。5％"), "3.5%");
        assert_eq!(halfwidth_beside_digits("なん％"), "なん％");
        assert_eq!(halfwidth_beside_digits("％5"), "％5");
    }

    #[test]
    fn other_symbols_beside_digits_stay_fullwidth() {
        assert_eq!(halfwidth_beside_digits("（1）"), "（1）");
        assert_eq!(halfwidth_beside_digits("1？2！3"), "1？2！3");
        assert_eq!(halfwidth_beside_digits("10〜20"), "10〜20");
        assert_eq!(halfwidth_beside_digits("「1」"), "「1」");
    }

    #[test]
    fn empty_text_stays_empty() {
        assert_eq!(halfwidth_beside_digits(""), "");
        assert_eq!(shown_after_digits(""), "");
    }

    #[test]
    fn fullwidth_changes_halfwidth_letters_digits_and_marks() {
        for (text, expected) in [
            ("3.5", "３．５"),
            ("5,000円", "５，０００円"),
            ("2026/12/29", "２０２６／１２／２９"),
            ("10:30", "１０：３０"),
            ("090-1234-5678", "０９０−１２３４−５６７８"),
            ("100%", "１００％"),
            ("1+1=2", "１＋１＝２"),
            ("5kg", "５ｋｇ"),
            ("PCを買う", "ＰＣを買う"),
            ("a'b\"c\\d~", "ａ’ｂ”ｃ￥ｄ〜"),
        ] {
            assert_eq!(fullwidth(text), expected, "{text}");
        }
    }

    #[test]
    fn fullwidth_keeps_text_without_halfwidth_characters() {
        for text in ["", "昨日", "きのう", "３．５", "、。ー・", "キノウ！"] {
            assert_eq!(fullwidth(text), text);
        }
    }

    #[test]
    fn to_fullwidth_digit_changes_only_halfwidth_digits() {
        assert_eq!(to_fullwidth_digit('0'), '０');
        assert_eq!(to_fullwidth_digit('9'), '９');
        for c in ['０', 'a', 'あ', '.', '。', '一'] {
            assert_eq!(to_fullwidth_digit(c), c);
        }
    }

    #[test]
    fn shown_after_digits_changes_the_mark_right_after_a_fullwidth_digit() {
        assert_eq!(shown_after_digits("３。５"), "３．５");
        assert_eq!(shown_after_digits("３。"), "３．");
        assert_eq!(shown_after_digits("５、０００"), "５，０００");
        assert_eq!(shown_after_digits("２、３にち"), "２，３にち");
        assert_eq!(
            shown_after_digits("０９０ー１２３４ー５６７８"),
            "０９０−１２３４−５６７８"
        );
    }

    #[test]
    fn shown_after_digits_keeps_other_marks_and_positions() {
        for text in [
            "そうです。",
            "あ、い",
            "らーめん",
            "ー５ど",
            "。５",
            "１０：３０",
            "２０２６・１２・２９",
            "１００％",
            "１＋１＝２",
            // 半角のまま入れた数字の右では変えない。
            "A4。",
            "3ー",
        ] {
            assert_eq!(shown_after_digits(text), text);
        }
        // 替えた記号の右の記号は、数字のすぐ右ではない。
        assert_eq!(shown_after_digits("３ーー"), "３−ー");
        assert_eq!(shown_after_digits("３。。"), "３．。");
    }

    /// 決まりに出てくる文字と、数字、かなを混ぜた文字列。
    fn reading() -> impl Strategy<Value = String> {
        proptest::string::string_regex("[0-9。、ー：・％＋＝＊あんｋ（）.,A-]{0,24}").unwrap()
    }

    proptest! {
        #[test]
        fn only_the_listed_symbols_beside_a_digit_change(text in reading()) {
            let before: Vec<char> = text.chars().collect();
            let after: Vec<char> = halfwidth_beside_digits(&text).chars().collect();
            prop_assert_eq!(before.len(), after.len());
            for (index, (&from, &to)) in before.iter().zip(&after).enumerate() {
                if from == to {
                    continue;
                }
                let expected = match from {
                    '。' => '.',
                    '、' => ',',
                    'ー' => '-',
                    '：' => ':',
                    '・' => '/',
                    '％' => '%',
                    '＋' => '+',
                    '＝' => '=',
                    '＊' => '*',
                    other => other,
                };
                prop_assert_eq!(to, expected);
                let left = index > 0 && before[index - 1].is_ascii_digit();
                let right = before.get(index + 1).is_some_and(char::is_ascii_digit);
                prop_assert!(left || right);
            }
        }

        #[test]
        fn shown_after_digits_looks_only_at_the_left_character(
            text in "[０-９。、ーあｋ：]{0,20}", next in "[０-９。、ーあｋ：]"
        ) {
            // 続けて打った文字は、表示してある文字を変えない。
            let before = shown_after_digits(&text);
            let after = shown_after_digits(&format!("{text}{next}"));
            prop_assert!(after.starts_with(&before));
            prop_assert_eq!(after.chars().count(), text.chars().count() + 1);
        }

        #[test]
        fn fullwidth_leaves_no_halfwidth_character(text in "[!-~あ日。]{0,24}") {
            let wide = fullwidth(&text);
            prop_assert_eq!(wide.chars().count(), text.chars().count());
            prop_assert!(!wide.chars().any(|c| c.is_ascii_graphic()));
            prop_assert_eq!(fullwidth(&wide), wide.clone());
        }

        #[test]
        fn applying_twice_changes_nothing_more(text in reading()) {
            let once = halfwidth_beside_digits(&text);
            prop_assert_eq!(halfwidth_beside_digits(&once), once);
        }

        #[test]
        fn text_without_digits_does_not_change(text in "[。、ー：・％＋＝＊あんｋ（）.,A-]{0,24}") {
            prop_assert_eq!(halfwidth_beside_digits(&text), text);
        }

        #[test]
        fn comma_becomes_a_separator_only_before_three_digits(
            left in "[0-9]{1,5}", right in "[0-9]{1,6}", tail in "[あ。]{0,2}"
        ) {
            let text = format!("{left}、{right}{tail}");
            let converted = halfwidth_beside_digits(&text);
            prop_assert_eq!(converted.contains(','), right.len() == 3);
        }
    }
}
