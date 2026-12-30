//! かなの変換と、文字の種類。

/// ひらがなをカタカナにする。ひらがな以外の文字は変えない。
pub fn to_katakana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ぁ'..='ゖ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// ひらがなか。「ー」は入らない。
pub(crate) fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ゝ' | 'ゞ')
}

/// カタカナか。半角のカタカナも入る。「ー」と、漢字と同じに扱う「ヶ」「ヵ」は入らない。
pub(crate) fn is_katakana(c: char) -> bool {
    matches!(c, 'ァ'..='ヺ' | 'ヽ' | 'ヾ' | 'ｦ'..='ﾟ') && !matches!(c, 'ヶ' | 'ヵ')
}

/// 漢字か。「1ヶ月」の「ヶ」と、「ヵ」は、読みが「か」なので、漢字と同じに扱う。
pub(crate) fn is_kanji(c: char) -> bool {
    matches!(c,
        '々' | '〆' | '〇' | 'ヶ' | 'ヵ'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}')
}

/// model が読みから作る文字（かなと漢字）か。数字、記号、英字は偽である。
pub(crate) fn is_japanese(c: char) -> bool {
    is_hiragana(c) || is_katakana(c) || is_kanji(c) || c == 'ー'
}

/// かなが 1 文字でもあるか。
pub(crate) fn has_kana(text: &str) -> bool {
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
    fn each_character_has_at_most_one_kind() {
        for c in '\0'..=char::MAX {
            let kinds = [is_hiragana(c), is_katakana(c), is_kanji(c), c == 'ー'];
            let count = kinds.iter().filter(|&&kind| kind).count();
            assert!(count <= 1, "{c}");
            assert_eq!(is_japanese(c), count == 1, "{c}");
        }
        for (c, kind) in [
            ('ゔ', 0),
            ('ゖ', 0),
            ('ゞ', 0),
            ('ァ', 1),
            ('ヴ', 1),
            ('ヺ', 1),
            ('ヾ', 1),
            ('ｱ', 1),
            ('ﾟ', 1),
            ('ヶ', 2),
            ('ヵ', 2),
            ('々', 2),
            ('〇', 2),
            ('一', 2),
            ('𠮷', 2),
        ] {
            assert!([is_hiragana(c), is_katakana(c), is_kanji(c)][kind], "{c}");
        }
        for c in ['1', '１', 'a', 'ａ', '、', '・', '゛', '○', ' ', '　', 'Ζ'] {
            assert!(!is_japanese(c), "{c}");
        }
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
