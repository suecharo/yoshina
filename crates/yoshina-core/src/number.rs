//! かなで打った数の表記。半角の数字の表記と、漢数字の表記を比べる。

use std::ops::Range;

/// `candidate` が、`surface` の中の `made` の数字を、同じ値の漢数字に替えただけの表記か。
///
/// `made` は、`surface` の中の、半角の数字の並びの範囲（byte）である。左から順に並んでいて、重ならない。
/// `made` のほかの文字は、`candidate` でも同じ文字である。`made` が空のときは偽である。
pub(crate) fn is_kanji_form(surface: &str, made: &[Range<usize>], candidate: &str) -> bool {
    if made.is_empty() {
        return false;
    }
    let mut parts = Vec::with_capacity(made.len() * 2 + 1);
    let mut start = 0;
    for range in made {
        parts.push(Part::Text(&surface[start..range.start]));
        parts.push(Part::Number(&surface[range.clone()]));
        start = range.end;
    }
    parts.push(Part::Text(&surface[start..]));
    matches(&parts, candidate)
}

/// 表記を、数字の並びと、ほかの文字の並びに分けたもの。
#[derive(Debug, Clone, Copy)]
enum Part<'a> {
    Text(&'a str),
    Number(&'a str),
}

/// `candidate` の全体が、`parts` の並びに当たるか。
fn matches(parts: &[Part], candidate: &str) -> bool {
    let Some((first, rest)) = parts.split_first() else {
        return candidate.is_empty();
    };
    match first {
        Part::Text(text) => candidate
            .strip_prefix(text)
            .is_some_and(|left| matches(rest, left)),
        Part::Number(digits) => {
            // 数字の右の文字が漢数字と同じ文字のことがある（「1万円」の「万」）ので、漢数字の並びのすべての長さを試す。
            candidate
                .char_indices()
                .take_while(|&(_, c)| digit_value(c).is_some() || unit_value(c).is_some())
                .map(|(at, c)| at + c.len_utf8())
                .any(|end| {
                    same_number(digits, &candidate[..end]) && matches(rest, &candidate[end..])
                })
        }
    }
}

/// 半角の数字の並び `digits` と、漢数字の並び `kanji` が、同じ数か。
///
/// 漢数字は、位取りの書き方（「二千二十六」）か、数字を 1 文字ずつ書く書き方（「二〇二六」）である。
/// 先頭が 0 の数字（「03」）は、1 文字ずつ書く書き方とだけ比べる。
fn same_number(digits: &str, kanji: &str) -> bool {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if kanji.chars().all(|c| digit_value(c).is_some()) {
        let written: Option<String> = kanji
            .chars()
            .map(|c| digit_value(c).and_then(|value| char::from_digit(value, 10)))
            .collect();
        return written.as_deref() == Some(digits);
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return false;
    }
    match (digits.parse::<u128>(), positional_value(kanji)) {
        (Ok(number), Some(value)) => number == value,
        _ => false,
    }
}

/// 半角の数字の並び `digits` を、位取りの書き方の漢数字にする（「120」が「百二十」）。
///
/// 0、先頭が 0 の数字、1 京以上の数、数字でない文字があるときは、`None` を返す。
pub(crate) fn kanji_numeral(digits: &str) -> Option<String> {
    const DIGITS: [&str; 10] = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    const LIMIT: u128 = 10_000_000_000_000_000;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = digits
        .parse::<u128>()
        .ok()
        .filter(|&number| number < LIMIT)?;
    // 「万」「億」「兆」で区切った、4 桁の値を書く。「十」「百」「千」の左の「一」は書かない。
    let section = |value: u128| {
        let mut text = String::new();
        for (unit, name) in [(1000, "千"), (100, "百"), (10, "十")] {
            let digit = (value / unit % 10) as usize;
            if digit > 1 {
                text.push_str(DIGITS[digit]);
            }
            if digit > 0 {
                text.push_str(name);
            }
        }
        text.push_str(DIGITS[(value % 10) as usize]);
        text
    };
    let mut text = String::new();
    for (unit, name) in [
        (1_000_000_000_000, "兆"),
        (100_000_000, "億"),
        (10_000, "万"),
    ] {
        let value = number / unit % 10_000;
        if value > 0 {
            // 「万」「億」「兆」の左の「一」は書く。
            text.push_str(&if value == 1 {
                "一".to_owned()
            } else {
                section(value)
            });
            text.push_str(name);
        }
    }
    text.push_str(&section(number % 10_000));
    Some(text)
}

/// 0 から 9 の漢数字の値。
fn digit_value(c: char) -> Option<u32> {
    "〇一二三四五六七八九"
        .chars()
        .position(|digit| digit == c)
        .map(|value| value as u32)
        .or((c == '零').then_some(0))
}

/// 位の漢数字の値。
fn unit_value(c: char) -> Option<u128> {
    match c {
        '十' => Some(10),
        '百' => Some(100),
        '千' => Some(1000),
        '万' => Some(10_000),
        '億' => Some(100_000_000),
        '兆' => Some(1_000_000_000_000),
        _ => None,
    }
}

/// 位取りで書いた漢数字の値。位取りの書き方でないときは `None` を返す。
fn positional_value(kanji: &str) -> Option<u128> {
    if kanji.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    mixed_value(kanji)
}

/// 数字の並びに使う文字か。半角の数字と、漢数字である。
pub(crate) fn is_number_char(c: char) -> bool {
    c.is_ascii_digit() || digit_value(c).is_some() || unit_value(c).is_some()
}

/// 表記の中の数の値。半角の数字、位取りの漢数字、数字を 1 文字ずつ書いた漢数字（「二〇二六」）を読む。
///
/// 値が決まらない並びは、`None` を返す。
pub(crate) fn written_value(text: &str) -> Option<u128> {
    let digits: Option<String> = text
        .chars()
        .map(|c| digit_value(c).and_then(|value| char::from_digit(value, 10)))
        .collect();
    match digits {
        Some(digits) if !digits.starts_with('0') => digits.parse().ok(),
        _ => mixed_value(text),
    }
}

/// 半角の数字と、位取りで書いた漢数字の並びの値（「2008」「二百八」「1万2千」）。
///
/// 「十」「百」「千」の左の数字は省ける（「百」は 100）。「万」「億」「兆」の左の数は省けない。
/// 位は、大きい順に、1 回ずつ並ぶ。値が決まらない並び（「007」「万三千」「二三」）は、`None` を返す。
fn mixed_value(text: &str) -> Option<u128> {
    let mut total: u128 = 0;
    // 「万」「億」「兆」で区切った、今の区切りの値。
    let mut section: u128 = 0;
    // 位の左に置いた数。漢数字は 1 から 9 で、半角の数字は、続いた並びの値である。
    let mut left: Option<u128> = None;
    // 最後に出た位。次の位は、これより小さい。
    let mut last_small = u128::MAX;
    let mut last_large = u128::MAX;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            let run = &rest[..digits];
            if left.is_some() || run.starts_with('0') {
                return None;
            }
            left = Some(run.parse().ok()?);
            rest = &rest[digits..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if let Some(value) = digit_value(c) {
            if value == 0 || left.is_some() {
                return None;
            }
            left = Some(u128::from(value));
            continue;
        }
        let unit = unit_value(c)?;
        if unit < 10_000 {
            if unit >= last_small {
                return None;
            }
            last_small = unit;
            section += left.take().unwrap_or(1).checked_mul(unit)?;
        } else {
            if unit >= last_large {
                return None;
            }
            last_large = unit;
            section += left.take().unwrap_or(0);
            if section == 0 {
                return None;
            }
            total += section.checked_mul(unit)?;
            section = 0;
            last_small = u128::MAX;
        }
    }
    let value = total + section + left.unwrap_or(0);
    (value > 0).then_some(value)
}

/// 数を読むかなと、同じ意味の漢数字。先頭が同じものは、長いほうを先に書く。
///
/// 「っ」で終わる形は、数える語の左の形である（「いっかい」「ひゃっこ」）。
const KANA_NUMERALS: [(&str, &str); 31] = [
    ("いち", "一"),
    ("いっ", "一"),
    ("に", "二"),
    ("さん", "三"),
    ("よん", "四"),
    ("よっ", "四"),
    ("よ", "四"),
    ("しち", "七"),
    ("し", "四"),
    ("ご", "五"),
    ("ろく", "六"),
    ("ろっ", "六"),
    ("なな", "七"),
    ("はち", "八"),
    ("はっ", "八"),
    ("きゅう", "九"),
    ("く", "九"),
    ("じゅう", "十"),
    ("じゅっ", "十"),
    ("じっ", "十"),
    ("ひゃく", "百"),
    ("びゃく", "百"),
    ("ぴゃく", "百"),
    ("ひゃっ", "百"),
    ("びゃっ", "百"),
    ("ぴゃっ", "百"),
    ("せん", "千"),
    ("ぜん", "千"),
    ("まん", "万"),
    ("おく", "億"),
    ("ちょう", "兆"),
];

/// 読みの全体が、位取りの数の読みのときに、その値を返す（「にひゃくはち」は 208）。
///
/// 数える語と一緒に使う別の読み（「ふた」「はつ」）と、数字を 1 つずつ読む読み（「にさん」）は、`None` を返す。
pub(crate) fn kana_value(reading: &str) -> Option<u128> {
    mixed_value(&kanji_numerals(reading)?)
}

/// 読みの全体が、`value` の読みか。数字を 1 つずつ読む読み（「にさんにち」の「23日」の「にさん」）でもよい。
pub(crate) fn reads_as(reading: &str, value: u128) -> bool {
    let Some(kanji) = kanji_numerals(reading) else {
        return false;
    };
    mixed_value(&kanji) == Some(value) || written_value(&kanji) == Some(value)
}

/// 数の読みを、同じ順番の漢数字の並びにする（「にひゃくはち」は「二百八」）。数の読みでない所があると、`None` を返す。
fn kanji_numerals(reading: &str) -> Option<String> {
    let mut kanji = String::new();
    let mut rest = reading;
    while !rest.is_empty() {
        let (kana, numeral) = KANA_NUMERALS
            .iter()
            .find(|(kana, _)| rest.starts_with(kana))?;
        kanji.push_str(numeral);
        rest = &rest[kana.len()..];
    }
    Some(kanji)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn same_number_positional_kanji_numerals_are_compared_by_value() {
        for (digits, kanji) in [
            ("1", "一"),
            ("9", "九"),
            ("10", "十"),
            ("12", "十二"),
            ("20", "二十"),
            ("26", "二十六"),
            ("100", "百"),
            ("110", "百十"),
            ("305", "三百五"),
            ("1000", "千"),
            ("2026", "二千二十六"),
            ("10000", "一万"),
            ("10001", "一万一"),
            ("15000", "一万五千"),
            ("10000000", "一千万"),
            ("10000000", "千万"),
            ("100000000", "一億"),
            ("12345678", "千二百三十四万五千六百七十八"),
            ("1000000000000", "一兆"),
        ] {
            assert!(same_number(digits, kanji), "{digits} {kanji}");
        }
    }

    #[test]
    fn same_number_kanji_numerals_written_digit_by_digit_are_compared_by_digits() {
        assert!(same_number("2026", "二〇二六"));
        assert!(same_number("2026", "二零二六"));
        assert!(same_number("03", "〇三"));
        assert!(same_number("0", "〇"));
        assert!(same_number("5", "五"));
        assert!(!same_number("2026", "二〇二七"));
        assert!(!same_number("3", "〇三"));
        assert!(!same_number("03", "三"));
        assert!(!same_number("55", "五"));
    }

    #[test]
    fn same_number_different_values_and_broken_numerals_are_not_the_same() {
        for (digits, kanji) in [
            ("20", "二十二"),
            ("1", "十"),
            ("10", "一〇〇"),
            ("10000", "万"),
            ("20", "十十"),
            ("11", "十一十"),
            ("120", "十百"),
            ("20000", "万二"),
            ("1", "壱"),
            ("1", "1"),
            ("1", ""),
            ("", "一"),
            ("一", "一"),
            ("030", "三十"),
            ("20", "二〇十"),
            ("100010000", "一万一億"),
        ] {
            assert!(!same_number(digits, kanji), "{digits} {kanji}");
        }
    }

    #[test]
    fn written_value_reads_digits_kanji_numerals_and_both() {
        for (text, value) in [
            ("2008", 2008),
            ("二百八", 208),
            ("1万2千", 12_000),
            ("一万2500", 12_500),
            ("2千5百", 2500),
            ("100万", 1_000_000),
            ("1億2000万", 120_000_000),
            ("二〇二六", 2026),
            ("一〇〇", 100),
            ("二三", 23),
        ] {
            assert_eq!(written_value(text), Some(value), "{text}");
        }
        for text in ["", "0", "〇", "007", "〇七", "万三千", "百千", "3二", "円"] {
            assert_eq!(written_value(text), None, "{text}");
        }
        // 大きすぎる数でも、止まらない。
        assert_eq!(written_value(&"9".repeat(60)), None);
        assert_eq!(written_value(&format!("{}万", "9".repeat(38))), None);
    }

    #[test]
    fn kana_value_reads_the_positional_readings() {
        for (reading, value) in [
            ("いち", 1),
            ("ご", 5),
            ("じゅう", 10),
            ("じゅうよっ", 14),
            ("しちじゅうしち", 77),
            ("ひゃっ", 100),
            ("にひゃくはち", 208),
            ("さんびゃくろくじゅうご", 365),
            ("ろっぴゃくに", 602),
            ("せん", 1000),
            ("いっせん", 1000),
            ("さんぜんはっぴゃく", 3800),
            ("いちまんごひゃく", 10_500),
            ("じゅうにまんさんぜん", 123_000),
            ("いっちょう", 1_000_000_000_000),
        ] {
            assert_eq!(kana_value(reading), Some(value), "{reading}");
        }
        for reading in [
            "",
            "ふた",
            "はつ",
            "にさん",
            "まん",
            "ひゃくえん",
            "ぜろ",
            "3まん",
            "っ",
        ] {
            assert_eq!(kana_value(reading), None, "{reading}");
        }
    }

    #[test]
    fn kanji_numeral_writes_the_value_with_positional_numerals() {
        for (digits, kanji) in [
            ("1", "一"),
            ("9", "九"),
            ("10", "十"),
            ("11", "十一"),
            ("15", "十五"),
            ("20", "二十"),
            ("99", "九十九"),
            ("100", "百"),
            ("101", "百一"),
            ("110", "百十"),
            ("120", "百二十"),
            ("305", "三百五"),
            ("999", "九百九十九"),
            ("1000", "千"),
            ("2026", "二千二十六"),
            ("10000", "一万"),
            ("15000", "一万五千"),
            ("10000000", "千万"),
            ("100000000", "一億"),
            ("12345678", "千二百三十四万五千六百七十八"),
            (
                "9999999999999999",
                "九千九百九十九兆九千九百九十九億九千九百九十九万九千九百九十九",
            ),
        ] {
            assert_eq!(kanji_numeral(digits).as_deref(), Some(kanji), "{digits}");
        }
    }

    #[test]
    fn kanji_numeral_zero_leading_zeros_and_other_text_have_no_numeral() {
        for digits in [
            "0",
            "00",
            "01",
            "030",
            "",
            "一",
            "1a",
            "１",
            "-1",
            "1.5",
            "10000000000000000",
            "99999999999999999999999999999999999999999999",
        ] {
            assert_eq!(kanji_numeral(digits), None, "{digits}");
        }
    }

    /// `surface` の中の、半角の数字の並びの範囲。
    fn digit_runs(surface: &str) -> Vec<Range<usize>> {
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (at, c) in surface.char_indices() {
            if !c.is_ascii_digit() {
                continue;
            }
            match runs.last_mut() {
                Some(last) if last.end == at => last.end = at + 1,
                _ => runs.push(at..at + 1),
            }
        }
        runs
    }

    /// `surface` の中の半角の数字が、すべて model が作った数字のときに、`candidate` が漢数字にした表記か。
    fn kanji_form(surface: &str, candidate: &str) -> bool {
        is_kanji_form(surface, &digit_runs(surface), candidate)
    }

    #[test]
    fn is_kanji_form_only_the_digits_are_replaced() {
        assert!(kanji_form("1回", "一回"));
        assert!(kanji_form("100円", "百円"));
        assert!(kanji_form("20日", "二十日"));
        assert!(kanji_form("12月30日", "十二月三十日"));
        assert!(kanji_form("第1", "第一"));
        assert!(kanji_form("もう1回やる", "もう一回やる"));
        assert!(kanji_form("2026年", "二〇二六年"));

        // 数字のほかの文字が違う表記。
        assert!(!kanji_form("1回", "一階"));
        assert!(!kanji_form("1回", "一回目"));
        assert!(!kanji_form("1回", "いっかい"));
        // 値が違う表記。
        assert!(!kanji_form("20日", "二十二日"));
        assert!(!kanji_form("12月30日", "十二月三十二日"));
        // 数字が残っている表記。
        assert!(!kanji_form("12月30日", "12月三十日"));
        assert!(!kanji_form("1回", "1回"));
    }

    #[test]
    fn is_kanji_form_kanji_numeral_next_to_the_digits_is_not_part_of_the_number() {
        assert!(kanji_form("1万円", "一万円"));
        assert!(kanji_form("10000円", "一万円"));
        assert!(kanji_form("3千円", "三千円"));
        assert!(kanji_form("2十", "二十"));
        assert!(!kanji_form("1万円", "十万円"));
    }

    #[test]
    fn is_kanji_form_digits_outside_the_ranges_stay() {
        // 「3月3日」の、右の「3」だけが、model が作った数字である。
        let right = vec![Range { start: 4, end: 5 }];
        assert!(is_kanji_form("3月3日", &right, "3月三日"));
        assert!(!is_kanji_form("3月3日", &right, "三月三日"));
        assert!(!is_kanji_form("3月3日", &right, "三月3日"));
        // model が作った数字が無いときは、漢数字にした表記は無い。
        assert!(!is_kanji_form("3月", &[], "3月"));
        assert!(!is_kanji_form("3月", &[], "三月"));
    }

    /// 数字を 1 文字ずつ書いた漢数字。
    fn digit_by_digit(digits: &str) -> String {
        digits
            .bytes()
            .map(|b| {
                "〇一二三四五六七八九"
                    .chars()
                    .nth(usize::from(b - b'0'))
                    .unwrap()
            })
            .collect()
    }

    proptest! {
        #[test]
        fn same_number_accepts_both_writings_of_the_same_value(number in 1u128..10_000_000_000_000_000) {
            let digits = number.to_string();
            prop_assert!(same_number(&digits, &kanji_numeral(&number.to_string()).unwrap()), "{}", kanji_numeral(&number.to_string()).unwrap());
            prop_assert!(same_number(&digits, &digit_by_digit(&digits)));
        }

        #[test]
        fn same_number_rejects_the_writing_of_another_value(
            number in 1u128..10_000_000_000,
            other in 1u128..10_000_000_000,
        ) {
            prop_assume!(number != other);
            let digits = number.to_string();
            prop_assert!(!same_number(&digits, &kanji_numeral(&other.to_string()).unwrap()));
            prop_assert!(!same_number(&digits, &digit_by_digit(&other.to_string())));
        }

        #[test]
        fn kanji_numeral_any_text_does_not_panic(digits in "\\PC{0,24}") {
            if let Some(kanji) = kanji_numeral(&digits) {
                prop_assert!(same_number(&digits, &kanji));
            }
        }

        #[test]
        fn same_number_any_text_does_not_panic(digits in "\\PC{0,12}", kanji in "[〇零一二三四五六七八九十百千万億兆あ1]{0,12}") {
            let _ = same_number(&digits, &kanji);
        }

        #[test]
        fn is_kanji_form_accepts_the_surface_with_its_digits_written_in_kanji(
            left in "[あ-んア-ン第回]{0,4}",
            number in 1u128..100_000_000,
            middle in "[あ-んア-ン回円年月日]{1,4}",
            typed in proptest::option::of(1u32..1000),
        ) {
            // 右に、数字の key で打った数字があるときは、その数字は変えない。
            let typed = typed.map(|value| value.to_string()).unwrap_or_default();
            let surface = format!("{left}{number}{middle}{typed}");
            let made = [Range {
                start: left.len(),
                end: left.len() + number.to_string().len(),
            }];
            let kanji = format!("{left}{}{middle}{typed}", kanji_numeral(&number.to_string()).unwrap());
            prop_assert!(is_kanji_form(&surface, &made, &kanji));
            prop_assert!(!is_kanji_form(&surface, &made, &surface));
        }
    }
}
