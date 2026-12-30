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

/// 最近計算した prompt の状態を覚える数。
///
/// 変換の本体は、直前の文を付けた prompt の間に、直前の文を付けない prompt を渡す（候補の一覧に並べる、直前の文を渡さずに変換した表記）。
/// 2 つ覚えると、間に別の prompt を渡した後も、直前の文を付けた prompt の状態を使える。
const RECENT_PROMPTS: usize = 2;

/// 計算した prompt と、計算した後の状態。
struct Prompted {
    tokens: Vec<u32>,
    state: State,
    /// prompt の次の token の logits。
    logits: Vec<f32>,
}

/// 読み込んだ zenz-v3.5-xsmall。
pub struct Zenz {
    tokenizer: Tokenizer,
    network: Network,
    /// 最近計算した prompt。新しい順に並ぶ。`RECENT_PROMPTS` 個までである。
    recent: Vec<Prompted>,
    /// `resume` が計算した token の数。
    #[cfg(test)]
    prompted: u64,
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
        Ok(Zenz {
            tokenizer,
            network,
            recent: Vec::new(),
            #[cfg(test)]
            prompted: 0,
        })
    }

    /// prompt の後ろに作れる token の数を返す。prompt が空のときは、`None` を返す。
    ///
    /// prompt が、model が一度に扱える長さに達しているときは、`ModelError::TooLong` を返す。
    fn room(&self, prompt: &[u32]) -> Result<Option<usize>, ModelError> {
        if prompt.is_empty() {
            return Ok(None);
        }
        match self.network.context_length().saturating_sub(prompt.len()) {
            0 => Err(ModelError::TooLong),
            room => Ok(Some(room)),
        }
    }

    /// `state` の続きに `tokens` を渡して、渡した後の状態と、次の token の logits を返す。`tokens` は空でない。
    fn advance(&self, mut state: State, tokens: &[u32]) -> (State, Vec<f32>) {
        let mut logits = vec![0.0f32; self.network.vocab_size()];
        let (last, head) = tokens.split_last().expect("token は空でない");
        for &token in head {
            self.network.step(&mut state, token, None);
        }
        self.network.step(&mut state, *last, Some(&mut logits));
        (state, logits)
    }

    /// prompt を先頭から計算して、計算した後の状態と、次の token の logits を返す。
    ///
    /// `prompt` は、空でなく、model が一度に扱える長さより短い。
    fn start(&self, prompt: &[u32]) -> (State, Vec<f32>) {
        self.advance(self.network.new_state(), prompt)
    }

    /// `start` と同じ値を返す。最近計算した prompt と、先頭が同じ所までは、計算し直さない。
    ///
    /// 変換の本体は、変換、候補、表記の確率で、同じ直前の文と読みを続けて渡す。
    /// 直前の文の token を先頭から計算し直すと、変換の時間の半分以上を使う。
    fn resume(&mut self, prompt: &[u32]) -> (State, Vec<f32>) {
        let shared = |one: &Prompted| {
            let same = one.tokens.iter().zip(prompt).take_while(|(a, b)| a == b);
            same.count()
        };
        // 先頭が一番長く同じ prompt。同じ長さのときは、新しいほうである。
        let best = (0..self.recent.len())
            .max_by_key(|&index| (shared(&self.recent[index]), std::cmp::Reverse(index)));
        let (state, logits) = match best {
            Some(index) if self.recent[index].tokens == prompt => {
                let same = self.recent.remove(index);
                (same.state, same.logits)
            }
            _ => {
                // 次の token の logits を作るために、最後の token は計算する。
                let keep =
                    best.map_or(0, |index| shared(&self.recent[index]).min(prompt.len() - 1));
                let state = match best {
                    Some(index) if keep > 0 => self.recent[index].state.prefix(keep),
                    _ => self.network.new_state(),
                };
                #[cfg(test)]
                {
                    self.prompted += (prompt.len() - keep) as u64;
                }
                self.advance(state, &prompt[keep..])
            }
        };
        self.recent.insert(
            0,
            Prompted {
                tokens: prompt.to_vec(),
                state: state.clone(),
                logits: logits.clone(),
            },
        );
        self.recent.truncate(RECENT_PROMPTS);
        (state, logits)
    }

    /// prompt の続きを、貪欲法で作る。
    ///
    /// 終わりの token が出るか、`max_new_tokens` 個の token を作ると止まる。
    /// prompt と作った token の合計が、model が一度に扱える長さを超えると、`ModelError::TooLong` を返す。
    pub fn generate(&self, prompt: &str, max_new_tokens: usize) -> Result<Generated, ModelError> {
        let prompt = self.tokenizer.encode(prompt);
        match self.room(&prompt)? {
            Some(room) => self.generate_from(self.start(&prompt), room, max_new_tokens),
            None => Ok(Generated {
                text: String::new(),
                log_prob: 0.0,
                tokens: 0,
            }),
        }
    }

    /// 計算した prompt の続きを、貪欲法で作る。`room` は、prompt の後ろに作れる token の数である。
    fn generate_from(
        &self,
        (mut state, mut logits): (State, Vec<f32>),
        room: usize,
        max_new_tokens: usize,
    ) -> Result<Generated, ModelError> {
        let mut generated = Generated {
            text: String::new(),
            log_prob: 0.0,
            tokens: 0,
        };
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
        match self.score_room(&prompt, surfaces) {
            Ok(room) => self.score_from(&self.start(&prompt), room, surfaces),
            Err(decided) => decided,
        }
    }

    /// prompt の後ろに作れる token の数を返す。model を計算せずに結果が決まるときは、その結果を `Err` で返す。
    ///
    /// prompt が空のときは、どの表記の対数確率も 0 である。表記が無いときは、空である。
    /// prompt が、model が一度に扱える長さに達しているときは、`ModelError::TooLong` である。
    #[allow(clippy::type_complexity)]
    fn score_room(
        &self,
        prompt: &[u32],
        surfaces: &[&str],
    ) -> Result<usize, Result<Vec<f64>, ModelError>> {
        if prompt.is_empty() {
            return Err(Ok(vec![0.0; surfaces.len()]));
        }
        if surfaces.is_empty() {
            return Err(Ok(Vec::new()));
        }
        match self.network.context_length().saturating_sub(prompt.len()) {
            0 => Err(Err(ModelError::TooLong)),
            room => Ok(room),
        }
    }

    /// 計算した prompt の続きが、`surfaces` のそれぞれの表記になる確率の、対数を返す。
    ///
    /// prompt の状態は、表記ごとに複製する。`room` は、prompt の後ろに作れる token の数である。
    fn score_from(
        &self,
        (prompt_state, prompt_logits): &(State, Vec<f32>),
        room: usize,
        surfaces: &[&str],
    ) -> Result<Vec<f64>, ModelError> {
        let mut scores = Vec::with_capacity(surfaces.len());
        let mut logits = vec![0.0f32; prompt_logits.len()];
        for surface in surfaces {
            let tokens = self.tokenizer.encode(surface);
            // 表記の token と、終わりの token が入る長さが要る。
            if tokens.len() >= room {
                return Err(ModelError::TooLong);
            }
            let mut state = prompt_state.clone();
            logits.copy_from_slice(prompt_logits);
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
        if beam == 0 || max_new_tokens == 0 {
            return Ok(Vec::new());
        }
        match self.room(&prompt)? {
            Some(room) => self.beam_from(self.start(&prompt), room, max_new_tokens, beam),
            None => Ok(Vec::new()),
        }
    }

    /// 計算した prompt の続きを、beam search で作る。`room` は、prompt の後ろに作れる token の数である。
    ///
    /// `beam` と `max_new_tokens` は 1 以上である。prompt の状態は、表記ごとに複製する。
    fn beam_from(
        &self,
        (state, logits): (State, Vec<f32>),
        room: usize,
        max_new_tokens: usize,
        beam: usize,
    ) -> Result<Vec<Generated>, ModelError> {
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
        let prompt = self.tokenizer.encode(&build_prompt(context, &reading));
        let Some(room) = self.room(&prompt)? else {
            return Ok(Vec::new());
        };
        let started = self.resume(&prompt);
        let generated = self.beam_from(started, room, max_new_tokens, count)?;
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
        let prompt = self.tokenizer.encode(&build_prompt(context, &reading));
        let Some(room) = self.room(&prompt)? else {
            return Ok(String::new());
        };
        let started = self.resume(&prompt);
        Ok(self.generate_from(started, room, max_new_tokens)?.text)
    }

    fn log_probs(
        &mut self,
        context: &str,
        reading: &str,
        surfaces: &[&str],
    ) -> Result<Vec<f64>, ModelError> {
        let reading = remove_control_chars(reading);
        let prompt = self.tokenizer.encode(&build_prompt(context, &reading));
        match self.score_room(&prompt, surfaces) {
            Ok(room) => {
                let started = self.resume(&prompt);
                self.score_from(&started, room, surfaces)
            }
            Err(decided) => decided,
        }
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

    /// 実際の model と、prompt の token を作る関数。
    fn loaded() -> Zenz {
        let path = default_model_path();
        Zenz::load(&path).unwrap_or_else(|error| panic!("{} を読めない: {error}", path.display()))
    }

    fn shared(a: &[u32], b: &[u32]) -> usize {
        a.iter().zip(b).take_while(|(x, y)| x == y).count()
    }

    #[test]
    fn resume_same_prompt_is_not_computed_again() {
        let mut zenz = loaded();
        let prompt = zenz
            .tokenizer
            .encode(&build_prompt("新しい画面に追加する", "きのう"));
        let (_, logits) = zenz.resume(&prompt);
        assert_eq!(zenz.prompted, prompt.len() as u64);
        let (_, again) = zenz.resume(&prompt);
        assert_eq!(zenz.prompted, prompt.len() as u64);
        assert_eq!(again, logits);
        assert_eq!(logits, zenz.start(&prompt).1);
    }

    #[test]
    fn resume_prompt_with_a_shared_head_is_computed_from_the_first_difference() {
        let mut zenz = loaded();
        let first = zenz
            .tokenizer
            .encode(&build_prompt("新しい画面に追加する", "きのう"));
        let second = zenz
            .tokenizer
            .encode(&build_prompt("新しい画面に追加する", "きのうのよる"));
        let same = shared(&first, &second);
        // 直前の文（10 文字）と、読みの先頭の 3 文字が同じである。区切りの文字は、3 つの token になる。
        assert_eq!(same, 3 + 10 + 3 + 3);
        assert!(same < first.len());
        zenz.resume(&first);
        let (_, logits) = zenz.resume(&second);
        assert_eq!(zenz.prompted, (first.len() + second.len() - same) as u64);
        assert_eq!(logits, zenz.start(&second).1);
    }

    #[test]
    fn resume_prompt_that_is_the_head_of_another_computes_its_last_token_again() {
        let mut zenz = loaded();
        let long = zenz.tokenizer.encode(&build_prompt("", "きのうのよる"));
        // 先頭の 5 個の token だけの prompt。
        let short = long[..5].to_vec();
        zenz.resume(&long);
        let (state, logits) = zenz.resume(&short);
        // 次の token の logits を作るために、最後の token だけを計算し直す。
        assert_eq!(zenz.prompted, long.len() as u64 + 1);
        assert_eq!(state.len(), 5);
        assert_eq!(logits, zenz.start(&short).1);
    }

    #[test]
    fn resume_keeps_the_two_most_recent_prompts() {
        let mut zenz = loaded();
        let prompt = |zenz: &Zenz, context: &str, reading: &str| {
            zenz.tokenizer.encode(&build_prompt(context, reading))
        };
        let a = prompt(&zenz, "新しい画面に追加する", "きのう");
        let b = prompt(&zenz, "", "きのう");
        let c = prompt(&zenz, "", "あした");
        zenz.resume(&a);
        zenz.resume(&b);
        let before = zenz.prompted;
        // 1 つ前の prompt も、計算し直さない。
        zenz.resume(&a);
        zenz.resume(&b);
        assert_eq!(zenz.prompted, before);
        // 3 つめの prompt を計算すると、一番古い prompt を忘れる。
        zenz.resume(&c);
        zenz.resume(&b);
        let before = zenz.prompted;
        let (_, logits) = zenz.resume(&a);
        assert!(zenz.prompted > before);
        assert_eq!(logits, zenz.start(&a).1);
        assert!(zenz.recent.len() <= RECENT_PROMPTS);
    }

    #[test]
    fn candidates_and_log_probs_reuse_the_prompt_of_convert() {
        let mut zenz = loaded();
        let (context, reading) = ("新しい画面に追加する", "きのう");
        let prompt = zenz.tokenizer.encode(&build_prompt(context, reading));
        zenz.convert(context, reading).unwrap();
        assert_eq!(zenz.prompted, prompt.len() as u64);
        zenz.candidates(context, reading, 8).unwrap();
        zenz.log_probs(context, reading, &["昨日", "機能"]).unwrap();
        assert_eq!(zenz.prompted, prompt.len() as u64);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]
        #[test]
        fn resume_any_order_of_prompts_returns_the_logits_of_start(
            picks in proptest::collection::vec((0usize..4, 0usize..5), 1..8)
        ) {
            let contexts = ["", "新しい画面に追加する", "新しい画面に", "あ"];
            let readings = ["きのう", "きのうのよる", "き", "あした", "しんきのがめん"];
            let mut zenz = loaded();
            for (context, reading) in picks {
                let prompt = zenz.tokenizer.encode(&build_prompt(contexts[context], readings[reading]));
                let (state, logits) = zenz.resume(&prompt);
                prop_assert_eq!(state.len(), prompt.len());
                prop_assert_eq!(logits, zenz.start(&prompt).1);
            }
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
