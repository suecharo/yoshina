//! 学習の data の file。
//!
//! file は 2 種類ある。確定の記録は、1 日に 1 つの file で、確定のたびに 1 行を足す。
//! 覚えた内容は、1 つの file で、覚えるたびに 1 行を足す。起動のときに読むのは、覚えた内容の file だけである。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::learning::{Event, KEEP_SECONDS};

/// 覚えた内容の file の名前。
const LEARNED_FILE: &str = "learned.tsv";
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
fn field(text: &str) -> String {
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

    /// 覚えた内容の file を、`events` で書き直す。途中で止まっても、元の file が残るように、別の file に書いてから置き換える。
    pub fn rewrite(&self, events: &[(u64, Event)]) -> std::io::Result<()> {
        let temporary = self.dir.join(format!("{LEARNED_FILE}.new"));
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut text = String::new();
        for (time, event) in events {
            text.push_str(&event_line(*time, event));
            text.push('\n');
        }
        options.open(&temporary)?.write_all(text.as_bytes())?;
        fs::rename(&temporary, self.dir.join(LEARNED_FILE))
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
            let is_record = name.len() == oldest.len()
                && name.ends_with(RECORD_SUFFIX)
                && name.bytes().take(10).enumerate().all(|(at, byte)| {
                    if at == 4 || at == 7 {
                        byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                });
            if is_record && name < oldest.as_str() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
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
                "learned.tsv"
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
    }
}
