//! 読みを model に渡して、表記を作る。

use crate::model::{Model, ModelError};

/// 長い読みを分ける位置の目印にする文字。目印の直後で分ける。
const BREAKS: [char; 4] = ['、', '。', '？', '！'];

/// 読みを表記に変換する。
///
/// 読みの中の数字、記号、英字は、表記の中でも同じ文字で、同じ順番に並ぶ。
/// model が error か空の表記を返した所は、読みをそのまま表記にする。
pub fn convert(model: &mut dyn Model, context: &str, reading: &str) -> String {
    // 最初に、読みの全体を渡す。model が、数字、記号、英字の隣の語を、隣の文字と一緒に見て選べる。
    let whole = convert_long(model, context, reading);
    if keeps_typed(reading, &whole) {
        return whole;
    }
    // model が数字、記号、英字を変えたときは、かなの並びだけを渡す。
    let parts = runs(reading);
    let mut surface = String::new();
    for (index, &(japanese, part)) in parts.iter().enumerate() {
        if !japanese {
            surface.push_str(part);
            continue;
        }
        let left = format!("{context}{surface}");
        let converted = convert_long(model, &left, part);
        // model が作った数字が、読みの中の数字とつながると、別の数になる。
        let joins_left = ends_with_digit(&surface) && starts_with_digit(&converted);
        let joins_right = ends_with_digit(&converted)
            && parts
                .get(index + 1)
                .is_some_and(|&(_, next)| starts_with_digit(next));
        surface.push_str(if joins_left || joins_right {
            part
        } else {
            &converted
        });
    }
    surface
}

/// 読みを model に渡す。model が長さの error を返すと、読みを 2 つに分けて、左から順に渡す。
///
/// 右の部分を渡すときは、左の部分の表記を、直前の文の後ろに足す。
/// かなも漢字も無い読みは、model に渡さない。
fn convert_long(model: &mut dyn Model, context: &str, reading: &str) -> String {
    if !reading.chars().any(is_japanese) {
        return reading.to_owned();
    }
    match model.convert(context, reading) {
        Ok(surface) if !surface.is_empty() => surface,
        Ok(_) => reading.to_owned(),
        Err(ModelError::TooLong) => {
            let Some(at) = split_point(reading) else {
                return reading.to_owned();
            };
            let (left, right) = reading.split_at(at);
            let mut surface = convert_long(model, context, left);
            let context = format!("{context}{surface}");
            surface.push_str(&convert_long(model, &context, right));
            surface
        }
    }
}

/// model が読みから作る文字（かなと漢字）か。数字、記号、英字は偽である。
fn is_japanese(c: char) -> bool {
    matches!(c,
        'ぁ'..='ゖ' | 'ゝ' | 'ゞ'
        | 'ァ'..='ヺ' | 'ー' | 'ヽ' | 'ヾ'
        | 'ｦ'..='ﾟ'
        | '々' | '〆' | '〇'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}')
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn ends_with_digit(text: &str) -> bool {
    text.ends_with(|c: char| c.is_ascii_digit())
}

/// 読みを、かなと漢字の並びと、数字、記号、英字の並びに分ける。真は、かなと漢字の並びである。
fn runs(reading: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut current = None;
    for (at, c) in reading.char_indices() {
        let japanese = is_japanese(c);
        if current.is_some_and(|kind| kind != japanese) {
            parts.push((!japanese, &reading[start..at]));
            start = at;
        }
        current = Some(japanese);
    }
    if let Some(kind) = current {
        parts.push((kind, &reading[start..]));
    }
    parts
}

/// 文字列の中の数字、記号、英字を、順に並べる。続いた半角の数字は、1 つにまとめる。
fn typed_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    // 続いている半角の数字の、先頭の位置。
    let mut digits = None;
    for (at, c) in text.char_indices() {
        if c.is_ascii_digit() {
            digits.get_or_insert(at);
            continue;
        }
        if let Some(start) = digits.take() {
            tokens.push(&text[start..at]);
        }
        if !is_japanese(c) {
            tokens.push(&text[at..at + c.len_utf8()]);
        }
    }
    if let Some(start) = digits {
        tokens.push(&text[start..]);
    }
    tokens
}

/// `reading` の中の数字、記号、英字が、`surface` の中に同じ順番で並んでいるか。
///
/// `surface` には、model がかなから作った数字、記号、英字が入っていてよい。
fn keeps_typed(reading: &str, surface: &str) -> bool {
    let mut shown = typed_tokens(surface).into_iter();
    typed_tokens(reading)
        .into_iter()
        .all(|typed| shown.any(|token| token == typed))
}

/// 長い読みを 2 つに分ける位置を、byte の数で返す。2 文字より短い読みは分けない。
///
/// 位置は、読みの中央に最も近い `BREAKS` の文字の直後である。どれも無いときは、中央である。
fn split_point(reading: &str) -> Option<usize> {
    // 文字の境目の位置。先頭と末尾を除く。
    let boundaries: Vec<(usize, char)> = reading.char_indices().skip(1).collect();
    let middle = boundaries.len().checked_sub(1)? / 2;
    let after_break = boundaries
        .iter()
        .enumerate()
        .filter(|&(index, _)| {
            let before = if index == 0 {
                reading.chars().next()
            } else {
                Some(boundaries[index - 1].1)
            };
            before.is_some_and(|c| BREAKS.contains(&c))
        })
        .min_by_key(|&(index, _)| index.abs_diff(middle))
        .map(|(_, &(at, _))| at);
    Some(after_break.unwrap_or(boundaries[middle].0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kana::to_katakana;
    use crate::model::testing::{Fake, replace_words};
    use proptest::prelude::*;

    fn call(context: &str, reading: &str) -> (String, String) {
        (context.to_owned(), reading.to_owned())
    }

    #[test]
    fn convert_kana_reading_is_passed_to_the_model_once() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("きょうと", "京都"), ("はたらく", "働く")],
            ))
        });
        assert_eq!(
            convert(&mut model, "直前の文", "きょうとではたらく"),
            "京都で働く"
        );
        assert_eq!(model.calls, [call("直前の文", "きょうとではたらく")]);
    }

    #[test]
    fn convert_reading_with_digits_is_passed_whole_when_the_model_keeps_them() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("だい", "第"), ("しょう", "章"), ("えん", "円")],
            ))
        });
        assert_eq!(convert(&mut model, "", "だい3しょう"), "第3章");
        assert_eq!(convert(&mut model, "", "100えん"), "100円");
        assert_eq!(model.calls, [call("", "だい3しょう"), call("", "100えん")]);
    }

    #[test]
    fn convert_dropped_digit_makes_the_kana_parts_converted_separately() {
        // 表記の最初の「0」を落とす model。
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(reading, &[("えんをはらう", "円を払う")]).replacen('0', "", 1))
        });
        assert_eq!(
            convert(&mut model, "前", "1000000えんをはらう"),
            "1000000円を払う"
        );
        // 分けた後は、左にある表記を、直前の文の後ろに足して渡す。
        assert_eq!(
            model.calls,
            [
                call("前", "1000000えんをはらう"),
                call("前1000000", "えんをはらう"),
            ]
        );
    }

    #[test]
    fn convert_added_digit_is_not_accepted() {
        let mut model =
            Fake::new(|_, reading| Ok(reading.replace("10", "100").replace("えん", "円")));
        assert_eq!(convert(&mut model, "", "10えん"), "10円");
    }

    #[test]
    fn convert_changed_symbols_and_letters_are_restored() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("うりあげは", "売上は"),
                    ("たっせい", "達成"),
                    ("かん", "缶"),
                    ("％", "覧"),
                    ("＠", "："),
                    ("ｋ", "緯"),
                ],
            ))
        });
        assert_eq!(
            convert(&mut model, "", "うりあげは100％たっせい"),
            "売上は100％達成"
        );
        assert_eq!(convert(&mut model, "", "かんｋ"), "缶ｋ");
        assert_eq!(convert(&mut model, "", "あ＠い"), "あ＠い");
    }

    #[test]
    fn convert_digits_made_from_kana_are_accepted() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("きょうは", "今日は"), ("さんにん", "3人")],
            ))
        });
        assert_eq!(
            convert(&mut model, "", "きょうは、さんにん。"),
            "今日は、3人。"
        );
        assert_eq!(model.calls.len(), 1);
    }

    #[test]
    fn convert_reading_without_kana_is_not_passed_to_the_model() {
        let mut model = Fake::new(|_, _| Ok("別の文字".to_owned()));
        for reading in ["", "100", "API", "。", "＠", "A1,.-[]/?!~", "ｋ", "3。5"] {
            assert_eq!(convert(&mut model, "直前の文", reading), reading);
        }
        assert!(model.calls.is_empty());
    }

    #[test]
    fn convert_error_and_empty_surface_fall_back_to_the_reading() {
        let mut failing = Fake::new(|_, _| Err(ModelError::TooLong));
        assert_eq!(convert(&mut failing, "", "あ"), "あ");
        assert_eq!(convert(&mut failing, "", "かな3かな"), "かな3かな");

        let mut empty = Fake::new(|_, _| Ok(String::new()));
        assert_eq!(convert(&mut empty, "", "かな"), "かな");
        assert_eq!(convert(&mut empty, "", "1かな"), "1かな");
    }

    /// 読みが `limit` 文字を超えると、長さの error を返す model。表記は、読みをカタカナにしたものである。
    fn limited(limit: usize) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(move |_, reading| {
            if reading.chars().count() > limit {
                Err(ModelError::TooLong)
            } else {
                Ok(to_katakana(reading))
            }
        })
    }

    #[test]
    fn convert_long_reading_is_split_after_the_punctuation_nearest_the_middle() {
        let mut model = limited(8);
        assert_eq!(
            convert(&mut model, "前", "あいうえ、おかきくけこさ"),
            "アイウエ、オカキクケコサ"
        );
        assert_eq!(
            model.calls,
            [
                call("前", "あいうえ、おかきくけこさ"),
                call("前", "あいうえ、"),
                call("前アイウエ、", "おかきくけこさ"),
            ]
        );
    }

    #[test]
    fn convert_long_reading_is_split_again_until_every_part_fits() {
        let mut model = limited(3);
        let reading = "あいうえおかきくけこ";
        assert_eq!(convert(&mut model, "", reading), "アイウエオカキクケコ");
        let converted: Vec<&str> = model
            .calls
            .iter()
            .map(|(_, part)| part.as_str())
            .filter(|part| part.chars().count() <= 3)
            .collect();
        assert_eq!(converted, ["あい", "うえお", "かき", "くけこ"]);
        // 右の部分には、左の部分の表記を、直前の文の後ろに足して渡す。
        assert_eq!(model.calls.last(), Some(&call("アイウエオカキ", "くけこ")));
    }

    #[test]
    fn convert_made_digit_next_to_a_typed_digit_is_not_used() {
        // 数字が入った読みには違う表記を返し、ひらがなだけの読みには、両端が数字の表記を返す model。
        let mut model = Fake::new(|_, reading| {
            if reading.chars().any(|c| c.is_ascii_digit()) {
                Ok("違う表記".to_owned())
            } else {
                Ok("0円0".to_owned())
            }
        });
        assert_eq!(convert(&mut model, "", "10えん5"), "10えん5");
        assert_eq!(convert(&mut model, "", "10えん"), "10えん");
        assert_eq!(convert(&mut model, "", "えん5"), "えん5");
        // 隣が数字でないときは、model が作った数字を使う。
        assert_eq!(convert(&mut model, "", "1Aえん"), "1A0円0");
    }

    #[test]
    fn is_japanese_kana_and_kanji_are_japanese() {
        for c in "あゖんーァヶヺ漢々〆〇𠮷ゝヾｶﾞ".chars() {
            assert!(is_japanese(c), "{c}");
        }
        for c in "1aA、。・「」％＠ｋＡ１… \n←〜".chars() {
            assert!(!is_japanese(c), "{c}");
        }
    }

    #[test]
    fn typed_tokens_join_only_consecutive_halfwidth_digits() {
        assert_eq!(typed_tokens(""), Vec::<&str>::new());
        assert_eq!(typed_tokens("きょうとではたらく"), Vec::<&str>::new());
        assert_eq!(typed_tokens("1000000えん"), ["1000000"]);
        assert_eq!(typed_tokens("3。5ばい"), ["3", "。", "5"]);
        assert_eq!(typed_tokens("Wi-Fi"), ["W", "i", "-", "F", "i"]);
        assert_eq!(typed_tokens("今日は、3人。"), ["、", "3", "。"]);
        assert_eq!(typed_tokens("10円と20円"), ["10", "20"]);
        assert_eq!(typed_tokens("A12b3"), ["A", "12", "b", "3"]);
        // 全角の数字は、1 文字ずつ並べる。
        assert_eq!(typed_tokens("ｋ１２"), ["ｋ", "１", "２"]);
    }

    #[test]
    fn keeps_typed_compares_digits_as_whole_numbers() {
        assert!(keeps_typed("100えん", "100円"));
        assert!(keeps_typed("きょうは、さんにん。", "今日は、3人。"));
        assert!(keeps_typed("かな", "仮名"));
        assert!(keeps_typed("", ""));
        assert!(!keeps_typed("1000000えん", "100000円"));
        assert!(!keeps_typed("10えん", "100円"));
        assert!(!keeps_typed("100％", "100覧"));
        assert!(!keeps_typed("5にんと10にん", "10人と5人"));
        assert!(!keeps_typed("1かい", "一回"));
        assert!(!keeps_typed("1かい", "１回"));
    }

    #[test]
    fn split_point_is_after_the_punctuation_nearest_the_middle() {
        let chars = |reading: &str| split_point(reading).map(|at| reading[..at].chars().count());
        assert_eq!(chars(""), None);
        assert_eq!(chars("あ"), None);
        assert_eq!(chars("あい"), Some(1));
        assert_eq!(chars("あいうえお"), Some(2));
        assert_eq!(chars("あいうえおか"), Some(3));
        // 中央は 4 文字めの後である。
        assert_eq!(chars("あ。いうえおかき"), Some(2));
        assert_eq!(chars("あ。いうえ、かきくけ"), Some(6));
        assert_eq!(chars("あい？うえ！かき"), Some(3));
        // 中央からの距離が同じときは、左で分ける。
        assert_eq!(chars("あ。いうえ、かき"), Some(2));
        // 先頭と末尾では分けない。
        assert_eq!(chars("あいうえおかき。"), Some(4));
        assert_eq!(chars("。。"), Some(1));
    }

    /// 読みに入る文字。ひらがな、数字、記号、英字を混ぜる。
    fn any_reading() -> impl Strategy<Value = String> {
        "[あ-んー0-9A-Za-z、。？！％＠ｋｎ「」・ 　]{0,40}"
    }

    /// model が返す文字。かな、漢字、数字、記号、英字を混ぜる。
    fn any_surface() -> impl Strategy<Value = String> {
        "[あ-んァ-ヶー一-十0-9A-Za-z、。％＠ｋ]{0,20}"
    }

    proptest! {
        #[test]
        fn convert_any_model_keeps_typed_characters(
            context in "\\PC{0,10}",
            reading in any_reading(),
            replies in proptest::collection::vec(proptest::option::weighted(0.8, any_surface()), 1..6),
        ) {
            let mut index = 0;
            let mut model = Fake::new(|_, _| {
                index += 1;
                replies[index % replies.len()].clone().ok_or(ModelError::TooLong)
            });
            let surface = convert(&mut model, &context, &reading);
            prop_assert!(keeps_typed(&reading, &surface), "{reading} -> {surface}");
            prop_assert_eq!(surface.is_empty(), reading.is_empty());
            // model に渡す回数は、読みの長さに比例する回数で終わる。
            prop_assert!(model.calls.len() <= 4 * reading.chars().count() + 2);
            for (_, part) in &model.calls {
                prop_assert!(!part.is_empty());
                prop_assert!(reading.contains(part.as_str()));
            }
        }

        #[test]
        fn convert_model_that_keeps_every_character_is_called_once(
            context in "\\PC{0,10}", reading in any_reading()
        ) {
            let mut model = Fake::new(|_, reading| Ok(to_katakana(reading)));
            let surface = convert(&mut model, &context, &reading);
            if reading.chars().any(is_japanese) {
                prop_assert_eq!(surface, to_katakana(&reading));
                prop_assert_eq!(&model.calls, &[call(&context, &reading)]);
            } else {
                prop_assert_eq!(surface, reading);
                prop_assert!(model.calls.is_empty());
            }
        }

        #[test]
        fn convert_failing_model_returns_the_reading(reading in any_reading()) {
            let mut model = Fake::new(|_, _| Err(ModelError::TooLong));
            prop_assert_eq!(convert(&mut model, "", &reading), reading);
        }

        #[test]
        fn convert_limited_model_converts_every_part(reading in "[あ-ん、。]{0,60}", limit in 1usize..12) {
            let mut model = limited(limit);
            prop_assert_eq!(convert(&mut model, "", &reading), to_katakana(&reading));
        }

        #[test]
        fn typed_tokens_are_in_order_and_cover_every_typed_character(text in "\\PC{0,30}") {
            let joined: String = typed_tokens(&text).concat();
            let typed: String = text.chars().filter(|&c| !is_japanese(c)).collect();
            prop_assert_eq!(joined, typed);
            prop_assert!(keeps_typed(&text, &text));
        }

        #[test]
        fn split_point_leaves_two_parts(reading in "\\PC{0,30}") {
            match split_point(&reading) {
                Some(at) => {
                    prop_assert!(reading.is_char_boundary(at));
                    prop_assert!(0 < at && at < reading.len());
                }
                None => prop_assert!(reading.chars().count() < 2),
            }
        }
    }
}
