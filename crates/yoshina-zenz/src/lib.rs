//! zenz-v3.5-xsmall を動かす部分。
//!
//! GGUF の読み込み、tokenizer、model の計算を、この crate の中で行う。
//! prompt の形式と、表記の作り方も、この crate の中だけにある。

pub mod gguf;
mod linalg;
pub mod network;
pub mod tokenizer;

use std::path::{Path, PathBuf};

use yoshina_core::kana::to_katakana;
use yoshina_core::model::{Model, ModelError, context_tail};

use crate::gguf::{Gguf, GgufError};
use crate::linalg::{argmax, log_prob};
use crate::network::{ENGRAM_MARKER, Network};
use crate::tokenizer::Tokenizer;

/// prompt の中で、読みの開始を表す文字。
const READING_START: char = '\u{ee00}';
/// prompt の中で、表記の開始を表す文字。
const OUTPUT_START: char = '\u{ee01}';
/// prompt の中で、直前の文の開始を表す文字。
const CONTEXT_START: char = '\u{ee02}';
/// zenz の prompt が、区切りに使う文字の範囲。
const CONTROL_CHARS: std::ops::RangeInclusive<char> = '\u{ee00}'..='\u{ee07}';
/// 表記の token の数の上限を決めるときに、読みの文字数に足す数。
const OUTPUT_MARGIN: usize = 8;
/// `model_dir()` の dir の中の、model の file の場所。
const MODEL_FILE: &str = "zenz-v3.5-xsmall/ggml-model-Q8_0.gguf";

/// model を置く dir を返す。環境変数 `YOSHINA_MODEL_DIR` が無いときは、home の下の既定の dir を返す。
pub fn model_dir() -> PathBuf {
    match std::env::var_os("YOSHINA_MODEL_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".local/share/yoshina/models"),
    }
}

/// zenz-v3.5-xsmall の file の、既定の場所を返す。
pub fn default_model_path() -> PathBuf {
    model_dir().join(MODEL_FILE)
}

/// zenz の prompt を作る。直前の文は、末尾の決まった文字数だけを使う。
pub fn build_prompt(context: &str, reading: &str) -> String {
    let context = remove_control_chars(context);
    let context = context_tail(&context);
    let mut prompt = String::new();
    if !context.is_empty() {
        prompt.push(CONTEXT_START);
        prompt.push_str(context);
    }
    prompt.push(READING_START);
    prompt.push_str(&to_katakana(&remove_control_chars(reading)));
    prompt.push(OUTPUT_START);
    prompt
}

fn remove_control_chars(text: &str) -> String {
    text.chars()
        .filter(|c| !CONTROL_CHARS.contains(c))
        .collect()
}

/// 貪欲法で作った表記。
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub text: String,
    /// 選んだ token の対数確率の合計。終わりの token の分を含む。
    pub log_prob: f64,
    /// 選んだ token の数。終わりの token を含む。
    pub tokens: usize,
}

/// 読み込んだ zenz-v3.5-xsmall。
pub struct Zenz {
    tokenizer: Tokenizer,
    network: Network,
}

impl Zenz {
    /// GGUF の file から model を読み込む。
    pub fn load(path: &Path) -> Result<Self, GgufError> {
        let gguf = Gguf::open(path)?;
        let tokenizer = Tokenizer::load(&gguf)?;
        let network = Network::load(&gguf)?;
        if tokenizer.vocab_size() != network.vocab_size() {
            return Err(GgufError::Format(
                "tokenizer の語彙の数が、model の語彙の数と合わない".to_owned(),
            ));
        }
        // model の中の hash の計算は、表記の開始の文字が、決まった 3 つの token になることを前提にしている。
        let marker: Vec<u32> = tokenizer
            .encode(&OUTPUT_START.to_string())
            .into_iter()
            .rev()
            .collect();
        if marker != ENGRAM_MARKER {
            return Err(GgufError::Format(
                "表記の開始の文字の token が、model の前提と合わない".to_owned(),
            ));
        }
        Ok(Zenz { tokenizer, network })
    }

    /// prompt の続きを、貪欲法で作る。
    ///
    /// 終わりの token が出るか、`max_new_tokens` 個の token を作ると止まる。
    /// prompt と作った token の合計が、model が一度に扱える長さを超えると、`ModelError::TooLong` を返す。
    pub fn generate(&self, prompt: &str, max_new_tokens: usize) -> Result<Generated, ModelError> {
        let prompt = self.tokenizer.encode(prompt);
        let mut generated = Generated {
            text: String::new(),
            log_prob: 0.0,
            tokens: 0,
        };
        if prompt.is_empty() {
            return Ok(generated);
        }
        let room = self.network.context_length().saturating_sub(prompt.len());
        if room == 0 {
            return Err(ModelError::TooLong);
        }

        let mut state = self.network.new_state();
        let mut logits = vec![0.0f32; self.network.vocab_size()];
        let (last, head) = prompt.split_last().expect("prompt は空でない");
        for &token in head {
            self.network.step(&mut state, token, None);
        }
        self.network.step(&mut state, *last, Some(&mut logits));

        let mut bytes = Vec::new();
        loop {
            if generated.tokens == max_new_tokens {
                break;
            }
            let best = argmax(&logits);
            generated.log_prob += log_prob(&logits, best);
            generated.tokens += 1;
            if best as u32 == self.tokenizer.eos() {
                break;
            }
            bytes.extend_from_slice(self.tokenizer.piece(best as u32));
            if generated.tokens == max_new_tokens {
                break;
            }
            if generated.tokens == room {
                return Err(ModelError::TooLong);
            }
            self.network
                .step(&mut state, best as u32, Some(&mut logits));
        }
        generated.text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(generated)
    }
}

impl Model for Zenz {
    fn convert(&mut self, context: &str, reading: &str) -> Result<String, ModelError> {
        let reading = remove_control_chars(reading);
        if reading.is_empty() {
            return Ok(String::new());
        }
        let max_new_tokens = reading.chars().count() + OUTPUT_MARGIN;
        Ok(self
            .generate(&build_prompt(context, &reading), max_new_tokens)?
            .text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use yoshina_core::model::CONTEXT_CHARS;

    #[test]
    fn build_prompt_without_context_has_no_context_mark() {
        assert_eq!(
            build_prompt("", "きょうとではたらく"),
            "\u{ee00}キョウトデハタラク\u{ee01}"
        );
    }

    #[test]
    fn build_prompt_with_context_puts_the_context_first() {
        assert_eq!(
            build_prompt("新しい画面に追加する", "きのう"),
            "\u{ee02}新しい画面に追加する\u{ee00}キノウ\u{ee01}"
        );
    }

    #[test]
    fn build_prompt_long_context_keeps_the_last_characters() {
        let context = format!("{}{}", "前".repeat(10), "後".repeat(CONTEXT_CHARS));
        let expected = format!("\u{ee02}{}\u{ee00}ア\u{ee01}", "後".repeat(CONTEXT_CHARS));
        assert_eq!(build_prompt(&context, "あ"), expected);
    }

    #[test]
    fn build_prompt_removes_control_characters_from_the_input() {
        let prompt = build_prompt("前\u{ee00}の\u{ee01}文\u{ee07}", "よ\u{ee02}み");
        assert_eq!(prompt, "\u{ee02}前の文\u{ee00}ヨミ\u{ee01}");
        // 直前の文が区切りの文字だけのときは、直前の文が無いときと同じ prompt になる。
        assert_eq!(
            build_prompt("\u{ee02}\u{ee03}", "あ"),
            build_prompt("", "あ")
        );
    }

    proptest! {
        #[test]
        fn build_prompt_always_has_one_reading_mark_and_one_output_mark(context in "\\PC*", reading in "\\PC*") {
            let prompt = build_prompt(&context, &reading);
            prop_assert_eq!(prompt.chars().filter(|&c| c == READING_START).count(), 1);
            prop_assert_eq!(prompt.chars().filter(|&c| c == OUTPUT_START).count(), 1);
            prop_assert!(prompt.chars().filter(|&c| c == CONTEXT_START).count() <= 1);
            prop_assert!(prompt.ends_with(OUTPUT_START));
            let reading_start = prompt.find(READING_START).unwrap();
            let context_chars = prompt[..reading_start].chars().count();
            prop_assert!(context_chars <= CONTEXT_CHARS + 1);
        }
    }

    #[test]
    fn model_dir_uses_the_environment_variable_or_the_default() {
        // 環境変数を書き換えると、ほかの test に影響する。ここでは、今の環境での結果だけを確かめる。
        let dir = model_dir();
        match std::env::var_os("YOSHINA_MODEL_DIR") {
            Some(value) if !value.is_empty() => assert_eq!(dir, PathBuf::from(value)),
            _ => assert!(dir.ends_with(".local/share/yoshina/models")),
        }
        assert!(default_model_path().starts_with(&dir));
    }
}
