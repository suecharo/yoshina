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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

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
