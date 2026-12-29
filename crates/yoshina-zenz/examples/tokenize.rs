//! 標準入力の 1 行ごとに、token の番号を空白で区切って表示する。tokenizer を、ほかの実装と比べるときに使う。

use std::io::BufRead;

use yoshina_zenz::gguf::Gguf;
use yoshina_zenz::tokenizer::Tokenizer;

fn main() {
    let path = std::env::args()
        .nth(1)
        .map_or_else(yoshina_zenz::default_model_path, Into::into);
    let gguf = Gguf::open(&path).expect("GGUF の file を読めない");
    let tokenizer = Tokenizer::load(&gguf).expect("tokenizer を読めない");
    for line in std::io::stdin().lock().lines() {
        let tokens = tokenizer.encode(&line.expect("標準入力を読めない"));
        let ids: Vec<String> = tokens.iter().map(u32::to_string).collect();
        println!("{}", ids.join(" "));
    }
}
