//! 変換を terminal から試す道具と、変換の精度を測る道具。

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use serde::Deserialize;
use yoshina_core::candidate::{candidate_list, push_typed_reading};
use yoshina_core::convert::{candidates, convert};
use yoshina_core::date::Date;
use yoshina_core::english::add_english;
use yoshina_core::records::{Counts, chosen_segments, count, replays};
use yoshina_core::segment::segments;
use yoshina_core::store::{Record, Store, learning_dir};
use yoshina_core::typo::corrected;
use yoshina_zenz::Zenz;

const USAGE: &str = "\
使い方:
  yoshina [--model <GGUF の file>] convert [--context <直前の文>] [--segments] [--candidates <数>] [--today <YYYY-MM-DD>] <読み>
      読みを、Mac に入れた yoshina と同じ方法で変換して、表記を表示する。
      --segments を付けると、文節ごとに、表記と読みを tab で区切って表示する。
      --candidates を付けると、候補の一覧を表示する。数は、model に作らせる候補の数である。説明がある候補は、表記と説明を tab で区切って表示する。
      --today を付けると、その日を今日として、日付の候補も並べる。
  yoshina segments
      標準入力の 1 行を 1 件として読み、読みと表記を文節に分ける。model は使わない。
      1 行は、読みと表記を tab で区切る。1 件ごとに、文節の読みと表記を、tab で区切って 1 行に並べる。
  yoshina [--model <GGUF の file>] eval ajimee [--outputs] [--candidates <数>] <evaluation_items.json>
      AJIMEE-Bench の一致率と、1 件の変換の時間を表示する。--outputs を付けると、1 件ごとの表記も表示する。
      --candidates を付けると、正解が候補の一覧の何番目までに入るかと、一覧を作る時間も表示する。
  yoshina [--model <GGUF の file>] eval pairs [--candidates <数>]
      標準入力の 1 行を 1 件として読み、eval ajimee と同じ値を表示する。
      1 行は、直前の文、読み、正解の表記を tab で区切る。正解の表記は 2 つ以上書ける。
  yoshina [--model <GGUF の file>] eval records [--since <YYYY-MM-DD>] [--replay] [--outputs]
      学習の data を置く dir の確定の記録から、ユーザーが、変換で表示された表記をどう扱ったかを数える。
      --since を付けると、その日（協定世界時）より後の記録だけを数える。
      --replay を付けると、記録の直前の文と読みを、今の変換で変換して、確定した表記と同じになる確定を数える。
      --outputs を付けると、選び直した文節と、今の変換が確定した表記と違う確定の、読みと表記も表示する。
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

/// `YYYY-MM-DD` の形の日付を読む。
fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::new(year, month, day)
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
        ["segments"] => split_pairs(),
        ["convert", ..] => {
            let mut rest = args[1..].to_vec();
            let context = take_option(&mut rest, "--context")?.unwrap_or_default();
            let show_segments = take_flag(&mut rest, "--segments");
            let count = take_count(&mut rest)?;
            let today = match take_option(&mut rest, "--today")? {
                Some(text) => Some(
                    parse_date(&text)
                        .ok_or_else(|| format!("--today の値が日付でない: {text}\n\n{USAGE}"))?,
                ),
                None => None,
            };
            let [reading] = rest.as_slice() else {
                return Err(USAGE.to_owned());
            };
            // Mac に入れた yoshina は、変換の前に、打ち間違いの読みを直す。
            let typed = reading;
            let reading = &corrected(typed);
            let mut zenz = load()?;
            let started = Instant::now();
            let surface = convert(&mut zenz, &context, reading);
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            println!("{surface}");
            eprintln!("{elapsed:.1} ms");
            if show_segments {
                for segment in segments(reading, &surface) {
                    println!("{}\t{}", segment.surface, segment.reading);
                }
            }
            if let Some(count) = count {
                let started = Instant::now();
                let mut list = candidate_list(&mut zenz, &context, reading, &surface, count, today);
                add_english(&mut list, "", "");
                push_typed_reading(&mut list, reading, typed);
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                for candidate in &list[1..] {
                    if candidate.description.is_empty() {
                        println!("{}", candidate.surface);
                    } else {
                        println!("{}\t{}", candidate.surface, candidate.description);
                    }
                }
                eprintln!("候補の一覧: {elapsed:.1} ms");
            }
            Ok(())
        }
        ["eval", "ajimee", ..] => {
            let mut rest = args[2..].to_vec();
            let outputs = take_flag(&mut rest, "--outputs");
            let count = take_count(&mut rest)?;
            let [path] = rest.as_slice() else {
                return Err(USAGE.to_owned());
            };
            let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
            let items: Vec<AjimeeItem> =
                serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
            let items = items
                .into_iter()
                .map(|item| Item {
                    index: item.index,
                    context: item.context_text,
                    reading: item.input,
                    expected: item.expected_output,
                })
                .collect();
            evaluate(&mut load()?, items, outputs, count)
        }
        ["eval", "pairs", ..] => {
            let mut rest = args[2..].to_vec();
            let count = take_count(&mut rest)?;
            if !rest.is_empty() {
                return Err(USAGE.to_owned());
            }
            evaluate(&mut load()?, read_pairs()?, false, count)
        }
        ["eval", "records", ..] => {
            let mut rest = args[2..].to_vec();
            let since = take_option(&mut rest, "--since")?;
            if since
                .as_deref()
                .is_some_and(|date| parse_date(date).is_none())
            {
                return Err(format!("--since の値が日付でない\n\n{USAGE}"));
            }
            let replay = take_flag(&mut rest, "--replay");
            let outputs = take_flag(&mut rest, "--outputs");
            if !rest.is_empty() {
                return Err(USAGE.to_owned());
            }
            let store = Store::open(&learning_dir()).map_err(|error| error.to_string())?;
            let mut records = Vec::new();
            let lines = store.load_records(since.as_deref(), |record| records.push(record));
            println!("確定の記録の行: {lines}");
            print_counts(&count(&records));
            if outputs {
                println!("選び直した文節（回数、読み、変換で表示した表記、確定した表記）:");
                for (times, reading, shown, confirmed) in chosen_segments(&records) {
                    println!("{times}\t{reading}\t{shown}\t{confirmed}");
                }
            }
            if replay {
                replay_records(&mut load()?, &records, outputs)?;
            }
            Ok(())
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

/// `--candidates` の値を `args` から取り除いて返す。
fn take_count(args: &mut Vec<String>) -> Result<Option<usize>, String> {
    match take_option(args, "--candidates")? {
        Some(value) => value
            .parse()
            .map(Some)
            .map_err(|_| format!("--candidates の値が数でない\n\n{USAGE}")),
        None => Ok(None),
    }
}

/// 精度を測る 1 件。
struct Item {
    index: String,
    context: String,
    reading: String,
    expected: Vec<String>,
}

/// 標準入力から、tab で区切った件を読む。
fn read_pairs() -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for (number, line) in std::io::stdin().lock().lines().enumerate() {
        let line = line.map_err(|error| error.to_string())?;
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split('\t').map(str::to_owned);
        let (Some(context), Some(reading)) = (fields.next(), fields.next()) else {
            return Err(format!("{} 行目に、読みが無い", number + 1));
        };
        let expected: Vec<String> = fields.collect();
        if reading.is_empty() || expected.is_empty() {
            return Err(format!("{} 行目に、読みか正解の表記が無い", number + 1));
        }
        items.push(Item {
            index: (number + 1).to_string(),
            context,
            reading,
            expected,
        });
    }
    Ok(items)
}

/// 小さい順に並べた時間から、中央値、90% の位置の値、最大の値を文字列にする。
fn summarize(times: &mut [f64]) -> String {
    times.sort_by(f64::total_cmp);
    format!(
        "中央値 {:.1} ms、90% {:.1} ms、最大 {:.1} ms",
        percentile(times, 0.5),
        percentile(times, 0.9),
        times[times.len() - 1]
    )
}

/// 一致率と、1 件の時間を表示する。`count` を渡すと、候補の一覧も作って、正解の順位を数える。
fn evaluate(
    zenz: &mut Zenz,
    items: Vec<Item>,
    outputs: bool,
    count: Option<usize>,
) -> Result<(), String> {
    if items.is_empty() {
        return Err("1 件も無い".to_owned());
    }
    let total = items.len();
    let percent = |matched: usize| matched as f64 / total as f64 * 100.0;
    let mut matched = 0;
    let mut times = Vec::with_capacity(total);
    let mut list_times = Vec::with_capacity(total);
    // 正解が、候補の一覧のその順位にあった件数。
    let mut ranks: Vec<usize> = Vec::new();
    let mut lengths = Vec::with_capacity(total);
    for item in &items {
        // Mac に入れた yoshina は、変換の前に、打ち間違いの読みを直す。
        let reading = corrected(&item.reading);
        let started = Instant::now();
        let surface = convert(zenz, &item.context, &reading);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        if item.expected.contains(&surface) {
            matched += 1;
        }
        if outputs {
            println!("{}\t{surface}", item.index);
        }
        if let Some(count) = count {
            let started = Instant::now();
            let list = candidates(zenz, &item.context, &reading, &surface, count);
            list_times.push(started.elapsed().as_secs_f64() * 1000.0);
            lengths.push(list.len() as f64);
            if let Some(rank) = list
                .iter()
                .position(|candidate| item.expected.contains(candidate))
            {
                if ranks.len() <= rank {
                    ranks.resize(rank + 1, 0);
                }
                ranks[rank] += 1;
            }
        }
    }
    println!("一致: {matched}/{total} ({:.1}%)", percent(matched));
    println!("1 件の時間: {}", summarize(&mut times));
    if count.is_some() {
        let mut within = 0;
        for (rank, found) in ranks.iter().enumerate() {
            within += found;
            println!(
                "正解が {} 番目までにある: {within}/{total} ({:.1}%)",
                rank + 1,
                percent(within)
            );
        }
        println!("正解が候補の一覧に無い: {}/{total}", total - within);
        lengths.sort_by(f64::total_cmp);
        println!(
            "候補の数: 中央値 {:.0}、最大 {:.0}",
            percentile(&lengths, 0.5),
            lengths[lengths.len() - 1]
        );
        println!("候補の一覧を作る時間: {}", summarize(&mut list_times));
    }
    Ok(())
}

/// `part` と、`whole` に対する割合を、文字列にする。
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        format!("{part}")
    } else {
        format!("{part} ({:.1}%)", part as f64 / whole as f64 * 100.0)
    }
}

/// 確定の記録を数えた値を表示する。読みと表記は表示しない。
fn print_counts(counts: &Counts) {
    println!("確定: {}", counts.commits + counts.predicted);
    println!("変換して確定した: {}", counts.converted);
    println!(
        "  変換で表示した表記のまま確定した: {}",
        share(counts.kept, counts.converted)
    );
    println!(
        "  候補から選び直して確定した: {}",
        share(counts.chosen, counts.converted)
    );
    println!(
        "  確定の直後に文字を消した: {}（表記の全体を消した: {}）",
        share(counts.erased_converted, counts.converted),
        counts.erased_converted_whole
    );
    println!("変換して確定した文節: {}", counts.segments);
    println!(
        "  変換で表示した表記のまま確定した: {}",
        share(counts.kept_segments, counts.segments)
    );
    println!(
        "  候補から選び直した: {}",
        share(counts.chosen_segments, counts.segments)
    );
    println!("学習が表記を替えた文節: {}", counts.learned_segments);
    println!(
        "  替えた表記のまま確定した: {}",
        share(counts.learned_kept, counts.learned_segments)
    );
    println!(
        "  model が作った表記に戻した: {}",
        share(counts.learned_reverted, counts.learned_segments)
    );
    println!(
        "  ほかの表記を選んだ: {}",
        share(counts.learned_other, counts.learned_segments)
    );
    println!(
        "変換せずに確定した: {}（直後に文字を消した: {}）",
        counts.plain, counts.erased_plain
    );
    println!(
        "予測の候補を選んで確定した: {}（直後に文字を消した: {}）",
        counts.predicted, counts.erased_predicted
    );
    println!(
        "入力先の app から読んだ文字を、直前の文にした確定: {}",
        counts.read
    );
}

/// 確定の記録の直前の文と読みを、今の変換で変換して、確定した表記と同じになる確定を数える。
///
/// 学習で覚えた内容は使わない。`outputs` が真のときは、今の変換が確定した表記と違う確定の、読みと表記も表示する。
fn replay_records(zenz: &mut Zenz, records: &[Record], outputs: bool) -> Result<(), String> {
    let (replays, unknown) = replays(records);
    println!(
        "今の変換で測り直した確定: {}（直前の文が記録に無い確定 {unknown} を除く）",
        replays.len()
    );
    if replays.is_empty() {
        return Ok(());
    }
    let total = replays.len();
    let (mut then, mut now, mut fixed, mut broken) = (0, 0, 0, 0);
    let mut times = Vec::with_capacity(total);
    let mut different = Vec::new();
    for replay in &replays {
        // Mac に入れた yoshina は、変換の前に、打ち間違いの読みを直す。
        let reading = corrected(&replay.reading);
        let started = Instant::now();
        let surface = convert(zenz, &replay.context, &reading);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        let matched_then = replay.model == replay.confirmed;
        let matched_now = surface == replay.confirmed;
        then += usize::from(matched_then);
        now += usize::from(matched_now);
        fixed += usize::from(!matched_then && matched_now);
        broken += usize::from(matched_then && !matched_now);
        if !matched_now {
            different.push((replay, surface));
        }
    }
    println!(
        "  記録のときに model が作った表記が、確定した表記と同じ: {}",
        share(then, total)
    );
    println!(
        "  今の変換の表記が、確定した表記と同じ: {}",
        share(now, total)
    );
    println!("  記録のときは違い、今は同じ: {fixed}");
    println!("  記録のときは同じで、今は違う: {broken}");
    println!("1 件の時間: {}", summarize(&mut times));
    if outputs {
        println!("今の変換が、確定した表記と違う確定（直前の文、読み、今の表記、確定した表記）:");
        for (replay, surface) in different {
            println!(
                "{}\t{}\t{surface}\t{}",
                replay.context, replay.reading, replay.confirmed
            );
        }
    }
    Ok(())
}

/// 標準入力から、tab で区切った読みと表記を読み、文節の読みと表記を、tab で区切って 1 行に並べる。
fn split_pairs() -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for (number, line) in std::io::stdin().lock().lines().enumerate() {
        let line = line.map_err(|error| error.to_string())?;
        let Some((reading, surface)) = line.split_once('\t') else {
            return Err(format!("{} 行目に、表記が無い", number + 1));
        };
        let fields: Vec<String> = segments(reading, surface)
            .into_iter()
            .flat_map(|segment| [segment.reading, segment.surface])
            .collect();
        writeln!(out, "{}", fields.join("\t")).map_err(|error| error.to_string())?;
    }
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
