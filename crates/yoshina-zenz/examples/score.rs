//! 読みを、渡した表記に変換する確率の対数を表示する。表記を選ぶ決まりの、境目の値を決めるときに使う。
//!
//! 使い方:
//!   score
//!       標準入力の 1 行を 1 件として読む。1 行は、直前の文、読み、1 つ以上の表記を tab で区切る。
//!       1 件ごとに、表記ごとの対数確率と表記を、tab で区切って 1 行に表示する。

use std::io::{BufRead, Write};

use yoshina_core::model::Model;
use yoshina_zenz::{Zenz, default_model_path};

fn main() {
    let path = default_model_path();
    let mut zenz = Zenz::load(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("標準入力を読めない");
        let mut fields = line.split('\t');
        let (Some(context), Some(reading)) = (fields.next(), fields.next()) else {
            continue;
        };
        let surfaces: Vec<&str> = fields.collect();
        let row = match zenz.log_probs(context, reading, &surfaces) {
            Ok(scores) => scores
                .iter()
                .zip(&surfaces)
                .map(|(score, surface)| format!("{score:.3}\t{surface}"))
                .collect::<Vec<_>>()
                .join("\t"),
            Err(error) => format!("{error:?}"),
        };
        writeln!(out, "{reading}\t{row}").expect("標準出力に書けない");
    }
}
