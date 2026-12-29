//! yoshina のローマ字の表を、Mozc のローマ字の表（`romanji-hiragana.tsv`）と比べる。
//!
//! 使い方: cargo run -p yoshina-core --example compare_romaji <romanji-hiragana.tsv>
//!
//! Mozc の表には、記号の設定で決まる行（「/」で「・」など）が無い。yoshina にだけある行として表示する。

use std::collections::BTreeMap;
use std::process::ExitCode;

use yoshina_core::romaji;

type Rows = BTreeMap<String, (String, String)>;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("使い方: compare_romaji <romanji-hiragana.tsv>");
        return ExitCode::FAILURE;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("{path} を読めない: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut theirs = Rows::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let mut columns = line.split('\t');
        let key = columns.next().unwrap_or_default().to_string();
        let output = columns.next().unwrap_or_default().to_string();
        let pending = columns.next().unwrap_or_default().to_string();
        theirs.insert(key, (output, pending));
    }
    let ours: Rows = romaji::rows()
        .iter()
        .map(|row| (row.key.clone(), (row.output.clone(), row.pending.clone())))
        .collect();

    let mut differences = 0;
    for (key, (output, pending)) in &theirs {
        match ours.get(key) {
            None => {
                differences += 1;
                println!("yoshina に無い: {key} -> {output} {pending}");
            }
            Some(row) if row != &(output.clone(), pending.clone()) => {
                differences += 1;
                println!(
                    "違う: {key} -> Mozc は {output} {pending}、yoshina は {} {}",
                    row.0, row.1
                );
            }
            Some(_) => {}
        }
    }
    let mut only_ours = 0;
    for (key, (output, pending)) in &ours {
        if !theirs.contains_key(key) {
            only_ours += 1;
            println!("yoshina にだけある: {key} -> {output} {pending}");
        }
    }
    println!(
        "Mozc {} 行、yoshina {} 行、Mozc と違う行 {differences} 個、yoshina にだけある行 {only_ours} 個",
        theirs.len(),
        ours.len()
    );
    if differences == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
