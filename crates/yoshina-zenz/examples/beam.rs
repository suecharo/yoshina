//! beam search で作った表記と、表記の対数確率を表示する。候補の数と、候補を落とす基準を決めるときに使う。
//!
//! 使い方:
//!   beam <beam の数> <読み> [直前の文]
//!       表記ごとに、対数確率、token の数、表記を表示する。
//!   beam <beam の数>
//!       標準入力の 1 行を 1 件として読む。1 行は、直前の文と読みを tab で区切る。
//!       1 件ごとに、時間（ms）と、表記ごとの対数確率と表記を、tab で区切って 1 行に表示する。

use std::io::{BufRead, Write};
use std::time::Instant;

use yoshina_zenz::{Generated, OUTPUT_MARGIN, Zenz, build_prompt, default_model_path};

/// `Zenz::candidates` と同じ長さの上限で、beam search を行う。読みが長すぎるときは、空の list を返す。
fn generate(zenz: &Zenz, context: &str, reading: &str, beam: usize) -> (Vec<Generated>, f64) {
    let prompt = build_prompt(context, reading);
    let limit = reading.chars().count() + OUTPUT_MARGIN;
    let started = Instant::now();
    let generated = zenz.generate_beam(&prompt, limit, beam).unwrap_or_default();
    (generated, started.elapsed().as_secs_f64() * 1000.0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(beam) = args.first().and_then(|n| n.parse().ok()) else {
        eprintln!("使い方: beam <beam の数> [<読み> [直前の文]]");
        std::process::exit(1);
    };
    let path = default_model_path();
    let zenz = Zenz::load(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));

    if let Some(reading) = args.get(1) {
        let context = args.get(2).map_or("", String::as_str);
        let (generated, elapsed) = generate(&zenz, context, reading, beam);
        for one in generated {
            println!("{:8.3}\t{}\t{:?}", one.log_prob, one.tokens, one.text);
        }
        eprintln!("{elapsed:.1} ms");
        return;
    }

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("標準入力を読めない");
        let (context, reading) = line.split_once('\t').unwrap_or(("", &line));
        let (generated, elapsed) = generate(&zenz, context, reading, beam);
        let mut row = format!("{elapsed:.3}");
        for one in generated {
            // 表記の中の tab と改行は、区切りと区別できないので、空白にする。
            let text = one.text.replace(['\t', '\n', '\r'], " ");
            row.push_str(&format!("\t{:.4}\t{text}", one.log_prob));
        }
        writeln!(out, "{row}").expect("標準出力に書けない");
    }
}
