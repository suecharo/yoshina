//! 実際の zenz-v3.5-xsmall の file を使う test。
//!
//! model の file は、`yoshina_zenz::default_model_path()` の場所に置く。

use proptest::prelude::*;
use yoshina_core::model::{Model, ModelError};
use yoshina_zenz::gguf::Gguf;
use yoshina_zenz::tokenizer::Tokenizer;
use yoshina_zenz::{Zenz, build_prompt, default_model_path};

fn load() -> Zenz {
    let path = default_model_path();
    Zenz::load(&path).unwrap_or_else(|error| panic!("{} を読めない: {error}", path.display()))
}

fn load_tokenizer() -> Tokenizer {
    let path = default_model_path();
    let gguf =
        Gguf::open(&path).unwrap_or_else(|error| panic!("{} を読めない: {error}", path.display()));
    Tokenizer::load(&gguf).unwrap()
}

#[test]
fn tokenizer_known_texts_match_the_reference_tokens() {
    // 期待する token は、model の作者の llama.cpp の tokenizer の出力である。
    let cases: [(&str, &[u32]); 6] = [
        (
            "\u{ee02}昨日の会議で話した\u{ee00}キノウ\u{ee01}",
            &[
                172, 120, 204, 1419, 304, 240, 394, 896, 246, 612, 244, 249, 172, 120, 202, 436,
                653, 400, 172, 120, 203,
            ],
        ),
        // 半角の空白は語彙に無く、[UNK]（0）になる。
        (
            "Rust 1.0 で書く!",
            &[53, 88, 86, 87, 0, 20, 17, 19, 0, 246, 592, 272, 4],
        ),
        ("😀と鬱と﨑", &[5247, 247, 2877, 247, 3703]),
        (
            "ｶﾀｶﾅ　全角ａ",
            &[2813, 2755, 2813, 3225, 567, 515, 1520, 2737],
        ),
        (
            "tab\tと改行なし",
            &[87, 68, 69, 185, 247, 936, 380, 252, 244],
        ),
        // 特殊な token の文字列は、普通の文字として token にする。
        ("<s>と</s>", &[31, 86, 33, 247, 31, 18, 86, 33]),
    ];
    let tokenizer = load_tokenizer();
    for (text, expected) in cases {
        assert_eq!(tokenizer.encode(text), expected, "{text}");
    }
}

#[test]
fn tokenizer_newline_becomes_the_unknown_token() {
    let tokenizer = load_tokenizer();
    assert_eq!(tokenizer.encode("あ\nあ"), [277, 0, 277]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn tokenizer_restores_text_without_unknown_bytes(text in "[ぁ-ゖァ-ヶ一-龠a-zA-Z0-9、。「」ー]*") {
        let tokenizer = load_tokenizer();
        let tokens = tokenizer.encode(&text);
        prop_assume!(!tokens.contains(&0));
        let bytes: Vec<u8> = tokens.iter().flat_map(|&token| tokenizer.piece(token).to_vec()).collect();
        prop_assert_eq!(bytes, text.as_bytes());
    }
}

#[test]
fn convert_known_readings_return_the_measured_surfaces() {
    let cases = [
        ("", "きょうとではたらく", "京都で働く"),
        ("", "した", "した"),
        ("", "したい", "したい"),
        ("", "ほうが", "ほうが"),
        ("", "かんじ", "感じ"),
        ("", "かくにんしたい", "確認したい"),
        ("", "きのうがたりない", "機能が足りない"),
        ("", "したあとは", "した後は"),
        ("", "そうしんまち", "送信待ち"),
    ];
    let mut zenz = load();
    for (context, reading, expected) in cases {
        assert_eq!(
            zenz.convert(context, reading).unwrap(),
            expected,
            "{context} + {reading}"
        );
    }
}

#[test]
fn convert_same_reading_changes_with_the_context() {
    let mut zenz = load();
    assert_eq!(zenz.convert("", "きのう").unwrap(), "昨日");
    assert_eq!(
        zenz.convert("新しい画面に追加する", "きのう").unwrap(),
        "機能"
    );
    assert_eq!(
        zenz.convert("昨日の会議で話した", "きのう").unwrap(),
        "昨日"
    );
}

#[test]
fn convert_katakana_reading_gives_the_same_surface_as_hiragana() {
    let mut zenz = load();
    assert_eq!(
        zenz.convert("", "キョウトデハタラク").unwrap(),
        zenz.convert("", "きょうとではたらく").unwrap()
    );
}

#[test]
fn convert_empty_reading_returns_an_empty_surface() {
    let mut zenz = load();
    assert_eq!(zenz.convert("", "").unwrap(), "");
    assert_eq!(zenz.convert("直前の文", "").unwrap(), "");
    // prompt の区切りの文字だけの読みは、空の読みとして扱う。
    assert_eq!(zenz.convert("", "\u{ee00}\u{ee01}").unwrap(), "");
}

#[test]
fn convert_calls_do_not_affect_each_other() {
    let mut zenz = load();
    let first = zenz.convert("新しい画面に追加する", "きのう").unwrap();
    let other = zenz.convert("", "こうえんでこうえんをきく").unwrap();
    assert_eq!(
        zenz.convert("新しい画面に追加する", "きのう").unwrap(),
        first
    );
    assert_eq!(zenz.convert("", "こうえんでこうえんをきく").unwrap(), other);
}

#[test]
fn convert_long_reading_within_the_limit_is_converted() {
    let mut zenz = load();
    let reading = "きょうはいいてんきです。".repeat(8);
    let surface = zenz.convert("", &reading).unwrap();
    assert!(surface.starts_with("今日はいい天気です。"), "{surface}");
    assert!(surface.chars().count() >= 60, "{surface}");
}

#[test]
fn convert_reading_over_the_limit_returns_too_long() {
    let mut zenz = load();
    // model が一度に扱えるのは 256 個の token である。読みの前後の区切りに 6 個を使う。
    assert_eq!(
        zenz.convert("", &"あ".repeat(250)),
        Err(ModelError::TooLong)
    );
    assert_eq!(
        zenz.convert("", &"あ".repeat(1000)),
        Err(ModelError::TooLong)
    );
    assert_eq!(
        zenz.convert(&"前".repeat(100), &"あ".repeat(220)),
        Err(ModelError::TooLong)
    );
}

#[test]
fn generate_stops_at_the_token_limit_and_reports_the_log_prob() {
    let zenz = load();
    let prompt = build_prompt("", "きょうとではたらく");
    let none = zenz.generate(&prompt, 0).unwrap();
    assert_eq!((none.text.as_str(), none.tokens), ("", 0));
    let one = zenz.generate(&prompt, 1).unwrap();
    assert_eq!((one.text.as_str(), one.tokens), ("京", 1));
    let all = zenz.generate(&prompt, 64).unwrap();
    // 5 文字と、終わりの token。
    assert_eq!((all.text.as_str(), all.tokens), ("京都で働く", 6));
    assert!(all.log_prob < one.log_prob && one.log_prob < 0.0);
    // model の作者の llama.cpp で計算した対数確率の合計は -0.0784 である。
    assert!((all.log_prob + 0.0784).abs() < 0.02, "{}", all.log_prob);
    assert_eq!(zenz.generate("", 8).unwrap().tokens, 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn convert_hiragana_reading_returns_a_surface(reading in "[ぁ-ん]{1,24}", context in "[ぁ-ん一-龠、。]{0,50}") {
        let mut zenz = load();
        let surface = zenz.convert(&context, &reading).unwrap();
        prop_assert!(!surface.is_empty());
        prop_assert_eq!(zenz.convert(&context, &reading).unwrap(), surface);
    }

    #[test]
    fn convert_arbitrary_text_never_panics(reading in "\\PC{0,40}", context in "\\PC{0,60}") {
        let mut zenz = load();
        let _ = zenz.convert(&context, &reading);
    }
}
