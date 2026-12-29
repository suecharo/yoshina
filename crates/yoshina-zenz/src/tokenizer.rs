//! zenz の tokenizer。
//!
//! GPT-2 の、byte 単位の BPE である。文字列を UTF-8 の byte 列にして、決まった順位で byte 列をつないでいく。
//! zenz の語彙には、2 文字以上の token が無い。そこで、1 文字ずつ token に分ける。

use std::collections::HashMap;

use crate::gguf::{Gguf, GgufError, Value};

/// GGUF の中で、普通の token を表す種類。特殊な token は別の種類である。
const TOKEN_TYPE_NORMAL: i64 = 1;
/// 語彙に無い byte の代わりに使う、特殊な token の文字列。
const UNKNOWN_TOKEN: &str = "[UNK]";
/// つなぐ規則の表で、左と右の byte 列を区切る byte。UTF-8 の byte 列には現れない。
const SEPARATOR: u8 = 0xff;

pub struct Tokenizer {
    /// token の番号から、byte 列を引く表。特殊な token は空である。
    pieces: Vec<Vec<u8>>,
    /// byte 列から、token の番号を引く表。特殊な token は入らない。
    ids: HashMap<Vec<u8>, u32>,
    /// 左、区切り、右の順に並べた byte 列から、つなぐ規則の順位を引く表。
    merges: HashMap<Vec<u8>, usize>,
    eos: u32,
    /// 語彙に無い byte の代わりに使う token。語彙に無いときは、語彙に無い byte を捨てる。
    unknown: Option<u32>,
}

fn format_error<T>(message: impl Into<String>) -> Result<T, GgufError> {
    Err(GgufError::Format(message.into()))
}

/// GPT-2 の語彙の中の文字を、元の byte に戻す。
///
/// GPT-2 の語彙は、byte を 1 つずつ、表示できる文字に置き換えて書いてある。
fn char_to_byte(c: char) -> Option<u8> {
    let code = c as u32;
    let byte = match code {
        33..=126 | 161..=172 | 174..=255 => code,
        256..=288 => code - 256,
        289..=322 => code - 289 + 127,
        323 => 173,
        _ => return None,
    };
    Some(byte as u8)
}

fn decode_piece(text: &str) -> Option<Vec<u8>> {
    text.chars().map(char_to_byte).collect()
}

/// byte 列が、1 つの文字の UTF-8 の byte 列の一部であるかを返す。
fn within_one_char(bytes: &[u8]) -> bool {
    let is_continuation = |byte: &u8| (0x80..=0xbf).contains(byte);
    let Some((first, rest)) = bytes.split_first() else {
        return false;
    };
    let max_rest = match first {
        0x00..=0x7f => 0,
        0x80..=0xbf => 2,
        0xc0..=0xdf => 1,
        0xe0..=0xef => 2,
        0xf0..=0xff => 3,
    };
    rest.len() <= max_rest && rest.iter().all(is_continuation)
}

fn merge_key(left: &[u8], right: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(left.len() + 1 + right.len());
    key.extend_from_slice(left);
    key.push(SEPARATOR);
    key.extend_from_slice(right);
    key
}

impl Tokenizer {
    /// GGUF の設定から tokenizer を作る。
    pub fn load(gguf: &Gguf) -> Result<Self, GgufError> {
        let model = gguf.string("tokenizer.ggml.model")?;
        if model != "gpt2" {
            return format_error(format!("tokenizer {model} には対応していない"));
        }
        let tokens = gguf.array("tokenizer.ggml.tokens")?;
        let types = gguf.array("tokenizer.ggml.token_type")?;
        if tokens.len() != types.len() {
            return format_error("token の数と、token の種類の数が合わない");
        }
        let mut pieces = Vec::with_capacity(tokens.len());
        let mut ids = HashMap::with_capacity(tokens.len());
        let mut unknown = None;
        for (id, (token, token_type)) in tokens.iter().zip(types).enumerate() {
            let (Value::String(token), Value::Signed(token_type)) = (token, token_type) else {
                return format_error("token か、token の種類の形が違う");
            };
            let Ok(id) = u32::try_from(id) else {
                return format_error("token が多すぎる");
            };
            if *token_type != TOKEN_TYPE_NORMAL {
                if token == UNKNOWN_TOKEN {
                    unknown = Some(id);
                }
                pieces.push(Vec::new());
                continue;
            }
            let Some(bytes) = decode_piece(token) else {
                return format_error(format!("token {id} を byte 列に戻せない"));
            };
            ids.insert(bytes.clone(), id);
            pieces.push(bytes);
        }

        let mut merges = HashMap::new();
        for (rank, merge) in gguf.array("tokenizer.ggml.merges")?.iter().enumerate() {
            let Value::String(merge) = merge else {
                return format_error("つなぐ規則が文字列でない");
            };
            let pair = merge
                .split_once(' ')
                .and_then(|(left, right)| Some((decode_piece(left)?, decode_piece(right)?)));
            let Some((left, right)) = pair else {
                return format_error(format!("つなぐ規則 {rank} を読めない"));
            };
            let joined = [left.as_slice(), right.as_slice()].concat();
            if !within_one_char(&joined) {
                return format_error("2 文字にまたがる token には対応していない");
            }
            merges.entry(merge_key(&left, &right)).or_insert(rank);
        }

        let eos = gguf.unsigned("tokenizer.ggml.eos_token_id")?;
        match u32::try_from(eos) {
            Ok(eos) if (eos as usize) < pieces.len() => Ok(Tokenizer {
                pieces,
                ids,
                merges,
                eos,
                unknown,
            }),
            _ => format_error("終わりの token の番号が、語彙の外にある"),
        }
    }

    /// 語彙の token の数を返す。
    pub fn vocab_size(&self) -> usize {
        self.pieces.len()
    }

    /// 文の終わりを表す token の番号を返す。
    pub fn eos(&self) -> u32 {
        self.eos
    }

    /// 文字列を token の列にする。
    ///
    /// 語彙に無い byte は、`[UNK]` の token にする。zenz の語彙には、半角の空白と改行が無い。
    /// 文字列の中に特殊な token の文字列（`</s>` など）があっても、特殊な token にはしない。
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut tokens = Vec::with_capacity(text.len());
        let mut buffer = [0u8; 4];
        for c in text.chars() {
            self.encode_char(c.encode_utf8(&mut buffer).as_bytes(), &mut tokens);
        }
        tokens
    }

    /// 1 文字の byte 列を token にして、`tokens` に足す。
    fn encode_char(&self, bytes: &[u8], tokens: &mut Vec<u32>) {
        // byte ごとの区切りから始めて、順位が一番上の規則で、隣どうしをつないでいく。
        let mut bounds: Vec<usize> = (0..=bytes.len()).collect();
        loop {
            let best = (0..bounds.len().saturating_sub(2))
                .filter_map(|i| {
                    let left = &bytes[bounds[i]..bounds[i + 1]];
                    let right = &bytes[bounds[i + 1]..bounds[i + 2]];
                    self.merges
                        .get(&merge_key(left, right))
                        .map(|&rank| (rank, i))
                })
                .min();
            match best {
                Some((_, i)) => {
                    bounds.remove(i + 1);
                }
                None => break,
            }
        }
        for pair in bounds.windows(2) {
            let part = &bytes[pair[0]..pair[1]];
            match self.ids.get(part) {
                Some(&id) => tokens.push(id),
                None => tokens.extend(self.unknown),
            }
        }
    }

    /// token の byte 列を返す。特殊な token と、語彙に無い番号は、空の byte 列になる。
    pub fn piece(&self, token: u32) -> &[u8] {
        self.pieces.get(token as usize).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
pub(crate) mod testing {
    /// byte 列を、GPT-2 の語彙の書き方の文字列にする。
    pub fn encode_piece(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|&byte| {
                let code = match byte {
                    33..=126 | 161..=172 | 174..=255 => u32::from(byte),
                    0..=32 => u32::from(byte) + 256,
                    127..=160 => u32::from(byte) - 127 + 289,
                    173 => 323,
                };
                char::from_u32(code).unwrap()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::encode_piece;
    use super::*;
    use crate::gguf::testing::{TestValue, build};
    use proptest::prelude::*;

    /// 「あ」「い」と ASCII の一部だけを持つ、小さい語彙の tokenizer を作る。
    fn small_tokenizer(extra_merges: &[(&[u8], &[u8])]) -> Result<Tokenizer, GgufError> {
        let mut pieces: Vec<Vec<u8>> = vec![b"[UNK]".to_vec(), b"<s>".to_vec(), b"</s>".to_vec()];
        let mut types = vec![3, 3, 3];
        for byte in [
            b'a', b'b', b'<', b's', b'>', b' ', 0xe3, 0x81, 0x82, 0x84, 0x86,
        ] {
            pieces.push(vec![byte]);
            types.push(1);
        }
        for piece in [&[0xe3, 0x81][..], "あ".as_bytes(), "い".as_bytes()] {
            pieces.push(piece.to_vec());
            types.push(1);
        }
        let mut merges: Vec<(&[u8], &[u8])> = vec![
            (&[0xe3], &[0x81]),
            (&[0xe3, 0x81], &[0x82]),
            (&[0xe3, 0x81], &[0x84]),
        ];
        merges.extend(extra_merges);
        let tokens: Vec<String> = pieces.iter().map(|piece| encode_piece(piece)).collect();
        let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
        let merges: Vec<String> = merges
            .iter()
            .map(|(left, right)| format!("{} {}", encode_piece(left), encode_piece(right)))
            .collect();
        let merges: Vec<&str> = merges.iter().map(String::as_str).collect();
        let data = build(
            &[
                ("tokenizer.ggml.model", TestValue::Str("gpt2")),
                ("tokenizer.ggml.tokens", TestValue::Strings(&tokens)),
                ("tokenizer.ggml.token_type", TestValue::I32s(&types)),
                ("tokenizer.ggml.merges", TestValue::Strings(&merges)),
                ("tokenizer.ggml.eos_token_id", TestValue::U32(2)),
            ],
            &[],
        );
        Tokenizer::load(&Gguf::parse(data)?)
    }

    fn id(tokenizer: &Tokenizer, bytes: &[u8]) -> u32 {
        tokenizer.ids[bytes]
    }

    proptest! {
        #[test]
        fn char_to_byte_inverts_the_gpt2_mapping(byte in any::<u8>()) {
            let piece = encode_piece(&[byte]);
            prop_assert_eq!(decode_piece(&piece), Some(vec![byte]));
        }
    }

    #[test]
    fn char_to_byte_unknown_character_returns_none() {
        assert_eq!(char_to_byte('あ'), None);
        assert_eq!(char_to_byte('\u{144}'), None);
        // 表示できない byte は、別の文字に置き換えてある。
        assert_eq!(char_to_byte(' '), None);
        assert_eq!(char_to_byte('Ġ'), Some(b' '));
    }

    #[test]
    fn within_one_char_accepts_parts_of_a_single_character() {
        assert!(within_one_char(b"a"));
        assert!(within_one_char(&[0xe3, 0x81]));
        assert!(within_one_char("あ".as_bytes()));
        assert!(within_one_char(&[0x81, 0x82]));
        assert!(within_one_char("😀".as_bytes()));
        assert!(!within_one_char(b""));
        assert!(!within_one_char(b"ab"));
        assert!(!within_one_char("ああ".as_bytes()));
        assert!(!within_one_char(&[0x82, 0xe3]));
        assert!(!within_one_char(&[0xc3, 0x81, 0x82]));
    }

    #[test]
    fn encode_character_in_the_vocabulary_becomes_one_token() {
        let tokenizer = small_tokenizer(&[]).unwrap();
        let tokens = tokenizer.encode("あいa b");
        let expected = [
            id(&tokenizer, "あ".as_bytes()),
            id(&tokenizer, "い".as_bytes()),
            id(&tokenizer, b"a"),
            id(&tokenizer, b" "),
            id(&tokenizer, b"b"),
        ];
        assert_eq!(tokens, expected);
    }

    #[test]
    fn encode_character_outside_the_vocabulary_becomes_byte_tokens() {
        let tokenizer = small_tokenizer(&[]).unwrap();
        // 「う」は E3 81 86 である。先頭の 2 byte だけが、つないだ token になる。
        assert_eq!(
            tokenizer.encode("う"),
            [id(&tokenizer, &[0xe3, 0x81]), id(&tokenizer, &[0x86])]
        );
    }

    #[test]
    fn encode_byte_without_a_token_becomes_the_unknown_token() {
        let tokenizer = small_tokenizer(&[]).unwrap();
        // 「え」は E3 81 88 で、0x88 の token は語彙に無い。「z」の token も無い。
        assert_eq!(
            tokenizer.encode("zえa"),
            [0, id(&tokenizer, &[0xe3, 0x81]), 0, id(&tokenizer, b"a")]
        );
        assert_eq!(tokenizer.encode(""), []);
    }

    #[test]
    fn encode_text_of_a_special_token_does_not_become_the_special_token() {
        let tokenizer = small_tokenizer(&[]).unwrap();
        let tokens = tokenizer.encode("<s>");
        assert_eq!(
            tokens,
            [
                id(&tokenizer, b"<"),
                id(&tokenizer, b"s"),
                id(&tokenizer, b">")
            ]
        );
        assert!(!tokens.contains(&1));
    }

    #[test]
    fn piece_returns_bytes_and_special_tokens_are_empty() {
        let tokenizer = small_tokenizer(&[]).unwrap();
        assert_eq!(
            tokenizer.piece(id(&tokenizer, "あ".as_bytes())),
            "あ".as_bytes()
        );
        assert_eq!(tokenizer.piece(tokenizer.eos()), b"");
        assert_eq!(tokenizer.piece(0), b"");
        assert_eq!(tokenizer.piece(9999), b"");
        assert_eq!(tokenizer.eos(), 2);
    }

    #[test]
    fn load_merge_across_characters_returns_error() {
        assert!(small_tokenizer(&[(b"a", b"b")]).is_err());
        assert!(small_tokenizer(&[("あ".as_bytes(), &[0xe3])]).is_err());
    }

    proptest! {
        #[test]
        fn encode_then_pieces_restores_text_made_of_known_characters(text in "[あいab ]*") {
            let tokenizer = small_tokenizer(&[]).unwrap();
            let bytes: Vec<u8> = tokenizer.encode(&text).iter().flat_map(|&token| tokenizer.piece(token).to_vec()).collect();
            prop_assert_eq!(bytes, text.as_bytes());
        }

        #[test]
        fn encode_arbitrary_text_never_panics(text in "\\PC*") {
            let tokenizer = small_tokenizer(&[]).unwrap();
            let tokens = tokenizer.encode(&text);
            prop_assert!(tokens.iter().all(|&token| (token as usize) < tokenizer.vocab_size()));
        }
    }
}
