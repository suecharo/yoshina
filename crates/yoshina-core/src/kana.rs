//! かなの変換。

/// ひらがなをカタカナにする。ひらがな以外の文字は変えない。
pub fn to_katakana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// かなが 1 文字でもあるか。
pub fn has_kana(text: &str) -> bool {
    text.chars().any(|c| matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn has_kana_finds_hiragana_and_katakana() {
        assert!(has_kana("100えん"));
        assert!(has_kana("APIキー"));
        assert!(!has_kana(""));
        assert!(!has_kana("100%、API。ー"));
    }

    #[test]
    fn to_katakana_hiragana_becomes_katakana() {
        assert_eq!(to_katakana("きょうとではたらく"), "キョウトデハタラク");
        assert_eq!(to_katakana("ぁゖ"), "ァヶ");
        assert_eq!(to_katakana("っゃゅょー"), "ッャュョー");
    }

    #[test]
    fn to_katakana_other_characters_are_unchanged() {
        assert_eq!(to_katakana(""), "");
        assert_eq!(
            to_katakana("カタカナ漢字abc123、。ー"),
            "カタカナ漢字abc123、。ー"
        );
        // ひらがなの範囲のすぐ外にある文字は変えない。
        assert_eq!(to_katakana("\u{3040}\u{3097}ゝゞ"), "\u{3040}\u{3097}ゝゞ");
    }

    proptest! {
        #[test]
        fn to_katakana_keeps_the_number_of_characters(text in "\\PC*") {
            prop_assert_eq!(to_katakana(&text).chars().count(), text.chars().count());
        }

        #[test]
        fn to_katakana_leaves_no_hiragana(text in "[ぁ-ゖa-zァ-ヶ一-鿿ー]*") {
            let converted = to_katakana(&text);
            prop_assert!(!converted.chars().any(|c| ('ぁ'..='ゖ').contains(&c)));
        }

        #[test]
        fn to_katakana_is_idempotent(text in "\\PC*") {
            let once = to_katakana(&text);
            prop_assert_eq!(to_katakana(&once), once);
        }
    }
}
