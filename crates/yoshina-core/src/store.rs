//! 学習の data の file。
//!
//! file は 3 種類ある。確定の記録は、1 日に 1 つの file で、確定のたびに 1 行を足す。
//! 覚えた内容は、1 つの file で、覚えるたびに 1 行を足す。
//! 予測の候補は、1 つの file で、確定のたびに、覚える組ごとに 1 行を足す。
//! 起動のときに読むのは、覚えた内容の file と、予測の候補の file である。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::learning::{Event, KEEP_SECONDS};

/// 覚えた内容の file の名前。
const LEARNED_FILE: &str = "learned.tsv";
/// 予測の候補の file の名前。
const PREDICTIONS_FILE: &str = "predictions.tsv";
/// 確定の記録の file の、名前の末尾。
const RECORD_SUFFIX: &str = ".tsv";
const DAY_SECONDS: u64 = 24 * 60 * 60;

/// 確定の記録の、1 つの文節。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSegment<'a> {
    pub reading: &'a str,
    /// model が作った表記。変換せずに確定したときは空である。
    pub model: &'a str,
    /// 変換で表示した表記。変換せずに確定したときは空である。
    pub shown: &'a str,
    /// 確定した表記。
    pub confirmed: &'a str,
}

/// 確定の記録から読んだ、1 つの文節。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedSegment {
    pub reading: String,
    /// model が作った表記。変換せずに確定したときは空である。
    pub model: String,
    /// 変換で表示した表記。変換せずに確定したときは空である。
    pub shown: String,
    /// 確定した表記。
    pub confirmed: String,
}

/// 確定の記録の 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// 確定。予測の候補を選んだ確定は入らない。
    Commit {
        time: u64,
        /// 確定した表記をつないだ文字。
        context: String,
        segments: Vec<CommittedSegment>,
    },
    /// 直前の確定の末尾の `count` 文字を、ユーザーが消した。
    Erased { time: u64, count: usize },
    /// 次の行の確定で、入力先の app から読んだ `count` 文字を、直前の文として model に渡した。
    Read { time: u64, count: usize },
    /// 予測の候補を選んだ確定。`typed` は、候補を選んだときに表示していた読みである。
    Predicted {
        time: u64,
        context: String,
        typed: String,
        reading: String,
        surface: String,
    },
}

/// 予測の候補の file の 1 行。読みと表記の組を、`count` 回確定したことを表す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PredictionLine<'a> {
    /// 組を最後に確定した日時。
    pub time: u64,
    pub count: u32,
    pub reading: &'a str,
    pub surface: &'a str,
}

/// 学習の data を置く dir。
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

/// 学習の data を置く dir を返す。環境変数 `YOSHINA_LEARNING_DIR` が無いときは、home の下の既定の dir を返す。
pub fn learning_dir() -> PathBuf {
    match std::env::var_os("YOSHINA_LEARNING_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".local/share/yoshina/learning"),
    }
}

/// tab と改行を、空白にする。1 行の中の区切りに使うためである。
pub(crate) fn field(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

/// 1970-01-01 から数えた日数を、西暦の年、月、日にする。
fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

/// 確定の記録の file の名前。日は、協定世界時で数える。
fn record_name(time: u64) -> String {
    let (year, month, day) = civil(time / DAY_SECONDS);
    format!("{year:04}-{month:02}-{day:02}{RECORD_SUFFIX}")
}

impl Store {
    /// `dir` を、学習の data を置く dir として使う。dir が無いときは、本人だけが読み書きできる権限で作る。
    pub fn open(dir: &Path) -> std::io::Result<Store> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir)?;
        Ok(Store {
            dir: dir.to_owned(),
        })
    }

    /// `name` の file の末尾に、1 行を足す。file が無いときは、本人だけが読み書きできる権限で作る。
    ///
    /// disk に書き終わるのを待たない。待つと、key を処理する時間が、数 ms 延びるためである。
    fn append(&self, name: &str, line: &str) -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(self.dir.join(name))?;
        file.write_all(format!("{line}\n").as_bytes())
    }

    /// `name` の file を、`text` で書き直す。途中で止まっても、元の file が残るように、別の file に書いてから置き換える。
    fn replace(&self, name: &str, text: &str) -> std::io::Result<()> {
        let temporary = self.dir.join(format!("{name}.new"));
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&temporary)?.write_all(text.as_bytes())?;
        fs::rename(&temporary, self.dir.join(name))
    }

    /// 確定の記録に、1 行を足す。
    pub fn append_record(
        &self,
        time: u64,
        context: &str,
        segments: &[RecordSegment],
    ) -> std::io::Result<()> {
        let mut line = format!("C\t{time}\t{}", field(context));
        for segment in segments {
            for text in [
                segment.reading,
                segment.model,
                segment.shown,
                segment.confirmed,
            ] {
                line.push('\t');
                line.push_str(&field(text));
            }
        }
        self.append(&record_name(time), &line)
    }

    /// 確定の記録に、直前の確定の末尾の `count` 文字を、ユーザーが消したことを足す。
    pub fn append_erased(&self, time: u64, count: usize) -> std::io::Result<()> {
        self.append(&record_name(time), &format!("X\t{time}\t{count}"))
    }

    /// 確定の記録に、次の行の確定で、入力先の app から読んだ `count` 文字を、直前の文として model に渡したことを足す。
    ///
    /// 読んだ文字は書かない。yoshina で打っていない文字が入るためである。
    pub fn append_read(&self, time: u64, count: usize) -> std::io::Result<()> {
        self.append(&record_name(time), &format!("L\t{time}\t{count}"))
    }

    /// 確定の記録に、ユーザーが予測の候補を選んで確定したことを足す。
    ///
    /// `typed` は、候補を選んだときに表示していた読みである。`reading` と `surface` は、選んだ候補の読みと表記である。
    pub fn append_predicted(
        &self,
        time: u64,
        context: &str,
        typed: &str,
        reading: &str,
        surface: &str,
    ) -> std::io::Result<()> {
        let line = format!(
            "P\t{time}\t{}\t{}\t{}\t{}",
            field(context),
            field(typed),
            field(reading),
            field(surface)
        );
        self.append(&record_name(time), &line)
    }

    /// 覚えた内容に、1 行を足す。
    pub fn append_event(&self, time: u64, event: &Event) -> std::io::Result<()> {
        self.append(LEARNED_FILE, &event_line(time, event))
    }

    /// 覚えた内容の file を読み、1 行ごとに、日時と出来事を `each` に渡す。file にあった行の数を返す。
    ///
    /// `now` から 1 年より前の行と、読めない行は渡さない。
    /// file の全体を memory に持たずに、1 行ずつ読む。起動のときに使う memory を、増やさないためである。
    pub fn load(&self, now: u64, mut each: impl FnMut(u64, Event)) -> usize {
        let Ok(file) = fs::File::open(self.dir.join(LEARNED_FILE)) else {
            return 0;
        };
        let oldest = now.saturating_sub(KEEP_SECONDS);
        let mut lines = 0;
        for line in BufReader::new(file).lines() {
            lines += 1;
            let Ok(line) = line else {
                continue;
            };
            if let Some((time, event)) = parse_event(&line)
                && time >= oldest
            {
                each(time, event);
            }
        }
        lines
    }

    /// 覚えた内容の file を、`events` で書き直す。
    pub fn rewrite(&self, events: &[(u64, Event)]) -> std::io::Result<()> {
        let mut text = String::new();
        for (time, event) in events {
            text.push_str(&event_line(*time, event));
            text.push('\n');
        }
        self.replace(LEARNED_FILE, &text)
    }

    /// 予測の候補の file に、行を足す。
    pub fn append_predictions(&self, lines: &[PredictionLine]) -> std::io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let text: Vec<String> = lines.iter().map(prediction_line).collect();
        self.append(PREDICTIONS_FILE, &text.join("\n"))
    }

    /// 予測の候補の file を読み、1 行ごとに `each` に渡す。file にあった行の数を返す。
    ///
    /// 読めない行は渡さない。file の全体を memory に持たずに、1 行ずつ読む。
    pub fn load_predictions(&self, mut each: impl FnMut(PredictionLine)) -> usize {
        let Ok(file) = fs::File::open(self.dir.join(PREDICTIONS_FILE)) else {
            return 0;
        };
        let mut lines = 0;
        for line in BufReader::new(file).lines() {
            lines += 1;
            let Ok(line) = line else {
                continue;
            };
            if let Some(parsed) = parse_prediction(&line) {
                each(parsed);
            }
        }
        lines
    }

    /// 予測の候補の file を、`lines` で書き直す。
    pub fn rewrite_predictions<'a>(
        &self,
        lines: impl IntoIterator<Item = PredictionLine<'a>>,
    ) -> std::io::Result<()> {
        let mut text = String::new();
        for line in lines {
            text.push_str(&prediction_line(&line));
            text.push('\n');
        }
        self.replace(PREDICTIONS_FILE, &text)
    }

    /// 確定の記録の file を、日の古い順に読み、1 行ごとに `each` に渡す。file にあった行の数を返す。
    ///
    /// `since` は `YYYY-MM-DD` の形の日で、渡すと、その日より前の日の file を読まない。読めない行は渡さない。
    pub fn load_records(&self, since: Option<&str>, mut each: impl FnMut(Record)) -> usize {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return 0;
        };
        // 日付の名前は、文字の順が、日の順である。
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_record_name(name) && since.is_none_or(|since| name.as_str() >= since))
            .collect();
        names.sort();
        let mut lines = 0;
        for name in names {
            let Ok(file) = fs::File::open(self.dir.join(name)) else {
                continue;
            };
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                lines += 1;
                if let Some(record) = parse_record(&line) {
                    each(record);
                }
            }
        }
        lines
    }

    /// `now` から 1 年より前の日の、確定の記録の file を消す。
    pub fn remove_old_records(&self, now: u64) {
        let oldest = record_name(now.saturating_sub(KEEP_SECONDS));
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            // 名前が日付の file だけを消す。日付の名前は、文字の順が、日の順である。
            if is_record_name(name) && name < oldest.as_str() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// 確定の記録の file の名前か。`YYYY-MM-DD` の形の日付に、`RECORD_SUFFIX` が付いた名前である。
fn is_record_name(name: &str) -> bool {
    name.len() == 10 + RECORD_SUFFIX.len()
        && name.ends_with(RECORD_SUFFIX)
        && name.bytes().take(10).enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// 確定の記録の 1 行を読む。読めない行は `None` を返す。
fn parse_record(line: &str) -> Option<Record> {
    let fields: Vec<&str> = line.split('\t').collect();
    let time = fields.get(1)?.parse().ok()?;
    match (fields[0], &fields[2..]) {
        ("C", [context, segments @ ..]) if !segments.is_empty() => {
            let (segments, rest) = segments.as_chunks::<4>();
            rest.is_empty().then(|| Record::Commit {
                time,
                context: (*context).to_owned(),
                segments: segments
                    .iter()
                    .map(|[reading, model, shown, confirmed]| CommittedSegment {
                        reading: (*reading).to_owned(),
                        model: (*model).to_owned(),
                        shown: (*shown).to_owned(),
                        confirmed: (*confirmed).to_owned(),
                    })
                    .collect(),
            })
        }
        ("X", [count]) => Some(Record::Erased {
            time,
            count: count.parse().ok()?,
        }),
        ("L", [count]) => Some(Record::Read {
            time,
            count: count.parse().ok()?,
        }),
        ("P", [context, typed, reading, surface]) => Some(Record::Predicted {
            time,
            context: (*context).to_owned(),
            typed: (*typed).to_owned(),
            reading: (*reading).to_owned(),
            surface: (*surface).to_owned(),
        }),
        _ => None,
    }
}

/// 組を、予測の候補の file の 1 行にする。
fn prediction_line(line: &PredictionLine) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        line.time,
        line.count,
        field(line.reading),
        field(line.surface)
    )
}

/// 予測の候補の file の 1 行を、組にする。読めない行は `None` を返す。
fn parse_prediction(line: &str) -> Option<PredictionLine<'_>> {
    let mut fields = line.split('\t');
    let time = fields.next()?.parse().ok()?;
    let count: u32 = fields.next()?.parse().ok()?;
    let reading = fields.next()?;
    let surface = fields.next()?;
    let valid = fields.next().is_none() && count > 0 && !reading.is_empty() && !surface.is_empty();
    valid.then_some(PredictionLine {
        time,
        count,
        reading,
        surface,
    })
}

/// 出来事を、覚えた内容の file の 1 行にする。
fn event_line(time: u64, event: &Event) -> String {
    let flag = |value: bool| if value { "1" } else { "0" };
    match event {
        Event::Reading {
            reading,
            surface,
            gap,
            chosen,
        } => format!(
            "{time}\tR\t{}\t{}\t{gap:.3}\t{}",
            field(reading),
            field(surface),
            flag(*chosen)
        ),
        Event::Pair { from, to, chosen } => {
            format!(
                "{time}\tP\t{}\t{}\t{}",
                field(from),
                field(to),
                flag(*chosen)
            )
        }
        Event::English {
            word,
            spelling,
            spaced,
        } => format!(
            "{time}\tE\t{}\t{}\t{}",
            field(word),
            field(spelling),
            flag(*spaced)
        ),
    }
}

/// 覚えた内容の file の 1 行を、日時と出来事にする。読めない行は `None` を返す。
fn parse_event(line: &str) -> Option<(u64, Event)> {
    let fields: Vec<&str> = line.split('\t').collect();
    let time = fields.first()?.parse().ok()?;
    let flag = |text: &str| match text {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    let event = match fields.get(1..)? {
        ["R", reading, surface, gap, chosen] => {
            let gap: f64 = gap.parse().ok()?;
            if !gap.is_finite() || reading.is_empty() || surface.is_empty() {
                return None;
            }
            Event::Reading {
                reading: (*reading).to_owned(),
                surface: (*surface).to_owned(),
                gap,
                chosen: flag(chosen)?,
            }
        }
        ["P", from, to, chosen] if !from.is_empty() && !to.is_empty() => Event::Pair {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
            chosen: flag(chosen)?,
        },
        ["E", word, spelling, spaced] if !word.is_empty() => Event::English {
            word: (*word).to_owned(),
            spelling: (*spelling).to_owned(),
            spaced: flag(spaced)?,
        },
        _ => return None,
    };
    Some((time, event))
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// test ごとの、空の dir。値を捨てると、dir を消す。
    pub(crate) struct TempDir(pub(crate) PathBuf);

    impl TempDir {
        pub(crate) fn new() -> Self {
            let name = format!(
                "yoshina-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&path);
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TempDir;
    use super::*;
    use proptest::prelude::*;

    const NOW: u64 = 1_800_000_000;

    /// 覚えた内容の file から読める出来事と、file の行の数。
    fn loaded(store: &Store, now: u64) -> (Vec<(u64, Event)>, usize) {
        let mut events = Vec::new();
        let lines = store.load(now, |time, event| events.push((time, event)));
        (events, lines)
    }

    fn reading(surface: &str, gap: f64, chosen: bool) -> Event {
        Event::Reading {
            reading: "きのう".to_owned(),
            surface: surface.to_owned(),
            gap,
            chosen,
        }
    }

    fn pair(chosen: bool) -> Event {
        Event::Pair {
            from: "いい".to_owned(),
            to: "良い".to_owned(),
            chosen,
        }
    }

    fn english(spelling: &str) -> Event {
        Event::English {
            word: "コミット".to_owned(),
            spelling: spelling.to_owned(),
            spaced: true,
        }
    }

    #[test]
    fn civil_known_days_are_the_calendar_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(59), (1970, 3, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(11_017), (2000, 3, 1));
        // 2026-12-30 は、1970-01-01 から 20,817 日後である。
        assert_eq!(civil(20_817), (2026, 12, 30));
        assert_eq!(record_name(20_817 * DAY_SECONDS + 5), "2026-12-30.tsv");
    }

    #[test]
    fn events_appended_are_loaded_in_order() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        assert_eq!(loaded(&store, NOW), (Vec::new(), 0));
        let events = [
            (NOW - 30, reading("機能", 3.25, true)),
            (NOW - 20, pair(true)),
            (NOW - 10, english("commit")),
            (NOW - 5, reading("機能", 6.0, false)),
            (NOW, english("")),
        ];
        for (time, event) in &events {
            store.append_event(*time, event).unwrap();
        }
        assert_eq!(loaded(&store, NOW), (events.to_vec(), 5));
    }

    #[test]
    fn load_skips_lines_older_than_a_year_and_broken_lines() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        store
            .append_event(NOW - KEEP_SECONDS - 1, &pair(true))
            .unwrap();
        store
            .append_event(NOW - KEEP_SECONDS, &pair(false))
            .unwrap();
        for line in [
            "",
            "x\tP\tいい\t良い\t1",
            "5\tP\tいい\t良い\t2",
            "5\tP\t\t良い\t1",
            "5\tR\tきのう\t機能\tNaN\t1",
            "5\tR\tきのう\t機能\t1.0",
            "5\tZ\tきのう",
            "5",
        ] {
            store.append(LEARNED_FILE, line).unwrap();
        }
        assert_eq!(
            loaded(&store, NOW),
            (vec![(NOW - KEEP_SECONDS, pair(false))], 10)
        );
    }

    #[test]
    fn rewrite_replaces_the_learned_file() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.append_event(NOW - 9, &pair(true)).unwrap();
        store.append_event(NOW - 8, &pair(false)).unwrap();
        let kept = vec![(NOW - 8, pair(false)), (NOW, english("commit"))];
        store.rewrite(&kept).unwrap();
        assert_eq!(loaded(&store, NOW), (kept, 2));
        assert!(!dir.0.join("learned.tsv.new").exists());
    }

    #[test]
    fn records_are_appended_to_the_file_of_the_day() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let day = 20_817 * DAY_SECONDS;
        let segments = [
            RecordSegment {
                reading: "あたらしい",
                model: "新しい",
                shown: "新しい",
                confirmed: "新しい",
            },
            RecordSegment {
                reading: "きのう",
                model: "昨日",
                shown: "機能",
                confirmed: "機能",
            },
        ];
        store
            .append_record(day + 1, "直前の\t文", &segments)
            .unwrap();
        store.append_erased(day + 2, 2).unwrap();
        store
            .append_record(day + DAY_SECONDS, "", &segments[..1])
            .unwrap();
        let first = fs::read_to_string(dir.0.join("2026-12-30.tsv")).unwrap();
        assert_eq!(
            first,
            format!(
                "C\t{}\t直前の 文\tあたらしい\t新しい\t新しい\t新しい\tきのう\t昨日\t機能\t機能\nX\t{}\t2\n",
                day + 1,
                day + 2
            )
        );
        let second = fs::read_to_string(dir.0.join("2026-12-31.tsv")).unwrap();
        assert_eq!(
            second,
            format!(
                "C\t{}\t\tあたらしい\t新しい\t新しい\t新しい\n",
                day + DAY_SECONDS
            )
        );
    }

    /// 予測の候補の file から読める行と、file の行の数。
    fn loaded_predictions(store: &Store) -> (Vec<(u64, u32, String, String)>, usize) {
        let mut found = Vec::new();
        let lines = store.load_predictions(|line| {
            found.push((
                line.time,
                line.count,
                line.reading.to_owned(),
                line.surface.to_owned(),
            ));
        });
        (found, lines)
    }

    fn prediction<'a>(
        time: u64,
        count: u32,
        reading: &'a str,
        surface: &'a str,
    ) -> PredictionLine<'a> {
        PredictionLine {
            time,
            count,
            reading,
            surface,
        }
    }

    #[test]
    fn predictions_appended_are_loaded_in_order() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        assert_eq!(loaded_predictions(&store), (Vec::new(), 0));
        store.append_predictions(&[]).unwrap();
        assert!(!dir.0.join(PREDICTIONS_FILE).exists());
        store
            .append_predictions(&[
                prediction(NOW - 9, 1, "あたらしいきかく", "新しい企画"),
                prediction(NOW - 9, 1, "あたらしい", "新しい"),
            ])
            .unwrap();
        store
            .append_predictions(&[prediction(NOW, 3, "こみっと", "commit message")])
            .unwrap();
        assert_eq!(
            loaded_predictions(&store),
            (
                vec![
                    (
                        NOW - 9,
                        1,
                        "あたらしいきかく".to_owned(),
                        "新しい企画".to_owned()
                    ),
                    (NOW - 9, 1, "あたらしい".to_owned(), "新しい".to_owned()),
                    (NOW, 3, "こみっと".to_owned(), "commit message".to_owned()),
                ],
                3
            )
        );
    }

    #[test]
    fn load_predictions_skips_broken_lines() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        for line in [
            "",
            "x\t1\tきのう\t機能",
            "5\t0\tきのう\t機能",
            "5\t-1\tきのう\t機能",
            "5\t1\t\t機能",
            "5\t1\tきのう\t",
            "5\t1\tきのう",
            "5\t1\tきのう\t機能\t余分",
            "5\t2\tきのう\t機能",
        ] {
            store.append(PREDICTIONS_FILE, line).unwrap();
        }
        assert_eq!(
            loaded_predictions(&store),
            (vec![(5, 2, "きのう".to_owned(), "機能".to_owned())], 9)
        );
    }

    #[test]
    fn rewrite_predictions_replaces_the_file() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        store
            .append_predictions(&[
                prediction(NOW - 9, 1, "きのう", "機能"),
                prediction(NOW - 8, 1, "きのう", "機能"),
            ])
            .unwrap();
        store
            .rewrite_predictions([prediction(NOW - 8, 2, "きのう", "機能")])
            .unwrap();
        assert_eq!(
            loaded_predictions(&store),
            (
                vec![(NOW - 8, 2, "きのう".to_owned(), "機能".to_owned())],
                1
            )
        );
        assert!(!dir.0.join("predictions.tsv.new").exists());
    }

    #[test]
    fn predicted_commits_are_appended_to_the_file_of_the_day() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let day = 20_817 * DAY_SECONDS;
        store
            .append_predicted(
                day + 3,
                "直前の文",
                "あた",
                "あたらしいきかく",
                "新しい企画",
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.0.join("2026-12-30.tsv")).unwrap(),
            format!(
                "P\t{}\t直前の文\tあた\tあたらしいきかく\t新しい企画\n",
                day + 3
            )
        );
    }

    /// 確定の記録を、すべて読む。
    fn records(store: &Store, since: Option<&str>) -> (Vec<Record>, usize) {
        let mut records = Vec::new();
        let lines = store.load_records(since, |record| records.push(record));
        (records, lines)
    }

    fn committed(reading: &str, model: &str, shown: &str, confirmed: &str) -> CommittedSegment {
        CommittedSegment {
            reading: reading.to_owned(),
            model: model.to_owned(),
            shown: shown.to_owned(),
            confirmed: confirmed.to_owned(),
        }
    }

    #[test]
    fn load_records_reads_every_kind_of_line_in_the_order_of_the_days() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let day = 20_817 * DAY_SECONDS;
        let segments = [
            RecordSegment {
                reading: "あたらしい",
                model: "新しい",
                shown: "新しい",
                confirmed: "新しい",
            },
            RecordSegment {
                reading: "きのう",
                model: "昨日",
                shown: "機能",
                confirmed: "機能",
            },
        ];
        // 次の日の行を、先に書く。
        store
            .append_predicted(day + DAY_SECONDS, "前", "あた", "あたらしい", "新しい")
            .unwrap();
        store.append_read(day + 1, 12).unwrap();
        store.append_record(day + 2, "直前の文", &segments).unwrap();
        store.append_erased(day + 3, 2).unwrap();
        // 変換せずに確定した行は、model が作った表記と、表示した表記が空である。
        let plain = RecordSegment {
            reading: "はい",
            model: "",
            shown: "",
            confirmed: "はい",
        };
        store.append_record(day + 4, "", &[plain]).unwrap();
        // 覚えた内容の file と、予測の候補の file は、確定の記録ではない。
        store.append_event(day, &pair(true)).unwrap();
        assert_eq!(
            records(&store, None),
            (
                vec![
                    Record::Read {
                        time: day + 1,
                        count: 12
                    },
                    Record::Commit {
                        time: day + 2,
                        context: "直前の文".to_owned(),
                        segments: vec![
                            committed("あたらしい", "新しい", "新しい", "新しい"),
                            committed("きのう", "昨日", "機能", "機能"),
                        ],
                    },
                    Record::Erased {
                        time: day + 3,
                        count: 2
                    },
                    Record::Commit {
                        time: day + 4,
                        context: String::new(),
                        segments: vec![committed("はい", "", "", "はい")],
                    },
                    Record::Predicted {
                        time: day + DAY_SECONDS,
                        context: "前".to_owned(),
                        typed: "あた".to_owned(),
                        reading: "あたらしい".to_owned(),
                        surface: "新しい".to_owned(),
                    },
                ],
                5
            )
        );
    }

    #[test]
    fn load_records_since_skips_the_days_before() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let day = 20_817 * DAY_SECONDS;
        store.append_erased(day - 1, 1).unwrap();
        store.append_erased(day, 2).unwrap();
        store.append_erased(day + DAY_SECONDS, 3).unwrap();
        let counts = |since: Option<&str>| -> Vec<usize> {
            records(&store, since)
                .0
                .iter()
                .map(|record| match record {
                    Record::Erased { count, .. } => *count,
                    _ => 0,
                })
                .collect()
        };
        assert_eq!(counts(None), [1, 2, 3]);
        assert_eq!(counts(Some("2026-12-30")), [2, 3]);
        assert_eq!(counts(Some("2026-12-31")), [3]);
        assert_eq!(counts(Some("2027-01-01")), [0usize; 0]);
    }

    #[test]
    fn load_records_skips_lines_that_cannot_be_read() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let day = 20_817 * DAY_SECONDS;
        let name = record_name(day);
        for line in [
            "",
            "C",
            "C\tx\t\tあ\tあ\tあ\tあ",
            // 文節が無い行と、文節の欄の数が合わない行。
            "C\t5\t直前の文",
            "C\t5\t\tあ\tあ\tあ",
            "C\t5\t\tあ\tあ\tあ\tあ\tい",
            "X\t5",
            "X\t5\t-1",
            "X\t5\t1\t2",
            "L\t5\tあ",
            "P\t5\t\tあた\tあたらしい",
            "Z\t5\t1",
        ] {
            store.append(&name, line).unwrap();
        }
        store.append_erased(day + 9, 4).unwrap();
        assert_eq!(
            records(&store, None),
            (
                vec![Record::Erased {
                    time: day + 9,
                    count: 4
                }],
                13
            )
        );
        // dir が無いときは、何も読まない。
        let missing = Store {
            dir: dir.0.join("missing"),
        };
        assert_eq!(records(&missing, None), (Vec::new(), 0));
    }

    #[test]
    fn remove_old_records_removes_only_the_days_before_a_year_ago() {
        let dir = TempDir::new();
        let store = Store::open(&dir.0).unwrap();
        let now = 20_817 * DAY_SECONDS + 100;
        // 2026-12-30 の 365 日前は、2025-12-30 である。
        for name in [
            "2025-12-29.tsv",
            "2025-12-30.tsv",
            "2026-12-30.tsv",
            "2024-01-01.tsv",
            "learned.tsv",
            "predictions.tsv",
            "2024-01-01.txt",
            "2024-1-01x.tsv",
        ] {
            fs::write(dir.0.join(name), "x\n").unwrap();
        }
        store.remove_old_records(now);
        let mut left: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "2024-01-01.txt",
                "2024-1-01x.tsv",
                "2025-12-30.tsv",
                "2026-12-30.tsv",
                "learned.tsv",
                "predictions.tsv"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn files_and_the_dir_are_readable_only_by_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let nested = dir.0.join("learning");
        let store = Store::open(&nested).unwrap();
        store.append_event(NOW, &pair(true)).unwrap();
        store.append_record(NOW, "", &[]).unwrap();
        store.rewrite(&[(NOW, pair(true))]).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&nested), 0o700);
        assert_eq!(mode(&nested.join(LEARNED_FILE)), 0o600);
        let line = prediction(NOW, 1, "きのう", "機能");
        store.append_predictions(&[line]).unwrap();
        assert_eq!(mode(&nested.join(PREDICTIONS_FILE)), 0o600);
        store.rewrite_predictions([line]).unwrap();
        assert_eq!(mode(&nested.join(PREDICTIONS_FILE)), 0o600);
        assert_eq!(mode(&nested.join(record_name(NOW))), 0o600);
    }

    fn any_text() -> impl Strategy<Value = String> {
        "[ぁ-ゖ一-龥a-z \\t\\n]{1,8}"
    }

    fn any_event() -> impl Strategy<Value = Event> {
        prop_oneof![
            (any_text(), any_text(), -50.0f64..50.0, any::<bool>()).prop_map(
                |(reading, surface, gap, chosen)| Event::Reading {
                    reading,
                    surface,
                    gap,
                    chosen
                }
            ),
            (any_text(), any_text(), any::<bool>()).prop_map(|(from, to, chosen)| Event::Pair {
                from,
                to,
                chosen
            }),
            (any_text(), "[a-zA-Z ]{0,8}", any::<bool>()).prop_map(|(word, spelling, spaced)| {
                Event::English {
                    word,
                    spelling,
                    spaced,
                }
            }),
        ]
    }

    proptest! {
        #[test]
        fn civil_days_are_in_order_and_within_the_calendar(days in 0u64..200_000) {
            let (year, month, day) = civil(days);
            prop_assert!((1..=12).contains(&month));
            prop_assert!((1..=31).contains(&day));
            prop_assert!(civil(days + 1) > (year, month, day));
        }

        #[test]
        fn event_line_is_one_line_that_parses_back(time in 0u64..4_000_000_000, event in any_event()) {
            let line = event_line(time, &event);
            prop_assert!(!line.contains('\n'));
            let (parsed_time, parsed) = parse_event(&line).unwrap();
            prop_assert_eq!(parsed_time, time);
            // tab と改行は空白になり、確率の差は小数の 3 桁になる。
            let plain = |text: &str| field(text);
            match (&event, &parsed) {
                (
                    Event::Reading { reading, surface, gap, chosen },
                    Event::Reading { reading: r, surface: s, gap: g, chosen: c },
                ) => {
                    prop_assert_eq!(&plain(reading), r);
                    prop_assert_eq!(&plain(surface), s);
                    prop_assert!((gap - g).abs() < 0.001);
                    prop_assert_eq!(chosen, c);
                }
                (Event::Pair { from, to, chosen }, Event::Pair { from: f, to: t, chosen: c }) => {
                    prop_assert_eq!(&plain(from), f);
                    prop_assert_eq!(&plain(to), t);
                    prop_assert_eq!(chosen, c);
                }
                (
                    Event::English { word, spelling, spaced },
                    Event::English { word: w, spelling: s, spaced: p },
                ) => {
                    prop_assert_eq!(&plain(word), w);
                    prop_assert_eq!(&plain(spelling), s);
                    prop_assert_eq!(spaced, p);
                }
                _ => prop_assert!(false, "出来事の種類が変わった"),
            }
        }

        #[test]
        fn parse_event_never_panics(line in "\\PC*") {
            let _ = parse_event(&line);
        }

        #[test]
        fn prediction_line_is_one_line_that_parses_back(
            time in 0u64..4_000_000_000,
            count in 1u32..100_000,
            reading in any_text(),
            surface in any_text(),
        ) {
            let line = prediction_line(&PredictionLine { time, count, reading: &reading, surface: &surface });
            prop_assert!(!line.contains('\n'));
            // tab と改行は、空白になる。
            let expected = PredictionLine { time, count, reading: &field(&reading), surface: &field(&surface) };
            prop_assert_eq!(parse_prediction(&line), Some(expected));
        }

        #[test]
        fn parse_prediction_never_panics(line in "\\PC*") {
            let _ = parse_prediction(&line);
        }
    }
}
