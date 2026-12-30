//! 打ち間違いの読みの訂正。

/// 読みの中で 2 個以上続く「ん」と「っ」を、1 個にする。
///
/// `n` か子音の key を 1 回多く打った読みを、打ち直さずに変換できるようにするためである。
/// 続く「ん」の後ろがあ行のときは、あ行をな行にする。「ん」を `nn` で打つときに、
/// な行の前で `n` を 1 回多く打つと、「んに」が「んんい」になるためである。
/// ほかの文字は変えない。
pub fn corrected(reading: &str) -> String {
    corrections(reading).into_iter().map(|(c, _)| c).collect()
}

/// 直した読みの 1 文字ごとに、その文字と、その文字になった、打ったままの読みの部分を返す。
///
/// 直した読みの一部（文節の読み）から、打ったままの読みを求めるために使う。
pub(crate) fn corrections(reading: &str) -> Vec<(char, &str)> {
    let mut pairs = Vec::with_capacity(reading.len() / 3);
    let mut chars = reading.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let mut end = start + c.len_utf8();
        let mut repeated = false;
        if c == 'ん' || c == 'っ' {
            while let Some((at, _)) = chars.next_if(|&(_, next)| next == c) {
                end = at + c.len_utf8();
                repeated = true;
            }
        }
        pairs.push((c, &reading[start..end]));
        if repeated
            && c == 'ん'
            && let Some(&(at, vowel)) = chars.peek()
            && let Some(n) = n_row(vowel)
        {
            pairs.push((n, &reading[at..at + vowel.len_utf8()]));
            chars.next();
        }
    }
    pairs
}

/// あ行の文字と同じ段の、な行の文字。
fn n_row(vowel: char) -> Option<char> {
    match vowel {
        'あ' => Some('な'),
        'い' => Some('に'),
        'う' => Some('ぬ'),
        'え' => Some('ね'),
        'お' => Some('の'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// `text` の中の、`c` が続く並びの数。
    fn runs_of(text: &str, c: char) -> usize {
        let mut count = 0;
        let mut previous = None;
        for current in text.chars() {
            if current == c && previous != Some(c) {
                count += 1;
            }
            previous = Some(current);
        }
        count
    }

    #[test]
    fn corrections_pair_each_character_with_the_typed_part() {
        assert_eq!(
            corrections("さんんいん"),
            [('さ', "さ"), ('ん', "んん"), ('に', "い"), ('ん', "ん")]
        );
        assert_eq!(
            corrections("すっっっごい"),
            [('す', "す"), ('っ', "っっっ"), ('ご', "ご"), ('い', "い")]
        );
        assert_eq!(corrections("5kg"), [('5', "5"), ('k', "k"), ('g', "g")]);
        assert_eq!(corrections(""), []);
    }

    #[test]
    fn corrected_repeated_n_becomes_one() {
        for (reading, expected) in [
            ("きょてんん", "きょてん"),
            ("きょてんんの", "きょてんの"),
            ("かくにんんして", "かくにんして"),
            ("かんんんじ", "かんじ"),
            ("こーんん", "こーん"),
            ("んんー", "んー"),
            ("んん", "ん"),
            ("100えんん", "100えん"),
            // や行の前は、「ん」を 1 個にするだけである。
            ("こんんやく", "こんやく"),
            // 小さいあ行は、な行にしない。
            ("ふんんぁ", "ふんぁ"),
        ] {
            assert_eq!(corrected(reading), expected, "{reading}");
        }
    }

    #[test]
    fn corrected_vowel_after_repeated_n_becomes_the_n_row() {
        for (reading, expected) in [
            ("かんたんんあ", "かんたんな"),
            ("さんんいん", "さんにん"),
            ("しんんうんで", "しんぬんで"),
            ("あんんえい", "あんねい"),
            ("きょてんんお", "きょてんの"),
            ("かくにんんんいなる", "かくにんになる"),
            // な行にするのは、「ん」のすぐ後ろの 1 文字だけである。
            ("ほんんおおい", "ほんのおい"),
            ("さんんいんんいん", "さんにんにん"),
        ] {
            assert_eq!(corrected(reading), expected, "{reading}");
        }
    }

    #[test]
    fn corrected_vowel_after_single_n_is_unchanged() {
        for reading in ["げんいん", "こんいちは", "たんい", "ぜんえい", "はんおん"]
        {
            assert_eq!(corrected(reading), reading);
        }
    }

    #[test]
    fn corrected_repeated_small_tsu_becomes_one() {
        for (reading, expected) in [
            ("しょっっぷ", "しょっぷ"),
            ("きっっっと", "きっと"),
            ("すっっごい", "すっごい"),
            ("あっっ", "あっ"),
            ("っっ", "っ"),
            // 「っ」の後ろのあ行は、変えない。
            ("あっっい", "あっい"),
            ("かんんっっんん", "かんっん"),
        ] {
            assert_eq!(corrected(reading), expected, "{reading}");
        }
    }

    #[test]
    fn corrected_other_readings_are_unchanged() {
        for reading in [
            "",
            "ん",
            "っ",
            "きょうとではたらく",
            "ふっきゅし",
            "みずらい",
            "きにゅう",
            "んーん",
            "んっんっ",
            "100えん",
            "5kgのこめ",
            // カタカナと英字は、変えない。
            "ンン",
            "ッッ",
            "nnn",
            "ｎｎ",
        ] {
            assert_eq!(corrected(reading), reading);
        }
    }

    proptest! {
        #[test]
        fn corrected_leaves_no_repeated_n_or_small_tsu(reading in "[んっあいうえおかにやー1a、]{0,24}") {
            let corrected = corrected(&reading);
            prop_assert!(!corrected.contains("んん"), "{corrected}");
            prop_assert!(!corrected.contains("っっ"), "{corrected}");
        }

        #[test]
        fn corrected_keeps_one_character_for_each_run(reading in "[んっあいうえおかにやー1a、]{0,24}") {
            let corrected = corrected(&reading);
            prop_assert_eq!(runs_of(&corrected, 'ん'), runs_of(&reading, 'ん'));
            prop_assert_eq!(runs_of(&corrected, 'っ'), runs_of(&reading, 'っ'));
        }

        #[test]
        fn corrected_keeps_the_other_characters(reading in "[んっあいうえおかにやー1a、]{0,24}") {
            let others = |text: &str| -> Vec<char> {
                text.chars().filter(|&c| c != 'ん' && c != 'っ').collect()
            };
            let before = others(&reading);
            let after = others(&corrected(&reading));
            prop_assert_eq!(before.len(), after.len());
            for (from, to) in before.into_iter().zip(after) {
                // 変わる文字は、な行になるあ行だけである。
                let n_row = "あいうえお".chars().zip("なにぬねの".chars()).any(|pair| pair == (from, to));
                prop_assert!(from == to || n_row, "{from} {to}");
            }
        }

        #[test]
        fn corrected_reading_without_repeats_is_unchanged(reading in "\\PC*") {
            prop_assume!(!reading.contains("んん") && !reading.contains("っっ"));
            prop_assert_eq!(corrected(&reading), reading);
        }

        #[test]
        fn corrections_join_into_the_typed_and_the_corrected_reading(reading in "[んっあいうえおかにやー1a、]{0,24}") {
            let pairs = corrections(&reading);
            let typed: String = pairs.iter().map(|&(_, part)| part).collect();
            prop_assert_eq!(typed, reading.clone());
            let joined: String = pairs.iter().map(|&(c, _)| c).collect();
            prop_assert_eq!(joined, corrected(&reading));
            // 打ったままの部分は、1 文字以上である。
            prop_assert!(pairs.iter().all(|(_, part)| !part.is_empty()));
        }

        #[test]
        fn corrected_is_idempotent(reading in "[んっあいうえおかにやー1a、]{0,24}") {
            let once = corrected(&reading);
            prop_assert_eq!(corrected(&once), once);
        }
    }
}
