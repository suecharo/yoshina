//! 入力中の予測の候補。ユーザーが確定した読みと表記の組から作る。

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Bound;

use crate::kana::has_kana;
use crate::learning::KEEP_SECONDS;
use crate::romaji;
use crate::store::{PredictionLine, Store, field};

/// 入力中に並べる、予測の候補の数。
const SHOWN: usize = 3;
/// 覚える組の数の上限。
///
/// 組は、起動のときにすべて memory に読むので、memory の使用量と起動の時間が、組の数に比例する。
const MAX_PAIRS: usize = 50_000;
/// 予測の候補にする読みが、打った読みより長い文字の数の下限。
///
/// 残りが 1 文字の組は、選んでも、打つ key がほとんど減らない。
const MIN_REST: usize = 2;
/// 覚える読みの文字の数の下限。短い読みは、予測の候補にならない。
const MIN_READING: usize = 3;
/// 予測の候補の file の行の数が、組の数の 1.5 倍より、この数を超えて多いときに、file を書き直す。
const REWRITE_SLACK: usize = 1000;
const DAY_SECONDS: u64 = 24 * 60 * 60;

/// 予測の候補。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prediction {
    pub reading: String,
    pub surface: String,
}

/// 予測の候補に使う、読みと表記の組。
#[derive(Debug)]
pub struct Predictions {
    /// 組ごとの、確定した回数と、最後に確定した日時。
    ///
    /// key は、読みと表記を tab でつないだ文字列である。読みの順に並ぶので、読みの先頭の部分から、続きの読みの範囲を探せる。
    /// 組ごとに 1 つの文字列だけを持つと、読みごとに表記の一覧を持つ形より、memory が少ない。
    pairs: BTreeMap<Box<str>, (u32, u64)>,
    /// 予測の候補の file の行の数。
    lines: usize,
    /// 覚える組の数の上限。
    limit: usize,
    store: Option<Store>,
}

impl Default for Predictions {
    fn default() -> Self {
        Self::new()
    }
}

/// 候補の並びを決める値。
struct Rank<'a> {
    value: f64,
    last: u64,
    /// 読みの文字の数。
    length: usize,
    key: &'a str,
}

impl Rank<'_> {
    /// 先に並ぶ順に比べる。
    ///
    /// 並びの値が大きい組、最後に確定した日時が新しい組、読みが短い組の順である。
    fn order(&self, other: &Self) -> Ordering {
        other
            .value
            .total_cmp(&self.value)
            .then(other.last.cmp(&self.last))
            .then(self.length.cmp(&other.length))
            .then(self.key.cmp(other.key))
    }
}

/// 並びの値。最後に確定してからの日数が少ない組を大きくして、確定した回数が多い組を少し大きくする。
fn value(count: u32, last: u64, now: u64) -> f64 {
    let days = now.saturating_sub(last) / DAY_SECONDS;
    10.0 / (1.0 + days as f64) + f64::from(count).ln_1p()
}

/// 読みに、ひらがなにならなかった英字が残っているか。母音を打ち損ねた読みである（「ありがとうございまs」）。
///
/// 変換の本体が受け取る読みは、ひらがなにならなかった英字が半角である。
/// shift を押しながら打った英字は、大文字で始まり、続けて打った英字、数字、記号が半角のまま並ぶ（「Node.js」）。
/// 半角の文字の並びの中で、大文字より左にある、小文字で始まる英字の並びを探す。
/// 数字のすぐ右の英字の並びは、単位なので、数えない（「5kg」）。
pub(crate) fn has_unfinished_letters(reading: &str) -> bool {
    let mut previous = None;
    // 続いている半角の文字の中に、大文字があったか。
    let mut shifted = false;
    for c in reading.chars() {
        shifted = c.is_ascii_graphic() && (shifted || c.is_ascii_uppercase());
        let starts_run = !previous.is_some_and(|p: char| p.is_ascii_alphanumeric());
        let unfinished = c.is_ascii_lowercase() && starts_run && !shifted;
        if unfinished || matches!(c, 'ａ'..='ｚ' | 'Ａ'..='Ｚ') {
            return true;
        }
        previous = Some(c);
    }
    false
}

/// 組の key を作る。覚えない組は `None` を返す。
///
/// かなが無い読み、短い読み、ひらがなにならなかった英字が残っている読みの組は、覚えない。表記は、両端の空白を除く。
/// 英語の候補が、隣の文節との間の空白を、文節の表記の端に持つためである。
fn key(reading: &str, surface: &str) -> Option<String> {
    let reading = field(reading);
    let surface = field(surface);
    let surface = surface.trim_matches(' ');
    let remembered = has_kana(&reading)
        && reading.chars().count() >= MIN_READING
        && !has_unfinished_letters(&reading)
        && !surface.is_empty();
    remembered.then(|| format!("{reading}\t{surface}"))
}

/// 探す読みの、先頭の部分を返す。
///
/// `letters` があるときは、`letters` から入りうる文字を `head` に続ける。
fn prefixes(head: &str, letters: &str) -> Vec<String> {
    if letters.is_empty() {
        return vec![head.to_owned()];
    }
    let mut found: Vec<String> = romaji::continuations(letters)
        .into_iter()
        .map(|kana| format!("{head}{kana}"))
        .collect();
    // 英字は、ひらがなにならずに、読みに残ることもある（「5kg」）。
    found.push(format!("{head}{letters}"));
    found.sort();
    // 別の先頭の部分で始まる文字列は除く。同じ範囲を 2 回調べないためである。
    let mut kept: Vec<String> = Vec::new();
    for prefix in found {
        if !kept
            .last()
            .is_some_and(|last| prefix.starts_with(last.as_str()))
        {
            kept.push(prefix);
        }
    }
    kept
}

impl Predictions {
    /// 組を 1 つも覚えていない状態を作る。file には書かない。
    pub fn new() -> Self {
        Predictions {
            pairs: BTreeMap::new(),
            lines: 0,
            limit: MAX_PAIRS,
            store: None,
        }
    }

    /// `store` の file から、組を読む。確定した組を、`store` の file に足していく。
    ///
    /// `now` から 1 年のあいだ確定しなかった組と、上限を超えた分の組を消す。
    pub fn open(store: Store, now: u64) -> Self {
        Self::open_limited(store, now, MAX_PAIRS)
    }

    /// `open` と同じ。覚える組を、`limit` 個までにする。
    fn open_limited(store: Store, now: u64, limit: usize) -> Self {
        let mut predictions = Predictions {
            limit,
            ..Self::new()
        };
        let lines = store.load_predictions(|line| {
            if let Some(key) = key(line.reading, line.surface) {
                predictions.count(&key, line.count, line.time);
            }
        });
        predictions.lines = lines;
        predictions.store = Some(store);
        let oldest = now.saturating_sub(KEEP_SECONDS);
        let stale = predictions.pairs.values().any(|&(_, last)| last < oldest);
        if stale || predictions.pairs.len() > limit || predictions.crowded() {
            predictions.tidy(now);
        }
        predictions
    }

    /// `key` の組の回数に `count` を足して、最後に確定した日時を、新しいほうにする。
    fn count(&mut self, key: &str, count: u32, time: u64) {
        match self.pairs.get_mut(key) {
            Some(pair) => {
                pair.0 = pair.0.saturating_add(count);
                pair.1 = pair.1.max(time);
            }
            None => {
                self.pairs.insert(key.into(), (count, time));
            }
        }
    }

    /// 予測の候補の file に、まとめ直すほどの行があるか。
    ///
    /// 同じ組を確定するたびに、行が増える。起動のときに読む行の数が、確定の回数に比例して増えないようにする。
    fn crowded(&self) -> bool {
        self.lines > self.pairs.len() * 3 / 2 + REWRITE_SLACK
    }

    /// 1 年のあいだ確定しなかった組と、上限を超えた分の組を消して、file を、1 つの組を 1 行にして書き直す。
    ///
    /// 上限を超えた分は、最後に確定した日時が古い順に消す。
    fn tidy(&mut self, now: u64) {
        let oldest = now.saturating_sub(KEEP_SECONDS);
        self.pairs.retain(|_, pair| pair.1 >= oldest);
        if self.pairs.len() > self.limit {
            let mut order: Vec<(u64, Box<str>)> = self
                .pairs
                .iter()
                .map(|(key, &(_, last))| (last, key.clone()))
                .collect();
            order.sort();
            order.truncate(self.pairs.len() - self.limit);
            for (_, key) in order {
                self.pairs.remove(&key);
            }
        }
        if let Some(store) = &self.store {
            let lines = self.pairs.iter().filter_map(|(key, &(count, time))| {
                let (reading, surface) = key.split_once('\t')?;
                Some(PredictionLine {
                    time,
                    count,
                    reading,
                    surface,
                })
            });
            let _ = store.rewrite_predictions(lines);
        }
        self.lines = self.pairs.len();
    }

    /// ユーザーが確定した、読みと表記の組を覚えて、予測の候補の file に足す。
    ///
    /// `pairs` の中の同じ組は、1 回だけ数える。
    pub fn add(&mut self, now: u64, pairs: &[(&str, &str)]) {
        let mut keys: Vec<String> = Vec::new();
        for &(reading, surface) in pairs {
            if let Some(key) = key(reading, surface)
                && !keys.contains(&key)
            {
                self.count(&key, 1, now);
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return;
        }
        if let Some(store) = &self.store {
            let lines: Vec<PredictionLine> = keys
                .iter()
                .filter_map(|key| {
                    let (reading, surface) = key.split_once('\t')?;
                    Some(PredictionLine {
                        time: now,
                        count: 1,
                        reading,
                        surface,
                    })
                })
                .collect();
            let _ = store.append_predictions(&lines);
        }
        self.lines += keys.len();
        if self.crowded() || self.pairs.len() > self.limit + REWRITE_SLACK {
            self.tidy(now);
        }
    }

    /// 入力中の予測の候補を、先に並ぶ順に返す。`SHOWN` 個までである。
    ///
    /// `head` は、打った読みのうち、末尾の、ひらがなになる前の英字より左の部分である。`letters` は、その英字である。
    /// 読みが、`head` と、`letters` から入りうる文字で始まり、`head` より `MIN_REST` 文字以上長い組を、候補にする。
    /// 同じ表記の組は、先に並ぶ組だけを候補にする。
    pub fn candidates(&self, now: u64, head: &str, letters: &str) -> Vec<Prediction> {
        if head.is_empty() && letters.is_empty() {
            return Vec::new();
        }
        let surface_of = |key: &str| -> usize { key.find('\t').map_or(key.len(), |at| at + 1) };
        let mut best: Vec<Rank> = Vec::with_capacity(SHOWN + 1);
        for prefix in prefixes(head, letters) {
            let range = self
                .pairs
                .range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded));
            for (key, &(count, last)) in range {
                if !key.starts_with(prefix.as_str()) {
                    break;
                }
                let value = value(count, last, now);
                if best.len() == SHOWN && value < best[SHOWN - 1].value {
                    continue;
                }
                let surface_at = surface_of(key);
                let reading = &key[..surface_at.saturating_sub(1)];
                let Some(rest) = reading.get(head.len()..) else {
                    continue;
                };
                if rest.chars().nth(MIN_REST - 1).is_none() {
                    continue;
                }
                let rank = Rank {
                    value,
                    last,
                    length: reading.chars().count(),
                    key,
                };
                let surface = &key[surface_at..];
                let same = best
                    .iter()
                    .position(|other| &other.key[surface_of(other.key)..] == surface);
                match same {
                    Some(at) if rank.order(&best[at]) == Ordering::Less => best[at] = rank,
                    Some(_) => continue,
                    None => best.push(rank),
                }
                best.sort_by(Rank::order);
                best.truncate(SHOWN);
            }
        }
        best.into_iter()
            .filter_map(|rank| {
                let (reading, surface) = rank.key.split_once('\t')?;
                Some(Prediction {
                    reading: reading.to_owned(),
                    surface: surface.to_owned(),
                })
            })
            .collect()
    }

    /// `reading` と `surface` の組の、確定した回数と、最後に確定した日時。
    #[cfg(test)]
    fn pair(&self, reading: &str, surface: &str) -> Option<(u32, u64)> {
        self.pairs
            .get(format!("{reading}\t{surface}").as_str())
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;
    use proptest::prelude::*;

    const NOW: u64 = 1_800_000_000;

    /// `pairs` を、`NOW` に 1 回ずつ確定した状態。
    fn remembered(pairs: &[(&str, &str)]) -> Predictions {
        let mut predictions = Predictions::new();
        for pair in pairs {
            predictions.add(NOW, &[*pair]);
        }
        predictions
    }

    /// 予測の候補の表記。
    fn surfaces(predictions: &Predictions, head: &str, letters: &str) -> Vec<String> {
        predictions
            .candidates(NOW, head, letters)
            .into_iter()
            .map(|prediction| prediction.surface)
            .collect()
    }

    fn lines_of(dir: &TempDir) -> usize {
        std::fs::read_to_string(dir.0.join("predictions.tsv"))
            .map_or(0, |text| text.lines().count())
    }

    #[test]
    fn pairs_added_are_candidates_for_the_start_of_the_reading() {
        let mut predictions = Predictions::new();
        predictions.add(
            NOW,
            &[
                ("あたらしいきかく", "新しい企画"),
                ("あたらしい", "新しい"),
                ("きかく", "企画"),
            ],
        );
        // 並びの値と日時が同じ組は、読みが短い組が先である。
        assert_eq!(surfaces(&predictions, "あた", ""), ["新しい", "新しい企画"]);
        assert_eq!(surfaces(&predictions, "あ", ""), ["新しい", "新しい企画"]);
        assert_eq!(surfaces(&predictions, "あたらしい", ""), ["新しい企画"]);
        assert_eq!(surfaces(&predictions, "き", "k"), ["企画"]);
        assert_eq!(surfaces(&predictions, "い", ""), Vec::<String>::new());
        assert_eq!(
            predictions.candidates(NOW, "き", ""),
            [Prediction {
                reading: "きかく".to_owned(),
                surface: "企画".to_owned()
            }]
        );
    }

    #[test]
    fn candidates_need_a_reading_at_least_two_characters_longer() {
        let predictions = remembered(&[("きかく", "企画"), ("きかくしょ", "企画書")]);
        assert_eq!(surfaces(&predictions, "き", ""), ["企画", "企画書"]);
        // 残りが 1 文字の組と、同じ読みの組は、候補にしない。
        assert_eq!(surfaces(&predictions, "きか", ""), ["企画書"]);
        assert_eq!(surfaces(&predictions, "きかく", ""), ["企画書"]);
        assert_eq!(surfaces(&predictions, "きかくし", ""), Vec::<String>::new());
        // ひらがなになる前の英字は、打った読みの文字に数えない。
        assert_eq!(surfaces(&predictions, "き", "k"), ["企画", "企画書"]);
        assert_eq!(surfaces(&predictions, "きか", "k"), ["企画書"]);
        assert_eq!(surfaces(&predictions, "きかく", "s"), ["企画書"]);
        assert_eq!(surfaces(&predictions, "", ""), Vec::<String>::new());
    }

    #[test]
    fn pending_letters_match_the_kana_they_can_become() {
        let predictions = remembered(&[
            ("きのう", "機能"),
            ("きんえん", "禁煙"),
            ("かっこ", "括弧"),
            ("かった", "買った"),
            ("5kgのこめ", "5kgの米"),
        ]);
        assert_eq!(surfaces(&predictions, "き", "n"), ["機能", "禁煙"]);
        assert_eq!(surfaces(&predictions, "き", "k"), Vec::<String>::new());
        // 「kk」は「っ」と「k」になるので、「っ」の後ろがか行の読みだけを探す。
        assert_eq!(surfaces(&predictions, "か", "k"), ["括弧"]);
        assert_eq!(surfaces(&predictions, "か", "t"), ["買った"]);
        // 読みに残る英字も探す。
        assert_eq!(surfaces(&predictions, "5", "k"), ["5kgの米"]);
        // 英字だけを打ったときも探す。
        assert_eq!(surfaces(&predictions, "", "k"), ["括弧", "買った", "機能"]);
    }

    #[test]
    fn recent_pairs_come_first_and_counts_raise_them() {
        let day = DAY_SECONDS;
        let mut predictions = Predictions::new();
        // 3 日前に 5 回、2 日前に 1 回、きのうに 3 回、きょうに 1 回と 2 回。
        for _ in 0..5 {
            predictions.add(NOW - 3 * day, &[("きかん", "期間")]);
        }
        predictions.add(NOW - 2 * day, &[("きろく", "記録")]);
        for _ in 0..3 {
            predictions.add(NOW - day, &[("きのう", "機能")]);
        }
        predictions.add(NOW - 60, &[("きかく", "企画")]);
        predictions.add(NOW - 120, &[("きほん", "基本")]);
        predictions.add(NOW - 90, &[("きほん", "基本")]);
        // きょうの組は、回数が多い組が先である。きのうの組は、回数が多くても、きょうの組の後である。
        assert_eq!(surfaces(&predictions, "き", ""), ["基本", "企画", "機能"]);
        // 日数が離れていない組は、回数が多い組が、新しい組より先になる。
        assert_eq!(surfaces(&predictions, "き", "k"), ["企画", "期間"]);
        assert_eq!(
            surfaces(&predictions, "き", "r"),
            ["記録"],
            "ほかの行のかなは探さない"
        );
        let mut older = Predictions::new();
        for _ in 0..5 {
            older.add(NOW - 3 * day, &[("きかん", "期間")]);
        }
        older.add(NOW - 2 * day, &[("きろく", "記録")]);
        assert_eq!(surfaces(&older, "き", ""), ["期間", "記録"]);
    }

    #[test]
    fn pairs_of_the_same_value_put_the_latest_first() {
        let mut predictions = Predictions::new();
        predictions.add(NOW - 30, &[("きかく", "企画")]);
        predictions.add(NOW - 10, &[("きのう", "機能")]);
        predictions.add(NOW - 20, &[("きろく", "記録")]);
        assert_eq!(surfaces(&predictions, "き", ""), ["機能", "記録", "企画"]);
    }

    #[test]
    fn same_surface_is_a_candidate_once() {
        let mut predictions = Predictions::new();
        predictions.add(NOW - 10, &[("こみっと", "commit")]);
        predictions.add(NOW, &[("こみっとする", "commit")]);
        predictions.add(NOW - 20, &[("こみっとめっせーじ", "commit message")]);
        assert_eq!(
            predictions.candidates(NOW, "こみ", ""),
            [
                Prediction {
                    reading: "こみっとする".to_owned(),
                    surface: "commit".to_owned()
                },
                Prediction {
                    reading: "こみっとめっせーじ".to_owned(),
                    surface: "commit message".to_owned()
                },
            ]
        );
    }

    #[test]
    fn candidates_are_three_at_most() {
        let predictions = remembered(&[
            ("きかく", "企画"),
            ("きのう", "機能"),
            ("きろく", "記録"),
            ("きほん", "基本"),
            ("きかん", "期間"),
        ]);
        assert_eq!(predictions.candidates(NOW, "き", "").len(), SHOWN);
    }

    #[test]
    fn short_readings_readings_without_kana_and_empty_surfaces_are_not_remembered() {
        let predictions = remembered(&[
            ("する", "する"),
            ("API", "API"),
            ("2026", "2026"),
            ("あいう", "  "),
            ("あいう", ""),
        ]);
        assert_eq!(predictions.pairs.len(), 0);
        assert_eq!(surfaces(&predictions, "", "s"), Vec::<String>::new());
        let kept = remembered(&[("APIきー", "APIキー"), ("するー", "スルー")]);
        assert_eq!(kept.pairs.len(), 2);
    }

    #[test]
    fn readings_with_letters_that_did_not_become_kana_are_not_remembered() {
        let predictions = remembered(&[
            // 母音を打ち損ねて、enter で確定した文字。読みは、英字が半角で、表記は、英字が全角である。
            ("ありがとうございまs", "ありがとうございまｓ"),
            // space で変換して確定した文字。
            ("ありがとうございまs", "ありがとうございまs"),
            ("ありgとう", "ありgとう"),
            ("kあいぎ", "k会議"),
            ("すごいw", "すごいw"),
            // shift を押しながら打った英字から、かなで離れている。
            ("Node.jsをつkう", "Node.jsをつkう"),
            // 読みの英字が全角のまま渡された組。
            ("ありがとうございまｓ", "ありがとうございまｓ"),
        ]);
        assert_eq!(predictions.pairs.len(), 0);
        assert_eq!(surfaces(&predictions, "あり", ""), Vec::<String>::new());
    }

    #[test]
    fn readings_with_letters_typed_with_shift_or_right_of_digits_are_remembered() {
        let predictions = remembered(&[
            // shift を押しながら打った英字の並びは、大文字で始まる。
            ("Slackでおくる", "Slackで送る"),
            ("Wi-Fiのせってい", "Wi-Fiの設定"),
            ("あたらしいPCをかう", "新しいPCを買う"),
            // 半角のまま続けて打った、記号をはさむ小文字。
            ("Node.jsをつかう", "Node.jsを使う"),
            ("GitHub-actionsのせってい", "GitHub-actionsの設定"),
            // 数字のすぐ右の英字は、単位である。
            ("5kgのこめ", "5kgの米"),
            ("100kmはしる", "100km走る"),
        ]);
        assert_eq!(predictions.pairs.len(), 7);
        assert_eq!(surfaces(&predictions, "5", "k"), ["5kgの米"]);
        assert_eq!(surfaces(&predictions, "Slack", ""), ["Slackで送る"]);
    }

    #[test]
    fn surfaces_are_remembered_without_the_spaces_at_both_ends() {
        let mut predictions = Predictions::new();
        predictions.add(NOW, &[("こみっと", " commit"), ("こみっと", "commit ")]);
        predictions.add(NOW, &[("あたらしいこみっと", "新しい commit")]);
        assert_eq!(predictions.pair("こみっと", "commit"), Some((1, NOW)));
        assert_eq!(surfaces(&predictions, "こ", ""), ["commit"]);
        assert_eq!(surfaces(&predictions, "あ", ""), ["新しい commit"]);
    }

    #[test]
    fn same_pair_in_one_add_is_counted_once_and_later_adds_are_counted() {
        let mut predictions = Predictions::new();
        predictions.add(NOW - 5, &[("きかく", "企画"), ("きかく", "企画")]);
        assert_eq!(predictions.pair("きかく", "企画"), Some((1, NOW - 5)));
        predictions.add(NOW, &[("きかく", "企画")]);
        assert_eq!(predictions.pair("きかく", "企画"), Some((2, NOW)));
        // 古い日時で足しても、最後に確定した日時は戻らない。
        predictions.add(NOW - 9, &[("きかく", "企画")]);
        assert_eq!(predictions.pair("きかく", "企画"), Some((3, NOW)));
    }

    #[test]
    fn pairs_are_written_to_the_file_and_loaded_again() {
        let dir = TempDir::new();
        let mut predictions = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
        predictions.add(
            NOW - 5,
            &[("あたらしいきかく", "新しい企画"), ("きかく", "企画")],
        );
        predictions.add(NOW, &[("きかく", "企画"), ("する", "する")]);
        assert_eq!(lines_of(&dir), 3);

        let loaded = Predictions::open(Store::open(&dir.0).unwrap(), NOW + 60);
        assert_eq!(loaded.pair("きかく", "企画"), Some((2, NOW)));
        assert_eq!(
            loaded.pair("あたらしいきかく", "新しい企画"),
            Some((1, NOW - 5))
        );
        assert_eq!(loaded.pairs.len(), 2);
        // 行が少ないうちは、file を書き直さない。
        assert_eq!(lines_of(&dir), 3);
    }

    #[test]
    fn pairs_not_confirmed_for_a_year_are_forgotten() {
        let dir = TempDir::new();
        let mut predictions = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
        predictions.add(NOW - KEEP_SECONDS - 1, &[("きかく", "企画")]);
        predictions.add(NOW - KEEP_SECONDS, &[("きのう", "機能")]);
        predictions.add(NOW - KEEP_SECONDS - 1, &[("きろく", "記録")]);
        predictions.add(NOW - 1, &[("きろく", "記録")]);

        let loaded = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
        assert_eq!(loaded.pair("きかく", "企画"), None);
        assert_eq!(loaded.pair("きのう", "機能"), Some((1, NOW - KEEP_SECONDS)));
        assert_eq!(loaded.pair("きろく", "記録"), Some((2, NOW - 1)));
        // 消した組の行は、file からも消える。
        assert_eq!(lines_of(&dir), 2);
    }

    #[test]
    fn pairs_over_the_limit_drop_the_ones_confirmed_longest_ago() {
        let dir = TempDir::new();
        let mut predictions = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
        predictions.add(NOW - 40, &[("きかく", "企画")]);
        predictions.add(NOW - 30, &[("きのう", "機能")]);
        predictions.add(NOW - 20, &[("きろく", "記録")]);
        predictions.add(NOW - 10, &[("きかく", "企画")]);

        let loaded = Predictions::open_limited(Store::open(&dir.0).unwrap(), NOW, 2);
        assert_eq!(loaded.pair("きのう", "機能"), None);
        assert_eq!(loaded.pair("きかく", "企画"), Some((2, NOW - 10)));
        assert_eq!(loaded.pair("きろく", "記録"), Some((1, NOW - 20)));
        assert_eq!(lines_of(&dir), 2);
    }

    #[test]
    fn pairs_far_over_the_limit_are_dropped_while_running() {
        let mut predictions = Predictions {
            limit: 2,
            ..Predictions::new()
        };
        for index in 0..REWRITE_SLACK + 3 {
            let reading = format!("きかく{index}");
            predictions.add(NOW + index as u64, &[(reading.as_str(), "企画")]);
        }
        assert_eq!(predictions.pairs.len(), 2);
        let last = format!("きかく{}", REWRITE_SLACK + 2);
        assert!(predictions.pair(&last, "企画").is_some());
    }

    #[test]
    fn file_with_many_lines_for_the_same_pairs_is_rewritten() {
        let dir = TempDir::new();
        let mut predictions = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
        let adds = REWRITE_SLACK + 10;
        for index in 0..adds {
            predictions.add(NOW + index as u64, &[("きかく", "企画")]);
        }
        // 行の数が、組の数の 1.5 倍と `REWRITE_SLACK` の合計を超えた時に、1 行にまとめ直す。
        assert_eq!(lines_of(&dir), 1 + (adds - (REWRITE_SLACK + 2)));
        let last = NOW + adds as u64 - 1;
        assert_eq!(
            predictions.pair("きかく", "企画"),
            Some((adds as u32, last))
        );
        let loaded = Predictions::open(Store::open(&dir.0).unwrap(), last);
        assert_eq!(loaded.pair("きかく", "企画"), Some((adds as u32, last)));

        // 起動のときに行が多い file も、まとめ直す。
        let store = Store::open(&dir.0).unwrap();
        let line = PredictionLine {
            time: NOW,
            count: 1,
            reading: "きのう",
            surface: "機能",
        };
        store
            .append_predictions(&vec![line; REWRITE_SLACK + 10])
            .unwrap();
        let loaded = Predictions::open(store, last);
        assert_eq!(
            loaded.pair("きのう", "機能"),
            Some((REWRITE_SLACK as u32 + 10, NOW))
        );
        assert_eq!(lines_of(&dir), 2);
    }

    /// 総当たりで作る、予測の候補。`candidates` の見本にする。
    fn brute_force(
        pairs: &BTreeMap<(String, String), (u32, u64)>,
        now: u64,
        head: &str,
        letters: &str,
    ) -> Vec<Prediction> {
        let starts: Vec<String> = if letters.is_empty() {
            vec![head.to_owned()]
        } else {
            let mut starts: Vec<String> = romaji::continuations(letters)
                .into_iter()
                .map(|kana| format!("{head}{kana}"))
                .collect();
            starts.push(format!("{head}{letters}"));
            starts
        };
        let mut found: Vec<(f64, u64, usize, &String, &String)> = pairs
            .iter()
            .filter(|((reading, _), _)| {
                starts
                    .iter()
                    .any(|start| reading.starts_with(start.as_str()))
                    && reading.chars().count() >= head.chars().count() + MIN_REST
            })
            .map(|((reading, surface), &(count, last))| {
                (
                    value(count, last, now),
                    last,
                    reading.chars().count(),
                    reading,
                    surface,
                )
            })
            .collect();
        found.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then(b.1.cmp(&a.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(b.3))
                .then(a.4.cmp(b.4))
        });
        let mut shown: Vec<Prediction> = Vec::new();
        for (_, _, _, reading, surface) in found {
            if shown.iter().all(|other| &other.surface != surface) {
                shown.push(Prediction {
                    reading: reading.clone(),
                    surface: surface.clone(),
                });
            }
        }
        shown.truncate(SHOWN);
        shown
    }

    /// 確定 1 回ぶんの、読み、表記、今より何秒前か。
    fn any_adds() -> impl Strategy<Value = Vec<(String, String, u64)>> {
        prop::collection::vec(
            (
                "[あかきくんっゃ5k]{1,6}",
                "[企画機能a ]{1,3}",
                0u64..6 * DAY_SECONDS,
            ),
            0..40,
        )
    }

    proptest! {
        #[test]
        fn candidates_are_the_same_as_the_brute_force(
            adds in any_adds(),
            head in "[あかきくんっゃ5]{0,3}",
            letters in "(|k|ky|n|kk|s|a)",
        ) {
            let mut predictions = Predictions::new();
            let mut expected: BTreeMap<(String, String), (u32, u64)> = BTreeMap::new();
            // 古い確定から順に足す。
            let mut adds = adds;
            adds.sort_by_key(|(_, _, ago)| std::cmp::Reverse(*ago));
            for (reading, surface, ago) in &adds {
                let time = NOW - ago;
                predictions.add(time, &[(reading.as_str(), surface.as_str())]);
                let surface = surface.trim_matches(' ');
                // 「k」は、数字か「k」のすぐ右に無いときに、ひらがなにならなかった英字である。
                let unfinished = reading
                    .chars()
                    .zip(std::iter::once(' ').chain(reading.chars()))
                    .any(|(c, previous)| c == 'k' && !matches!(previous, '5' | 'k'));
                if has_kana(reading)
                    && reading.chars().count() >= MIN_READING
                    && !unfinished
                    && !surface.is_empty()
                {
                    let pair = expected.entry((reading.clone(), surface.to_owned())).or_insert((0, 0));
                    pair.0 += 1;
                    pair.1 = pair.1.max(time);
                }
            }
            let found = predictions.candidates(NOW, &head, &letters);
            if head.is_empty() && letters.is_empty() {
                prop_assert!(found.is_empty());
            } else {
                prop_assert_eq!(&found, &brute_force(&expected, NOW, &head, &letters));
            }
            prop_assert!(found.len() <= SHOWN);
            for (index, prediction) in found.iter().enumerate() {
                prop_assert!(prediction.reading.starts_with(head.as_str()));
                prop_assert!(found[..index].iter().all(|other| other.surface != prediction.surface));
            }
        }

        #[test]
        fn pairs_loaded_from_the_file_give_the_same_candidates(
            adds in any_adds(),
            head in "[あかきくんっゃ5]{1,2}",
        ) {
            let dir = TempDir::new();
            let mut predictions = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
            for (reading, surface, ago) in &adds {
                predictions.add(NOW - ago, &[(reading.as_str(), surface.as_str())]);
            }
            let loaded = Predictions::open(Store::open(&dir.0).unwrap(), NOW);
            prop_assert_eq!(&loaded.pairs, &predictions.pairs);
            prop_assert_eq!(loaded.candidates(NOW, &head, ""), predictions.candidates(NOW, &head, ""));
        }
    }
}
