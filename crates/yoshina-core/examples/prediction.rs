//! 予測の候補に使う組を増やしたときの、起動のときに読む時間、組が使う memory、key ごとに探す時間、確定のときに足す時間を測る。
//!
//! 組は、乱数で作る。ユーザーの学習の data は読まない。file は、一時の dir に作って、終わりに消す。
//! 引数は、組の数と、同じ組を確定して増えた行の数である。省略すると、50,000 組と 0 行にする。

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use yoshina_core::key::{Key, KeyEvent};
use yoshina_core::learning::Learning;
use yoshina_core::model::NoModel;
use yoshina_core::session::{Context, Session};
use yoshina_core::store::{PredictionLine, Store};

const NOW: u64 = 1_800_000_000;
const YEAR: u64 = 365 * 24 * 60 * 60;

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

/// かなを 1 文字作る。日本語の読みのように、よく出るかなに偏らせる。
fn kana(rng: &mut Rng) -> char {
    let unit = (rng.next() % 1_000_000) as f64 / 1_000_000.0;
    char::from_u32(0x3042 + (80.0 * unit * unit) as u32).expect("かながある")
}

/// 読み。3 文字から 12 文字のかなである。
fn reading(rng: &mut Rng) -> String {
    let length = 3 + rng.next() % 10;
    (0..length).map(|_| kana(rng)).collect()
}

/// 表記。1 文字から 8 文字の漢字である。
fn surface(rng: &mut Rng) -> String {
    let length = 1 + rng.next() % 8;
    (0..length)
        .map(|_| char::from_u32(0x4E00 + (rng.next() % 3000) as u32).expect("漢字がある"))
        .collect()
}

/// この process が使っている memory（RSS）を、MB で返す。
fn rss_mb() -> f64 {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps を実行できる");
    let kb: f64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    kb / 1024.0
}

fn file_mb(dir: &Path) -> f64 {
    std::fs::metadata(dir.join("predictions.tsv")).map_or(0.0, |file| file.len() as f64 / 1e6)
}

fn lines(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("predictions.tsv")).map_or(0, |text| text.lines().count())
}

/// `queries` を 1 つずつ探して、1 回の時間の平均と最大を表示する。
fn measure(name: &str, learning: &Learning, queries: &[(String, String)]) {
    let mut total = 0.0;
    let mut worst: f64 = 0.0;
    let mut found = 0;
    for (head, letters) in queries {
        let start = Instant::now();
        found += learning.predict(head, letters).len();
        let elapsed = start.elapsed().as_secs_f64() * 1e6;
        total += elapsed;
        worst = worst.max(elapsed);
    }
    let count = queries.len() as f64;
    println!(
        "{name}: 平均 {:.1} µs、最大 {:.1} µs、候補の平均 {:.1} 個",
        total / count,
        worst,
        found as f64 / count
    );
}

fn main() {
    let pairs: usize = std::env::args()
        .nth(1)
        .map_or(50_000, |text| text.parse().expect("組の数を渡す"));
    let repeated: usize = std::env::args()
        .nth(2)
        .map_or(0, |text| text.parse().expect("増えた行の数を渡す"));
    let dir = std::env::temp_dir().join(format!("yoshina-prediction-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // 乱数で作った組を、予測の候補の file に書く。
    let mut rng = Rng(42);
    let made: Vec<(u64, u32, String, String)> = (0..pairs)
        .map(|_| {
            (
                NOW - rng.next() % YEAR,
                1 + (rng.next() % 30) as u32,
                reading(&mut rng),
                surface(&mut rng),
            )
        })
        .collect();
    let store = Store::open(&dir).expect("一時の dir を作れる");
    store
        .rewrite_predictions(
            made.iter()
                .map(|(time, count, reading, surface)| PredictionLine {
                    time: *time,
                    count: *count,
                    reading,
                    surface,
                }),
        )
        .expect("file に書ける");
    // 同じ組を確定するたびに、回数が 1 の行が増える。
    let again: Vec<PredictionLine> = (0..repeated)
        .map(|_| {
            let pair = &made[(rng.next() % pairs as u64) as usize];
            PredictionLine {
                time: NOW,
                count: 1,
                reading: &pair.2,
                surface: &pair.3,
            }
        })
        .collect();
    store.append_predictions(&again).expect("file に書ける");
    println!(
        "予測の候補の file: {} 行、{:.2} MB（disk の上の大きさ）",
        lines(&dir),
        file_mb(&dir)
    );

    // 起動のときに読む時間と、組が使う memory。
    let before = rss_mb();
    let start = Instant::now();
    let mut learning = Learning::open(&dir, NOW);
    let opened = start.elapsed().as_secs_f64() * 1e3;
    println!("起動のときに読む時間: {opened:.1} ms");
    println!(
        "組が使う memory（RSS の増えた分）: {:.1} MB",
        rss_mb() - before
    );

    // key ごとに探す時間。打った読みは、覚えた読みの先頭の部分である。
    let queries = 20_000;
    let head = |rng: &mut Rng, chars: usize| -> String {
        let pair = &made[(rng.next() % pairs as u64) as usize];
        pair.2.chars().take(chars).collect()
    };
    for chars in 1..=3 {
        let list: Vec<(String, String)> = (0..queries)
            .map(|_| (head(&mut rng, chars), String::new()))
            .collect();
        measure(&format!("かな {chars} 文字で探す"), &learning, &list);
    }
    for chars in 0..=1 {
        let list: Vec<(String, String)> = (0..queries)
            .map(|_| {
                let letter = ["k", "s", "t", "n", "h", "m", "y", "r"][(rng.next() % 8) as usize];
                (head(&mut rng, chars), letter.to_owned())
            })
            .collect();
        measure(
            &format!("かな {chars} 文字と、ひらがなになる前の英字 1 文字で探す"),
            &learning,
            &list,
        );
    }

    // 入力中の key を 1 つ処理する時間。予測の候補を探す時間を含む。
    let mut session = Session::new();
    let mut context = Context::new();
    let typed = 20_000;
    let start = Instant::now();
    for index in 0..typed {
        let key = if index % 6 == 5 {
            Key::Escape
        } else {
            Key::Char(['k', 'a', 's', 'i', 't', 'o'][(rng.next() % 6) as usize])
        };
        session.handle_key(
            KeyEvent::plain(key),
            &mut NoModel,
            &mut context,
            &mut learning,
        );
    }
    println!(
        "入力中の key を 1 つ処理する: 平均 {:.1} µs",
        start.elapsed().as_secs_f64() * 1e6 / f64::from(typed)
    );

    // 確定のときに、組を足す時間。file をまとめ直す確定が、一番長い。
    let commits = pairs / 2 + 2_000;
    let mut total = 0.0;
    let mut worst: f64 = 0.0;
    for index in 0..commits {
        let (reading, surface) = if index % 2 == 0 {
            let pair = &made[(rng.next() % pairs as u64) as usize];
            (pair.2.clone(), pair.3.clone())
        } else {
            (reading(&mut rng), surface(&mut rng))
        };
        learning.set_now(NOW + index as u64);
        let start = Instant::now();
        learning.commit_plain("", &reading, &surface);
        learning.settle();
        let elapsed = start.elapsed().as_secs_f64() * 1e6;
        total += elapsed;
        worst = worst.max(elapsed);
    }
    println!(
        "確定を 1 回記録して、組を足す: 平均 {:.1} µs、最大 {:.1} ms（file をまとめ直した確定）",
        total / commits as f64,
        worst / 1e3
    );
    println!(
        "{commits} 回の確定の後の、予測の候補の file: {} 行、{:.2} MB（disk の上の大きさ）",
        lines(&dir),
        file_mb(&dir)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
