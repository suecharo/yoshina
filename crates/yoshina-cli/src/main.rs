//! 変換を terminal から試す道具と、変換の精度を測る道具。

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use serde::Deserialize;
use yoshina_core::model::Model;
use yoshina_zenz::Zenz;

const USAGE: &str = "\
使い方:
  yoshina [--model <GGUF の file>] convert [--context <直前の文>] <読み>
      読みを変換して、表記を表示する。
  yoshina [--model <GGUF の file>] eval ajimee [--outputs] <evaluation_items.json>
      AJIMEE-Bench の一致率と、1 件の変換の時間を表示する。--outputs を付けると、1 件ごとの表記も表示する。
  yoshina [--model <GGUF の file>] generate [--max-new <token の数>]
      標準入力の 1 行を 1 つの prompt として読み、表記、対数確率の合計、token の数、時間（ms）を tab で区切って表示する。
";

/// AJIMEE-Bench の 1 件。
#[derive(Deserialize)]
struct AjimeeItem {
    index: String,
    context_text: String,
    input: String,
    expected_output: Vec<String>,
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// `name` の option を `args` から取り除いて、値を返す。
fn take_option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    match args.iter().position(|arg| arg == name) {
        Some(index) if index + 1 < args.len() => {
            args.remove(index);
            Ok(Some(args.remove(index)))
        }
        Some(_) => Err(format!("{name} の値が無い\n\n{USAGE}")),
        None => Ok(None),
    }
}

/// `name` の flag を `args` から取り除いて、あったかを返す。
fn take_flag(args: &mut Vec<String>, name: &str) -> bool {
    match args.iter().position(|arg| arg == name) {
        Some(index) => {
            args.remove(index);
            true
        }
        None => false,
    }
}

fn run(mut args: Vec<String>) -> Result<(), String> {
    let model_path = take_option(&mut args, "--model")?
        .map_or_else(yoshina_zenz::default_model_path, PathBuf::from);
    let load =
        || Zenz::load(&model_path).map_err(|error| format!("{}: {error}", model_path.display()));
    let command: Vec<&str> = args.iter().map(String::as_str).collect();
    match command.as_slice() {
        ["convert", ..] => {
            let mut rest = args[1..].to_vec();
            let context = take_option(&mut rest, "--context")?.unwrap_or_default();
            let [reading] = rest.as_slice() else {
                return Err(USAGE.to_owned());
            };
            let mut zenz = load()?;
            let started = Instant::now();
            let surface = zenz
                .convert(&context, reading)
                .map_err(|error| error.to_string())?;
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            println!("{surface}");
            eprintln!("{elapsed:.1} ms");
            Ok(())
        }
        ["eval", "ajimee", ..] => {
            let mut rest = args[2..].to_vec();
            let outputs = take_flag(&mut rest, "--outputs");
            let [path] = rest.as_slice() else {
                return Err(USAGE.to_owned());
            };
            eval_ajimee(&mut load()?, path, outputs)
        }
        ["generate", ..] => {
            let mut rest = args[1..].to_vec();
            let max_new = match take_option(&mut rest, "--max-new")? {
                Some(value) => value
                    .parse()
                    .map_err(|_| format!("--max-new の値が数でない\n\n{USAGE}"))?,
                None => 64,
            };
            if !rest.is_empty() {
                return Err(USAGE.to_owned());
            }
            generate(&load()?, max_new)
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// 小さい順に並べた値から、`q` の位置の値を返す。
fn percentile(sorted: &[f64], q: f64) -> f64 {
    sorted[((q * sorted.len() as f64) as usize).min(sorted.len() - 1)]
}

fn eval_ajimee(zenz: &mut Zenz, path: &str, outputs: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let items: Vec<AjimeeItem> =
        serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    if items.is_empty() {
        return Err(format!("{path}: 1 件も無い"));
    }
    let mut matched = 0;
    let mut times = Vec::with_capacity(items.len());
    for item in &items {
        let started = Instant::now();
        let surface = match zenz.convert(&item.context_text, &item.input) {
            Ok(surface) => surface,
            Err(error) => format!("<{error}>"),
        };
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        if item.expected_output.contains(&surface) {
            matched += 1;
        }
        if outputs {
            println!("{}\t{surface}", item.index);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "一致: {matched}/{} ({:.1}%)",
        items.len(),
        matched as f64 / items.len() as f64 * 100.0
    );
    println!(
        "1 件の時間: 中央値 {:.1} ms、90% {:.1} ms、最大 {:.1} ms",
        percentile(&times, 0.5),
        percentile(&times, 0.9),
        times[times.len() - 1]
    );
    Ok(())
}

fn generate(zenz: &Zenz, max_new: usize) -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::stdin().lock().lines() {
        let prompt = line.map_err(|error| error.to_string())?;
        let started = Instant::now();
        let result = zenz.generate(&prompt, max_new);
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        let written = match result {
            Ok(generated) => {
                writeln!(
                    out,
                    "{}\t{:.4}\t{}\t{elapsed:.3}",
                    generated.text, generated.log_prob, generated.tokens
                )
            }
            Err(_) => writeln!(out, "\t0.0000\t0\t{elapsed:.3}"),
        };
        written
            .and_then(|()| out.flush())
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
