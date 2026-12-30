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
use crate::linalg::{argmax, log_prob, top_log_probs};
use crate::network::{ENGRAM_MARKER, Network, State};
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
/// 候補にする表記の、対数確率の下限を決める値。先頭の表記の対数確率から、この値を引いた値が下限である。
///
/// 確率がとても低い表記には、読みに無い文字が付いた表記が混じる。
const CANDIDATE_MARGIN: f64 = 8.0;
/// Unicode の私用領域。zenz の prompt の区切りの文字が、この範囲にある。
const PRIVATE_USE: std::ops::RangeInclusive<char> = '\u{e000}'..='\u{f8ff}';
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

impl Zenz {
    /// prompt の続きが、`surfaces` のそれぞれの表記になる確率の、対数を返す。終わりの token の確率を含む。
    ///
    /// prompt と表記の token の合計が、model が一度に扱える長さを超えると、`ModelError::TooLong` を返す。
    pub fn score(&self, prompt: &str, surfaces: &[&str]) -> Result<Vec<f64>, ModelError> {
        let prompt = self.tokenizer.encode(prompt);
        let Some((last, head)) = prompt.split_last() else {
            return Ok(vec![0.0; surfaces.len()]);
        };
        if surfaces.is_empty() {
            return Ok(Vec::new());
        }
        let room = self.network.context_length().saturating_sub(prompt.len());

        // prompt の計算は 1 回だけ行い、表記ごとに状態を複製する。
        let mut prompt_state = self.network.new_state();
        let mut prompt_logits = vec![0.0f32; self.network.vocab_size()];
        for &token in head {
            self.network.step(&mut prompt_state, token, None);
        }
        self.network
            .step(&mut prompt_state, *last, Some(&mut prompt_logits));

        let mut scores = Vec::with_capacity(surfaces.len());
        let mut logits = vec![0.0f32; prompt_logits.len()];
        for surface in surfaces {
            let tokens = self.tokenizer.encode(surface);
            // 表記の token と、終わりの token が入る長さが要る。
            if tokens.len() >= room {
                return Err(ModelError::TooLong);
            }
            let mut state = prompt_state.clone();
            logits.copy_from_slice(&prompt_logits);
            let mut total = 0.0;
            for &token in &tokens {
                total += log_prob(&logits, token as usize);
                self.network.step(&mut state, token, Some(&mut logits));
            }
            total += log_prob(&logits, self.tokenizer.eos() as usize);
            scores.push(total);
        }
        Ok(scores)
    }
}

/// beam search の途中の表記。
struct Beam {
    state: State,
    /// 次の token の logits。
    logits: Vec<f32>,
    bytes: Vec<u8>,
    log_prob: f64,
    tokens: usize,
}

impl Zenz {
    /// prompt の続きを、beam search で作る。確率の高い順に、`beam` 個までの表記を返す。
    ///
    /// 表記は、終わりの token が出るか、`max_new_tokens` 個の token を作ると終わる。
    /// 終わった表記が 1 つも無いまま、prompt と作った token の合計が、model が一度に扱える長さを超えると、`ModelError::TooLong` を返す。
    pub fn generate_beam(
        &self,
        prompt: &str,
        max_new_tokens: usize,
        beam: usize,
    ) -> Result<Vec<Generated>, ModelError> {
        let prompt = self.tokenizer.encode(prompt);
        if prompt.is_empty() || beam == 0 || max_new_tokens == 0 {
            return Ok(Vec::new());
        }
        let room = self.network.context_length().saturating_sub(prompt.len());
        if room == 0 {
            return Err(ModelError::TooLong);
        }

        // prompt の計算は 1 回だけ行い、表記ごとに状態を複製する。
        let mut state = self.network.new_state();
        let mut logits = vec![0.0f32; self.network.vocab_size()];
        let (last, head) = prompt.split_last().expect("prompt は空でない");
        for &token in head {
            self.network.step(&mut state, token, None);
        }
        self.network.step(&mut state, *last, Some(&mut logits));

        let mut live = vec![Beam {
            state,
            logits,
            bytes: Vec::new(),
            log_prob: 0.0,
            tokens: 0,
        }];
        // 終わった表記。確率の高い順に、`beam` 個までを持つ。
        let mut finished: Vec<Generated> = Vec::new();
        let mut too_long = false;
        while !live.is_empty() {
            // 続きの token を、途中の表記ごとに `beam` 個ずつ集めて、確率の高い順に `beam` 個を残す。
            let mut steps: Vec<(usize, u32, f64)> = Vec::with_capacity(live.len() * beam);
            for (parent, one) in live.iter().enumerate() {
                for (token, log_prob) in top_log_probs(&one.logits, beam) {
                    steps.push((parent, token as u32, one.log_prob + log_prob));
                }
            }
            steps.sort_by(|a, b| b.2.total_cmp(&a.2));
            steps.truncate(beam);

            let mut children = vec![0usize; live.len()];
            for &(parent, _, _) in &steps {
                children[parent] += 1;
            }
            let mut parents: Vec<Option<Beam>> = live.into_iter().map(Some).collect();
            live = Vec::with_capacity(beam);
            for (parent, token, log_prob) in steps {
                children[parent] -= 1;
                // 最後の続きには、複製せずに、元の状態を渡す。
                let source = if children[parent] == 0 {
                    parents[parent].take()
                } else {
                    None
                };
                let one = source.as_ref().or(parents[parent].as_ref());
                let one = one.expect("続きの元の表記がある");
                let tokens = one.tokens + 1;
                if token == self.tokenizer.eos() {
                    finished.push(Generated {
                        text: String::from_utf8_lossy(&one.bytes).into_owned(),
                        log_prob,
                        tokens,
                    });
                    continue;
                }
                let mut bytes = one.bytes.clone();
                bytes.extend_from_slice(self.tokenizer.piece(token));
                if tokens == max_new_tokens {
                    finished.push(Generated {
                        text: String::from_utf8_lossy(&bytes).into_owned(),
                        log_prob,
                        tokens,
                    });
                    continue;
                }
                if tokens == room {
                    too_long = true;
                    continue;
                }
                let (mut state, mut logits) = match source {
                    Some(owned) => (owned.state, owned.logits),
                    None => (one.state.clone(), vec![0.0f32; one.logits.len()]),
                };
                self.network.step(&mut state, token, Some(&mut logits));
                live.push(Beam {
                    state,
                    logits,
                    bytes,
                    log_prob,
                    tokens,
                });
            }

            finished.sort_by(|a, b| b.log_prob.total_cmp(&a.log_prob));
            finished.truncate(beam);
            // 途中の表記の確率は、token を足すたびに下がる。終わった表記の `beam` 番目より低い表記は、続けても残らない。
            if finished.len() == beam {
                let lowest = finished[beam - 1].log_prob;
                live.retain(|one| one.log_prob > lowest);
            }
        }
        if finished.is_empty() && too_long {
            return Err(ModelError::TooLong);
        }
        Ok(finished)
    }
}

impl Model for Zenz {
    fn candidates(
        &mut self,
        context: &str,
        reading: &str,
        count: usize,
    ) -> Result<Vec<String>, ModelError> {
        let reading = remove_control_chars(reading);
        if reading.is_empty() || count == 0 {
            return Ok(Vec::new());
        }
        let max_new_tokens = reading.chars().count() + OUTPUT_MARGIN;
        let generated =
            self.generate_beam(&build_prompt(context, &reading), max_new_tokens, count)?;
        let best = generated.first().map_or(0.0, |one| one.log_prob);
        let mut candidates: Vec<String> = Vec::with_capacity(generated.len());
        for one in generated {
            if best - one.log_prob > CANDIDATE_MARGIN {
                break;
            }
            // 文字の途中で終わった表記と、区切りの文字が入った表記は、候補にしない。
            let broken = one
                .text
                .contains(|c| c == char::REPLACEMENT_CHARACTER || PRIVATE_USE.contains(&c));
            if !one.text.is_empty() && !broken && !candidates.contains(&one.text) {
                candidates.push(one.text);
            }
        }
        Ok(candidates)
    }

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

    fn log_probs(
        &mut self,
        context: &str,
        reading: &str,
        surfaces: &[&str],
    ) -> Result<Vec<f64>, ModelError> {
        let reading = remove_control_chars(reading);
        self.score(&build_prompt(context, &reading), surfaces)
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
