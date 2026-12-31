//! 学習。ユーザーが候補から選んで確定した表記を覚えて、次に変換で表示する表記を替える。
//!
//! 覚えた表記に替えるかは、model が付ける確率で決める。model が作った表記の対数確率から、
//! 覚えた表記に替えた表記の対数確率を引いた値を、「確率の差」と呼ぶ。
//! 差が大きいほど、model から見て、替えた表記が、その場面に合わない。

use std::collections::HashMap;
use std::path::Path;

use crate::english;
use crate::kana::has_kana;
use crate::model::{CONTEXT_CHARS, Model};
use crate::prediction::{Prediction, Predictions, has_unfinished_letters};
use crate::segment::Segment;
use crate::store::{RecordSegment, Store};

/// 同じ読みの文節を替えるときに、ユーザーが前にその表記を選んだ場面の確率の差に足す幅。
///
/// 差が、前に選んだ場面の差にこの幅を足した値までの場面を、同じくらい自然な場面とする。
const READING_MARGIN: f64 = 1.0;
/// ほかの読みの中の同じ語を替えるときの、確率の差の上限。
///
/// かなと漢字の違いは、差がこの値までに多い。同じ読みの別の語は、差がもっと大きい。
const PAIR_LIMIT: f64 = 2.0;
/// 1 回の変換で、model に確率を計算させる、覚えた表記の数の上限。
///
/// 確率の計算は、覚えた表記 1 つにつき、変換 1 回に近い時間がかかる。
const MAX_SCORED: usize = 4;
/// 読みごとに覚えておく、出来事の数の上限。
///
/// 替えるかは、新しい出来事で決まる。古い出来事を残すと、起動のときに読む行が増える。
const MAX_EVENTS: usize = 8;
/// 2 つの場面を同じ場面と見る、確率の差の違いの上限。
const SAME_SCENE: f64 = 0.2;
/// 表記の中の違う部分として覚える文字列の、文字数の上限。
const MAX_PAIR_CHARS: usize = 10;
/// 覚えた内容を残す秒数。1 年である。
pub(crate) const KEEP_SECONDS: u64 = 365 * 24 * 60 * 60;
/// 覚える出来事の数の上限。超えた分は、起動のときに、古い順に消す。
///
/// 覚えた内容は、起動のときにすべて memory に読むので、memory の使用量と起動の時間が、出来事の数に比例する。
const MAX_LEARNED: usize = 100_000;
/// 覚えた内容の file を書き直すかを決める、行の数。
///
/// file の行の数が、覚えている出来事の数の 2 倍と、この数の合計を超えたら、書き直す。
const REWRITE_SLACK: usize = 1000;

/// 覚える出来事。
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// 読みが `reading` の文節で、ユーザーが、`surface` を選んだ（`chosen`）か、選ばなかった。
    /// `gap` は、その場面の確率の差である。
    Reading {
        reading: String,
        surface: String,
        gap: f64,
        chosen: bool,
    },
    /// 読みが `reading` の文節で、確率の差が `gap` の場面では、`surface` に替えない。
    ///
    /// ユーザーが、学習で替えた別の表記を、model が作った表記に戻した場面である。
    /// `surface` は表示していないので、ほかの場面で `surface` を選んだ出来事は、そのまま使う。
    Skipped {
        reading: String,
        surface: String,
        gap: f64,
    },
    /// model が作った表記の中の `from` を、ユーザーが、`to` に替えた（`chosen`）か、替えなかった。
    Pair {
        from: String,
        to: String,
        chosen: bool,
    },
    /// カタカナの語 `word` を、ユーザーが、英語のつづり `spelling` で確定した。
    /// `spelling` が空のときは、カタカナで確定した。`spaced` は、隣のかなと漢字の間に空白を入れた表記かである。
    English {
        word: String,
        spelling: String,
        spaced: bool,
    },
}

/// 覚えた表記のもとになった決まり。
#[derive(Debug, Clone, PartialEq)]
enum Rule {
    /// 同じ読みの文節。
    Reading,
    /// 表記の中の違う部分。
    Pair { from: String, to: String },
    /// カタカナの語の、英語のつづり。
    English { word: String },
}

/// 変換のときに調べた、覚えた表記。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Considered {
    /// 覚えた表記に替えた、文節の表記。
    pub surface: String,
    /// その場面の確率の差。英語のつづりは、確率を計算しないので 0 である。
    pub gap: f64,
    /// 変換で表示する表記にしたか。
    pub fired: bool,
    rule: Rule,
}

impl Considered {
    /// ユーザーが、この表記を選ばなかったときに覚える出来事。
    fn refused(&self, reading: &str) -> Event {
        match &self.rule {
            Rule::Reading => Event::Reading {
                reading: reading.to_owned(),
                surface: self.surface.clone(),
                gap: self.gap,
                chosen: false,
            },
            Rule::Pair { from, to } => Event::Pair {
                from: from.clone(),
                to: to.clone(),
                chosen: false,
            },
            Rule::English { word } => Event::English {
                word: word.clone(),
                spelling: String::new(),
                spaced: true,
            },
        }
    }
}

/// 変換で表示する、1 つの文節の表記。
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Shown {
    /// 変換で表示する表記。model が作った表記か、覚えた表記である。
    pub surface: String,
    /// 変換のときに調べた、覚えた表記。
    pub considered: Vec<Considered>,
}

/// 確定した、1 つの文節。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Confirmed<'a> {
    pub reading: &'a str,
    /// model が作った表記。
    pub model: &'a str,
    /// 変換で表示した表記。
    pub shown: &'a str,
    /// ユーザーが確定した表記。
    pub confirmed: &'a str,
    /// 変換のときに調べた、覚えた表記。`Learning::apply` が返した値である。
    pub considered: &'a [Considered],
    /// 覚えてよい表記か。1 回の入力のために選ぶ候補（`Candidate::is_for_one_input`）と、打ったままの読みは、覚えない。
    pub learnable: bool,
}

impl Confirmed<'_> {
    /// 変換のときに、覚えた表記に替えたか。確率で決めない英語のつづりは、数えない。
    fn replaced(&self) -> bool {
        self.considered
            .iter()
            .any(|c| c.fired && !matches!(c.rule, Rule::English { .. }))
    }
}

/// 文節の位置と表記ごとの、確率の差。
type Gaps = HashMap<(usize, String), f64>;

/// 確定のときの直前の文。
///
/// 入力先の app から読んだ文字を model に渡したときは、2 つの文字が違う。
/// 入力先の文字には、yoshina で打っていない文字が入るので、確定の記録には `committed` だけを書く。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preceding<'a> {
    /// 変換のときに model に渡した文字。
    pub model: &'a str,
    /// yoshina が確定した表記を、確定した順につないだ文字。
    pub committed: &'a str,
}

impl<'a> From<&'a str> for Preceding<'a> {
    fn from(text: &'a str) -> Self {
        Preceding {
            model: text,
            committed: text,
        }
    }
}

/// 読みごとに覚える、1 つの出来事。
#[derive(Debug, Clone, PartialEq)]
struct ReadingEvent {
    time: u64,
    surface: String,
    gap: f64,
    verdict: Verdict,
}

/// ユーザーが、表記をどう扱ったか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// 選んだ。
    Chosen,
    /// 表示した表記を、選ばなかった。
    Refused,
    /// 表示しなかった。この場面では、替えない（`Event::Skipped`）。
    Skipped,
}

/// 表記の中の違う部分の、替えた先の文字列と、最後の出来事。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PairChoice {
    to: String,
    chosen: bool,
    time: u64,
}

/// 直前の確定。確定の直後に、ユーザーが backspace で消したかを見るために持つ。
#[derive(Debug, Clone, PartialEq)]
struct Pending {
    /// 確定した日時。
    time: u64,
    /// 確定した文字の数。
    length: usize,
    /// ユーザーが backspace で消した文字の数。
    deleted: usize,
    /// 文節ごとの、確定した文字の中の先頭の位置と、文節を消したときに覚える出来事。
    segments: Vec<(usize, Vec<Event>)>,
    /// 予測の候補に使う組。確定した文字の中の末尾の位置、読み、表記である。
    ///
    /// ユーザーが消した文字を含む組は、覚えない。
    pairs: Vec<(usize, String, String)>,
}

/// 覚えた内容。process に 1 つ作り、key と一緒に、入力の状態に渡す。
#[derive(Debug, Default)]
pub struct Learning {
    /// 文節の読みごとの出来事。古い順に並ぶ。
    readings: HashMap<String, Vec<ReadingEvent>>,
    /// model が作った文字列ごとの、替えた先の文字列。
    pairs: HashMap<String, Vec<PairChoice>>,
    /// カタカナの語ごとの、英語のつづり、空白を入れるか、覚えた日時。
    english: HashMap<String, (String, bool, u64)>,
    /// 今の日時。1970-01-01 から数えた秒である。変換の本体は時計を読まないので、呼ぶ側が設定する。
    now: u64,
    pending: Option<Pending>,
    /// 直前の文の末尾のうち、確定の記録に書いてよい文字の数。
    ///
    /// 保存しない確定（かなが無い読み）の文字を、次の確定の直前の文として保存しないために数える。
    clean_tail: usize,
    /// 入力中の予測の候補に使う、読みと表記の組。
    predictions: Predictions,
    store: Option<Store>,
}

fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ー')
}

/// 出来事から、替える確率の差の範囲を返す。返すのは、(その差までは替える, その差からは替えない) である。
///
/// `events` は、1 つの表記の出来事を、新しい順に並べたものである。
/// 新しい出来事と食い違う古い出来事は、使わない。ユーザーが最後に選んだ表記に合わせるためである。
fn interval<'a>(events: impl Iterator<Item = &'a ReadingEvent>) -> (f64, f64) {
    let (mut low, mut high) = (f64::NEG_INFINITY, f64::INFINITY);
    for event in events {
        match event.verdict {
            Verdict::Chosen if event.gap < high => low = low.max(event.gap),
            Verdict::Refused if event.gap > low => high = high.min(event.gap),
            Verdict::Chosen | Verdict::Refused | Verdict::Skipped => {}
        }
    }
    (low, high)
}

/// model が作った表記と、ユーザーが確定した表記の、違う部分を返す。
///
/// 違う部分が、ひらがな 1 文字以下のときは、隣の文字を足す。ひらがな 1 文字は、どの表記にもあるためである。
/// 足しても、ひらがな 1 文字のままのときと、違う部分が長いときは、`None` を返す。
pub(crate) fn unit(model: &str, confirmed: &str) -> Option<(String, String)> {
    let a: Vec<char> = model.chars().collect();
    let b: Vec<char> = confirmed.chars().collect();
    let shorter = a.len().min(b.len());
    let mut prefix = (0..shorter).take_while(|&i| a[i] == b[i]).count();
    let mut suffix = (0..shorter - prefix)
        .take_while(|&i| a[a.len() - 1 - i] == b[b.len() - 1 - i])
        .count();
    let weak = |part: &[char]| part.len() < 2 && part.iter().all(|&c| is_hiragana(c));
    while weak(&a[prefix..a.len() - suffix]) {
        if suffix > 0 && is_hiragana(a[a.len() - suffix]) {
            suffix -= 1;
        } else if prefix > 0 {
            prefix -= 1;
        } else {
            return None;
        }
    }
    let from: String = a[prefix..a.len() - suffix].iter().collect();
    let to: String = b[prefix..b.len() - suffix].iter().collect();
    let short = a.len() - suffix - prefix <= MAX_PAIR_CHARS;
    (short && !to.is_empty() && from != to).then_some((from, to))
}

impl Learning {
    /// 何も覚えていない状態を作る。file には書かない。
    pub fn new() -> Self {
        Self::default()
    }

    /// `dir` の file から、覚えた内容を読む。確定と、覚えた内容を、`dir` の file に足していく。
    ///
    /// `now` から 1 年より前の、確定の記録の file と、覚えた内容を消す。
    /// dir を作れないときは、file に書かずに、memory の中だけで覚える。
    pub fn open(dir: &Path, now: u64) -> Self {
        Self::open_limited(dir, now, MAX_LEARNED)
    }

    /// `open` と同じ。覚える出来事を、新しい `limit` 個までにする。
    fn open_limited(dir: &Path, now: u64, limit: usize) -> Self {
        let mut learning = Learning {
            now,
            ..Self::default()
        };
        let Ok(store) = Store::open(dir) else {
            return learning;
        };
        let lines = store.load(now, |time, event| learning.learn(time, event));
        store.remove_old_records(now);
        learning.predictions = Predictions::open(store.clone(), now);
        if learning.count() > limit {
            // 古い出来事を消して、新しい `limit` 個を覚え直す。
            let mut events = learning.events();
            events.drain(..events.len() - limit);
            learning.readings.clear();
            learning.pairs.clear();
            learning.english.clear();
            for (time, event) in &events {
                learning.learn(*time, event.clone());
            }
            let _ = store.rewrite(&events);
        } else if lines > learning.count() * 2 + REWRITE_SLACK {
            let _ = store.rewrite(&learning.events());
        }
        learning.store = Some(store);
        learning
    }

    /// 今の日時を設定する。呼ぶ側が、key を渡す前に設定する。
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    /// 覚えている出来事の数。
    fn count(&self) -> usize {
        let readings: usize = self.readings.values().map(Vec::len).sum();
        let pairs: usize = self.pairs.values().map(Vec::len).sum();
        readings + pairs + self.english.len()
    }

    /// 覚えている出来事を、古い順に返す。
    fn events(&self) -> Vec<(u64, Event)> {
        let mut events = Vec::new();
        for (reading, list) in &self.readings {
            for event in list {
                let (reading, surface, gap) = (reading.clone(), event.surface.clone(), event.gap);
                let event_of_reading = match event.verdict {
                    Verdict::Skipped => Event::Skipped {
                        reading,
                        surface,
                        gap,
                    },
                    verdict => Event::Reading {
                        reading,
                        surface,
                        gap,
                        chosen: verdict == Verdict::Chosen,
                    },
                };
                events.push((event.time, event_of_reading));
            }
        }
        for (from, list) in &self.pairs {
            for choice in list {
                events.push((
                    choice.time,
                    Event::Pair {
                        from: from.clone(),
                        to: choice.to.clone(),
                        chosen: choice.chosen,
                    },
                ));
            }
        }
        for (word, (spelling, spaced, time)) in &self.english {
            events.push((
                *time,
                Event::English {
                    word: word.clone(),
                    spelling: spelling.clone(),
                    spaced: *spaced,
                },
            ));
        }
        events.sort_by_key(|(time, _)| *time);
        events
    }

    /// 出来事を、memory の中に覚える。
    fn learn(&mut self, time: u64, event: Event) {
        match event {
            Event::Reading {
                reading,
                surface,
                gap,
                chosen,
            } => {
                let verdict = if chosen {
                    Verdict::Chosen
                } else {
                    Verdict::Refused
                };
                self.learn_reading(time, reading, surface, gap, verdict);
            }
            Event::Skipped {
                reading,
                surface,
                gap,
            } => self.learn_reading(time, reading, surface, gap, Verdict::Skipped),
            Event::Pair { from, to, chosen } => {
                let list = self.pairs.entry(from).or_default();
                match list.iter_mut().find(|choice| choice.to == to) {
                    Some(choice) => {
                        choice.chosen = chosen;
                        choice.time = time;
                    }
                    None => list.push(PairChoice { to, chosen, time }),
                }
            }
            Event::English {
                word,
                spelling,
                spaced,
            } => {
                if spelling.is_empty() {
                    self.english.remove(&word);
                } else {
                    self.english.insert(word, (spelling, spaced, time));
                }
            }
        }
    }

    fn learn_reading(
        &mut self,
        time: u64,
        reading: String,
        surface: String,
        gap: f64,
        verdict: Verdict,
    ) {
        let list = self.readings.entry(reading).or_default();
        list.push(ReadingEvent {
            time,
            surface,
            gap,
            verdict,
        });
        if list.len() > MAX_EVENTS {
            list.remove(0);
        }
    }

    /// 出来事を覚えて、覚えた内容の file に足す。
    fn remember(&mut self, event: Event) {
        if let Some(store) = &self.store {
            let _ = store.append_event(self.now, &event);
        }
        self.learn(self.now, event);
    }

    /// 1 つの文節の出来事を覚えて、覚えた内容の file に足す。
    ///
    /// その場面で出さないと覚える表記（`Event::Skipped`）は、もう出ないときは、足さない。
    /// 同じ読みの出来事の数には上限があり、選んだ出来事が押し出されるためである。
    /// もう出ないかは、ほかの出来事を足した後に調べる。足した出来事が、出さないと覚えた古い出来事を押し出すと、また出るためである。
    fn remember_segment(&mut self, events: Vec<Event>) {
        let (skips, others): (Vec<Event>, Vec<Event>) = events
            .into_iter()
            .partition(|event| matches!(event, Event::Skipped { .. }));
        for event in others {
            self.remember(event);
        }
        // 出さないと覚える出来事どうしも押し出すので、足すものが無くなるまで調べる。
        for _ in 0..skips.len() {
            let mut added = false;
            for skip in &skips {
                if let Event::Skipped {
                    reading,
                    surface,
                    gap,
                } = skip
                    && !self.skipped(reading, surface, *gap)
                {
                    self.remember(skip.clone());
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
    }

    /// 読みが `reading` の文節で、ユーザーが前に選んだ表記のうち、`model` と違う表記を、新しく選んだ順に返す。
    ///
    /// 返すのは、表記、替える確率の差の範囲、選んだ日時である。どの場面でも替えなくなった表記は、返さない。
    fn remembered(&self, reading: &str, model: &str) -> Vec<(String, f64, f64, u64)> {
        let mut found = Vec::new();
        let events = self.readings.get(reading).map_or(&[][..], Vec::as_slice);
        let mut seen: Vec<&str> = Vec::new();
        for event in events.iter().rev() {
            let chosen = event.verdict == Verdict::Chosen;
            if !chosen || event.surface == model || seen.contains(&event.surface.as_str()) {
                continue;
            }
            seen.push(&event.surface);
            let same = events
                .iter()
                .rev()
                .filter(|one| one.surface == event.surface);
            let (low, high) = interval(same);
            if low > f64::NEG_INFINITY {
                found.push((event.surface.clone(), low, high, event.time));
            }
        }
        found
    }

    /// 読みが `reading` の文節で、確率の差が `gap` の場面で、`surface` を出さないと覚えたか。
    ///
    /// 後から同じ場面で `surface` を選んだときは、出す。
    fn skipped(&self, reading: &str, surface: &str, gap: f64) -> bool {
        let events = self.readings.get(reading).map_or(&[][..], Vec::as_slice);
        events
            .iter()
            .rev()
            .filter(|event| event.surface == surface && (event.gap - gap).abs() < SAME_SCENE)
            .find(|event| event.verdict != Verdict::Refused)
            .is_some_and(|event| event.verdict == Verdict::Skipped)
    }

    /// `surface` の中にある、ユーザーが最後に替えた文字列を返す。返すのは、替える前、替えた先、替えた日時である。
    ///
    /// 表記のすべての位置から、`MAX_PAIR_CHARS` 文字までの部分を引く。覚えた文字列の数で、時間が変わらない。
    fn replaced_in(&self, surface: &str) -> Vec<(&str, &str, u64)> {
        let mut found: Vec<(&str, &str, u64)> = Vec::new();
        if self.pairs.is_empty() {
            return found;
        }
        let ends: Vec<usize> = surface
            .char_indices()
            .map(|(at, _)| at)
            .chain([surface.len()])
            .collect();
        for (i, &start) in ends.iter().enumerate() {
            for &end in ends.iter().skip(i + 1).take(MAX_PAIR_CHARS) {
                let Some((from, choices)) = self.pairs.get_key_value(&surface[start..end]) else {
                    continue;
                };
                for choice in choices.iter().filter(|choice| choice.chosen) {
                    if found.iter().all(|&(f, t, _)| (f, t) != (from, &choice.to)) {
                        found.push((from, &choice.to, choice.time));
                    }
                }
            }
        }
        found
    }

    /// 変換で表示する表記を、文節ごとに決める。
    ///
    /// `segments` は、model が作った表記を分けた文節で、`reading` は、文節の読みをつないだ読みである。
    /// 覚えた表記があると、model に、model が作った表記と、覚えた表記に替えた表記の確率を計算させて、替えるかを決める。
    pub(crate) fn apply(
        &self,
        model: &mut dyn Model,
        context: &str,
        reading: &str,
        segments: &[Segment],
    ) -> Vec<Shown> {
        let mut shown: Vec<Shown> = segments
            .iter()
            .map(|segment| Shown {
                surface: segment.surface.clone(),
                considered: Vec::new(),
            })
            .collect();

        struct Alternative {
            index: usize,
            surface: String,
            rule: Rule,
            time: u64,
            low: f64,
            high: f64,
            /// 同じ読みの文節の表記が、ユーザーが最後に替えた、表記の中の違う部分を替えた表記でもあるか。
            paired: bool,
        }
        let mut alternatives: Vec<Alternative> = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            // 英語のつづりは、model が作る表記ではないので、確率を計算せずに、最後に確定した形にする。
            if let Some(word) = english::katakana_word(&segment.surface)
                && let Some((spelling, spaced, _)) = self.english.get(word)
            {
                let left: String = shown[..index]
                    .iter()
                    .map(|one| one.surface.as_str())
                    .collect();
                let right = segments
                    .get(index + 1)
                    .map_or("", |next| next.surface.as_str());
                let spelled = english::spelled(&segment.surface, spelling, *spaced, &left, right);
                if let Some(surface) = spelled {
                    shown[index].surface = surface.clone();
                    shown[index].considered.push(Considered {
                        surface,
                        gap: 0.0,
                        fired: true,
                        rule: Rule::English {
                            word: word.to_owned(),
                        },
                    });
                    continue;
                }
            }
            let newest = self
                .remembered(&segment.reading, &segment.surface)
                .into_iter()
                .next();
            if let Some((surface, low, high, time)) = newest {
                alternatives.push(Alternative {
                    index,
                    surface,
                    rule: Rule::Reading,
                    time,
                    low,
                    high,
                    paired: false,
                });
            }
            for (from, to, time) in self.replaced_in(&segment.surface) {
                let surface = segment.surface.replace(from, to);
                let listed = alternatives
                    .iter_mut()
                    .find(|one| one.index == index && one.surface == surface);
                match listed {
                    Some(one) => one.paired = true,
                    None => alternatives.push(Alternative {
                        index,
                        surface,
                        rule: Rule::Pair {
                            from: from.to_owned(),
                            to: to.to_owned(),
                        },
                        time,
                        low: f64::NEG_INFINITY,
                        high: f64::INFINITY,
                        paired: true,
                    }),
                }
            }
        }
        if alternatives.is_empty() {
            return shown;
        }
        // 同じ読みの文節の表記を先に、新しい順に調べる。
        alternatives.sort_by(|a, b| {
            let first = |one: &Alternative| one.rule == Rule::Reading;
            first(b).cmp(&first(a)).then(b.time.cmp(&a.time))
        });
        alternatives.truncate(MAX_SCORED);

        let base: String = segments.iter().map(|one| one.surface.as_str()).collect();
        let replaced: Vec<String> = alternatives
            .iter()
            .map(|alternative| {
                segments
                    .iter()
                    .enumerate()
                    .map(|(index, segment)| {
                        if index == alternative.index {
                            alternative.surface.as_str()
                        } else {
                            segment.surface.as_str()
                        }
                    })
                    .collect()
            })
            .collect();
        let mut surfaces = vec![base.as_str()];
        surfaces.extend(replaced.iter().map(String::as_str));
        let Ok(scores) = model.log_probs(context, reading, &surfaces) else {
            return shown;
        };
        if scores.len() != surfaces.len() {
            return shown;
        }
        for (alternative, score) in alternatives.into_iter().zip(&scores[1..]) {
            let gap = scores[0] - score;
            // 同じ読みの文節で、ユーザーが戻した場面より確率の差が大きい場面では、替えない。
            let near_the_chosen = gap <= alternative.low + READING_MARGIN;
            let close = alternative.paired && gap <= PAIR_LIMIT;
            let allowed = match alternative.rule {
                Rule::Reading => near_the_chosen || close,
                Rule::Pair { .. } => close,
                Rule::English { .. } => false,
            } && gap < alternative.high
                && !self.skipped(
                    &segments[alternative.index].reading,
                    &alternative.surface,
                    gap,
                );
            let one = &mut shown[alternative.index];
            let fired = allowed && one.considered.iter().all(|other| !other.fired);
            if fired {
                one.surface = alternative.surface.clone();
            }
            one.considered.push(Considered {
                surface: alternative.surface,
                gap,
                fired,
                rule: alternative.rule,
            });
        }
        shown
    }

    /// ユーザーが変換して確定した文節を覚えて、確定の記録に足す。
    ///
    /// `context` は、変換に使った直前の文である。ユーザーが新しく選んだ表記の、確率の差を、`model` で計算する。
    /// `model` が error を返したときは、新しく選んだ表記を、同じ読みの文節の表記として覚えない。
    pub(crate) fn commit<'a>(
        &mut self,
        model: &mut dyn Model,
        context: impl Into<Preceding<'a>>,
        segments: &[Confirmed],
    ) {
        let context = context.into();
        self.settle();
        let reading: String = segments.iter().map(|one| one.reading).collect();
        let length: usize = segments
            .iter()
            .map(|one| one.confirmed.chars().count())
            .sum();
        if !has_kana(&reading) {
            self.clean_tail = 0;
            return;
        }

        // ユーザーが新しく選んだ表記の、確率の差を計算する。英語のつづりは、確率で決めないので、計算しない。
        let is_new = |one: &Confirmed| {
            one.learnable
                && one.confirmed != one.shown
                && one.confirmed != one.model
                && one.considered.iter().all(|c| c.surface != one.confirmed)
                && english::spelling_of(one.model, one.confirmed, "", "").is_none()
        };
        // 文節の位置と、確率の差を計算する表記。
        let mut wanted: Vec<(usize, String)> = Vec::new();
        for (index, one) in segments.iter().enumerate() {
            if is_new(one) {
                wanted.push((index, one.confirmed.to_owned()));
            }
            // 学習で替えた表記を戻したときに、続けて出さない表記を決めるために、前に選んだほかの表記も計算する。
            if one.learnable && one.replaced() && [one.model, one.shown].contains(&one.confirmed) {
                let others = self.remembered(one.reading, one.model).into_iter();
                let unknown = others
                    .map(|(surface, ..)| surface)
                    .filter(|surface| one.considered.iter().all(|c| &c.surface != surface));
                wanted.extend(unknown.map(|surface| (index, surface)));
            }
        }
        wanted.truncate(MAX_SCORED.max(segments.len()));
        let mut gaps: Gaps = HashMap::new();
        if !wanted.is_empty() {
            let whole = |replaced: Option<&(usize, String)>| -> String {
                segments
                    .iter()
                    .enumerate()
                    .map(|(index, one)| match replaced {
                        Some((at, surface)) if *at == index => surface,
                        _ => one.model,
                    })
                    .collect()
            };
            let base = whole(None);
            let replaced: Vec<String> = wanted.iter().map(|one| whole(Some(one))).collect();
            let mut surfaces = vec![base.as_str()];
            surfaces.extend(replaced.iter().map(String::as_str));
            if let Ok(scores) = model.log_probs(context.model, &reading, &surfaces)
                && scores.len() == surfaces.len()
            {
                for (one, score) in wanted.into_iter().zip(&scores[1..]) {
                    let gap = scores[0] - score;
                    if gap.is_finite() {
                        gaps.insert(one, gap);
                    }
                }
            }
        }

        // 文節ごとの、覚える出来事。
        let mut events: Vec<Vec<Event>> = Vec::new();
        let mut pending: Vec<(usize, Vec<Event>)> = Vec::new();
        let mut pairs: Vec<(usize, String, String)> = Vec::new();
        let mut start = 0;
        for (index, one) in segments.iter().enumerate() {
            let mut on_commit: Vec<Event> = Vec::new();
            let mut on_erase: Vec<Event> = Vec::new();
            if one.learnable {
                let end = start + one.confirmed.chars().count();
                pairs.push((end, one.reading.to_owned(), one.confirmed.to_owned()));
                let left: String = segments[..index].iter().map(|s| s.confirmed).collect();
                let right = segments.get(index + 1).map_or("", |next| next.confirmed);
                self.observe(
                    one,
                    &left,
                    right,
                    |surface| gaps.get(&(index, surface.to_owned())).copied(),
                    &mut on_commit,
                    &mut on_erase,
                );
            }
            events.push(on_commit);
            pending.push((start, on_erase));
            start += one.confirmed.chars().count();
        }
        for of_segment in events {
            self.remember_segment(of_segment);
        }
        if let Some(store) = &self.store {
            let record: Vec<RecordSegment> = segments
                .iter()
                .map(|one| RecordSegment {
                    reading: one.reading,
                    model: one.model,
                    shown: one.shown,
                    confirmed: one.confirmed,
                })
                .collect();
            self.mark_read(store, context);
            let _ = store.append_record(self.now, self.saved_context(context.committed), &record);
        }
        // 確定した全体も、予測の候補に使う。文節が 1 つのときは、文節の組と同じである。
        if segments.len() > 1 && segments.iter().all(|one| one.learnable) {
            let surface: String = segments.iter().map(|one| one.confirmed).collect();
            pairs.push((length, reading.clone(), surface));
        }
        // 母音を打ち損ねた読みの確定は、文節の組も、予測の候補に使わない。
        // 英字の左の文節は、語の途中で切れている（「ありがとうございまs」の「ありがとうございま」）。
        if has_unfinished_letters(&reading) {
            pairs.clear();
        }
        self.clean_tail = (self.clean_tail + length).min(CONTEXT_CHARS);
        self.pending = Some(Pending {
            time: self.now,
            length,
            deleted: 0,
            segments: pending,
            pairs,
        });
    }

    /// 確定した 1 つの文節から、覚える出来事と、文節を消したときに覚える出来事を作る。
    ///
    /// `gap` は、確定のときに計算した、表記の確率の差を返す。
    fn observe(
        &self,
        one: &Confirmed,
        left: &str,
        right: &str,
        gap: impl Fn(&str) -> Option<f64>,
        events: &mut Vec<Event>,
        on_erase: &mut Vec<Event>,
    ) {
        let explicit = one.confirmed != one.shown;
        // 学習で替えた表記を、ユーザーが別の表記にした。
        for considered in one.considered {
            if considered.fired && considered.surface != one.confirmed {
                events.extend(self.refusals(one, considered));
            }
        }
        let spelling = english::katakana_word(one.model).and_then(|word| {
            let (spelling, spaced) = english::spelling_of(one.model, one.confirmed, left, right)?;
            Some(Event::English {
                word: word.to_owned(),
                spelling,
                spaced,
            })
        });
        if let Some(event) = spelling {
            if explicit {
                events.push(event);
            } else if let Event::English { word, .. } = event {
                // 学習で英語のつづりにした表記を、そのまま確定した。確定の直後に消したら、カタカナに戻す。
                on_erase.push(Event::English {
                    word,
                    spelling: String::new(),
                    spaced: true,
                });
            }
            return;
        }
        if explicit && one.confirmed != one.model {
            // ユーザーが、model が作った表記と違う表記を選んだ。
            // 確定の直後に消しても、覚えたままにする。消す理由が、表記とは限らないためである。
            let known = one.considered.iter().find(|c| c.surface == one.confirmed);
            let gap = known.map(|c| c.gap).or_else(|| gap(one.confirmed));
            if let Some(gap) = gap.filter(|gap| gap.is_finite()) {
                events.push(Event::Reading {
                    reading: one.reading.to_owned(),
                    surface: one.confirmed.to_owned(),
                    gap,
                    chosen: true,
                });
            }
            if let Some((from, to)) = unit(one.model, one.confirmed) {
                events.push(Event::Pair {
                    from,
                    to,
                    chosen: true,
                });
            }
        } else if !explicit && one.shown != one.model {
            // 学習で替えた表記を、そのまま確定した。替える場面は広げない。
            // 確定の直後に消したら、選ばなかった場面として覚える。
            for considered in one.considered.iter().filter(|c| c.fired) {
                on_erase.extend(self.refusals(one, considered));
            }
            on_erase.extend(self.other_refusals(one, gap));
        } else if explicit {
            // 学習で替えた表記を、model が作った表記に戻した。前に選んだほかの表記も、この場面では出さない。
            events.extend(self.other_refusals(one, gap));
        }
        // model が作った表記を、そのまま確定したときは、何も覚えない。替える場面を狭めない。
    }

    /// ユーザーが、学習で替えた表記 `considered` を選ばなかったときに覚える出来事。
    ///
    /// 同じ表記になる、表記の中の違う部分の組も、替えなかったと覚える。組が残ると、同じ表記に、また替わるためである。
    fn refusals(&self, one: &Confirmed, considered: &Considered) -> Vec<Event> {
        let mut events = vec![considered.refused(one.reading)];
        if considered.rule == Rule::Reading
            && let Some((from, to)) = unit(one.model, &considered.surface)
            && self.pairs.get(&from).is_some_and(|choices| {
                choices
                    .iter()
                    .any(|choice| choice.to == to && choice.chosen)
            })
        {
            events.push(Event::Pair {
                from,
                to,
                chosen: false,
            });
        }
        events
    }

    /// 学習で替えた表記を、ユーザーが選ばなかった場面で、続けて出るほかの表記を、その場面では出さないと覚える出来事。
    ///
    /// 覚えないと、戻した表記の代わりに、前に選んだ別の表記が、次の変換で出る。
    fn other_refusals(&self, one: &Confirmed, gap: impl Fn(&str) -> Option<f64>) -> Vec<Event> {
        if !one.replaced() {
            return Vec::new();
        }
        // 前に選んだ表記と、表記の中の違う部分を替えた表記。
        let remembered = self.remembered(one.reading, one.model);
        let mut others: Vec<(&str, f64)> = remembered
            .iter()
            .map(|(surface, low, ..)| (surface.as_str(), (low + READING_MARGIN).max(PAIR_LIMIT)))
            .collect();
        for considered in one.considered.iter().filter(|c| !c.fired) {
            if others
                .iter()
                .all(|&(surface, _)| surface != considered.surface)
            {
                others.push((&considered.surface, PAIR_LIMIT));
            }
        }
        let mut events = Vec::new();
        for (surface, limit) in others {
            let known = one.considered.iter().find(|c| c.surface == surface);
            // 同じ読みの表記として出したときは、選ばなかった場面として覚える（`refusals`）。
            // 表記の中の違う部分として出したときは、同じ読みの表記としても、この場面では出さないと覚える。
            if known.is_some_and(|c| c.fired && c.rule == Rule::Reading) {
                continue;
            }
            let gap = known.map(|c| c.gap).or_else(|| gap(surface));
            if let Some(gap) = gap.filter(|&gap| gap <= limit) {
                events.push(Event::Skipped {
                    reading: one.reading.to_owned(),
                    surface: surface.to_owned(),
                    gap,
                });
            }
        }
        events
    }

    /// ユーザーが変換せずに確定した文字を、確定の記録に足す。
    pub fn commit_plain<'a>(
        &mut self,
        context: impl Into<Preceding<'a>>,
        reading: &str,
        committed: &str,
    ) {
        let context = context.into();
        self.settle();
        if committed.is_empty() {
            return;
        }
        if !has_kana(reading) {
            self.clean_tail = 0;
            return;
        }
        if let Some(store) = &self.store {
            let record = [RecordSegment {
                reading,
                model: "",
                shown: "",
                confirmed: committed,
            }];
            self.mark_read(store, context);
            let _ = store.append_record(self.now, self.saved_context(context.committed), &record);
        }
        let length = committed.chars().count();
        self.clean_tail = (self.clean_tail + length).min(CONTEXT_CHARS);
        self.pending = Some(Pending {
            time: self.now,
            length,
            deleted: 0,
            segments: Vec::new(),
            pairs: vec![(length, reading.to_owned(), committed.to_owned())],
        });
    }

    /// ユーザーが予測の候補を選んで確定した表記を、確定の記録に足す。
    ///
    /// `typed` は、候補を選んだときに表示していた読みである。学習が変換で表示する表記は、変えない。
    pub(crate) fn commit_prediction<'a>(
        &mut self,
        context: impl Into<Preceding<'a>>,
        typed: &str,
        prediction: &Prediction,
    ) {
        let context = context.into();
        self.settle();
        if let Some(store) = &self.store {
            self.mark_read(store, context);
            let _ = store.append_predicted(
                self.now,
                self.saved_context(context.committed),
                typed,
                &prediction.reading,
                &prediction.surface,
            );
        }
        let length = prediction.surface.chars().count();
        self.clean_tail = (self.clean_tail + length).min(CONTEXT_CHARS);
        self.pending = Some(Pending {
            time: self.now,
            length,
            deleted: 0,
            segments: Vec::new(),
            pairs: vec![(
                length,
                prediction.reading.clone(),
                prediction.surface.clone(),
            )],
        });
    }

    /// 入力中の予測の候補を返す。
    ///
    /// `head` は、打った読みのうち、末尾の、ひらがなになる前の英字より左の部分である。`letters` は、その英字である。
    pub fn predict(&self, head: &str, letters: &str) -> Vec<Prediction> {
        self.predictions.candidates(self.now, head, letters)
    }

    /// model に渡した直前の文が、確定の記録に書く文字と違うときに、確定の行の前に、印の行を足す。
    ///
    /// 確定の記録から変換を再現するときに、model に渡した文字が記録に無い確定を、見分けられるようにするためである。
    fn mark_read(&self, store: &Store, context: Preceding) {
        if context.model != context.committed {
            let _ = store.append_read(self.now, context.model.chars().count());
        }
    }

    /// 直前の文のうち、確定の記録に書いてよい、末尾の部分。
    fn saved_context<'a>(&self, context: &'a str) -> &'a str {
        match context.char_indices().rev().nth(self.clean_tail) {
            Some((at, c)) => &context[at + c.len_utf8()..],
            None => context,
        }
    }

    /// ユーザーが、読みが空のときに backspace を押して、入力先の文字を 1 文字消した。
    pub(crate) fn erased(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.deleted += 1;
        }
        self.clean_tail = self.clean_tail.saturating_sub(1);
    }

    /// 今の直前の文とつながらない確定を、`commit` で行う。前の入力先の確定が、遅れて来たときに使う。
    ///
    /// 確定の記録に書いてよい、直前の文の末尾の文字の数は、変えない。
    pub(crate) fn apart<T>(&mut self, commit: impl FnOnce(&mut Self) -> T) -> T {
        let clean_tail = self.clean_tail;
        let committed = commit(self);
        // 今の入力先の backspace は、前の入力先で確定した文字を消さない。
        self.settle();
        self.clean_tail = clean_tail;
        committed
    }

    /// 直前の確定を、消したかを見る対象から外す。backspace のほかの key を処理するときに呼ぶ。
    ///
    /// 確定した読みと表記の組を、予測の候補に使う組として覚える。ユーザーが消した文字を含む組は、覚えない。
    /// 確定の直後に、ユーザーが、文節の全体を backspace で消していたら、その文節の表記を、選ばなかった表記として覚える。
    /// ユーザーが、合わない表記を、消して打ち直すためである。
    pub fn settle(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let kept = pending.length.saturating_sub(pending.deleted);
        let pairs: Vec<(&str, &str)> = pending
            .pairs
            .iter()
            .filter(|(end, _, _)| *end <= kept)
            .map(|(_, reading, surface)| (reading.as_str(), surface.as_str()))
            .collect();
        self.predictions.add(pending.time, &pairs);
        if pending.deleted == 0 {
            return;
        }
        if let Some(store) = &self.store {
            let _ = store.append_erased(self.now, pending.deleted);
        }
        for (start, events) in pending.segments {
            if pending.deleted >= pending.length - start {
                self.remember_segment(events);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::Fake;
    use crate::model::{ModelError, NoModel};
    use crate::store::testing::TempDir;
    use proptest::prelude::*;

    const NOW: u64 = 1_800_000_000;

    /// 読みをそのまま返し、表記ごとに決めた対数確率を返す test 用の model。
    fn scoring(
        score: fn(&str, &str, &str) -> f64,
    ) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| Ok(reading.to_owned())).scoring(score)
    }

    fn segment(reading: &str, surface: &str) -> Segment {
        Segment {
            reading: reading.to_owned(),
            surface: surface.to_owned(),
        }
    }

    fn surfaces(shown: &[Shown]) -> Vec<&str> {
        shown.iter().map(|one| one.surface.as_str()).collect()
    }

    /// 1 つの文節を変換して、`confirmed` で確定する。変換で表示した表記を返す。
    fn convert_and_commit(
        learning: &mut Learning,
        model: &mut dyn Model,
        context: &str,
        reading: &str,
        surface: &str,
        confirmed: Option<&str>,
    ) -> String {
        let shown = learning.apply(model, context, reading, &[segment(reading, surface)]);
        let one = &shown[0];
        learning.commit(
            model,
            context,
            &[Confirmed {
                reading,
                model: surface,
                shown: &one.surface,
                confirmed: confirmed.unwrap_or(&one.surface),
                considered: &one.considered,
                learnable: true,
            }],
        );
        one.surface.clone()
    }

    /// 直前の文と表記で決まる、「昨日」と「機能」の対数確率。
    fn kinou(context: &str, _reading: &str, surface: &str) -> f64 {
        if !surface.contains("機能") {
            return 0.0;
        }
        match context {
            "" => -3.3,
            "近い" => -4.0,
            "遠い" => -6.0,
            _ => -9.0,
        }
    }

    #[test]
    fn interval_newer_events_override_the_older_events_that_disagree() {
        let event = |gap, chosen| ReadingEvent {
            time: 0,
            surface: String::new(),
            gap,
            verdict: if chosen {
                Verdict::Chosen
            } else {
                Verdict::Refused
            },
        };
        let range = |events: &[ReadingEvent]| interval(events.iter().rev());
        assert_eq!(range(&[]), (f64::NEG_INFINITY, f64::INFINITY));
        assert_eq!(range(&[event(3.3, true)]), (3.3, f64::INFINITY));
        assert_eq!(
            range(&[event(3.3, true), event(5.5, true)]),
            (5.5, f64::INFINITY)
        );
        // 選んだ場面より差が大きい場面で選ばなかったことは、食い違わない。
        assert_eq!(range(&[event(3.3, true), event(6.0, false)]), (3.3, 6.0));
        assert_eq!(
            range(&[event(3.3, true), event(5.5, true), event(4.0, false)]),
            (3.3, 4.0)
        );
        // 同じ場面で、後から選ばなかったときは、替えなくなる。
        assert_eq!(
            range(&[event(3.3, true), event(3.3, false)]),
            (f64::NEG_INFINITY, 3.3)
        );
        // 同じ場面で、後からもう 1 回選んだときは、また替える。
        assert_eq!(
            range(&[event(3.3, true), event(3.3, false), event(3.3, true)]),
            (3.3, f64::INFINITY)
        );
    }

    #[test]
    fn unit_returns_the_part_that_differs() {
        let pair = |from: &str, to: &str| Some((from.to_owned(), to.to_owned()));
        assert_eq!(unit("昨日の", "機能の"), pair("昨日", "機能"));
        assert_eq!(unit("欲しい", "ほしい"), pair("欲", "ほ"));
        assert_eq!(unit("ダメ", "だめ"), pair("ダメ", "だめ"));
        assert_eq!(unit("した方が", "したほうが"), pair("方", "ほう"));
        // ひらがな 1 文字の違いには、右のひらがなを足す。
        assert_eq!(unit("いい感じ", "良い感じ"), pair("いい", "良い"));
        assert_eq!(unit("できる", "出来る"), pair("でき", "出来"));
        // 右にひらがなが無いときは、左の文字を足す。
        assert_eq!(unit("一覧か", "一覧化"), pair("覧か", "覧化"));
        assert_eq!(unit("行う", "行なう"), pair("行う", "行なう"));
        assert_eq!(unit("か", "化"), None);
        assert_eq!(unit("昨日", "昨日"), None);
        assert_eq!(unit("", ""), None);
        assert_eq!(unit("昨日", ""), None);
        let long = "漢".repeat(MAX_PAIR_CHARS + 1);
        assert_eq!(unit(&long, "かな"), None);
    }

    #[test]
    fn nothing_learned_shows_the_model_surface_without_scoring() {
        let learning = Learning::new();
        let mut model = scoring(kinou);
        let shown = learning.apply(&mut model, "", "きのう", &[segment("きのう", "昨日")]);
        assert_eq!(surfaces(&shown), ["昨日"]);
        assert!(shown[0].considered.is_empty());
        assert!(model.score_calls.is_empty());
    }

    #[test]
    fn surface_chosen_once_is_shown_for_the_same_reading() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        let first = convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        assert_eq!(first, "昨日");
        let shown = learning.apply(&mut model, "", "きのう", &[segment("きのう", "昨日")]);
        assert_eq!(surfaces(&shown), ["機能"]);
        assert!(shown[0].considered[0].fired);
        assert!((shown[0].considered[0].gap - 3.3).abs() < 1e-9);
    }

    #[test]
    fn remembered_surface_is_shown_only_where_it_is_about_as_natural() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        let convert = |learning: &Learning, model: &mut dyn Model, context: &str| {
            let shown = learning.apply(model, context, "きのう", &[segment("きのう", "昨日")]);
            shown[0].surface.clone()
        };
        // 差が 4.0 の場面は、選んだ場面の差（3.3）に幅を足した値までなので、替える。
        assert_eq!(convert(&learning, &mut model, "近い"), "機能");
        // 差が 6.0 と 9.0 の場面は、替えない。
        assert_eq!(convert(&learning, &mut model, "遠い"), "昨日");
        assert_eq!(convert(&learning, &mut model, "合わない"), "昨日");
    }

    #[test]
    fn surface_changed_back_is_not_shown_again() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        // 学習で替えた「機能」を、ユーザーが「昨日」に戻して確定する。
        let shown = convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("昨日"),
        );
        assert_eq!(shown, "機能");
        let again = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(again, "昨日");
        // もう 1 回選ぶと、また替える。
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        let last = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(last, "機能");
    }

    /// 「きかん」の表記ごとの対数確率。直前の文で、合う表記が変わる。
    fn kikan(context: &str, _reading: &str, surface: &str) -> f64 {
        match (context, surface) {
            ("組織の", "機関") => -1.0,
            ("組織の", "器官") => -9.0,
            ("体の", "機関") => -9.0,
            ("体の", "器官") => -4.5,
            (_, "機関") => -1.8,
            (_, "器官") => -5.0,
            _ => 0.0,
        }
    }

    #[test]
    fn surface_changed_back_is_not_replaced_by_another_surface_chosen_before() {
        for erase in [false, true] {
            let mut learning = Learning::new();
            let mut model = scoring(kikan);
            let mut commit = |learning: &mut Learning, context: &str, confirmed: Option<&str>| {
                convert_and_commit(learning, &mut model, context, "きかん", "期間", confirmed)
            };
            commit(&mut learning, "組織の", Some("機関"));
            commit(&mut learning, "体の", Some("器官"));
            // 最後に選んだ「器官」に替わる。
            if erase {
                // そのまま確定して、確定の直後に消す。
                assert_eq!(commit(&mut learning, "", None), "器官");
                learning.erased();
                learning.erased();
                learning.settle();
            } else {
                assert_eq!(commit(&mut learning, "", Some("期間")), "器官");
            }
            // 同じ場面では、前に選んだ「機関」にも替えない。
            assert_eq!(commit(&mut learning, "", None), "期間", "{erase}");
            // 「機関」を選んだ場面では、「機関」に替える。
            assert_eq!(commit(&mut learning, "組織の", None), "機関", "{erase}");
            // もう 1 回選ぶと、また替える。
            commit(&mut learning, "", Some("機関"));
            assert_eq!(commit(&mut learning, "", None), "機関", "{erase}");
        }
    }

    #[test]
    fn surface_that_was_not_shown_is_kept_for_the_scene_where_it_was_chosen() {
        // 「器官」は、選んだ場面（差 3.0）より、戻した場面（差 2.5）のほうが、もっと合う。
        fn score(context: &str, _: &str, surface: &str) -> f64 {
            match (context, surface) {
                ("体の", "器官") => -3.0,
                ("体の", "機関") => -9.0,
                ("組織の", "機関") => -4.0,
                ("組織の", "器官") => -9.0,
                (_, "機関") => -4.0,
                (_, "器官") => -2.5,
                _ => 0.0,
            }
        }
        let mut learning = Learning::new();
        let mut model = scoring(score);
        let mut commit = |learning: &mut Learning, context: &str, confirmed: Option<&str>| {
            convert_and_commit(learning, &mut model, context, "きかん", "期間", confirmed)
        };
        commit(&mut learning, "体の", Some("器官"));
        commit(&mut learning, "組織の", Some("機関"));
        // 何回戻しても、選んだ場面の表記は残る。
        for _ in 0..6 {
            commit(&mut learning, "", Some("期間"));
            assert_eq!(commit(&mut learning, "", None), "期間");
            assert_eq!(commit(&mut learning, "体の", None), "器官");
        }
        // 戻した場面で「器官」を選ぶと、また出る。
        commit(&mut learning, "", Some("器官"));
        assert_eq!(commit(&mut learning, "", None), "器官");
    }

    #[test]
    fn surface_changed_back_again_is_not_replaced_when_the_old_events_are_dropped() {
        // 直前の文の長さで場面が決まる。文が長いほど、「機関」も「器官」も、確率が低い。
        fn score(context: &str, _: &str, surface: &str) -> f64 {
            let scene = context.chars().count() as f64;
            match surface {
                "機関" => -(scene * 1.2 + 0.3),
                "器官" => -(scene * 0.9 + 1.7),
                _ => 0.0,
            }
        }
        for erase in [false, true] {
            let dir = TempDir::new();
            let mut learning = Learning::open(&dir.0, NOW);
            let mut model = scoring(score);
            let mut commit = |learning: &mut Learning, scene: usize, confirmed: Option<&str>| {
                let context = "あ".repeat(scene);
                convert_and_commit(learning, &mut model, &context, "きかん", "期間", confirmed)
            };
            commit(&mut learning, 0, Some("機関"));
            commit(&mut learning, 1, Some("器官"));
            // 直前の文が無い場面で戻す。「機関」も、この場面では出さないと覚える。
            commit(&mut learning, 0, Some("期間"));
            assert_eq!(commit(&mut learning, 0, None), "期間");
            // ほかの場面で選び直して、覚えた出来事を、上限の数にする。
            commit(&mut learning, 5, Some("機関"));
            commit(&mut learning, 3, Some("器官"));
            commit(&mut learning, 3, Some("機関"));
            commit(&mut learning, 4, Some("器官"));
            assert_eq!(learning.readings["きかん"].len(), MAX_EVENTS);
            // もう 1 回戻すと、古い出来事が消えても、「機関」に替えない。
            if erase {
                assert_eq!(commit(&mut learning, 0, None), "器官");
                learning.erased();
                learning.erased();
                learning.settle();
            } else {
                assert_eq!(commit(&mut learning, 0, Some("期間")), "器官");
            }
            assert_eq!(commit(&mut learning, 0, None), "期間", "{erase}");
            let mut loaded = Learning::open(&dir.0, NOW);
            assert_eq!(commit(&mut loaded, 0, None), "期間", "{erase}");
        }
    }

    #[test]
    fn surface_shown_for_its_replaced_part_and_changed_back_is_not_shown_for_the_same_reading() {
        fn score(context: &str, _: &str, surface: &str) -> f64 {
            match (context, surface) {
                ("体の", "器官") => -3.0,
                ("組織の", "機関") => -1.0,
                ("", "器官") => -1.5,
                (_, "機関" | "器官") => -9.0,
                _ => 0.0,
            }
        }
        for erase in [false, true] {
            let mut learning = Learning::new();
            let mut model = scoring(score);
            let mut commit = |learning: &mut Learning, context: &str, confirmed: Option<&str>| {
                convert_and_commit(learning, &mut model, context, "きかん", "期間", confirmed)
            };
            commit(&mut learning, "体の", Some("器官"));
            commit(&mut learning, "組織の", Some("機関"));
            // 同じ読みの表記は、最後に選んだ「機関」だけを調べる。「器官」は、表記の中の違う部分として出る。
            if erase {
                assert_eq!(commit(&mut learning, "", None), "器官");
                learning.erased();
                learning.erased();
                learning.settle();
            } else {
                assert_eq!(commit(&mut learning, "", Some("期間")), "器官");
            }
            assert_eq!(commit(&mut learning, "", None), "期間", "{erase}");
            // 「機関」を戻すと、同じ読みの表記として「器官」を調べる。戻した場面では、替えない。
            assert_eq!(commit(&mut learning, "組織の", Some("期間")), "機関");
            assert_eq!(commit(&mut learning, "", None), "期間", "{erase}");
            assert_eq!(commit(&mut learning, "体の", None), "器官", "{erase}");
        }
    }

    #[test]
    fn accepting_the_remembered_surface_does_not_widen_where_it_is_shown() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        // 差が 4.0 の場面で、学習で替えた「機能」を、そのまま確定する。
        for _ in 0..5 {
            let shown =
                convert_and_commit(&mut learning, &mut model, "近い", "きのう", "昨日", None);
            assert_eq!(shown, "機能");
        }
        // 差が 4.0 の場面を覚えると、幅を足した 5.0 を超える 6.0 でも、いずれ替わってしまう。
        let far = convert_and_commit(&mut learning, &mut model, "遠い", "きのう", "昨日", None);
        assert_eq!(far, "昨日");
        assert_eq!(
            learning.readings["きのう"]
                .iter()
                .filter(|e| e.verdict == Verdict::Chosen)
                .count(),
            1
        );
    }

    #[test]
    fn changing_the_shown_surface_back_narrows_where_it_is_shown() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "遠い",
            "きのう",
            "昨日",
            Some("機能"),
        );
        // 差が 6.0 の場面で選んだので、差が 4.0 の場面でも替える。
        let near = convert_and_commit(
            &mut learning,
            &mut model,
            "近い",
            "きのう",
            "昨日",
            Some("昨日"),
        );
        assert_eq!(near, "機能");
        // 差が 4.0 の場面で戻したので、差が 4.0 以上の場面では替えない。
        let far = convert_and_commit(&mut learning, &mut model, "遠い", "きのう", "昨日", None);
        assert_eq!(far, "昨日");
        let plain = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(plain, "昨日");
    }

    #[test]
    fn surface_erased_right_after_the_commit_is_not_shown_again() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        // 学習で替えた「機能」を、そのまま確定して、2 文字とも消す。
        let shown = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(shown, "機能");
        learning.erased();
        learning.erased();
        learning.settle();
        let again = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(again, "昨日");
    }

    #[test]
    fn surface_erased_partly_or_after_another_key_is_still_shown() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        // 1 文字だけ消したときは、文節の全体を消していないので、覚えたままである。
        convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        learning.erased();
        learning.settle();
        let shown = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(shown, "機能");
        // 別の key の後に消したときも、覚えたままである。
        learning.settle();
        learning.erased();
        learning.erased();
        learning.settle();
        let again = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(again, "機能");
    }

    #[test]
    fn surface_chosen_and_erased_right_after_is_still_learned() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        learning.erased();
        learning.erased();
        learning.settle();
        let shown = convert_and_commit(&mut learning, &mut model, "", "きのう", "昨日", None);
        assert_eq!(shown, "機能");
    }

    #[test]
    fn keeping_the_model_surface_learns_nothing() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "遠い",
            "きのう",
            "昨日",
            Some("機能"),
        );
        let before = learning.readings.clone();
        // 差が 9.0 の場面では替えない。model が作った表記を、そのまま確定する。
        let shown = convert_and_commit(
            &mut learning,
            &mut model,
            "合わない",
            "きのう",
            "昨日",
            None,
        );
        assert_eq!(shown, "昨日");
        assert_eq!(learning.readings, before);
    }

    #[test]
    fn same_reading_is_replaced_when_the_part_that_differs_allows_it() {
        // 「いい」を「良い」に替えた場面の確率の差が小さいと、同じ読みの決まりだけでは、差が 1.6 の場面で替えない。
        // 表記の中の違う部分の決まりは、差が 2.0 までの場面で替える。
        fn score(context: &str, _: &str, surface: &str) -> f64 {
            match (surface.contains("良い"), context) {
                (false, _) => 0.0,
                (true, "") => -0.2,
                (true, "少し") => -1.6,
                (true, _) => -2.5,
            }
        }
        let mut learning = Learning::new();
        let mut model = scoring(score);
        convert_and_commit(&mut learning, &mut model, "", "いい", "いい", Some("良い"));
        let near = convert_and_commit(&mut learning, &mut model, "少し", "いい", "いい", None);
        assert_eq!(near, "良い");
        let far = convert_and_commit(&mut learning, &mut model, "かなり", "いい", "いい", None);
        assert_eq!(far, "いい");
        // 差が 1.6 の場面で戻すと、その場面では、どちらの決まりでも替えない。
        convert_and_commit(
            &mut learning,
            &mut model,
            "少し",
            "いい",
            "いい",
            Some("いい"),
        );
        convert_and_commit(&mut learning, &mut model, "", "いい", "いい", Some("良い"));
        let again = convert_and_commit(&mut learning, &mut model, "少し", "いい", "いい", None);
        assert_eq!(again, "いい");
    }

    #[test]
    fn english_spelling_chosen_and_erased_is_still_learned_but_the_shown_one_is_forgotten() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっと",
            "コミット",
            Some("commit"),
        );
        for _ in 0..6 {
            learning.erased();
        }
        learning.settle();
        // 学習で英語のつづりにした表記を、そのまま確定して消すと、カタカナに戻る。
        let shown = convert_and_commit(&mut learning, &mut model, "", "こみっと", "コミット", None);
        assert_eq!(shown, "commit");
        for _ in 0..6 {
            learning.erased();
        }
        learning.settle();
        let again = convert_and_commit(&mut learning, &mut model, "", "こみっと", "コミット", None);
        assert_eq!(again, "コミット");
    }

    #[test]
    fn new_english_spelling_is_learned_without_scoring() {
        // 英語のつづりは、確率で決めない。model に確率を計算させると、確定の時間が、変換 1 回に近い時間だけ延びる。
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっと",
            "コミット",
            Some("commit"),
        );
        assert!(model.score_calls.is_empty());
        let shown = convert_and_commit(&mut learning, &mut model, "", "こみっと", "コミット", None);
        assert_eq!(shown, "commit");
    }

    #[test]
    fn learned_content_over_the_limit_drops_the_oldest() {
        let dir = TempDir::new();
        let mut learning = Learning::open(&dir.0, NOW);
        for (index, from) in ["一", "二", "三", "四", "五"].into_iter().enumerate() {
            learning.set_now(NOW + index as u64);
            learning.remember(Event::Pair {
                from: from.to_owned(),
                to: "数".to_owned(),
                chosen: true,
            });
        }
        let kept = Learning::open_limited(&dir.0, NOW + 10, 3);
        let mut froms: Vec<&str> = kept.pairs.keys().map(String::as_str).collect();
        froms.sort_unstable();
        assert_eq!(froms, ["三", "五", "四"]);
        // file も、新しい 3 行だけになる。
        let text = std::fs::read_to_string(dir.0.join("learned.tsv")).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.starts_with(&format!("{}\tP\t三", NOW + 2)));
        // 上限までのときは、消さない。
        let same = Learning::open_limited(&dir.0, NOW + 10, 3);
        assert_eq!(same.pairs.len(), 3);
    }

    #[test]
    fn only_the_erased_segments_are_forgotten() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        let commit = |learning: &mut Learning, model: &mut dyn Model, first: &str, second: &str| {
            let segments = [segment("あ", "亜"), segment("い", "意")];
            let shown = learning.apply(model, "", "あい", &segments);
            let confirmed: Vec<Confirmed> = shown
                .iter()
                .zip(&segments)
                .zip([first, second])
                .map(|((one, segment), confirmed)| Confirmed {
                    reading: &segment.reading,
                    model: &segment.surface,
                    shown: &one.surface,
                    confirmed: if confirmed.is_empty() {
                        &one.surface
                    } else {
                        confirmed
                    },
                    considered: &one.considered,
                    learnable: true,
                })
                .collect();
            learning.commit(model, "", &confirmed);
            surfaces(&shown).join("|")
        };
        assert_eq!(commit(&mut learning, &mut model, "阿", "井戸"), "亜|意");
        assert_eq!(commit(&mut learning, &mut model, "", ""), "阿|井戸");
        // 末尾の文節の 2 文字だけを消す。
        learning.erased();
        learning.erased();
        learning.settle();
        assert_eq!(commit(&mut learning, &mut model, "", ""), "阿|意");
    }

    #[test]
    fn word_replaced_in_one_reading_is_replaced_in_other_readings_when_the_gap_is_small() {
        fn score(_: &str, reading: &str, surface: &str) -> f64 {
            match (reading, surface.contains("良い")) {
                (_, false) => 0.0,
                ("いいね", true) => -3.8,
                (_, true) => -1.6,
            }
        }
        let mut learning = Learning::new();
        let mut model = scoring(score);
        convert_and_commit(&mut learning, &mut model, "", "いい", "いい", Some("良い"));
        let convert = |learning: &Learning, model: &mut dyn Model, reading: &str, surface: &str| {
            learning.apply(model, "", reading, &[segment(reading, surface)])[0]
                .surface
                .clone()
        };
        assert_eq!(
            convert(&learning, &mut model, "いいかんじ", "いい感じ"),
            "良い感じ"
        );
        // 差が上限より大きい場面では、替えない。
        assert_eq!(convert(&learning, &mut model, "いいね", "いいね"), "いいね");
        // 替えた表記を、ユーザーが戻すと、ほかの読みでも替えなくなる。
        let shown = convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "いいかんじ",
            "いい感じ",
            Some("いい感じ"),
        );
        assert_eq!(shown, "良い感じ");
        assert_eq!(
            convert(&learning, &mut model, "それでいい", "それでいい"),
            "それでいい"
        );
    }

    #[test]
    fn surface_changed_back_is_not_shown_again_by_the_part_that_differs() {
        // 確率の差が小さい語は、同じ読みの文節の表記としても、表記の中の違う部分としても覚える。
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, surface| {
            if surface.contains("良い") {
                -1.6
            } else {
                0.0
            }
        });
        convert_and_commit(&mut learning, &mut model, "", "いい", "いい", Some("良い"));
        let shown = convert_and_commit(&mut learning, &mut model, "", "いい", "いい", Some("いい"));
        assert_eq!(shown, "良い");
        let again = convert_and_commit(&mut learning, &mut model, "", "いい", "いい", None);
        assert_eq!(again, "いい");
        let other = learning.apply(
            &mut model,
            "",
            "いいかんじ",
            &[segment("いいかんじ", "いい感じ")],
        );
        assert_eq!(surfaces(&other), ["いい感じ"]);
    }

    #[test]
    fn same_reading_is_checked_before_the_other_readings() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのうの",
            "昨日の",
            Some("機能の"),
        );
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("帰納"),
        );
        // 「きのうの」には、同じ読みで選んだ「機能の」と、違う部分の「帰納」の両方が当たる。
        let shown = learning.apply(&mut model, "", "きのうの", &[segment("きのうの", "昨日の")]);
        assert_eq!(surfaces(&shown), ["機能の"]);
        let listed: Vec<(&str, bool)> = shown[0]
            .considered
            .iter()
            .map(|c| (c.surface.as_str(), c.fired))
            .collect();
        assert_eq!(listed, [("機能の", true), ("帰納の", false)]);
    }

    #[test]
    fn remembered_surfaces_scored_in_one_conversion_are_limited() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        let readings = ["あ", "い", "う", "え", "お", "か"];
        for reading in readings {
            let chosen = format!("{reading}{reading}");
            convert_and_commit(
                &mut learning,
                &mut model,
                "",
                reading,
                reading,
                Some(&chosen),
            );
        }
        model.score_calls.clear();
        let segments: Vec<Segment> = readings.iter().map(|r| segment(r, r)).collect();
        learning.apply(&mut model, "", "あいうえおか", &segments);
        assert_eq!(model.score_calls.len(), 1);
        assert_eq!(model.score_calls[0].2.len(), MAX_SCORED + 1);
    }

    #[test]
    fn model_that_cannot_score_changes_nothing() {
        let mut learning = Learning::new();
        let mut model = scoring(kinou);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        let mut failing = scoring(kinou).failing_to_score();
        let shown = learning.apply(&mut failing, "", "きのう", &[segment("きのう", "昨日")]);
        assert_eq!(surfaces(&shown), ["昨日"]);
        assert!(shown[0].considered.is_empty());
        // 確率を計算できないときは、新しく選んだ表記を、同じ読みの文節の表記として覚えない。
        let mut fresh = Learning::new();
        convert_and_commit(&mut fresh, &mut failing, "", "きかん", "期間", Some("機関"));
        assert!(fresh.readings.is_empty());
        assert_eq!(fresh.pairs.len(), 1);
    }

    #[test]
    fn english_spelling_chosen_once_is_shown_for_the_katakana_word() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, surface| {
            if surface.contains("commit") {
                -12.5
            } else {
                0.0
            }
        });
        let first = convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっと",
            "コミット",
            Some("commit"),
        );
        assert_eq!(first, "コミット");
        model.score_calls.clear();
        let shown = learning.apply(
            &mut model,
            "",
            "こみっと",
            &[segment("こみっと", "コミット")],
        );
        assert_eq!(surfaces(&shown), ["commit"]);
        // 英語のつづりは、確率を計算しない。
        assert!(model.score_calls.is_empty());
        // 隣のかなと漢字の間に、空白を入れる。
        let segments = [
            segment("あたらしい", "新しい"),
            segment("こみっとを", "コミットを"),
        ];
        let shown = learning.apply(&mut model, "", "あたらしいこみっとを", &segments);
        assert_eq!(surfaces(&shown), ["新しい", " commit を"]);
        // カタカナに戻して確定すると、カタカナで表示する。
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっと",
            "コミット",
            Some("コミット"),
        );
        let shown = learning.apply(
            &mut model,
            "",
            "こみっと",
            &[segment("こみっと", "コミット")],
        );
        assert_eq!(surfaces(&shown), ["コミット"]);
        assert!(learning.readings.is_empty() && learning.pairs.is_empty());
    }

    #[test]
    fn english_spelling_without_spaces_is_remembered_without_spaces() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっとを",
            "コミットを",
            Some("commitを"),
        );
        let shown = learning.apply(
            &mut model,
            "",
            "こみっとを",
            &[segment("こみっとを", "コミットを")],
        );
        assert_eq!(surfaces(&shown), ["commitを"]);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "こみっとを",
            "コミットを",
            Some("Commit を"),
        );
        let shown = learning.apply(
            &mut model,
            "",
            "こみっとが",
            &[segment("こみっとが", "コミットが")],
        );
        assert_eq!(surfaces(&shown), ["Commit が"]);
    }

    #[test]
    fn candidates_that_are_not_learnable_are_not_learned() {
        let mut learning = Learning::new();
        let mut model = scoring(|_, _, _| 0.0);
        learning.commit(
            &mut model,
            "",
            &[Confirmed {
                reading: "きのう",
                model: "昨日",
                shown: "昨日",
                confirmed: "2026/12/29",
                considered: &[],
                learnable: false,
            }],
        );
        assert!(learning.readings.is_empty() && learning.pairs.is_empty());
        let shown = learning.apply(&mut model, "", "きのう", &[segment("きのう", "昨日")]);
        assert_eq!(surfaces(&shown), ["昨日"]);
    }

    /// 学習の無い、1 つの文節。
    fn confirmed<'a>(reading: &'a str, surface: &'a str) -> Confirmed<'a> {
        Confirmed {
            reading,
            model: surface,
            shown: surface,
            confirmed: surface,
            considered: &[],
            learnable: true,
        }
    }

    /// 予測の候補の表記。
    fn predicted(learning: &Learning, head: &str, letters: &str) -> Vec<String> {
        learning
            .predict(head, letters)
            .into_iter()
            .map(|prediction| prediction.surface)
            .collect()
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn confirmed_segments_and_the_whole_are_predicted_after_the_next_key() {
        let mut learning = Learning::new();
        learning.commit(
            &mut NoModel,
            "",
            &[
                confirmed("あたらしい", "新しい"),
                confirmed("きかく", "企画"),
            ],
        );
        // 確定の直後は、ユーザーが消すかもしれないので、まだ覚えない。
        assert_eq!(predicted(&learning, "あた", ""), NONE);
        learning.settle();
        assert_eq!(predicted(&learning, "あた", ""), ["新しい", "新しい企画"]);
        assert_eq!(predicted(&learning, "き", "k"), ["企画"]);
        // 後から確定した組が、先に並ぶ。残りが 1 文字の組は、候補にしない。
        learning.set_now(NOW + 1);
        learning.commit(&mut NoModel, "", &[confirmed("きのう", "機能")]);
        learning.settle();
        assert_eq!(predicted(&learning, "き", ""), ["機能", "企画"]);
        assert_eq!(predicted(&learning, "きの", ""), NONE);
    }

    #[test]
    fn next_commit_also_settles_the_commit_before_it() {
        let mut learning = Learning::new();
        learning.commit(&mut NoModel, "", &[confirmed("あたらしい", "新しい")]);
        learning.commit_plain("新しい", "きかくです", "きかくです");
        assert_eq!(predicted(&learning, "あ", ""), ["新しい"]);
        assert_eq!(predicted(&learning, "き", ""), NONE);
    }

    #[test]
    fn segments_with_erased_characters_and_the_whole_are_not_predicted() {
        let commit = |deleted: usize| {
            let mut learning = Learning::new();
            learning.commit(
                &mut NoModel,
                "",
                &[
                    confirmed("あたらしい", "新しい"),
                    confirmed("きかく", "企画"),
                ],
            );
            for _ in 0..deleted {
                learning.erased();
            }
            learning.settle();
            learning
        };
        // 1 文字でも消すと、消した文字を含む文節と、全体を覚えない。
        for deleted in [1, 2] {
            let learning = commit(deleted);
            assert_eq!(predicted(&learning, "あ", ""), ["新しい"], "{deleted}");
            assert_eq!(predicted(&learning, "き", ""), NONE, "{deleted}");
        }
        for deleted in [3, 5, 9] {
            let learning = commit(deleted);
            assert_eq!(predicted(&learning, "あ", ""), NONE, "{deleted}");
            assert_eq!(predicted(&learning, "き", ""), NONE, "{deleted}");
        }
    }

    #[test]
    fn candidates_that_are_not_learnable_and_the_whole_with_them_are_not_predicted() {
        let mut learning = Learning::new();
        learning.commit(
            &mut NoModel,
            "",
            &[
                Confirmed {
                    confirmed: "2026/12/29",
                    learnable: false,
                    ..confirmed("きのう", "昨日")
                },
                confirmed("かくにんした", "確認した"),
            ],
        );
        learning.settle();
        assert_eq!(predicted(&learning, "き", ""), NONE);
        assert_eq!(predicted(&learning, "か", ""), ["確認した"]);
    }

    #[test]
    fn commits_without_conversion_are_predicted_unless_erased() {
        let mut learning = Learning::new();
        learning.commit_plain("", "ありがとう", "ありがとう");
        learning.settle();
        assert_eq!(predicted(&learning, "あり", ""), ["ありがとう"]);
        learning.commit_plain("", "よろしく", "よろしく");
        learning.erased();
        learning.settle();
        assert_eq!(predicted(&learning, "よ", ""), NONE);
        // かなが無い読みは、覚えない。
        learning.commit_plain("", "password1", "password1");
        learning.commit(&mut NoModel, "", &[confirmed("2026", "2026")]);
        learning.settle();
        assert_eq!(learning.predict("pass", ""), []);
        assert_eq!(learning.predict("20", ""), []);
    }

    #[test]
    fn chosen_predictions_are_counted_recorded_and_loaded_again() {
        let dir = TempDir::new();
        {
            let mut learning = Learning::open(&dir.0, NOW);
            learning.commit(
                &mut NoModel,
                "",
                &[
                    confirmed("あたらしい", "新しい"),
                    confirmed("きかく", "企画"),
                ],
            );
            learning.set_now(NOW + 1);
            learning.commit(
                &mut NoModel,
                "新しい企画",
                &[confirmed("あたらしいきのう", "新しい機能")],
            );
            learning.settle();
            // 最後に確定した「新しい機能」が先に並ぶ。
            let shown = learning.predict("あた", "");
            assert_eq!(
                shown
                    .iter()
                    .map(|one| one.surface.as_str())
                    .collect::<Vec<_>>(),
                ["新しい機能", "新しい", "新しい企画"]
            );
            learning.set_now(NOW + 60);
            learning.commit_prediction("新しい企画新しい機能", "あた", &shown[2]);
            learning.settle();
            // 選んだ候補は、回数が増えて、先に並ぶ。
            assert_eq!(
                predicted(&learning, "あた", ""),
                ["新しい企画", "新しい機能", "新しい"]
            );
            // 選んで確定して、すぐに消した候補は、数えない。
            learning.set_now(NOW + 90);
            learning.commit_prediction("", "あた", &shown[1]);
            learning.erased();
            learning.settle();
            assert_eq!(
                predicted(&learning, "あた", ""),
                ["新しい企画", "新しい機能", "新しい"]
            );
        }
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert!(
            record.contains(&format!(
                "P\t{}\t新しい企画新しい機能\tあた\tあたらしいきかく\t新しい企画\n",
                NOW + 60
            )),
            "{record}"
        );
        // 別の process が、同じ dir から読む。
        let learning = Learning::open(&dir.0, NOW + 120);
        assert_eq!(
            predicted(&learning, "あた", ""),
            ["新しい企画", "新しい機能", "新しい"]
        );
    }

    #[test]
    fn commits_are_recorded_and_the_learned_content_is_loaded_again() {
        let dir = TempDir::new();
        let mut model = scoring(kinou);
        {
            let mut learning = Learning::open(&dir.0, NOW);
            convert_and_commit(
                &mut learning,
                &mut model,
                "追加する",
                "きのう",
                "昨日",
                Some("機能"),
            );
            learning.set_now(NOW + 60);
            learning.commit_plain("追加する機能", "です", "です");
        }
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            format!(
                "C\t{NOW}\t\tきのう\t昨日\t昨日\t機能\nC\t{}\t機能\tです\t\t\tです\n",
                NOW + 60
            )
        );
        // 別の process が、同じ dir から読む。
        let learning = Learning::open(&dir.0, NOW + 120);
        let shown = learning.apply(
            &mut model,
            "追加する",
            "きのう",
            &[segment("きのう", "昨日")],
        );
        assert_eq!(surfaces(&shown), ["機能"]);
    }

    #[test]
    fn text_of_a_commit_without_kana_is_not_recorded_as_the_context() {
        // 直前の文のうち、保存しなかった確定より前の文字と、その確定の文字は、記録に書かない。
        let dir = TempDir::new();
        let mut learning = Learning::open(&dir.0, NOW);
        learning.commit_plain("", "09012345678", "09012345678");
        learning.commit_plain("09012345678", "です", "です");
        learning.commit_plain("09012345678です", "よろしく", "よろしく");
        learning.erased();
        learning.commit_plain("09012345678ですよろし", "ね", "ね");
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            format!(
                "C\t{NOW}\t\tです\t\t\tです\nC\t{NOW}\tです\tよろしく\t\t\tよろしく\nX\t{NOW}\t1\nC\t{NOW}\tですよろし\tね\t\t\tね\n"
            )
        );
        assert!(!record.contains("090"));
    }

    #[test]
    fn text_read_from_the_app_is_not_recorded() {
        // model に渡した直前の文が、入力先の app から読んだ文字のときは、確定した表記をつないだ文字だけを記録に書く。
        // 入力先の文字には、yoshina で打っていない文字が入る。
        let dir = TempDir::new();
        let mut learning = Learning::open(&dir.0, NOW);
        learning.commit_plain("", "です", "です");
        let read = |model: &'static str, committed: &'static str| Preceding { model, committed };
        learning.commit_plain(read("貼り付けた文です", "です"), "よろしく", "よろしく");
        learning.commit(
            &mut NoModel,
            read("ほかの人が書いた文", "ですよろしく"),
            &[Confirmed {
                reading: "きのう",
                model: "昨日",
                shown: "昨日",
                confirmed: "昨日",
                considered: &[],
                learnable: true,
            }],
        );
        let prediction = Prediction {
            reading: "よろしく".to_owned(),
            surface: "よろしく".to_owned(),
        };
        learning.commit_prediction(read("0312345678", "ですよろしく昨日"), "よろ", &prediction);
        // 2 つの文字が同じときは、印の行を足さない。
        learning.commit_plain(read("よろしく", "よろしく"), "です", "です");
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            format!(
                "C\t{NOW}\t\tです\t\t\tです\n\
                 L\t{NOW}\t8\nC\t{NOW}\tです\tよろしく\t\t\tよろしく\n\
                 L\t{NOW}\t9\nC\t{NOW}\tですよろしく\tきのう\t昨日\t昨日\t昨日\n\
                 L\t{NOW}\t10\nP\t{NOW}\tですよろしく昨日\tよろ\tよろしく\tよろしく\n\
                 C\t{NOW}\tよろしく\tです\t\t\tです\n"
            )
        );
        for unsaved in ["貼り付けた", "ほかの人", "0312345678"] {
            assert!(!record.contains(unsaved), "{unsaved}");
        }
    }

    #[test]
    fn learned_content_older_than_a_year_is_forgotten() {
        let dir = TempDir::new();
        let mut model = scoring(kinou);
        let mut learning = Learning::open(&dir.0, NOW);
        convert_and_commit(
            &mut learning,
            &mut model,
            "",
            "きのう",
            "昨日",
            Some("機能"),
        );
        let later = Learning::open(&dir.0, NOW + KEEP_SECONDS);
        assert_eq!(later.readings.len(), 1);
        let expired = Learning::open(&dir.0, NOW + KEEP_SECONDS + 1);
        assert!(expired.readings.is_empty() && expired.pairs.is_empty());
        // 確定の記録は、1 日ごとの file なので、次の日に消える。
        assert!(dir.0.join("2027-01-15.tsv").exists());
        Learning::open(&dir.0, NOW + KEEP_SECONDS + 24 * 60 * 60);
        assert!(!dir.0.join("2027-01-15.tsv").exists());
    }

    #[test]
    fn learned_file_with_many_stale_lines_is_rewritten() {
        let dir = TempDir::new();
        let mut learning = Learning::open(&dir.0, NOW);
        // 同じ組を何回も替えると、行は増えるが、覚えている出来事は 1 つである。
        for round in 0..REWRITE_SLACK + 10 {
            learning.remember(Event::Pair {
                from: "いい".to_owned(),
                to: "良い".to_owned(),
                chosen: round % 2 == 0,
            });
        }
        let lines = |dir: &TempDir| {
            std::fs::read_to_string(dir.0.join("learned.tsv"))
                .unwrap()
                .lines()
                .count()
        };
        assert_eq!(lines(&dir), REWRITE_SLACK + 10);
        let reopened = Learning::open(&dir.0, NOW);
        assert_eq!(lines(&dir), 1);
        assert_eq!(
            reopened.pairs["いい"],
            [PairChoice {
                to: "良い".to_owned(),
                chosen: false,
                time: NOW
            }]
        );
    }

    #[test]
    fn reading_without_kana_is_not_recorded_or_learned() {
        let dir = TempDir::new();
        let mut learning = Learning::open(&dir.0, NOW);
        let mut model = scoring(|_, _, _| 0.0);
        convert_and_commit(&mut learning, &mut model, "", "100", "100", Some("１００"));
        learning.commit_plain("", "Slack", "Slack");
        assert!(learning.readings.is_empty() && learning.pairs.is_empty());
        assert!(!dir.0.join("2027-01-15.tsv").exists());
        assert!(!dir.0.join("learned.tsv").exists());
    }

    fn any_surface() -> impl Strategy<Value = String> {
        "[ぁ-ゖァ-ヺ一-龥a-z]{0,6}"
    }

    proptest! {
        #[test]
        fn unit_parts_rebuild_both_surfaces(model in any_surface(), confirmed in any_surface()) {
            if let Some((from, to)) = unit(&model, &confirmed) {
                prop_assert!(!to.is_empty() && from != to);
                prop_assert!(from.chars().count() <= MAX_PAIR_CHARS);
                // 違う部分の左と右は、2 つの表記で同じである。
                let at = model.find(&from).unwrap();
                let sides: Vec<(usize, &str)> = model.match_indices(&from).collect();
                prop_assert!(sides.iter().any(|&(start, _)| {
                    let rebuilt = format!("{}{to}{}", &model[..start], &model[start + from.len()..]);
                    rebuilt == confirmed
                }), "{} {}", at, from);
                let weak = from.chars().count() < 2 && from.chars().all(is_hiragana);
                prop_assert!(!weak);
            }
        }

        #[test]
        fn interval_never_allows_a_gap_at_or_above_the_latest_refusal(
            gaps in proptest::collection::vec((0.0f64..10.0, any::<bool>()), 1..12),
        ) {
            let events: Vec<ReadingEvent> = gaps
                .iter()
                .map(|&(gap, chosen)| {
                    let verdict = if chosen { Verdict::Chosen } else { Verdict::Refused };
                    ReadingEvent { time: 0, surface: String::new(), gap, verdict }
                })
                .collect();
            let (low, high) = interval(events.iter().rev());
            prop_assert!(low < high);
            let (gap, chosen) = *gaps.last().unwrap();
            if chosen {
                // 最後に選んだ場面では、替える。
                prop_assert!(gap <= low && gap < high);
            } else {
                // 最後に選ばなかった場面と、差がもっと大きい場面では、替えない。
                prop_assert!(high <= gap);
            }
        }

        #[test]
        fn last_confirmed_surface_is_shown_next_and_the_same_after_loading(
            // 場面と、確定する表記の番号。`None` は、表示した表記をそのまま確定して、確定の直後に消す。
            steps in proptest::collection::vec(
                (0usize..8, proptest::option::weighted(0.8, 0usize..5)), 1..32,
            ),
        ) {
            // 場面（直前の文の長さ）と表記で、確率の差が決まる。差は、小数が続く値にする。
            fn score(context: &str, _: &str, surface: &str) -> f64 {
                let scene = context.chars().count() as f64;
                match surface {
                    "機能" => -(scene * 1.234_567 + 0.300_6),
                    "帰納" => -(scene * 0.876_543 + 1.700_4),
                    "木の" => -(scene * 0.456_789 + 0.900_7),
                    "黄の" => -((7.0 - scene) * 0.654_321 + 0.500_2),
                    _ => 0.0,
                }
            }
            let dir = TempDir::new();
            let mut learning = Learning::open(&dir.0, NOW);
            let mut model = scoring(score);
            let scenes: Vec<String> = (0..8).map(|count| "あ".repeat(count)).collect();
            for (at, (scene, choice)) in steps.into_iter().enumerate() {
                learning.set_now(NOW + at as u64);
                let chosen = choice.map(|choice| ["昨日", "機能", "帰納", "木の", "黄の"][choice]);
                convert_and_commit(
                    &mut learning, &mut model, &scenes[scene], "きのう", "昨日", chosen,
                );
                if chosen.is_none() {
                    learning.erased();
                    learning.erased();
                    learning.settle();
                }
                // 同じ場面の次の変換では、最後に確定した表記が出る。消したときは、model が作った表記が出る。
                let confirmed = chosen.unwrap_or("昨日");
                let segments = [segment("きのう", "昨日")];
                let next = learning.apply(&mut model, &scenes[scene], "きのう", &segments);
                prop_assert_eq!(&next[0].surface, confirmed, "{}", scene);
            }
            let reopened = Learning::open(&dir.0, NOW + 100);
            for scene in &scenes {
                let segments = [segment("きのう", "昨日")];
                let live = learning.apply(&mut model, scene, "きのう", &segments);
                let loaded = reopened.apply(&mut model, scene, "きのう", &segments);
                prop_assert_eq!(live, loaded, "{}", scene.chars().count());
            }
        }

        #[test]
        fn apply_and_commit_never_panic_and_keep_the_segments(
            steps in proptest::collection::vec(
                (0usize..3, any_surface(), proptest::option::of(any_surface()), 0usize..4, any::<bool>()),
                1..20,
            ),
        ) {
            let readings = ["きのう", "いい", "こみっと"];
            let mut learning = Learning::new();
            let mut model = scoring(|_, _, surface| -(surface.chars().count() as f64));
            for (which, surface, confirmed, erased, learnable) in steps {
                let reading = readings[which];
                let segments = [segment(reading, &surface)];
                let shown = learning.apply(&mut model, "", reading, &segments);
                prop_assert_eq!(shown.len(), 1);
                let fired = shown[0].considered.iter().filter(|c| c.fired).count();
                prop_assert!(fired <= 1);
                if fired == 0 {
                    prop_assert_eq!(&shown[0].surface, &surface);
                }
                learning.commit(
                    &mut model,
                    "",
                    &[Confirmed {
                        reading,
                        model: &surface,
                        shown: &shown[0].surface,
                        confirmed: confirmed.as_deref().unwrap_or(&shown[0].surface),
                        considered: &shown[0].considered,
                        learnable,
                    }],
                );
                for _ in 0..erased {
                    learning.erased();
                }
                prop_assert!(learning.readings.values().all(|list| list.len() <= MAX_EVENTS));
            }
        }
    }
}
