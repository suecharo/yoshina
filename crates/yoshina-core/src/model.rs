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
}

/// 読みをそのまま表記として返す model。model の file を読み込めないときに使う。
#[derive(Debug, Clone, Copy, Default)]
pub struct NoModel;

impl Model for NoModel {
    fn convert(&mut self, _context: &str, reading: &str) -> Result<String, ModelError> {
        Ok(reading.to_owned())
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::{Model, ModelError};

    /// test 用の model。受け取った直前の文と読みを覚えて、`reply` が作った表記を返す。
    pub(crate) struct Fake<F> {
        reply: F,
        /// 受け取った、直前の文と読みの組。
        pub(crate) calls: Vec<(String, String)>,
    }

    impl<F: FnMut(&str, &str) -> Result<String, ModelError>> Fake<F> {
        pub(crate) fn new(reply: F) -> Self {
            Fake {
                reply,
                calls: Vec::new(),
            }
        }
    }

    impl<F: FnMut(&str, &str) -> Result<String, ModelError>> Model for Fake<F> {
        fn convert(&mut self, context: &str, reading: &str) -> Result<String, ModelError> {
            self.calls.push((context.to_owned(), reading.to_owned()));
            (self.reply)(context, reading)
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
