//! 学習を入れたときの、変換、確定、起動の時間を測る。
//!
//! 覚えた内容は、乱数で作る。ユーザーの学習の data は読まない。file は、一時の dir に作って、終わりに消す。
//! 引数は、覚えた内容の file に入れる行の数である。省略すると 100,000 行にする。

use std::time::Instant;

use yoshina_core::key::{Key, KeyEvent};
use yoshina_core::learning::{Event, Learning};
use yoshina_core::session::{Context, Session};
use yoshina_core::store::Store;
use yoshina_zenz::Zenz;

const NOW: u64 = 1_800_000_000;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
}

/// `base` から始まる文字の種類で、`min` 文字から `max` 文字の文字列を作る。
fn text(seed: u64, base: u32, span: u64, min: u64, max: u64) -> String {
    let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let len = min + rng.next() % (max - min + 1);
    (0..len)
        .map(|_| char::from_u32(base + (rng.next() % span) as u32).expect("文字がある"))
        .collect()
}

/// 覚えた内容の file の 1 行ぶんの、乱数で作った出来事。
fn random_event(rng: &mut Rng, words: u64) -> Event {
    let id = rng.next() % words;
    let chosen = rng.next() % 4 != 0;
    if rng.next() % 2 == 0 {
        Event::Reading {
            reading: text(id, 0x3042, 80, 2, 8),
            surface: text(id + words, 0x4E00, 3000, 1, 4),
            gap: (rng.next() % 800) as f64 / 100.0,
            chosen,
        }
    } else {
        Event::Pair {
            from: text(id, 0x4E00, 3000, 1, 3),
            to: text(id + words, 0x4E00, 3000, 1, 3),
            chosen,
        }
    }
}

struct Typing {
    session: Session,
    context: Context,
    learning: Learning,
}

impl Typing {
    fn key(&mut self, zenz: &mut Zenz, key: Key) -> (String, String, f64) {
        let started = Instant::now();
        let response = self.session.handle_key(
            KeyEvent::plain(key),
            zenz,
            &mut self.context,
            &mut self.learning,
        );
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        (response.preedit, response.commit, elapsed)
    }

    /// ローマ字を打って、space で変換する。表示した表記と、space を処理した時間（ms）を返す。
    fn convert(&mut self, zenz: &mut Zenz, keys: &str) -> (String, f64) {
        for c in keys.chars() {
            self.key(zenz, Key::Char(c));
        }
        let (preedit, _, elapsed) = self.key(zenz, Key::Space);
        (preedit, elapsed)
    }

    /// 変換を取り消して、読みを空にする。
    fn cancel(&mut self, zenz: &mut Zenz) {
        self.key(zenz, Key::Escape);
        self.key(zenz, Key::Escape);
    }
}

/// この process が使っている memory（RSS）を、MB で返す。
fn resident() -> f64 {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps を実行できない");
    let kilobytes: f64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("ps の出力が数でない");
    kilobytes / 1024.0
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn main() {
    let lines: u64 = std::env::args()
        .nth(1)
        .map_or(100_000, |text| text.parse().expect("行の数"));
    let mut zenz = Zenz::load(&yoshina_zenz::default_model_path()).expect("model を読めない");

    // 覚えた内容の file を、乱数で作る。
    let dir = std::env::temp_dir().join(format!("yoshina-learning-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::open(&dir).expect("dir を作れない");
    let mut rng = Rng(7);
    let words = (lines / 3).max(1);
    let events: Vec<(u64, Event)> = (0..lines)
        .map(|line| (NOW - lines + line, random_event(&mut rng, words)))
        .collect();
    store.rewrite(&events).expect("file を書けない");
    drop(events);
    let size = std::fs::metadata(dir.join("learned.tsv")).map_or(0, |meta| meta.len());
    println!("覚えた内容の file: {lines} 行、{:.1} MB", size as f64 / 1e6);

    let before = resident();
    let started = Instant::now();
    let learning = Learning::open(&dir, NOW);
    println!(
        "起動のときに、覚えた内容を読む: {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );

    println!(
        "覚えた内容が使う memory: {:.1} MB（読む前の process は {:.1} MB）",
        resident() - before,
        before
    );

    let readings = [
        "kinou",
        "iikanji",
        "atarasiikikaku",
        "kinounotuika",
        "kakuninsitai",
        "komittomesse-jiwo",
    ];
    for (label, learning) in [
        ("覚えた内容が無い", Learning::new()),
        ("覚えた内容がある", learning),
    ] {
        let mut typing = Typing {
            session: Session::new(),
            context: Context::new(),
            learning,
        };
        let mut times = Vec::new();
        for _ in 0..30 {
            for keys in readings {
                times.push(typing.convert(&mut zenz, keys).1);
                typing.cancel(&mut zenz);
            }
        }
        println!(
            "変換（{label}、覚えた表記に当たらない読み）: 中央値 {:.2} ms",
            median(&mut times)
        );

        // 「きのう」の「昨日」を「機能」に、「いい」の「いい」を「良い」に替えて確定する。
        for (keys, wanted) in [("kinou", "機能"), ("ii", "良い")] {
            typing.context.clear();
            typing.convert(&mut zenz, keys);
            let mut shown = String::new();
            for _ in 0..8 {
                shown = typing.key(&mut zenz, Key::Space).0;
                if shown == wanted {
                    break;
                }
            }
            assert_eq!(shown, wanted, "{keys} の候補に {wanted} が無い");
            let (_, commit, elapsed) = typing.key(&mut zenz, Key::Enter);
            println!("確定（{label}、{commit} を新しく選んだ）: {elapsed:.2} ms");
        }
        for (keys, expected) in [
            ("kinou", "機能"),
            ("kinounoyoru", "昨日の夜"),
            ("iikanji", "良い感じ"),
            ("kinoutuikasitanoyoiito", ""),
        ] {
            let mut times = Vec::new();
            let mut shown = String::new();
            for _ in 0..30 {
                typing.context.clear();
                let (preedit, elapsed) = typing.convert(&mut zenz, keys);
                times.push(elapsed);
                shown = preedit;
                typing.cancel(&mut zenz);
            }
            if !expected.is_empty() {
                assert_eq!(shown, expected, "{keys}");
            }
            println!(
                "変換（{label}、{keys} が {shown}）: 中央値 {:.2} ms",
                median(&mut times)
            );
        }
        typing.context.clear();
        typing.convert(&mut zenz, "kinou");
        let (_, commit, elapsed) = typing.key(&mut zenz, Key::Enter);
        println!("確定（{label}、{commit} をそのまま確定した）: {elapsed:.2} ms");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
