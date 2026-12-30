//! 実際の zenz-v3.5-xsmall の file を使う test。
//!
//! model の file は、`yoshina_zenz::default_model_path()` の場所に置く。

use proptest::prelude::*;
use yoshina_core::model::{Model, ModelError};
use yoshina_zenz::gguf::Gguf;
use yoshina_zenz::network::Network;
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
fn model_calls_after_other_prompts_return_the_same_values_as_a_new_model() {
    // 同じ prompt、先頭が同じ prompt、短くなった prompt、別の prompt を、続けて渡す。
    let calls = [
        ("", "きのう"),
        ("", "きのう"),
        ("", "きのうのよる"),
        ("", "きの"),
        ("新しい画面に追加する", "きのう"),
        ("新しい画面に追加する", "きのうがたりない"),
        ("新しい画面に追加する機能", "きのう"),
        ("新しい画面に", "きのう"),
        ("", "きょうとではたらく"),
        ("新しい画面に追加する", "きのう"),
        ("", ""),
        ("新しい画面に追加する", "きのう"),
    ];
    let surfaces = ["昨日", "機能", "きのうの夜"];
    let mut reused = load();
    for (index, (context, reading)) in calls.into_iter().enumerate() {
        let mut fresh = load();
        // 呼ぶ順番を、回ごとに変える。
        for call in 0..3 {
            match (index + call) % 3 {
                0 => assert_eq!(
                    reused.convert(context, reading),
                    fresh.convert(context, reading),
                    "{index}: {context} + {reading}"
                ),
                1 => assert_eq!(
                    reused.candidates(context, reading, 5),
                    fresh.candidates(context, reading, 5),
                    "{index}: {context} + {reading}"
                ),
                _ => assert_eq!(
                    reused.log_probs(context, reading, &surfaces),
                    fresh.log_probs(context, reading, &surfaces),
                    "{index}: {context} + {reading}"
                ),
            }
        }
    }
}

#[test]
fn model_calls_after_a_too_long_prompt_return_the_same_values_as_a_new_model() {
    let mut reused = load();
    let long = "あ".repeat(250);
    assert_eq!(reused.convert("", &long), Err(ModelError::TooLong));
    assert_eq!(reused.candidates("", &long, 3), Err(ModelError::TooLong));
    assert_eq!(reused.convert("", "あああ"), load().convert("", "あああ"));
    assert_eq!(
        reused.candidates("", &"あ".repeat(40), 3),
        load().candidates("", &"あ".repeat(40), 3)
    );
}

#[test]
fn state_prefix_continues_like_a_state_that_stopped_there() {
    let path = default_model_path();
    let network = Network::load(&Gguf::open(&path).unwrap()).unwrap();
    let step_all = |tokens: &[u32]| {
        let mut state = network.new_state();
        let mut logits = vec![0.0f32; network.vocab_size()];
        for &token in tokens {
            network.step(&mut state, token, Some(&mut logits));
        }
        (state, logits)
    };
    let (long, _) = step_all(&[300, 301, 302, 303, 304, 305]);
    for keep in 0..=6 {
        let mut state = long.prefix(keep);
        assert_eq!(state.len(), keep);
        let mut logits = vec![0.0f32; network.vocab_size()];
        network.step(&mut state, 400, Some(&mut logits));
        let tokens: Vec<u32> = (300..300 + keep as u32).chain([400]).collect();
        assert_eq!(logits, step_all(&tokens).1, "{keep}");
    }
    // 持っている token より長い範囲を求めると、全体を返す。
    assert_eq!(long.prefix(100).len(), 6);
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

#[test]
fn generate_beam_width_one_equals_the_greedy_generation() {
    let zenz = load();
    for (context, reading) in [
        ("", "きょうとではたらく"),
        ("", "きのう"),
        ("新しい画面に追加する", "きのう"),
        ("", "かくにんしたい"),
        ("", "100えん"),
    ] {
        let prompt = build_prompt(context, reading);
        let greedy = zenz.generate(&prompt, 64).unwrap();
        let beam = zenz.generate_beam(&prompt, 64, 1).unwrap();
        assert_eq!(beam.len(), 1, "{reading}");
        assert_eq!(beam[0].text, greedy.text);
        assert_eq!(beam[0].tokens, greedy.tokens);
        assert!((beam[0].log_prob - greedy.log_prob).abs() < 1e-9);
    }
}

#[test]
fn generate_beam_returns_distinct_surfaces_in_order_of_probability() {
    let zenz = load();
    let beam = zenz
        .generate_beam(&build_prompt("", "きのう"), 64, 5)
        .unwrap();
    assert_eq!(beam.len(), 5);
    for pair in beam.windows(2) {
        assert!(pair[0].log_prob >= pair[1].log_prob);
    }
    let texts: Vec<&str> = beam.iter().map(|one| one.text.as_str()).collect();
    assert!(texts.contains(&"昨日"), "{texts:?}");
    assert!(texts.contains(&"機能"), "{texts:?}");
    for (index, text) in texts.iter().enumerate() {
        assert!(!texts[..index].contains(text), "{texts:?}");
    }
    assert!(beam.iter().all(|one| one.log_prob < 0.0 && one.tokens >= 2));
}

#[test]
fn generate_beam_stops_at_the_token_limit() {
    let zenz = load();
    let prompt = build_prompt("", "きょうとではたらく");
    assert_eq!(zenz.generate_beam(&prompt, 64, 0).unwrap(), []);
    assert_eq!(zenz.generate_beam("", 64, 3).unwrap(), []);
    assert_eq!(zenz.generate_beam(&prompt, 0, 3).unwrap(), []);
    // 1 個の token で止めると、最初の 1 文字の候補が並ぶ。
    let one = zenz.generate_beam(&prompt, 1, 3).unwrap();
    assert_eq!(one.len(), 3);
    assert_eq!(one[0].text, "京");
    assert!(one.iter().all(|one| one.tokens == 1));
}

#[test]
fn generate_beam_over_the_limit_returns_too_long() {
    let zenz = load();
    let long = build_prompt("", &"あ".repeat(250));
    assert_eq!(zenz.generate_beam(&long, 300, 3), Err(ModelError::TooLong));
    let longer = build_prompt("", &"あ".repeat(1000));
    assert_eq!(
        zenz.generate_beam(&longer, 300, 3),
        Err(ModelError::TooLong)
    );
}

#[test]
fn candidates_known_readings_contain_the_expected_surfaces() {
    let cases: [(&str, &str, &[&str]); 5] = [
        ("", "きのう", &["昨日", "機能"]),
        ("", "かんじ", &["感じ", "漢字"]),
        ("", "した", &["した", "下"]),
        ("", "こうえん", &["公園", "講演"]),
        ("新しい画面に追加する", "きのう", &["機能", "昨日"]),
    ];
    let mut zenz = load();
    for (context, reading, expected) in cases {
        let candidates = zenz.candidates(context, reading, 8).unwrap();
        for surface in expected {
            assert!(
                candidates.iter().any(|candidate| candidate == surface),
                "{reading}: {candidates:?}"
            );
        }
    }
}

#[test]
fn candidates_with_low_probability_are_dropped() {
    let mut zenz = load();
    // beam search は、「昨日!」と、prompt の区切りの文字が付いた表記も作る。どれも確率がとても低い。
    let beam = zenz
        .generate_beam(&build_prompt("", "きのう"), 11, 10)
        .unwrap();
    assert!(beam.iter().any(|one| one.text == "昨日!"));
    assert!(beam.iter().any(|one| one.text.contains('\u{ee08}')));
    assert_eq!(
        zenz.candidates("", "きのう", 10).unwrap(),
        ["昨日", "きのう", "機能"]
    );
    assert_eq!(
        zenz.candidates("", "した", 10).unwrap(),
        ["した", "下", "舌", "シタ"]
    );
}

#[test]
fn candidates_count_limits_the_number() {
    let mut zenz = load();
    assert_eq!(
        zenz.candidates("", "きのう", 0).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(zenz.candidates("", "", 5).unwrap(), Vec::<String>::new());
    assert_eq!(
        zenz.candidates("", "きのう", 1).unwrap(),
        [zenz.convert("", "きのう").unwrap()]
    );
    assert_eq!(zenz.candidates("", "きのう", 3).unwrap().len(), 3);
    assert_eq!(
        zenz.candidates("", &"あ".repeat(250), 3),
        Err(ModelError::TooLong)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn candidates_are_distinct_readable_and_repeatable(
        reading in "[ぁ-ん]{1,16}", context in "[ぁ-ん一-龠、。]{0,30}", count in 1usize..7
    ) {
        let mut zenz = load();
        let candidates = zenz.candidates(&context, &reading, count).unwrap();
        prop_assert!(!candidates.is_empty() && candidates.len() <= count);
        for (index, candidate) in candidates.iter().enumerate() {
            prop_assert!(!candidate.is_empty());
            prop_assert!(!candidate.contains(char::REPLACEMENT_CHARACTER));
            let private_use = candidate.chars().any(|c| (0xE000..=0xF8FF).contains(&(c as u32)));
            prop_assert!(!private_use);
            prop_assert!(!candidates[..index].contains(candidate));
        }
        prop_assert_eq!(zenz.candidates(&context, &reading, count).unwrap(), candidates);
    }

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

#[test]
fn log_probs_of_the_greedy_surface_equals_the_generated_log_prob() {
    let mut zenz = load();
    let cases = [
        ("", "きのう"),
        ("新しい画面に追加する", "きのう"),
        ("", "あたらしいきかく"),
        ("", "100えんをはらう"),
    ];
    for (context, reading) in cases {
        let generated = zenz.generate(&build_prompt(context, reading), 64).unwrap();
        let scored = zenz
            .log_probs(context, reading, &[&generated.text])
            .unwrap();
        assert!(
            (scored[0] - generated.log_prob).abs() < 1e-6,
            "{reading}: {} と {}",
            scored[0],
            generated.log_prob
        );
    }
}

#[test]
fn log_probs_known_surfaces_have_the_measured_gaps() {
    // 期待する差は、model の作者の llama.cpp で計算した、左の表記と右の表記の対数確率の差である。
    // Q8_0 の file では、行列の積の丸め方が llama.cpp と違うので、差は少しずれる。
    let cases = [
        ("", "きのう", "昨日", "機能", 3.3),
        ("", "きのうのよる", "昨日の夜", "機能の夜", 7.2),
        ("", "いいかんじ", "いい感じ", "良い感じ", 1.6),
        ("確認", "したい", "したい", "死体", 13.2),
        ("私はA", "したい", "したい", "死体", 2.6),
        ("", "こみっと", "コミット", "commit", 12.5),
    ];
    let mut zenz = load();
    for (context, reading, left, right, expected) in cases {
        let scored = zenz.log_probs(context, reading, &[left, right]).unwrap();
        let gap = scored[0] - scored[1];
        assert!(
            (gap - expected).abs() < 0.5,
            "{context} {reading}: {gap} と {expected}"
        );
    }
}

#[test]
fn log_probs_returns_one_value_per_surface_in_order() {
    let mut zenz = load();
    assert_eq!(zenz.log_probs("", "きのう", &[]), Ok(Vec::new()));
    let scored = zenz
        .log_probs("", "きのう", &["機能", "昨日", "機能", ""])
        .unwrap();
    assert_eq!(scored.len(), 4);
    assert_eq!(scored[0], scored[2]);
    assert!(scored[1] > scored[0]);
    // 空の表記の確率は、終わりの token の確率である。
    assert!(scored[3] < scored[1]);
    assert!(
        scored
            .iter()
            .all(|value| value.is_finite() && *value <= 0.0)
    );
}

#[test]
fn log_probs_calls_do_not_affect_each_other() {
    let mut zenz = load();
    let first = zenz.log_probs("", "きのう", &["昨日", "機能"]).unwrap();
    zenz.log_probs("追加する", "きかん", &["期間"]).unwrap();
    assert_eq!(zenz.convert("", "きのう"), Ok("昨日".to_owned()));
    assert_eq!(zenz.log_probs("", "きのう", &["昨日", "機能"]), Ok(first));
}

#[test]
fn log_probs_prompt_over_the_limit_returns_too_long() {
    let mut zenz = load();
    // 直前の文と読みだけで、model が一度に扱える長さを超える。
    for reading in ["あ".repeat(250), "あ".repeat(251), "あ".repeat(1000)] {
        assert_eq!(
            zenz.log_probs("", &reading, &["あ"]),
            Err(ModelError::TooLong),
            "{}",
            reading.chars().count()
        );
    }
    assert_eq!(zenz.log_probs("", &"あ".repeat(1000), &[]), Ok(Vec::new()));
}

#[test]
fn log_probs_over_the_limit_returns_too_long() {
    let mut zenz = load();
    let reading = "あ".repeat(100);
    let surface = "亜".repeat(200);
    assert_eq!(
        zenz.log_probs("", &reading, &["あ", &surface]),
        Err(ModelError::TooLong)
    );
}
