//! model を動かす部分の形。

use std::fmt;

/// 直前の文のうち、model に渡す末尾の文字数。
pub const CONTEXT_CHARS: usize = 40;

/// 直前の文から、model に渡す末尾の部分を取り出す。
pub fn context_tail(context: &str) -> &str {
    match context.char_indices().rev().nth(CONTEXT_CHARS - 1) {
        Some((start, _)) => &context[start..],
        None => context,
    }
}

/// model を動かす部分が返す error。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// 直前の文と読みが、model が一度に扱える長さを超えた。
    TooLong,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::TooLong => write!(f, "直前の文と読みが、model が一度に扱える長さを超えた"),
        }
    }
}

impl std::error::Error for ModelError {}

/// model を動かす部分。直前の文と読みを受け取り、表記を返す。
pub trait Model {
    /// 読みを、貪欲法で表記に変換する。
    ///
    /// `reading` は読み、`context` は直前の文である。直前の文が無いときは、空の文字列を渡す。
    fn convert(&mut self, context: &str, reading: &str) -> Result<String, ModelError>;

    /// 読みの表記の候補を、確率の高い順に、`count` 個まで返す。
    ///
    /// 先頭の候補は、`convert` が返す表記と同じとは限らない。
    fn candidates(
        &mut self,
        context: &str,
        reading: &str,
        count: usize,
    ) -> Result<Vec<String>, ModelError>;

    /// 読みを、`surfaces` のそれぞれの表記に変換する確率の、対数を返す。`surfaces` と同じ順に並べる。
    ///
    /// 同じ直前の文と読みで、2 つの表記のどちらが自然かを比べるために使う。
    fn log_probs(
        &mut self,
        context: &str,
        reading: &str,
        surfaces: &[&str],
    ) -> Result<Vec<f64>, ModelError>;
}

/// 読みをそのまま表記として返す model。model の file を読み込めないときに使う。
#[derive(Debug, Clone, Copy, Default)]
pub struct NoModel;

impl Model for NoModel {
    fn convert(&mut self, _context: &str, reading: &str) -> Result<String, ModelError> {
        Ok(reading.to_owned())
    }

    fn candidates(
        &mut self,
        _context: &str,
        reading: &str,
        count: usize,
    ) -> Result<Vec<String>, ModelError> {
        Ok(vec![reading.to_owned(); count.min(1)])
    }

    /// どの表記にも、同じ確率を付ける。
    fn log_probs(
        &mut self,
        _context: &str,
        _reading: &str,
        surfaces: &[&str],
    ) -> Result<Vec<f64>, ModelError> {
        Ok(vec![0.0; surfaces.len()])
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::{Model, ModelError};

    /// test 用の model。受け取った直前の文と読みを覚えて、`reply` が作った表記を返す。
    pub(crate) struct Fake<F> {
        reply: F,
        /// `candidates` が返す候補。`None` のときは、長さの error を返す。
        listed: Option<Vec<String>>,
        /// 読みごとに決めた、`candidates` が返す候補。ここに無い読みには、`listed` を返す。
        listed_for: Vec<(String, Vec<String>)>,
        /// `convert` が受け取った、直前の文と読みの組。
        pub(crate) calls: Vec<(String, String)>,
        /// `candidates` が受け取った、直前の文、読み、候補の数の組。
        pub(crate) list_calls: Vec<(String, String, usize)>,
        /// `log_probs` が、直前の文、読み、表記から、対数確率を決める関数。`None` のときは、長さの error を返す。
        score: Option<fn(&str, &str, &str) -> f64>,
        /// `log_probs` が受け取った、直前の文、読み、表記の組。
        pub(crate) score_calls: Vec<(String, String, Vec<String>)>,
    }

    impl<F: FnMut(&str, &str) -> Result<String, ModelError>> Fake<F> {
        pub(crate) fn new(reply: F) -> Self {
            Fake {
                reply,
                listed: Some(Vec::new()),
                listed_for: Vec::new(),
                calls: Vec::new(),
                list_calls: Vec::new(),
                score: Some(|_, _, _| 0.0),
                score_calls: Vec::new(),
            }
        }

        /// `log_probs` が返す対数確率を決める。関数は、直前の文、読み、表記を受け取る。
        pub(crate) fn scoring(mut self, score: fn(&str, &str, &str) -> f64) -> Self {
            self.score = Some(score);
            self
        }

        /// `log_probs` が、長さの error を返すようにする。
        pub(crate) fn failing_to_score(mut self) -> Self {
            self.score = None;
            self
        }

        /// `candidates` が返す候補を決める。
        pub(crate) fn listing(mut self, candidates: &[&str]) -> Self {
            self.listed = Some(candidates.iter().map(|&c| c.to_owned()).collect());
            self
        }

        /// 読みが `reading` のときに `candidates` が返す候補を決める。
        pub(crate) fn listing_for(mut self, reading: &str, candidates: &[&str]) -> Self {
            let candidates = candidates.iter().map(|&c| c.to_owned()).collect();
            self.listed_for.push((reading.to_owned(), candidates));
            self
        }

        /// `candidates` が、長さの error を返すようにする。
        pub(crate) fn failing_to_list(mut self) -> Self {
            self.listed = None;
            self
        }
    }

    impl<F: FnMut(&str, &str) -> Result<String, ModelError>> Model for Fake<F> {
        fn convert(&mut self, context: &str, reading: &str) -> Result<String, ModelError> {
            self.calls.push((context.to_owned(), reading.to_owned()));
            (self.reply)(context, reading)
        }

        fn candidates(
            &mut self,
            context: &str,
            reading: &str,
            count: usize,
        ) -> Result<Vec<String>, ModelError> {
            self.list_calls
                .push((context.to_owned(), reading.to_owned(), count));
            let for_reading = self.listed_for.iter().find(|(key, _)| key == reading);
            match (for_reading, &self.listed) {
                (Some((_, candidates)), _) | (None, Some(candidates)) => {
                    Ok(candidates.iter().take(count).cloned().collect())
                }
                (None, None) => Err(ModelError::TooLong),
            }
        }

        fn log_probs(
            &mut self,
            context: &str,
            reading: &str,
            surfaces: &[&str],
        ) -> Result<Vec<f64>, ModelError> {
            let listed = surfaces.iter().map(|&surface| surface.to_owned()).collect();
            self.score_calls
                .push((context.to_owned(), reading.to_owned(), listed));
            let score = self.score.ok_or(ModelError::TooLong)?;
            Ok(surfaces
                .iter()
                .map(|surface| score(context, reading, surface))
                .collect())
        }
    }

    /// 読みの中の語を、`words` の表記に置き換える。`words` に無い文字は変えない。
    pub(crate) fn replace_words(reading: &str, words: &[(&str, &str)]) -> String {
        words.iter().fold(reading.to_owned(), |text, (from, to)| {
            text.replace(from, to)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn no_model_returns_the_reading_as_is() {
        assert_eq!(
            NoModel.convert("直前の文", "きのう"),
            Ok("きのう".to_owned())
        );
        assert_eq!(NoModel.convert("", ""), Ok(String::new()));
        assert_eq!(
            NoModel.candidates("直前の文", "きのう", 5),
            Ok(vec!["きのう".to_owned()])
        );
        assert_eq!(NoModel.candidates("", "きのう", 0), Ok(Vec::new()));
    }

    #[test]
    fn no_model_gives_every_surface_the_same_log_prob() {
        assert_eq!(
            NoModel.log_probs("直前の文", "きのう", &["昨日", "機能"]),
            Ok(vec![0.0, 0.0])
        );
        assert_eq!(NoModel.log_probs("", "きのう", &[]), Ok(Vec::new()));
    }

    #[test]
    fn context_tail_short_context_is_returned_as_is() {
        assert_eq!(context_tail(""), "");
        assert_eq!(context_tail("昨日の会議で話した"), "昨日の会議で話した");
        let exact: String = "あ".repeat(CONTEXT_CHARS);
        assert_eq!(context_tail(&exact), exact);
    }

    #[test]
    fn context_tail_long_context_keeps_the_last_characters() {
        let long = format!("{}{}", "前".repeat(5), "後".repeat(CONTEXT_CHARS));
        assert_eq!(context_tail(&long), "後".repeat(CONTEXT_CHARS));
        let one_over = format!("x{}", "あ".repeat(CONTEXT_CHARS));
        assert_eq!(context_tail(&one_over), "あ".repeat(CONTEXT_CHARS));
    }

    proptest! {
        #[test]
        fn context_tail_is_a_suffix_within_the_limit(context in "\\PC*") {
            let tail = context_tail(&context);
            prop_assert!(context.ends_with(tail));
            let expected = context.chars().count().min(CONTEXT_CHARS);
            prop_assert_eq!(tail.chars().count(), expected);
        }
    }
}
