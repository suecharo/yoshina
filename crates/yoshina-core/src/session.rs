//! 入力先 1 つぶんの入力の状態と、key の動き。

use std::collections::HashMap;
use std::ops::Range;

use crate::candidate::{Candidate, Target, shown_candidates};
use crate::composition::Composition;
use crate::convert::{CANDIDATE_COUNT, convert};
use crate::date::Date;
use crate::key::{Key, KeyEvent};
use crate::learning::{Confirmed, Considered, Learning, Preceding, Shown};
use crate::model::{Model, context_tail};
use crate::prediction::Prediction;
use crate::segment::{Segment, segments};
use crate::typo::corrections;

/// key を 1 つ処理した結果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    /// yoshina が key を処理したか。処理しなかった key は、入力先の app に渡す。
    pub handled: bool,
    /// 確定する文字。確定しないときは空である。
    pub commit: String,
    /// 下線付きで表示する文字。入力中は読みで、変換中は表記で、予測の候補を選んでいる間は、選ばれている候補の表記である。
    pub preedit: String,
    /// `preedit` の中の cursor の位置。先頭から数えた文字の数である。変換中は、選ばれている文節の右端である。
    pub cursor: usize,
    /// `preedit` の中の、選ばれている文節の範囲。先頭から数えた文字の数である。入力中は `None` である。
    /// 予測の候補を選んでいる間は、`preedit` の全体である。
    pub selected: Option<Range<usize>>,
    /// 候補の一覧。変換中の文節の候補か、入力中の予測の候補である。一覧を表示しないときは空である。
    pub candidates: Vec<Candidate>,
    /// `candidates` の中の、選ばれている候補の位置。入力中の予測の候補は、どれも選ばれていないので、`None` である。
    pub candidate: Option<usize>,
}

/// 変換中の文節。
#[derive(Debug, Clone)]
struct ConvertedSegment {
    /// 文節の読み。
    reading: String,
    /// model が作った表記。
    model: String,
    /// 変換のときに調べた、学習で覚えた表記。
    considered: Vec<Considered>,
    /// 候補。先頭は、変換で最初に表示した表記である。候補の一覧を作る前は、先頭の 1 つだけを持つ。
    candidates: Vec<Candidate>,
    /// 選ばれている候補の位置。
    selected: usize,
    /// 候補の一覧を作ったか。
    listed: bool,
}

impl ConvertedSegment {
    fn new(reading: String, surface: String) -> Self {
        ConvertedSegment {
            reading,
            model: surface.clone(),
            considered: Vec::new(),
            candidates: vec![Candidate::new(surface)],
            selected: 0,
            listed: false,
        }
    }

    /// 変換で最初に表示する表記を、学習が決めた表記にする。
    fn show(&mut self, shown: Shown) {
        self.candidates = vec![Candidate::new(shown.surface)];
        self.considered = shown.considered;
    }

    /// 変換で最初に表示した表記。
    fn shown(&self) -> &str {
        &self.candidates[0].surface
    }

    fn surface(&self) -> &str {
        &self.candidates[self.selected].surface
    }
}

/// 変換中の文節と、選ばれている文節。
#[derive(Debug, Clone)]
struct Conversion {
    /// 文節。1 つ以上ある。
    segments: Vec<ConvertedSegment>,
    /// 選ばれている文節の位置。
    focus: usize,
    /// 候補の一覧を表示しているか。
    listing: bool,
    /// 変換に使った直前の文。
    ///
    /// 変換中に、cmd を使う key を入力先の app に渡すと、`Context` の文字は空になる。
    /// 候補と、学習が比べる確率は、変換したときと同じ文で作る。
    context: String,
    /// 変換に使った読みの 1 文字ごとの、打ったままの読みの部分。
    typed: Vec<String>,
}

impl Conversion {
    /// 読みと表記を文節に分けて、先頭の文節を選ぶ。
    ///
    /// `context` は、変換に使った直前の文である。
    /// `typed` は、`reading` の 1 文字ごとの、打ったままの読みの部分である。
    fn new(context: &str, reading: &str, surface: &str, typed: Vec<String>) -> Self {
        Conversion {
            context: context.to_owned(),
            segments: converted_segments(reading, surface),
            focus: 0,
            listing: false,
            typed,
        }
    }

    /// `from` の位置から右の文節に、学習で覚えた表記があると、変換で表示する表記を替える。
    ///
    /// `context` は、直前の文に、`from` より左にある表記を足した文字である。
    fn learn(&mut self, from: usize, learning: &Learning, model: &mut dyn Model, context: &str) {
        let segments: Vec<Segment> = self.segments[from..]
            .iter()
            .map(|segment| Segment {
                reading: segment.reading.clone(),
                surface: segment.model.clone(),
            })
            .collect();
        let reading: String = segments.iter().map(|one| one.reading.as_str()).collect();
        let shown = learning.apply(model, context, &reading, &segments);
        for (segment, one) in self.segments[from..].iter_mut().zip(shown) {
            segment.show(one);
        }
    }

    /// 確定する文節を、学習に渡す形にする。
    ///
    /// 1 回の入力のために選ぶ候補（`Candidate::is_for_one_input`）と、打ったままの読みは、覚えない。
    fn confirmed(&self) -> Vec<Confirmed<'_>> {
        self.segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                let candidate = &segment.candidates[segment.selected];
                let for_one_input = candidate.is_for_one_input()
                    || (candidate.surface != segment.reading
                        && candidate.surface == self.typed_reading(index));
                Confirmed {
                    reading: &segment.reading,
                    model: &segment.model,
                    shown: segment.shown(),
                    confirmed: &candidate.surface,
                    considered: &segment.considered,
                    learnable: !for_one_input,
                }
            })
            .collect()
    }

    /// `index` の文節の読みになった、打ったままの読み。
    ///
    /// 文節の読みをつなぐと、変換に使った読みになるので、文節の位置は、左にある文節の読みの文字の数で決まる。
    fn typed_reading(&self, index: usize) -> String {
        let count = |segment: &ConvertedSegment| segment.reading.chars().count();
        let start: usize = self.segments[..index].iter().map(count).sum();
        let end = start + count(&self.segments[index]);
        match self.typed.get(start..end) {
            Some(parts) => parts.concat(),
            None => self.segments[index].reading.clone(),
        }
    }

    /// 表示する表記。文節の表記をつないだものである。
    fn surface(&self) -> String {
        self.surface_before(self.segments.len())
    }

    /// `index` の文節より左にある表記。
    fn surface_before(&self, index: usize) -> String {
        self.segments[..index]
            .iter()
            .map(ConvertedSegment::surface)
            .collect()
    }

    /// 隣の文節を選ぶ。末尾の文節の右は、先頭の文節である。先頭の文節の左は、末尾の文節である。
    fn move_focus(&mut self, right: bool) {
        let count = self.segments.len();
        let step = if right { 1 } else { count - 1 };
        self.focus = (self.focus + step) % count;
        self.listing = false;
    }
}

/// 読みと表記を、変換中の文節に分ける。
fn converted_segments(reading: &str, surface: &str) -> Vec<ConvertedSegment> {
    segments(reading, surface)
        .into_iter()
        .map(|segment| ConvertedSegment::new(segment.reading, segment.surface))
        .collect()
}

/// 修飾 key と合わせて読んだ key。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Char(char),
    Space,
    ShiftSpace,
    Tab,
    ShiftTab,
    Enter,
    Escape,
    Backspace,
    Left,
    Right,
    ShiftLeft,
    ShiftRight,
    Up,
    Down,
    /// key の表に無い key。
    Other,
}

impl Input {
    /// 文字を入れる key、shift+space、shift+tab、shift+左右の矢印のほかは、修飾 key を押すと、表に無い key になる。
    fn read(event: KeyEvent) -> Self {
        let modifiers = event.modifiers;
        let control_or_option = modifiers.control || modifiers.option;
        match event.key {
            Key::Char(c) if c.is_ascii_graphic() && !control_or_option => Input::Char(c),
            Key::Space if modifiers.shift && !control_or_option => Input::ShiftSpace,
            Key::Tab if modifiers.shift && !control_or_option => Input::ShiftTab,
            Key::Left if modifiers.shift && !control_or_option => Input::ShiftLeft,
            Key::Right if modifiers.shift && !control_or_option => Input::ShiftRight,
            _ if modifiers.shift || control_or_option => Input::Other,
            Key::Char(_) | Key::Other => Input::Other,
            Key::Space => Input::Space,
            Key::Tab => Input::Tab,
            Key::Enter => Input::Enter,
            Key::Escape => Input::Escape,
            Key::Backspace => Input::Backspace,
            Key::Left => Input::Left,
            Key::Right => Input::Right,
            Key::Up => Input::Up,
            Key::Down => Input::Down,
        }
    }
}

/// `event` が、入力先の cursor の左の 1 文字を消す key か。shift を押していても、1 文字を消す。
fn erases_one_character(event: KeyEvent) -> bool {
    let modifiers = event.modifiers;
    event.key == Key::Backspace && !(modifiers.control || modifiers.option || modifiers.command)
}

/// 入力先の app が、yoshina が確定した表記を返したかを確かめるときに比べる、表記の末尾の文字の数の上限。
const CHECKED_CHARS: usize = 20;
/// 入力先の app が返したかを確かめる表記の、文字の数の下限。1 文字は、別の位置の文字と偶然に一致する。
const CHECKED_CHARS_MIN: usize = 2;

/// 行を分ける文字か。
fn is_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// 空白か。
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{a0}' | '\u{3000}')
}

/// `text` から、改行と、改行の隣の空白を消す。
///
/// model の語彙に改行が無いので、改行を残すと、直前の文の効きが悪くなる。
/// 消してつなぐと、確定した表記をつないだ文字と同じ形になる。
fn joined(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    let mut after_break = false;
    for c in text.chars() {
        if is_break(c) {
            joined.truncate(joined.trim_end_matches(is_blank).len());
            after_break = true;
        } else if !(after_break && is_blank(c)) {
            after_break = false;
            joined.push(c);
        }
    }
    joined
}

/// 末尾の `count` 文字。
fn last_chars(text: &str, count: usize) -> &str {
    match text.char_indices().rev().nth(count.saturating_sub(1)) {
        Some((at, _)) if count > 0 => &text[at..],
        _ => text,
    }
}

/// 入力先の app ごとに覚えること。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct App {
    /// この app で、yoshina が最後に確定した表記の、末尾の部分。
    last: String,
    /// yoshina が確定した表記を、cursor の左の文字として返したことがあるか。
    reliable: bool,
}

/// 直前の文。入力先の cursor の左にある文字で、変換のときに model に渡す。
///
/// yoshina が確定した表記を、確定した順につないだ文字と、入力先の app から読んだ文字の、2 つを持つ。
/// 入力先の app から読んだ文字があるときは、読んだ文字を model に渡す。
///
/// 入力の状態（`Session`）の外に持ち、key と一緒に渡す。
/// 呼ぶ側が入力の状態を作り直しても、直前の文が残るようにするためである。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    /// yoshina が確定した表記を、確定した順につないだ文字の、末尾の部分。
    committed: String,
    /// 入力先の app から読んだ、cursor の左の文字。改行は消してある。使わないときは `None` である。
    left: Option<String>,
    /// 最後に cursor の左の文字を聞いた、入力先の app。
    app: String,
    apps: HashMap<String, App>,
}

impl Context {
    pub fn new() -> Self {
        Self::default()
    }

    /// model に渡す文字。
    ///
    /// 入力先の app から読んだ文字は、末尾の空白を除く。model の語彙に半角の空白が無いので、
    /// 末尾に空白があると、直前の文の効きが悪くなる。
    pub fn as_str(&self) -> &str {
        match &self.left {
            Some(left) => left.trim_end_matches(is_blank),
            None => &self.committed,
        }
    }

    /// 確定のときに学習に渡す、model に渡した文字と、確定した表記をつないだ文字。
    fn preceding(&self) -> Preceding<'_> {
        Preceding {
            model: self.as_str(),
            committed: &self.committed,
        }
    }

    /// 確定した表記をつないだ文字を空にする。前面の app が変わったときに呼ぶ。
    ///
    /// 別の app で作業した後に打つ文は、前に打った文の続きとは限らないためである。
    pub fn clear(&mut self) {
        self.committed.clear();
        self.left = None;
        self.app.clear();
    }

    /// 入力先の app `app` から読んだ、cursor の左の文字を受け取る。入力を始める key を処理する前に呼ぶ。
    ///
    /// `left` は、入力先の app が返した文字である。返さなかったときは `None` である。
    /// 受け取った文字を直前の文に使うかを返す。使わないときは、確定した表記をつないだ文字が直前の文になる。
    ///
    /// 使うのは、入力先の app が、yoshina が最後に確定した表記を、cursor の左の文字として返したことがあるときである。
    /// cursor の位置を誤って返す app の文字を、直前の文にしないためである。
    pub fn read(&mut self, app: &str, left: Option<&str>) -> bool {
        self.app = app.to_owned();
        self.left = None;
        let Some(text) = left.map(joined) else {
            return false;
        };
        let shown = text.trim_end_matches(is_blank);
        if shown.is_empty() || app.is_empty() {
            return false;
        }
        let entry = self.apps.entry(app.to_owned()).or_default();
        let last = entry.last.trim_end_matches(is_blank);
        if last.chars().count() >= CHECKED_CHARS_MIN && shown.ends_with(last) {
            entry.reliable = true;
        }
        if entry.reliable {
            // 末尾の空白は、続けて確定した表記を足すときのために残す。
            let blanks = &text[shown.len()..];
            self.left = Some(format!("{}{blanks}", context_tail(shown)));
        }
        entry.reliable
    }

    /// 確定した文字を、後ろに足す。
    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.committed.push_str(text);
        self.committed = context_tail(&self.committed).to_owned();
        // 続けて次の読みを打ち始めるときは、入力先に聞かないので、読んだ文字の後ろにも足す。
        if let Some(left) = &mut self.left {
            left.push_str(text);
            *left = context_tail(left).to_owned();
        }
        if !self.app.is_empty() {
            let entry = self.apps.entry(self.app.clone()).or_default();
            entry.last = last_chars(text, CHECKED_CHARS).to_owned();
        }
    }

    /// 入力先の app に渡す key に合わせて、確定した表記をつないだ文字を変える。
    ///
    /// 入力先の cursor の左にある文字が、つないだ文字と合わなくなる key では、空にする。
    /// 入力先の app から読んだ文字は、どの key でも使うのをやめる。次に入力を始めるときに、読み直す。
    fn passed_to_app(&mut self, event: KeyEvent) {
        self.left = None;
        if erases_one_character(event) {
            self.committed.pop();
            return;
        }
        let modifiers = event.modifiers;
        let modified = modifiers.control || modifiers.option || modifiers.command;
        match event.key {
            Key::Enter | Key::Space if !modified => {}
            _ => self.committed.clear(),
        }
    }
}

/// 入力先 1 つぶんの入力の状態。
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// 読み。変換中も、変換する前のまま持つ。
    composition: Composition,
    /// 変換中の表記と候補。入力中は `None` である。
    conversion: Option<Conversion>,
    /// 今日の日付。日付の候補を作るときに使う。`None` のときは、日付の候補を作らない。
    today: Option<Date>,
    /// 入力中に表示する、予測の候補。
    predictions: Vec<Prediction>,
    /// `predictions` の中の、選ばれている候補の位置。予測の候補を選んでいないときは `None` である。
    chosen: Option<usize>,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// 今日の日付を設定する。変換の本体は時計を読まないので、呼ぶ側が、key を渡す前に設定する。
    pub fn set_today(&mut self, today: Option<Date>) {
        self.today = today;
    }

    /// `event` が、入力を始める key かを返す。入力中の文字が無いときの、読みになる文字の key である。
    ///
    /// 呼ぶ側は、入力を始める key を処理する前に、入力先の app に cursor の左の文字を聞いて、`Context::read` に渡す。
    /// 入力中の文字があるときは、入力先の app が返す cursor の位置が、app ごとに違うので、聞かない。
    pub fn starts_input(&self, event: KeyEvent) -> bool {
        self.conversion.is_none()
            && self.chosen.is_none()
            && self.composition.is_empty()
            && !event.modifiers.command
            && matches!(Input::read(event), Input::Char(_))
    }

    /// key を 1 つ処理する。変換するときと、候補を作るときに、`model` に、読みと直前の文を渡す。
    ///
    /// 確定した文字と、入力先の app に渡す key に合わせて、`context` を変える。
    /// 変換のときに、`learning` が覚えた表記に替え、確定のときに、確定した表記を `learning` に覚えさせる。
    /// 入力中は、`learning` が覚えた読みと表記の組から、予測の候補を探す。
    pub fn handle_key(
        &mut self,
        event: KeyEvent,
        model: &mut dyn Model,
        context: &mut Context,
        learning: &mut Learning,
    ) -> Response {
        let (handled, commit) = self.process(event, model, context, learning);
        // 予測の候補を選んでいる間は、選ぶ前に表示した候補を、そのまま表示する。
        if self.chosen.is_none() {
            self.predict(learning);
        }
        self.response(handled, commit)
    }

    /// key を 1 つ処理する。yoshina が key を処理したかと、確定する文字を返す。
    fn process(
        &mut self,
        event: KeyEvent,
        model: &mut dyn Model,
        context: &mut Context,
        learning: &mut Learning,
    ) -> (bool, String) {
        if event.modifiers.command {
            context.passed_to_app(event);
            learning.settle();
            return (false, String::new());
        }
        let input = Input::read(event);

        if self.conversion.is_some() {
            return (
                true,
                self.handle_converting(input, model, context, learning),
            );
        }
        if let Some(index) = self.chosen {
            return (true, self.handle_choosing(input, index, context, learning));
        }
        if self.composition.is_empty() {
            return match input {
                Input::Char(c) => {
                    learning.settle();
                    self.composition.insert(c);
                    (true, String::new())
                }
                _ => {
                    context.passed_to_app(event);
                    // 確定の直後の backspace は、確定した文字を消す。ほかの key の後は、消した文字が分からない。
                    if erases_one_character(event) {
                        learning.erased();
                    } else {
                        learning.settle();
                    }
                    (false, String::new())
                }
            };
        }

        let mut commit = String::new();
        match input {
            Input::Char(c) => self.composition.insert(c),
            Input::Space => {
                // 変換に使う読みだけを直す。変換を取り消すと、打ったままの読みに戻る。
                let typed = self.composition.reading();
                let pairs = corrections(&typed);
                let reading: String = pairs.iter().map(|&(c, _)| c).collect();
                let typed = pairs.iter().map(|&(_, part)| part.to_owned()).collect();
                let surface = convert(model, context.as_str(), &reading);
                let mut conversion = Conversion::new(context.as_str(), &reading, &surface, typed);
                conversion.learn(0, learning, model, context.as_str());
                self.conversion = Some(conversion);
            }
            Input::Tab | Input::Down => {
                if !self.predictions.is_empty() {
                    self.chosen = Some(0);
                }
            }
            Input::Enter => {
                commit = self.commit_reading(context, learning);
            }
            Input::Escape => self.composition.clear(),
            Input::Backspace => self.composition.backspace(),
            Input::Left => self.composition.move_left(),
            Input::Right => self.composition.move_right(),
            Input::ShiftSpace
            | Input::ShiftTab
            | Input::ShiftLeft
            | Input::ShiftRight
            | Input::Up
            | Input::Other => {}
        }
        (true, commit)
    }

    /// 入力中に表示する、予測の候補を探し直す。入力中でないときは、候補を空にする。
    fn predict(&mut self, learning: &Learning) {
        self.predictions = match self.composition.typed_for_prediction() {
            Some((head, letters)) if self.conversion.is_none() && !self.composition.is_empty() => {
                learning.predict(&head, &letters)
            }
            _ => Vec::new(),
        };
    }

    /// 予測の候補を選んでいる間の key を処理する。確定する文字を返す。
    ///
    /// `index` は、選ばれている候補の位置である。末尾の候補の次は、先頭の候補である。先頭の候補の前は、末尾の候補である。
    fn handle_choosing(
        &mut self,
        input: Input,
        index: usize,
        context: &mut Context,
        learning: &mut Learning,
    ) -> String {
        let count = self.predictions.len();
        let mut commit = String::new();
        match input {
            Input::Tab | Input::Space | Input::Down => self.chosen = Some((index + 1) % count),
            Input::ShiftTab | Input::ShiftSpace | Input::Up => {
                self.chosen = Some((index + count - 1) % count);
            }
            Input::Enter => commit = self.commit_prediction(context, learning),
            // 読みと cursor は、候補を選ぶ前のままである。
            Input::Escape | Input::Backspace => self.chosen = None,
            Input::Char(c) => {
                commit = self.commit_prediction(context, learning);
                // 次の読みを打ち始めたので、確定した文字を、消したかを見る対象から外す。
                learning.settle();
                self.composition.insert(c);
            }
            Input::Left | Input::Right | Input::ShiftLeft | Input::ShiftRight | Input::Other => {}
        }
        commit
    }

    /// 変換中の key を処理する。確定する文字を返す。
    fn handle_converting(
        &mut self,
        input: Input,
        model: &mut dyn Model,
        context: &mut Context,
        learning: &mut Learning,
    ) -> String {
        let mut commit = String::new();
        match input {
            Input::Enter => commit = self.commit_conversion(model, context, learning),
            Input::Escape | Input::Backspace => self.conversion = None,
            Input::Char(c) => {
                commit = self.commit_conversion(model, context, learning);
                // 次の読みを打ち始めたので、確定した文字を、消したかを見る対象から外す。
                learning.settle();
                self.composition.insert(c);
            }
            Input::Space | Input::Down => self.select_candidate(model, true),
            Input::ShiftSpace | Input::Up => self.select_candidate(model, false),
            Input::Left | Input::Right => {
                if let Some(conversion) = &mut self.conversion {
                    conversion.move_focus(input == Input::Right);
                }
            }
            Input::ShiftLeft | Input::ShiftRight => {
                self.resize_segment(model, learning, input == Input::ShiftRight);
            }
            Input::Tab | Input::ShiftTab | Input::Other => {}
        }
        commit
    }

    /// 選ばれている文節の、次の候補か、前の候補を選ぶ。候補の一覧は、その文節で最初に選ぶときに作る。
    ///
    /// 候補は、左にある表記を直前の文の後ろに足して作る。
    /// 末尾の候補の次は、先頭の候補である。先頭の候補の前は、末尾の候補である。
    fn select_candidate(&mut self, model: &mut dyn Model, forward: bool) {
        let today = self.today;
        let Some(conversion) = &mut self.conversion else {
            return;
        };
        let typed = conversion.typed_reading(conversion.focus);
        // 同じ変換の中で、左と右にある表記。英語の候補に空白を入れるかを決める。
        let before = conversion.surface_before(conversion.focus);
        let left = format!("{}{before}", conversion.context);
        let after: String = conversion.segments[conversion.focus + 1..]
            .iter()
            .map(ConvertedSegment::surface)
            .collect();
        let segment = &mut conversion.segments[conversion.focus];
        if !segment.listed {
            let target = Target {
                context: &left,
                reading: &segment.reading,
                typed: &typed,
                first: segment.shown(),
                model: &segment.model,
                left: &before,
                right: &after,
            };
            segment.candidates = shown_candidates(model, target, CANDIDATE_COUNT, today);
            segment.selected = 0;
            segment.listed = true;
        }
        let count = segment.candidates.len();
        let step = if forward { 1 } else { count - 1 };
        segment.selected = (segment.selected + step) % count;
        conversion.listing = true;
    }

    /// 選ばれている文節を、読みの 1 文字ぶん長くするか、短くする。
    ///
    /// 選ばれている文節と、右にある文節を変換し直す。左にある文節は変えない。
    /// 読みが 1 文字の文節は短くならず、末尾の文節は長くならない。
    fn resize_segment(&mut self, model: &mut dyn Model, learning: &Learning, longer: bool) {
        let Some(conversion) = &mut self.conversion else {
            return;
        };
        conversion.listing = false;
        let focus = conversion.focus;
        // 選ばれている文節から右の読み。
        let rest: String = conversion.segments[focus..]
            .iter()
            .map(|segment| segment.reading.as_str())
            .collect();
        let current = conversion.segments[focus].reading.chars().count();
        let length = if longer {
            current + 1
        } else {
            current.saturating_sub(1)
        };
        if length == 0 || length > rest.chars().count() {
            return;
        }
        let split = rest
            .char_indices()
            .nth(length)
            .map_or(rest.len(), |(at, _)| at);
        let (head, tail) = rest.split_at(split);
        let left = format!("{}{}", conversion.context, conversion.surface_before(focus));
        let head_surface = convert(model, &left, head);
        let head_segment = Segment {
            reading: head.to_owned(),
            surface: head_surface.clone(),
        };
        // 右に残った読みは、画面に表示する左の表記の続きとして変換する。
        let shown_head = learning
            .apply(model, &left, head, &[head_segment])
            .pop()
            .unwrap_or_default();
        // 長さを変えた文節は、1 つの文節のままにする。右に残った読みは、文節に分け直す。
        let tail_segments = if tail.is_empty() {
            Vec::new()
        } else {
            let tail_surface = convert(model, &format!("{left}{}", shown_head.surface), tail);
            converted_segments(tail, &tail_surface)
        };
        conversion.segments.truncate(focus);
        conversion
            .segments
            .push(ConvertedSegment::new(head.to_owned(), head_surface));
        conversion.segments.extend(tail_segments);
        conversion.learn(focus, learning, model, &left);
        // 右の文節を足して調べ直すと、左の文節の表記が変わることがある。右の変換に使った表記を表示する。
        // 英語のつづりの端の空白は、右の文節で決まるので、比べない。
        let head = &mut conversion.segments[focus];
        if head.shown().trim() != shown_head.surface.trim() {
            head.show(shown_head);
        }
    }

    /// 変換中の表記を確定して、読みを空にする。確定した表記を返す。
    ///
    /// 学習が、ユーザーが新しく選んだ表記の確率を、`model` で計算する。
    fn commit_conversion(
        &mut self,
        model: &mut dyn Model,
        context: &mut Context,
        learning: &mut Learning,
    ) -> String {
        let surface = match self.conversion.take() {
            Some(conversion) => {
                let preceding = Preceding {
                    model: &conversion.context,
                    committed: &context.committed,
                };
                learning.commit(model, preceding, &conversion.confirmed());
                conversion.surface()
            }
            None => String::new(),
        };
        self.composition.clear();
        context.push(&surface);
        surface
    }

    /// 読みを、変換せずに確定して、読みを空にする。確定した文字を返す。
    fn commit_reading(&mut self, context: &mut Context, learning: &mut Learning) -> String {
        let commit = self.composition.committed();
        learning.commit_plain(context.preceding(), &self.composition.reading(), &commit);
        self.composition.clear();
        context.push(&commit);
        commit
    }

    /// 選ばれている予測の候補を確定して、読みを空にする。確定した表記を返す。
    fn commit_prediction(&mut self, context: &mut Context, learning: &mut Learning) -> String {
        let chosen = self.chosen.take();
        let Some(prediction) = chosen.and_then(|index| self.predictions.get(index).cloned()) else {
            return String::new();
        };
        learning.commit_prediction(context.preceding(), &self.composition.text(), &prediction);
        self.composition.clear();
        self.predictions.clear();
        context.push(&prediction.surface);
        prediction.surface
    }

    /// 表示されている文字を確定する。入力先が変わるときと、入力ソースが切り替わるときに呼ぶ。
    ///
    /// 直前の文は残して、確定した文字を後ろに足す。
    /// 入力ソースを切り替えながら打った文で、切り替える前の語を変換に使うためである。
    pub fn commit(
        &mut self,
        model: &mut dyn Model,
        context: &mut Context,
        learning: &mut Learning,
    ) -> Response {
        let commit = if self.conversion.is_some() {
            self.commit_conversion(model, context, learning)
        } else if self.chosen.is_some() {
            self.commit_prediction(context, learning)
        } else {
            self.commit_reading(context, learning)
        };
        self.predictions.clear();
        self.response(true, commit)
    }

    /// 表示されている文字を確定する。次の入力先が有効になった後に、前の入力先の確定が遅れて来たときに呼ぶ。
    ///
    /// 確定した文字は、次の入力先の cursor の左に無いので、直前の文に足さない。学習には渡す。
    pub fn commit_late(&mut self, model: &mut dyn Model, learning: &mut Learning) -> Response {
        learning.apart(|learning| self.commit(model, &mut Context::new(), learning))
    }

    fn response(&self, handled: bool, commit: String) -> Response {
        match &self.conversion {
            Some(conversion) => {
                let surface = conversion.surface();
                let focused = &conversion.segments[conversion.focus];
                let start = conversion.surface_before(conversion.focus).chars().count();
                let end = start + focused.surface().chars().count();
                Response {
                    handled,
                    commit,
                    // 選ばれている文節は、cursor の位置で示す。
                    cursor: end,
                    preedit: surface,
                    selected: Some(start..end),
                    candidates: if conversion.listing {
                        focused.candidates.clone()
                    } else {
                        Vec::new()
                    },
                    candidate: conversion.listing.then_some(focused.selected),
                }
            }
            None => {
                // 予測の候補には、表記の文字の種類の説明を付けない。
                let candidates = self
                    .predictions
                    .iter()
                    .map(|prediction| Candidate::described(prediction.surface.as_str(), ""))
                    .collect();
                let chosen = self
                    .chosen
                    .and_then(|index| Some((index, self.predictions.get(index)?)));
                match chosen {
                    Some((index, prediction)) => {
                        let length = prediction.surface.chars().count();
                        Response {
                            handled,
                            commit,
                            preedit: prediction.surface.clone(),
                            cursor: length,
                            selected: Some(0..length),
                            candidates,
                            candidate: Some(index),
                        }
                    }
                    None => Response {
                        handled,
                        commit,
                        preedit: self.composition.text(),
                        cursor: self.composition.cursor(),
                        selected: None,
                        candidates,
                        candidate: None,
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::CANDIDATE_COUNT;
    use crate::date::Date;
    use crate::kana::to_katakana;
    use crate::key::Modifiers;
    use crate::model::testing::{Fake, replace_words};
    use crate::model::{CONTEXT_CHARS, ModelError, NoModel};
    use crate::typo::corrected;
    use proptest::prelude::*;

    const SPECIAL_KEYS: [Key; 10] = [
        Key::Space,
        Key::Tab,
        Key::Enter,
        Key::Escape,
        Key::Backspace,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Other,
    ];

    /// 入力の状態と、直前の文の組。
    #[derive(Default)]
    struct Typing {
        session: Session,
        context: Context,
        learning: Learning,
    }

    impl Typing {
        fn new() -> Self {
            Self::default()
        }

        fn handle_key(&mut self, event: KeyEvent, model: &mut dyn Model) -> Response {
            self.session
                .handle_key(event, model, &mut self.context, &mut self.learning)
        }

        fn commit(&mut self) -> Response {
            self.commit_with(&mut NoModel)
        }

        fn commit_with(&mut self, model: &mut dyn Model) -> Response {
            self.session
                .commit(model, &mut self.context, &mut self.learning)
        }

        fn set_today(&mut self, today: Option<Date>) {
            self.session.set_today(today);
        }

        /// 入力の状態を作り直す。入力ソースを切り替えて戻したときに、呼ぶ側が行う。
        fn reopen(&mut self) {
            self.session = Session::new();
        }
    }

    /// 読みをカタカナにして返す test 用の model。
    fn katakana() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| Ok(to_katakana(reading)))
    }

    /// 読みの中の語を、`words` の表記に置き換える test 用の model。
    fn words(
        words: &'static [(&'static str, &'static str)],
    ) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(move |_, reading| Ok(replace_words(reading, words)))
    }

    /// 読みをそのまま返す model で、key を 1 つ処理する。
    fn send(session: &mut Typing, event: KeyEvent) -> Response {
        session.handle_key(event, &mut NoModel)
    }

    fn press(session: &mut Typing, key: Key) -> Response {
        send(session, KeyEvent::plain(key))
    }

    fn type_keys(session: &mut Typing, keys: &str) -> Response {
        let mut last = Response::default();
        for c in keys.chars() {
            last = press(session, Key::Char(c));
        }
        last
    }

    fn typed(keys: &str) -> Typing {
        let mut session = Typing::new();
        type_keys(&mut session, keys);
        session
    }

    fn with(key: Key, change: impl FnOnce(&mut Modifiers)) -> KeyEvent {
        let mut modifiers = Modifiers::default();
        change(&mut modifiers);
        KeyEvent { key, modifiers }
    }

    fn shown(preedit: &str, cursor: usize) -> Response {
        Response {
            handled: true,
            preedit: preedit.to_string(),
            cursor,
            ..Response::default()
        }
    }

    /// 候補の一覧を表示している変換中の表示。`index` の位置の候補が選ばれている。
    fn listed(candidates: &[&str], index: usize) -> Response {
        Response {
            candidates: candidates.iter().map(|&c| Candidate::new(c)).collect(),
            candidate: Some(index),
            ..converted(candidates[index])
        }
    }

    /// 変換中の表示。表記の全体が 1 つの文節で、cursor は末尾にある。
    fn converted(surface: &str) -> Response {
        segmented(&[surface], 0)
    }

    /// 変換中の表示。`parts` が文節の表記で、`focus` の位置の文節が選ばれている。cursor は、選ばれている文節の右端にある。
    fn segmented(parts: &[&str], focus: usize) -> Response {
        let surface = parts.concat();
        let start: usize = parts[..focus].iter().map(|part| part.chars().count()).sum();
        let end = start + parts[focus].chars().count();
        Response {
            selected: Some(start..end),
            ..shown(&surface, end)
        }
    }

    /// 候補の一覧を表示している変換中の表示。`focus` の位置の文節の、`index` の位置の候補が選ばれている。
    fn segmented_list(parts: &[&str], focus: usize, candidates: &[&str], index: usize) -> Response {
        assert_eq!(parts[focus], candidates[index]);
        Response {
            candidates: candidates.iter().map(|&c| Candidate::new(c)).collect(),
            candidate: Some(index),
            ..segmented(parts, focus)
        }
    }

    fn committed(commit: &str) -> Response {
        Response {
            commit: commit.to_string(),
            ..shown("", 0)
        }
    }

    /// 入力中の表示。読みの下に、予測の候補を表示している。どの候補も選ばれていない。
    fn predicting(preedit: &str, cursor: usize, candidates: &[&str]) -> Response {
        Response {
            candidates: candidates
                .iter()
                .map(|&c| Candidate::described(c, ""))
                .collect(),
            ..shown(preedit, cursor)
        }
    }

    /// 予測の候補を選んでいる間の表示。`index` の位置の候補が選ばれている。
    fn choosing(candidates: &[&str], index: usize) -> Response {
        Response {
            candidate: Some(index),
            ..predicting("", 0, candidates)
        }
        .with_preedit(candidates[index])
    }

    impl Response {
        /// 表記の全体を、選ばれている文節として表示する。cursor は末尾にある。
        fn with_preedit(self, surface: &str) -> Response {
            let length = surface.chars().count();
            Response {
                preedit: surface.to_string(),
                cursor: length,
                selected: Some(0..length),
                ..self
            }
        }
    }

    #[test]
    fn empty_reading_passes_special_keys_to_the_app() {
        let mut session = Typing::new();
        for key in SPECIAL_KEYS {
            assert_eq!(press(&mut session, key), Response::default(), "{key:?}");
        }
    }

    #[test]
    fn empty_reading_starts_with_letters_digits_and_symbols() {
        assert_eq!(type_keys(&mut Typing::new(), "k"), shown("ｋ", 1));
        assert_eq!(type_keys(&mut Typing::new(), "1"), shown("１", 1));
        assert_eq!(type_keys(&mut Typing::new(), ","), shown("、", 1));
        assert_eq!(type_keys(&mut Typing::new(), "("), shown("（", 1));
        assert_eq!(type_keys(&mut Typing::new(), "S"), shown("S", 1));
    }

    #[test]
    fn letters_become_underlined_hiragana() {
        assert_eq!(type_keys(&mut Typing::new(), "kyou"), shown("きょう", 3));
    }

    #[test]
    fn enter_commits_the_reading() {
        let mut session = typed("kyouhakan");
        assert_eq!(press(&mut session, Key::Enter), committed("きょうはかん"));
        // 確定した後は、読みが空に戻る。
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    #[test]
    fn escape_discards_the_reading() {
        let mut session = typed("kyou");
        assert_eq!(press(&mut session, Key::Escape), shown("", 0));
        assert_eq!(press(&mut session, Key::Escape), Response::default());
    }

    #[test]
    fn backspace_removes_one_character_and_ends_at_empty() {
        let mut session = typed("ka");
        assert_eq!(press(&mut session, Key::Backspace), shown("", 0));
        assert_eq!(press(&mut session, Key::Backspace), Response::default());

        let mut session = typed("kyo");
        assert_eq!(press(&mut session, Key::Backspace), shown("き", 1));
    }

    #[test]
    fn arrows_move_the_cursor_inside_the_reading() {
        let mut session = typed("aiu");
        assert_eq!(press(&mut session, Key::Left), shown("あいう", 2));
        assert_eq!(press(&mut session, Key::Left), shown("あいう", 1));
        assert_eq!(type_keys(&mut session, "ka"), shown("あかいう", 2));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 3));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 4));
        assert_eq!(press(&mut session, Key::Right), shown("あかいう", 4));
    }

    #[test]
    fn keys_outside_the_table_do_nothing_while_typing() {
        let mut session = typed("ka");
        let unchanged = shown("か", 1);
        for key in [Key::Other, Key::Up, Key::Down] {
            assert_eq!(press(&mut session, key), unchanged, "{key:?}");
        }
        for key in SPECIAL_KEYS {
            for event in [
                with(key, |m| m.shift = true),
                with(key, |m| m.control = true),
                with(key, |m| m.option = true),
            ] {
                assert_eq!(send(&mut session, event), unchanged, "{event:?}");
            }
        }
        assert_eq!(
            send(&mut session, with(Key::Char('h'), |m| m.control = true)),
            unchanged
        );
        assert_eq!(
            send(&mut session, with(Key::Char('a'), |m| m.option = true)),
            unchanged
        );
        assert_eq!(press(&mut session, Key::Char('å')), unchanged);
        assert_eq!(press(&mut session, Key::Char('あ')), unchanged);
        assert_eq!(press(&mut session, Key::Char('\u{8}')), unchanged);
    }

    #[test]
    fn modified_keys_pass_to_the_app_when_the_reading_is_empty() {
        let mut session = Typing::new();
        for event in [
            with(Key::Char('h'), |m| m.control = true),
            with(Key::Char('a'), |m| m.option = true),
            with(Key::Space, |m| m.shift = true),
            with(Key::Enter, |m| m.shift = true),
            KeyEvent::plain(Key::Char('å')),
            KeyEvent::plain(Key::Char('\u{8}')),
            KeyEvent::plain(Key::Char(' ')),
        ] {
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
        }
    }

    #[test]
    fn command_keys_always_pass_to_the_app() {
        let mut session = Typing::new();
        let event = with(Key::Char('v'), |m| m.command = true);
        assert_eq!(send(&mut session, event), Response::default());

        let mut session = typed("ka");
        let unhandled = Response {
            handled: false,
            ..shown("か", 1)
        };
        for key in SPECIAL_KEYS
            .into_iter()
            .chain([Key::Char('v'), Key::Char('A')])
        {
            assert_eq!(
                send(&mut session, with(key, |m| m.command = true)),
                unhandled
            );
            let event = with(key, |m| {
                m.command = true;
                m.shift = true;
            });
            assert_eq!(send(&mut session, event), unhandled);
        }
    }

    #[test]
    fn shifted_letters_are_typed_halfwidth() {
        let mut session = Typing::new();
        // shift を押しながら打った英字と記号は、大文字と記号の文字として届く。
        for c in "PCwo".chars() {
            let event = with(Key::Char(c), |m| m.shift = c.is_ascii_uppercase());
            send(&mut session, event);
        }
        assert_eq!(
            send(&mut session, with(Key::Char('!'), |m| m.shift = true)),
            shown("PCを！", 4)
        );
    }

    #[test]
    fn commit_commits_the_reading_and_empties_it() {
        let mut session = typed("kan");
        assert_eq!(session.commit(), committed("かん"));
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    fn any_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            8 => any::<char>().prop_map(Key::Char),
            20 => proptest::char::range('!', '~').prop_map(Key::Char),
            3 => Just(Key::Space),
            2 => Just(Key::Tab),
            1 => Just(Key::Up),
            1 => Just(Key::Down),
            2 => Just(Key::Enter),
            1 => Just(Key::Escape),
            3 => Just(Key::Backspace),
            2 => Just(Key::Left),
            2 => Just(Key::Right),
            1 => Just(Key::Other),
        ]
    }

    fn any_event() -> impl Strategy<Value = KeyEvent> {
        (any_key(), 0u8..16, any::<bool>()).prop_map(|(key, bits, modified)| KeyEvent {
            key,
            modifiers: if modified {
                Modifiers {
                    shift: bits & 1 != 0,
                    control: bits & 2 != 0,
                    option: bits & 4 != 0,
                    command: bits & 8 != 0,
                }
            } else {
                Modifiers::default()
            },
        })
    }

    #[test]
    fn space_converts_the_whole_reading_and_selects_the_first_segment() {
        let mut session = typed("kyoutodehataraku");
        let mut model = words(&[("きょうと", "京都"), ("はたらく", "働く")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["京都で", "働く"], 0)
        );
        assert_eq!(
            model.calls,
            [(String::new(), "きょうとではたらく".to_owned())]
        );
    }

    #[test]
    fn space_converts_the_trailing_n_as_hiragana_n() {
        let mut session = typed("kan");
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("カン")
        );
        assert_eq!(model.calls[0].1, "かん");
    }

    #[test]
    fn space_converts_the_reading_without_repeated_n_and_small_tsu() {
        for (keys, reading, surface) in [
            ("kyotennn", "きょてん", "キョテン"),
            ("kakuninnnsite", "かくにんして", "カクニンシテ"),
            ("sannnnin", "さんにん", "サンニン"),
            ("syopppu", "しょっぷ", "ショップ"),
        ] {
            let mut session = typed(keys);
            let mut model = katakana();
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                converted(surface),
                "{keys}"
            );
            assert_eq!(model.calls[0].1, reading, "{keys}");
            assert_eq!(
                press(&mut session, Key::Enter),
                committed(surface),
                "{keys}"
            );
        }
    }

    #[test]
    fn enter_and_commit_keep_repeated_n_and_small_tsu() {
        assert_eq!(
            press(&mut typed("kyotennn"), Key::Enter),
            committed("きょてんん")
        );
        assert_eq!(
            press(&mut typed("sugggoi"), Key::Enter),
            committed("すっっごい")
        );
        // 入力先が変わるときも、打ったままの読みを確定する。
        assert_eq!(typed("kyotennn").commit(), committed("きょてんん"));
    }

    #[test]
    fn escape_after_conversion_returns_to_the_reading_with_repeated_n() {
        // 「きょてんの」の `n` を 1 回多く打つと、「きょてんんお」になる。
        let mut session = typed("kyotennnno");
        let shown_before = shown("きょてんんお", 6);
        assert_eq!(press(&mut session, Key::Left), shown("きょてんんお", 5));
        assert_eq!(press(&mut session, Key::Right), shown_before);
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("キョテンノ")
        );
        assert_eq!(press(&mut session, Key::Escape), shown_before);
        // 入力中に戻った後に変換し直しても、同じ表記になる。
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("キョテンノ")
        );
    }

    #[test]
    fn segments_and_candidates_are_made_from_the_reading_without_repeated_n() {
        let mut session = typed("kyotennnnosiryou");
        let mut model =
            words(&[("きょてん", "拠点"), ("しりょう", "資料")]).listing(&["拠点の", "挙点の"]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["拠点の", "資料"], 0)
        );
        // 候補の一覧のひらがなとカタカナは、直した読みである。末尾に、打ったままの読みが並ぶ。
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            rows(&response),
            [
                ("拠点の", ""),
                ("挙点の", ""),
                ("きょてんの", "ひらがな"),
                ("キョテンノ", "カタカナ"),
                ("きょてんんお", "ひらがな")
            ]
        );
        assert_eq!(model.list_calls[0].1, "きょてんの");
        // 直した所が無い文節の一覧には、打ったままの読みを足さない。
        session.handle_key(KeyEvent::plain(Key::Right), &mut model);
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            rows(&response),
            [
                ("資料", ""),
                ("拠点の", ""),
                ("挙点の", ""),
                ("しりょう", "ひらがな"),
                ("シリョウ", "カタカナ")
            ]
        );
    }

    #[test]
    fn typed_reading_follows_the_segment_after_it_is_resized() {
        let mut session = typed("kyotennnnosiryou");
        let mut model = words(&[("きょてん", "拠点"), ("しりょう", "資料")]);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        // 文節の長さは、直した読みの 1 文字ぶん変わる。
        let response = session.handle_key(shifted(Key::Left), &mut model);
        assert_eq!(response.preedit, "拠点の資料");
        let read: Vec<&str> = model.calls.iter().map(|(_, r)| r.as_str()).collect();
        assert_eq!(read, ["きょてんのしりょう", "きょてん", "のしりょう"]);
        // 打ったままの読みは、文節の読みになった部分である。
        let response = session.handle_key(shifted(Key::Space), &mut model);
        assert_eq!(response.preedit, "きょてんんの資料");
        // 「の」になった「お」も、打ったままの読みである。
        session.handle_key(KeyEvent::plain(Key::Right), &mut model);
        let response = session.handle_key(shifted(Key::Space), &mut model);
        assert_eq!(response.preedit, "きょてんんお資料");
    }

    #[test]
    fn shifted_space_after_conversion_selects_the_typed_reading() {
        let mut session = typed("sugggoi");
        let mut model = words(&[("すっごい", "凄い")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("凄い")
        );
        let response = session.handle_key(shifted(Key::Space), &mut model);
        assert_eq!(response.preedit, "すっっごい");
        assert_eq!(
            rows(&response),
            [
                ("凄い", ""),
                ("すっごい", "ひらがな"),
                ("スッゴイ", "カタカナ"),
                ("すっっごい", "ひらがな")
            ]
        );
        assert_eq!(press(&mut session, Key::Enter), committed("すっっごい"));
    }

    #[test]
    fn space_without_a_model_shows_the_reading_as_converted() {
        let mut session = typed("kyou100");
        assert_eq!(
            press(&mut session, Key::Space),
            segmented(&["きょう", "100"], 0)
        );
    }

    #[test]
    fn digits_and_marks_are_shown_and_committed_fullwidth() {
        let mut session = Typing::new();
        assert_eq!(type_keys(&mut session, "3."), shown("３．", 2));
        assert_eq!(type_keys(&mut session, "5"), shown("３．５", 3));
        assert_eq!(press(&mut session, Key::Enter), committed("３．５"));

        let mut session = typed("2026/12/29");
        assert_eq!(session.commit(), committed("２０２６・１２・２９"));
    }

    #[test]
    fn space_converts_digits_and_the_marks_inside_numbers_as_halfwidth() {
        for (keys, surface) in [
            ("3.5", "3.5"),
            ("2026/12/29", "2026/12/29"),
            ("090-1234-5678", "090-1234-5678"),
            ("100%", "100%"),
            ("1+1=2", "1+1=2"),
        ] {
            let mut session = typed(keys);
            assert_eq!(
                press(&mut session, Key::Space),
                converted(surface),
                "{keys}"
            );
            assert_eq!(
                press(&mut session, Key::Enter),
                committed(surface),
                "{keys}"
            );
        }
    }

    #[test]
    fn space_converts_the_reading_with_halfwidth_digits_and_marks() {
        let mut session = typed("5,000en");
        assert_eq!(type_keys(&mut session, "n"), shown("５，０００えん", 7));
        let mut model = words(&[("えん", "円")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("5,000円")
        );
        assert_eq!(model.calls[0].1, "5,000えん");

        // 数字の一部でない記号は、変換で全角の句読点になる。
        let mut session = typed("goukeiha3.");
        let mut model = words(&[("ごうけい", "合計")]);
        assert_eq!(
            session
                .handle_key(KeyEvent::plain(Key::Space), &mut model)
                .preedit,
            "合計は3。"
        );
        assert_eq!(model.calls[0].1, "ごうけいは3。");
    }

    #[test]
    fn escape_after_conversion_returns_to_the_fullwidth_reading() {
        let mut session = typed("3.5");
        assert_eq!(press(&mut session, Key::Space), converted("3.5"));
        assert_eq!(press(&mut session, Key::Escape), shown("３．５", 3));
    }

    #[test]
    fn space_converts_leftover_letters_as_halfwidth() {
        let mut session = typed("5kgnokome");
        let mut model = words(&[("こめ", "米")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["5kgの", "米"], 0)
        );
        assert_eq!(model.calls[0].1, "5kgのこめ");
        // 変換を取り消すと、打ったときの表示に戻る。
        assert_eq!(press(&mut session, Key::Escape), shown("５ｋｇのこめ", 6));
    }

    #[test]
    fn repeated_consonants_are_committed_and_converted_as_shown() {
        for (keys, shown, halfwidth) in [
            ("kusawww", "くさｗｗｗ", "クサwww"),
            ("soudaneww", "そうだねｗｗ", "ソウダネww"),
            ("ww", "ｗｗ", "ww"),
        ] {
            let mut session = typed(keys);
            assert_eq!(session.session.composition.text(), shown);
            assert_eq!(press(&mut session, Key::Enter), committed(shown), "{keys}");
            let mut session = typed(keys);
            let response = session.handle_key(KeyEvent::plain(Key::Space), &mut katakana());
            assert_eq!(response.preedit, halfwidth, "{keys}");
        }
        // 続きのかなを打つと、「っ」になる。
        assert_eq!(press(&mut typed("wwa"), Key::Enter), committed("っわ"));
    }

    #[test]
    fn enter_commits_leftover_letters_and_digits_fullwidth() {
        let mut session = typed("5kg");
        assert_eq!(press(&mut session, Key::Enter), committed("５ｋｇ"));
        // 入力先が変わるときも、表示されている文字を確定する。
        let mut session = typed("5kg");
        assert_eq!(session.commit(), committed("５ｋｇ"));
    }

    #[test]
    fn space_keeps_letters_typed_with_shift() {
        let mut session = typed("PCwokau");
        let mut model = words(&[("かう", "買う")]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["PCを", "買う"], 0)
        );
    }

    #[test]
    fn space_on_an_empty_reading_passes_to_the_app() {
        let mut session = Typing::new();
        let mut model = katakana();
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response, Response::default());
        assert!(model.calls.is_empty());
    }

    #[test]
    fn shifted_space_does_not_convert_while_typing() {
        let mut session = typed("ka");
        let mut model = katakana();
        let event = with(Key::Space, |m| m.shift = true);
        assert_eq!(session.handle_key(event, &mut model), shown("か", 1));
        assert!(model.calls.is_empty());
    }

    /// 「きょう」を打って、カタカナにする model で変換した状態。
    fn converting() -> Typing {
        let mut session = typed("kyou");
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut katakana()),
            converted("キョウ")
        );
        session
    }

    #[test]
    fn converting_enter_commits_the_surface() {
        let mut session = converting();
        assert_eq!(press(&mut session, Key::Enter), committed("キョウ"));
        // 確定した後は、読みが空に戻る。
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    #[test]
    fn converting_escape_and_backspace_return_to_the_reading() {
        for key in [Key::Escape, Key::Backspace] {
            let mut session = converting();
            assert_eq!(press(&mut session, key), shown("きょう", 3), "{key:?}");
            // 入力中に戻った後は、読みを直せる。
            assert_eq!(press(&mut session, Key::Backspace), shown("きょ", 2));
            assert_eq!(type_keys(&mut session, "u"), shown("きょう", 3));
        }
    }

    #[test]
    fn converting_escape_keeps_the_cursor_and_pending_letters() {
        let mut session = typed("aiun");
        press(&mut session, Key::Left);
        press(&mut session, Key::Left);
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("アイウン")
        );
        assert_eq!(press(&mut session, Key::Escape), shown("あいうｎ", 2));
    }

    #[test]
    fn converting_character_commits_the_surface_and_starts_the_next_reading() {
        let mut session = converting();
        assert_eq!(
            press(&mut session, Key::Char('h')),
            Response {
                commit: "キョウ".to_string(),
                ..shown("ｈ", 1)
            }
        );
        assert_eq!(type_keys(&mut session, "a"), shown("は", 1));

        let mut session = converting();
        assert_eq!(
            press(&mut session, Key::Char('1')),
            Response {
                commit: "キョウ".to_string(),
                ..shown("１", 1)
            }
        );
        let mut session = converting();
        assert_eq!(
            send(&mut session, with(Key::Char('S'), |m| m.shift = true)),
            Response {
                commit: "キョウ".to_string(),
                ..shown("S", 1)
            }
        );
    }

    #[test]
    fn converting_other_keys_do_nothing() {
        let mut session = converting();
        let unchanged = converted("キョウ");
        let mut model = katakana();
        for key in [Key::Left, Key::Right, Key::Other] {
            let response = session.handle_key(KeyEvent::plain(key), &mut model);
            assert_eq!(response, unchanged, "{key:?}");
        }
        for key in SPECIAL_KEYS {
            for event in [
                with(key, |m| m.control = true),
                with(key, |m| m.option = true),
                with(key, |m| {
                    m.shift = true;
                    m.control = true;
                }),
            ] {
                assert_eq!(
                    session.handle_key(event, &mut model),
                    unchanged,
                    "{event:?}"
                );
            }
            // shift+space は前の候補を選び、shift+左右の矢印は文節の長さを変える。
            if !matches!(key, Key::Space | Key::Left | Key::Right) {
                let event = with(key, |m| m.shift = true);
                assert_eq!(
                    session.handle_key(event, &mut model),
                    unchanged,
                    "{event:?}"
                );
            }
        }
        let event = with(Key::Char('h'), |m| m.control = true);
        assert_eq!(session.handle_key(event, &mut model), unchanged);
        assert_eq!(press(&mut session, Key::Char('あ')), unchanged);
        assert!(model.calls.is_empty());
        assert!(model.list_calls.is_empty());
    }

    const KINOU: [&str; 5] = ["昨日", "機能", "帰納", "きのう", "キノウ"];

    /// 「きのう」を「昨日」に変換し、候補に「昨日」「機能」「帰納」を返す test 用の model。
    fn kinou_model() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        words(&[("きのう", "昨日")]).listing(&["昨日", "機能", "帰納"])
    }

    /// 「きのう」を打って、「昨日」に変換した状態。
    fn kinou() -> Typing {
        let mut session = typed("kinou");
        let mut model = kinou_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("昨日")
        );
        // 変換のときには、候補を作らない。
        assert!(model.list_calls.is_empty());
        session
    }

    fn next(session: &mut Typing) -> Response {
        session.handle_key(KeyEvent::plain(Key::Space), &mut kinou_model())
    }

    fn previous(session: &mut Typing) -> Response {
        session.handle_key(with(Key::Space, |m| m.shift = true), &mut kinou_model())
    }

    #[test]
    fn second_space_lists_the_candidates_and_selects_the_second() {
        let mut session = kinou();
        let mut model = kinou_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            listed(&KINOU, 1)
        );
        assert_eq!(
            model.list_calls,
            [(String::new(), "きのう".to_owned(), CANDIDATE_COUNT)]
        );
        assert!(model.calls.is_empty());
    }

    /// 候補の一覧の、表記と説明の組。
    fn rows(response: &Response) -> Vec<(&str, &str)> {
        response
            .candidates
            .iter()
            .map(|candidate| (candidate.surface.as_str(), candidate.description.as_str()))
            .collect()
    }

    #[test]
    fn candidates_have_descriptions() {
        let mut session = kinou();
        assert_eq!(
            rows(&next(&mut session)),
            [
                ("昨日", ""),
                ("機能", ""),
                ("帰納", ""),
                ("きのう", "ひらがな"),
                ("キノウ", "カタカナ")
            ]
        );
    }

    #[test]
    fn candidates_of_a_date_word_have_the_dates_from_the_fourth() {
        let mut session = kinou();
        session.set_today(Date::new(2026, 12, 30));
        let response = next(&mut session);
        assert_eq!(
            rows(&response),
            [
                ("昨日", ""),
                ("機能", ""),
                ("帰納", ""),
                ("2026/12/29", "昨日の日付"),
                ("2026-12-29", "昨日の日付"),
                ("2026年12月29日", "昨日の日付"),
                ("きのう", "ひらがな"),
                ("キノウ", "カタカナ")
            ]
        );
        assert_eq!(response.candidate, Some(1));
        // 日付の候補を選んで確定する。
        next(&mut session);
        assert_eq!(next(&mut session).preedit, "2026/12/29");
        assert_eq!(press(&mut session, Key::Enter), committed("2026/12/29"));
    }

    #[test]
    fn candidates_without_today_have_no_dates() {
        let mut session = kinou();
        session.set_today(None);
        assert_eq!(next(&mut session), listed(&KINOU, 1));
    }

    #[test]
    fn candidates_use_the_date_set_before_the_list_is_made() {
        let mut session = kinou();
        session.set_today(Date::new(2026, 12, 30));
        next(&mut session);
        // 一覧を作った後に日付が変わっても、表示している一覧は変えない。
        session.set_today(Date::new(2026, 12, 31));
        assert_eq!(rows(&next(&mut session))[3].0, "2026/12/29");
    }

    #[test]
    fn candidates_of_a_segment_with_a_particle_have_no_dates() {
        let mut session = typed("kinouno");
        session.set_today(Date::new(2026, 12, 30));
        let mut model = words(&[("きのう", "昨日")]);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            rows(&response),
            [
                ("昨日の", ""),
                ("きのうの", "ひらがな"),
                ("キノウノ", "カタカナ")
            ]
        );
    }

    #[test]
    fn candidates_of_a_katakana_word_have_the_english_spelling_second() {
        let mut session = typed("komitto");
        let mut model =
            words(&[("こみっと", "コミット")]).listing(&["コミット", "Comit", "こみっと"]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("コミット")
        );
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response.preedit, "commit");
        // model が作った、つづりの誤った候補は、同じ形の、表のつづりになる。
        assert_eq!(
            rows(&response),
            [
                ("コミット", "カタカナ"),
                ("commit", ""),
                ("Commit", ""),
                ("こみっと", "ひらがな"),
                ("COMMIT", "")
            ]
        );
        assert_eq!(press(&mut session, Key::Enter), committed("commit"));
    }

    #[test]
    fn english_candidates_have_spaces_next_to_the_other_segments() {
        let mut session = typed("atarasiikomittowokaku");
        let mut model = words(&[
            ("あたらしい", "新しい"),
            ("こみっと", "コミット"),
            ("かく", "書く"),
        ]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["新しい", "コミットを", "書く"], 0)
        );
        session.handle_key(KeyEvent::plain(Key::Right), &mut model);
        // 左の文節の「新しい」と、同じ文節の「を」の隣に、空白が入る。
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response.preedit, "新しい commit を書く");
        assert_eq!(
            rows(&response),
            [
                ("コミットを", ""),
                (" commit を", ""),
                ("commitを", ""),
                ("こみっとを", "ひらがな"),
                ("コミットヲ", "カタカナ"),
                (" Commit を", ""),
                (" COMMIT を", "")
            ]
        );
        // 空白が入らない候補は、すぐ後ろにある。
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response.preedit, "新しいcommitを書く");
        assert_eq!(
            press(&mut session, Key::Enter),
            committed("新しいcommitを書く")
        );
    }

    #[test]
    fn english_candidates_have_no_space_next_to_the_committed_text() {
        // 直前の文との間には、空白を入れない。
        let mut session = with_context();
        type_keys(&mut session, "komitto");
        let mut model = words(&[("こみっと", "コミット")]);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(response.preedit, "commit");
    }

    #[test]
    fn space_selects_the_next_candidate_and_returns_to_the_first() {
        let mut session = kinou();
        for index in [1, 2, 3, 4, 0, 1] {
            assert_eq!(next(&mut session), listed(&KINOU, index));
        }
    }

    #[test]
    fn shifted_space_selects_the_previous_candidate_and_returns_to_the_last() {
        let mut session = kinou();
        for index in [4, 3, 2, 1, 0, 4] {
            assert_eq!(previous(&mut session), listed(&KINOU, index));
        }
        assert_eq!(next(&mut session), listed(&KINOU, 0));
    }

    #[test]
    fn down_and_up_arrows_select_candidates_like_space() {
        let mut session = kinou();
        let mut model = kinou_model();
        let mut press_with = |key| session.handle_key(KeyEvent::plain(key), &mut model);
        assert_eq!(press_with(Key::Down), listed(&KINOU, 1));
        assert_eq!(press_with(Key::Down), listed(&KINOU, 2));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 1));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 0));
        assert_eq!(press_with(Key::Up), listed(&KINOU, 4));
        // 候補は、一覧を最初に表示するときに 1 回だけ作る。
        assert_eq!(model.list_calls.len(), 1);
    }

    #[test]
    fn candidates_are_made_with_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kinou");
        let mut model = kinou_model();
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            model.list_calls,
            [(
                "昨日の会議で".to_owned(),
                "きのう".to_owned(),
                CANDIDATE_COUNT
            )]
        );
    }

    #[test]
    fn enter_commits_the_selected_candidate() {
        let mut session = kinou();
        next(&mut session);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
        // 選んで確定した候補が、直前の文に入る。
        assert_eq!(context_seen(&mut session, "ka"), "機能");
    }

    #[test]
    fn character_commits_the_selected_candidate_and_starts_the_next_reading() {
        let mut session = kinou();
        next(&mut session);
        next(&mut session);
        assert_eq!(
            press(&mut session, Key::Char('g')),
            Response {
                commit: "帰納".to_string(),
                ..shown("ｇ", 1)
            }
        );
    }

    #[test]
    fn escape_and_backspace_close_the_candidates_and_return_to_the_reading() {
        for key in [Key::Escape, Key::Backspace] {
            let mut session = kinou();
            next(&mut session);
            next(&mut session);
            assert_eq!(press(&mut session, key), shown("きのう", 3), "{key:?}");
            // 変換し直すと、先頭の候補に戻り、候補を作り直す。
            let mut model = kinou_model();
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                converted("昨日")
            );
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                listed(&KINOU, 1)
            );
            assert_eq!(model.list_calls.len(), 1);
        }
    }

    #[test]
    fn commit_commits_the_selected_candidate() {
        let mut session = kinou();
        next(&mut session);
        assert_eq!(session.commit(), committed("機能"));
        assert_eq!(session.commit(), shown("", 0));
    }

    #[test]
    fn command_keys_keep_the_listed_candidates() {
        let mut session = kinou();
        next(&mut session);
        let unhandled = Response {
            handled: false,
            ..listed(&KINOU, 1)
        };
        assert_eq!(
            send(&mut session, with(Key::Char('v'), |m| m.command = true)),
            unhandled
        );
        assert_eq!(next(&mut session), listed(&KINOU, 2));
    }

    #[test]
    fn keys_that_do_nothing_keep_the_listed_candidates() {
        let mut session = kinou();
        next(&mut session);
        assert_eq!(press(&mut session, Key::Other), listed(&KINOU, 1));
        let event = with(Key::Left, |m| m.control = true);
        assert_eq!(send(&mut session, event), listed(&KINOU, 1));
    }

    #[test]
    fn arrows_close_the_candidate_list_even_with_one_segment() {
        for key in [Key::Left, Key::Right] {
            let mut session = kinou();
            next(&mut session);
            // 一覧は消えて、選んだ候補は残る。
            assert_eq!(press(&mut session, key), converted("機能"), "{key:?}");
            // もう一度 space を押すと、一覧を作り直さずに、次の候補を選ぶ。
            let mut model = kinou_model();
            assert_eq!(
                session.handle_key(KeyEvent::plain(Key::Space), &mut model),
                listed(&KINOU, 2)
            );
            assert!(model.list_calls.is_empty());
        }
    }

    const KIKAKU: [&str; 3] = ["新しい", "企画の", "資料"];
    const KIKAKU_LIST: [&str; 4] = ["企画の", "規格の", "きかくの", "キカクノ"];

    /// 「あたらしいきかくのしりょう」を「新しい企画の資料」に変換する test 用の model。候補は、文節の読みごとに返す。
    fn kikaku_model() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        words(&[
            ("あたらしい", "新しい"),
            ("きかく", "企画"),
            ("しりょう", "資料"),
        ])
        .listing_for("あたらしい", &["新しい", "新らしい"])
        .listing_for("きかくの", &["企画の", "規格の"])
        .listing_for("しりょう", &["資料", "史料"])
    }

    /// 「あたらしいきかくのしりょう」を打って、3 つの文節に変換した状態。
    fn kikaku() -> Typing {
        let mut session = typed("atarasiikikakunosiryou");
        let mut model = kikaku_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&KIKAKU, 0)
        );
        // 変換は、読みの全体を 1 回だけ model に渡す。
        assert_eq!(
            model.calls,
            [(String::new(), "あたらしいきかくのしりょう".to_owned())]
        );
        session
    }

    fn shifted(key: Key) -> KeyEvent {
        with(key, |m| m.shift = true)
    }

    #[test]
    fn right_arrow_selects_the_next_segment_and_returns_to_the_first() {
        let mut session = kikaku();
        for focus in [1, 2, 0, 1] {
            assert_eq!(press(&mut session, Key::Right), segmented(&KIKAKU, focus));
        }
    }

    #[test]
    fn left_arrow_selects_the_previous_segment_and_returns_to_the_last() {
        let mut session = kikaku();
        for focus in [2, 1, 0, 2] {
            assert_eq!(press(&mut session, Key::Left), segmented(&KIKAKU, focus));
        }
    }

    #[test]
    fn space_lists_the_candidates_of_the_selected_segment_only() {
        let mut session = kikaku();
        press(&mut session, Key::Right);
        let mut model = kikaku_model();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented_list(&["新しい", "規格の", "資料"], 1, &KIKAKU_LIST, 1)
        );
        // 候補は、左にある表記を直前の文の後ろに足して、文節の読みから作る。
        assert_eq!(
            model.list_calls,
            [("新しい".to_owned(), "きかくの".to_owned(), CANDIDATE_COUNT)]
        );
        // 左に表記があるので、何も渡さずに変換した表記も、一覧に入れる。
        assert_eq!(model.calls, [(String::new(), "きかくの".to_owned())]);
        assert_eq!(
            session.handle_key(shifted(Key::Space), &mut model),
            segmented_list(&KIKAKU, 1, &KIKAKU_LIST, 0)
        );
    }

    #[test]
    fn candidates_of_a_segment_use_the_context_and_the_selected_candidates_on_the_left() {
        let mut session = with_context();
        type_keys(&mut session, "atarasiikikakunosiryou");
        let mut model = kikaku_model();
        let mut key = |event| session.handle_key(event, &mut model);
        key(KeyEvent::plain(Key::Space));
        // 先頭の文節を「新らしい」、次の文節を「規格の」にしてから、末尾の文節の候補を作る。
        key(KeyEvent::plain(Key::Space));
        key(KeyEvent::plain(Key::Right));
        key(KeyEvent::plain(Key::Space));
        key(KeyEvent::plain(Key::Right));
        assert_eq!(
            key(KeyEvent::plain(Key::Space)),
            segmented_list(
                &["新らしい", "規格の", "史料"],
                2,
                &["資料", "史料", "しりょう", "シリョウ"],
                1
            )
        );
        let contexts: Vec<&str> = model
            .list_calls
            .iter()
            .map(|(context, _, _)| context.as_str())
            .collect();
        assert_eq!(
            contexts,
            [
                "昨日の会議で",
                "昨日の会議で新らしい",
                "昨日の会議で新らしい規格の"
            ]
        );
    }

    #[test]
    fn arrows_close_the_candidate_list_and_keep_the_selected_candidate() {
        let mut session = kikaku();
        let mut model = kikaku_model();
        let mut key = |key| session.handle_key(KeyEvent::plain(key), &mut model);
        key(Key::Right);
        key(Key::Space);
        let changed = ["新しい", "規格の", "資料"];
        assert_eq!(key(Key::Right), segmented(&changed, 2));
        assert_eq!(key(Key::Left), segmented(&changed, 1));
        // 戻った文節で space を押すと、一覧をもう一度表示して、選んでいた候補の次の候補を選ぶ。
        assert_eq!(
            key(Key::Space),
            segmented_list(&["新しい", "きかくの", "資料"], 1, &KIKAKU_LIST, 2)
        );
        assert_eq!(model.list_calls.len(), 1);
    }

    #[test]
    fn enter_and_character_commit_every_segment() {
        let mut session = kikaku();
        press(&mut session, Key::Right);
        session.handle_key(KeyEvent::plain(Key::Space), &mut kikaku_model());
        assert_eq!(
            press(&mut session, Key::Enter),
            committed("新しい規格の資料")
        );
        assert_eq!(context_seen(&mut session, "ka"), "新しい規格の資料");

        let mut session = kikaku();
        press(&mut session, Key::Left);
        // 確定した文節の「きかくの」が、次の読みの予測の候補になる。
        assert_eq!(
            press(&mut session, Key::Char('k')),
            Response {
                commit: "新しい企画の資料".to_string(),
                ..predicting("ｋ", 1, &["企画の"])
            }
        );

        let mut session = kikaku();
        press(&mut session, Key::Right);
        assert_eq!(session.commit(), committed("新しい企画の資料"));
    }

    const ISHA: &[(&str, &str)] = &[
        ("きょうはいしゃに", "今日歯医者に"),
        ("きょうは", "今日は"),
        ("いしゃに", "医者に"),
        ("いく", "行く"),
    ];

    /// 「きょうはいしゃにいく」を打って、「今日歯医者に|行く」に変換した状態。
    fn isha() -> Typing {
        let mut session = typed("kyouhaishaniiku");
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut words(ISHA)),
            segmented(&["今日歯医者に", "行く"], 0)
        );
        session
    }

    #[test]
    fn shifted_left_arrow_shortens_the_segment_and_converts_the_rest_again() {
        let mut session = isha();
        let mut model = words(ISHA);
        let mut shorten = || session.handle_key(shifted(Key::Left), &mut model);
        assert_eq!(shorten(), segmented(&["今日はいしゃ", "に", "行く"], 0));
        assert_eq!(shorten(), segmented(&["今日はいし", "ゃに", "行く"], 0));
        assert_eq!(shorten(), segmented(&["今日はい", "しゃに", "行く"], 0));
        assert_eq!(shorten(), segmented(&["今日は", "医者に", "行く"], 0));
        // 長さを変えた文節の読みを変換してから、右に残った読みを、左の表記を直前の文に足して変換する。
        let call = |context: &str, reading: &str| (context.to_owned(), reading.to_owned());
        assert_eq!(
            model.calls,
            [
                call("", "きょうはいしゃ"),
                call("今日はいしゃ", "にいく"),
                call("", "きょうはいし"),
                call("今日はいし", "ゃにいく"),
                call("", "きょうはい"),
                call("今日はい", "しゃにいく"),
                call("", "きょうは"),
                call("今日は", "いしゃにいく"),
            ]
        );
    }

    #[test]
    fn shifted_right_arrow_lengthens_the_segment_and_converts_the_rest_again() {
        let mut session = isha();
        let mut model = words(ISHA);
        let mut key = |event| session.handle_key(event, &mut model);
        for _ in 0..4 {
            key(shifted(Key::Left));
        }
        assert_eq!(
            key(shifted(Key::Right)),
            segmented(&["今日はい", "しゃに", "行く"], 0)
        );
        // 右の読みをすべて取ると、文節は 1 つになる。
        for _ in 0..6 {
            key(shifted(Key::Right));
        }
        assert_eq!(key(shifted(Key::Right)), converted("今日歯医者に行く"));
    }

    #[test]
    fn resizing_keeps_the_segments_on_the_left() {
        let mut session = with_context();
        type_keys(&mut session, "atarasiikikakunosiryou");
        let mut model = kikaku_model();
        let mut key = |event| session.handle_key(event, &mut model);
        key(KeyEvent::plain(Key::Space));
        key(KeyEvent::plain(Key::Space));
        key(KeyEvent::plain(Key::Right));
        // 長さを変えた文節が、選ばれたままである。左の文節は、選んだ候補のままである。
        assert_eq!(
            key(shifted(Key::Right)),
            segmented(&["新らしい", "企画のし", "りょう"], 1)
        );
        assert_eq!(
            key(shifted(Key::Left)),
            segmented(&["新らしい", "企画の", "資料"], 1)
        );
        let call = |context: &str, reading: &str| (context.to_owned(), reading.to_owned());
        // 候補の一覧を作るときに、直前の文を渡さない変換を、1 回行う。
        assert_eq!(model.calls[1], call("", "あたらしい"));
        assert_eq!(
            model.calls[2..],
            [
                call("昨日の会議で新らしい", "きかくのし"),
                call("昨日の会議で新らしい企画のし", "りょう"),
                call("昨日の会議で新らしい", "きかくの"),
                call("昨日の会議で新らしい企画の", "しりょう"),
            ]
        );
    }

    #[test]
    fn resizing_closes_the_candidate_list_and_makes_the_candidates_again() {
        let mut session = kikaku();
        let mut model = kikaku_model();
        let mut key = |event| session.handle_key(event, &mut model);
        key(KeyEvent::plain(Key::Right));
        key(KeyEvent::plain(Key::Space));
        assert_eq!(
            key(shifted(Key::Left)),
            segmented(&["新しい", "企画", "の", "資料"], 1)
        );
        assert_eq!(
            key(shifted(Key::Right)),
            segmented(&["新しい", "企画の", "資料"], 1)
        );
        // 変換し直した文節では、候補の一覧を作り直す。
        assert_eq!(
            key(KeyEvent::plain(Key::Space)),
            segmented_list(&["新しい", "規格の", "資料"], 1, &KIKAKU_LIST, 1)
        );
        assert_eq!(model.list_calls.len(), 2);
    }

    #[test]
    fn segment_at_the_length_limit_is_not_resized() {
        // 読みが 1 文字の文節は、短くならない。
        let mut session = typed("ka");
        let mut model = katakana();
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            session.handle_key(shifted(Key::Left), &mut model),
            converted("カ")
        );
        // 末尾の文節は、長くならない。
        assert_eq!(
            session.handle_key(shifted(Key::Right), &mut model),
            converted("カ")
        );
        assert_eq!(model.calls.len(), 1);

        let mut session = kikaku();
        press(&mut session, Key::Left);
        let mut model = kikaku_model();
        assert_eq!(
            session.handle_key(shifted(Key::Right), &mut model),
            segmented(&KIKAKU, 2)
        );
        assert!(model.calls.is_empty());
    }

    #[test]
    fn resizing_at_the_length_limit_closes_the_candidate_list() {
        let mut session = kinou();
        next(&mut session);
        // 選んだ候補は残る。
        assert_eq!(send(&mut session, shifted(Key::Right)), converted("機能"));
    }

    #[test]
    fn shortening_the_last_segment_makes_a_new_segment() {
        let mut session = converting();
        let mut model = katakana();
        assert_eq!(
            session.handle_key(shifted(Key::Left), &mut model),
            segmented(&["キョ", "ウ"], 0)
        );
        assert_eq!(
            session.handle_key(shifted(Key::Left), &mut model),
            segmented(&["キ", "ョウ"], 0)
        );
        assert_eq!(
            press(&mut session, Key::Right),
            segmented(&["キ", "ョウ"], 1)
        );
        assert_eq!(
            session.handle_key(shifted(Key::Left), &mut model),
            segmented(&["キ", "ョ", "ウ"], 1)
        );
    }

    #[test]
    fn escape_returns_to_the_reading_after_moving_and_resizing() {
        let mut session = isha();
        let mut model = words(ISHA);
        session.handle_key(shifted(Key::Left), &mut model);
        session.handle_key(KeyEvent::plain(Key::Right), &mut model);
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            press(&mut session, Key::Escape),
            shown("きょうはいしゃにいく", 10)
        );
        // 変換し直すと、最初の文節に戻る。
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            segmented(&["今日歯医者に", "行く"], 0)
        );
    }

    #[test]
    fn shifted_arrows_do_nothing_while_typing() {
        let mut session = typed("kyou");
        let mut model = katakana();
        for key in [Key::Left, Key::Right] {
            assert_eq!(
                session.handle_key(shifted(key), &mut model),
                shown("きょう", 3)
            );
        }
        assert!(model.calls.is_empty());
    }

    #[test]
    fn reading_with_one_candidate_lists_only_that_candidate() {
        let mut session = typed("!");
        let mut model = kinou_model();
        let mut space = || session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(space(), converted("！"));
        assert_eq!(space(), listed(&["！"], 0));
        assert_eq!(space(), listed(&["！"], 0));
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn long_mark_key_lists_the_wave_and_the_hyphens() {
        let mut session = Typing::new();
        let mut model = kinou_model();
        // 選んだ記号は覚えないので、並びは変わらない。
        for (spaces, mark) in [
            (2, "〜"),
            (3, "-"),
            (4, "−"),
            (5, "—"),
            (6, "ー"),
            (2, "〜"),
        ] {
            assert_eq!(
                convert_keys(&mut session, &mut model, "-", 1),
                converted("ー")
            );
            let mut response = Response::default();
            for _ in 1..spaces {
                response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
            }
            assert_eq!(response.preedit, mark);
            assert_eq!(
                rows(&response),
                [
                    ("ー", "長音"),
                    ("〜", "波線"),
                    ("-", "半角ハイフン"),
                    ("−", "全角ハイフン"),
                    ("—", "ダッシュ"),
                ]
            );
            assert_eq!(press(&mut session, Key::Enter), committed(mark));
        }
        assert!(model.calls.is_empty());
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn wave_candidate_is_second_and_is_not_learned() {
        let mut session = Typing::new();
        let mut model = words(&[]).listing(&["いいですねー", "良いですねー"]);
        for _ in 0..2 {
            assert_eq!(
                convert_keys(&mut session, &mut model, "iidesune-", 1),
                converted("いいですねー")
            );
            let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
            assert_eq!(response.preedit, "いいですね〜");
            assert_eq!(rows(&response)[1], ("いいですね〜", "波線"));
            assert_eq!(press(&mut session, Key::Enter), committed("いいですね〜"));
        }
        // ほかの語の「ー」も、波線にしない。
        assert_eq!(
            convert_keys(&mut session, &mut model, "soudane-", 1),
            converted("そうだねー")
        );
    }

    #[test]
    fn long_mark_separated_from_the_word_lists_the_marks_and_is_not_learned() {
        let mut session = Typing::new();
        let mut model = words(&[]);
        for _ in 0..2 {
            convert_keys(&mut session, &mut model, "iidesune-", 1);
            assert_eq!(
                session.handle_key(shifted(Key::Left), &mut model),
                segmented(&["いいですね", "ー"], 0)
            );
            session.handle_key(KeyEvent::plain(Key::Right), &mut model);
            let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
            assert_eq!(response.preedit, "いいですね〜");
            assert_eq!(rows(&response).len(), 5);
            assert_eq!(press(&mut session, Key::Enter), committed("いいですね〜"));
        }
    }

    #[test]
    fn converted_number_lists_the_fullwidth_surface_as_the_last_candidate() {
        let mut session = typed("3.5");
        let mut model = kinou_model();
        let mut space = || session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(space(), converted("3.5"));
        let second = space();
        assert_eq!(rows(&second), [("3.5", ""), ("３．５", "全角")]);
        assert_eq!(second.preedit, "３．５");
        assert_eq!(second.candidate, Some(1));
        // 末尾の候補の次は、先頭の候補である。
        assert_eq!(space().preedit, "3.5");
        assert_eq!(space().preedit, "３．５");
        // かなの無い読みは、model に渡さない。
        assert!(model.list_calls.is_empty());
        assert_eq!(press(&mut session, Key::Enter), committed("３．５"));
    }

    #[test]
    fn fullwidth_candidate_is_one_shifted_space_away_from_the_first() {
        let mut session = typed("100enn");
        let mut model = words(&[("えん", "円")]).listing(&["100円", "百円"]);
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("100円")
        );
        let last = session.handle_key(with(Key::Space, |m| m.shift = true), &mut model);
        assert_eq!(
            rows(&last),
            [
                ("100円", ""),
                ("100えん", ""),
                ("100エン", ""),
                ("１００円", "全角")
            ]
        );
        assert_eq!(last.preedit, "１００円");
    }

    #[test]
    fn candidates_without_a_model_are_hiragana_and_katakana() {
        let mut session = typed("kyou");
        assert_eq!(press(&mut session, Key::Space), converted("きょう"));
        assert_eq!(
            press(&mut session, Key::Space),
            listed(&["きょう", "キョウ"], 1)
        );
        assert_eq!(
            press(&mut session, Key::Space),
            listed(&["きょう", "キョウ"], 0)
        );
    }

    #[test]
    fn candidates_model_error_leaves_the_first_surface_and_kana() {
        let mut session = typed("kinou");
        let mut model = words(&[("きのう", "昨日")]).failing_to_list();
        let mut space = || session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(space(), converted("昨日"));
        assert_eq!(space(), listed(&["昨日", "きのう", "キノウ"], 1));
    }

    #[test]
    fn converting_command_keys_pass_to_the_app_and_keep_the_surface() {
        let mut session = converting();
        let unhandled = Response {
            handled: false,
            ..converted("キョウ")
        };
        for key in SPECIAL_KEYS.into_iter().chain([Key::Char('v')]) {
            assert_eq!(
                send(&mut session, with(key, |m| m.command = true)),
                unhandled
            );
        }
        assert_eq!(press(&mut session, Key::Enter), committed("キョウ"));
    }

    #[test]
    fn commit_while_converting_commits_the_surface() {
        let mut session = converting();
        assert_eq!(session.commit(), committed("キョウ"));
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    /// 読みを打って、space で変換する。model が受け取った直前の文を返す。
    fn context_seen(session: &mut Typing, keys: &str) -> String {
        type_keys(session, keys);
        let mut model = katakana();
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        let (context, _) = model.calls.pop().expect("model に読みが渡っていない");
        press(session, Key::Escape);
        press(session, Key::Escape);
        context
    }

    /// 「きのうの」「かいぎで」を、変換して確定した状態。
    fn with_context() -> Typing {
        let mut session = Typing::new();
        let mut model = words(&[("きのうの", "昨日の"), ("かいぎで", "会議で")]);
        type_keys(&mut session, "kinouno");
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        press(&mut session, Key::Enter);
        type_keys(&mut session, "kaigide");
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        // 変換中に次の文字を打って確定した表記も、直前の文に入る。
        assert_eq!(press(&mut session, Key::Char('a')).commit, "会議で");
        press(&mut session, Key::Escape);
        session
    }

    #[test]
    fn context_is_empty_at_first() {
        assert_eq!(context_seen(&mut Typing::new(), "ka"), "");
    }

    #[test]
    fn context_joins_the_committed_text_in_order() {
        let mut session = with_context();
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
        // 変換を取り消した読みと、取り消した入力は、直前の文に入らない。
        assert_eq!(context_seen(&mut session, "ki"), "昨日の会議で");
        // enter でそのまま確定した読みも、直前の文に入る。
        type_keys(&mut session, "hanasiTA1,");
        press(&mut session, Key::Enter);
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議ではなしTA1,");
    }

    #[test]
    fn context_keeps_only_the_last_characters() {
        let mut session = Typing::new();
        for _ in 0..CONTEXT_CHARS {
            type_keys(&mut session, "a");
            press(&mut session, Key::Enter);
        }
        type_keys(&mut session, "ka");
        press(&mut session, Key::Enter);
        let expected = format!("{}か", "あ".repeat(CONTEXT_CHARS - 1));
        assert_eq!(context_seen(&mut session, "ki"), expected);
    }

    #[test]
    fn context_backspace_passed_to_the_app_removes_the_last_character() {
        let mut session = with_context();
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議");
        for _ in 0..3 {
            press(&mut session, Key::Backspace);
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日");
        for _ in 0..5 {
            press(&mut session, Key::Backspace);
        }
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn context_backspace_inside_the_reading_does_not_change_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kaki");
        press(&mut session, Key::Backspace);
        press(&mut session, Key::Backspace);
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議");
    }

    #[test]
    fn context_enter_and_space_passed_to_the_app_keep_the_context() {
        let mut session = with_context();
        for event in [
            KeyEvent::plain(Key::Enter),
            KeyEvent::plain(Key::Space),
            with(Key::Enter, |m| m.shift = true),
            with(Key::Space, |m| m.shift = true),
        ] {
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
    }

    #[test]
    fn context_other_keys_passed_to_the_app_empty_the_context() {
        for event in [
            KeyEvent::plain(Key::Left),
            KeyEvent::plain(Key::Right),
            KeyEvent::plain(Key::Escape),
            KeyEvent::plain(Key::Other),
            KeyEvent::plain(Key::Char('å')),
            with(Key::Left, |m| m.shift = true),
            with(Key::Backspace, |m| m.option = true),
            with(Key::Backspace, |m| m.control = true),
            with(Key::Enter, |m| m.control = true),
            with(Key::Space, |m| m.option = true),
            with(Key::Char('h'), |m| m.control = true),
            with(Key::Char('v'), |m| m.command = true),
            with(Key::Char('z'), |m| m.command = true),
            with(Key::Enter, |m| m.command = true),
            with(Key::Backspace, |m| m.command = true),
        ] {
            let mut session = with_context();
            assert_eq!(send(&mut session, event), Response::default(), "{event:?}");
            assert_eq!(context_seen(&mut session, "ka"), "", "{event:?}");
        }
    }

    #[test]
    fn context_command_key_while_typing_empties_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "ki");
        send(&mut session, with(Key::Char('z'), |m| m.command = true));
        press(&mut session, Key::Escape);
        press(&mut session, Key::Escape);
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn context_keys_handled_while_typing_keep_the_context() {
        let mut session = with_context();
        type_keys(&mut session, "kaki");
        for key in [
            Key::Left,
            Key::Right,
            Key::Backspace,
            Key::Other,
            Key::Escape,
        ] {
            press(&mut session, key);
        }
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
    }

    #[test]
    fn commit_keeps_the_context() {
        let mut session = with_context();
        assert_eq!(session.commit(), shown("", 0));
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
        // 続けて呼ばれても、直前の文は変わらない。
        session.commit();
        session.commit();
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");
    }

    #[test]
    fn commit_adds_the_committed_text_to_the_context() {
        // 入力中に呼ばれて確定した読みは、直前の文に入る。
        let mut session = with_context();
        type_keys(&mut session, "ki");
        assert_eq!(session.commit().commit, "き");
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議でき");

        // 変換中に呼ばれて確定した表記も、直前の文に入る。
        let mut session = with_context();
        type_keys(&mut session, "ki");
        session.handle_key(KeyEvent::plain(Key::Space), &mut katakana());
        assert_eq!(session.commit().commit, "キ");
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議でキ");
    }

    #[test]
    fn commit_keeps_only_the_last_characters_of_the_context() {
        let mut session = Typing::new();
        for _ in 0..CONTEXT_CHARS + 3 {
            type_keys(&mut session, "a");
            session.commit();
        }
        assert_eq!(context_seen(&mut session, "ki"), "あ".repeat(CONTEXT_CHARS));
    }

    #[test]
    fn late_commit_is_learned_without_changing_the_context() {
        let dir = crate::store::testing::TempDir::new();
        let mut session = Typing {
            learning: Learning::open(&dir.0, 1_800_000_000),
            ..Typing::default()
        };
        let mut late = Session::new();
        std::mem::swap(&mut session.session, &mut late);
        // 前の入力先で「かいぎ」を打ちかけて、次の入力先で「Secret99」を確定した後に、前の入力先の確定が来る。
        for c in "kaigi".chars() {
            let event = KeyEvent::plain(Key::Char(c));
            late.handle_key(
                event,
                &mut NoModel,
                &mut session.context,
                &mut session.learning,
            );
        }
        type_keys(&mut session, "Secret99");
        press(&mut session, Key::Enter);
        let response = late.commit_late(&mut NoModel, &mut session.learning);
        assert_eq!(response, committed("かいぎ"));
        assert_eq!(session.context.as_str(), "Secret99");
        // 次の入力先の backspace は、「かいぎ」を消した key と数えない。
        press(&mut session, Key::Backspace);
        type_keys(&mut session, "desu");
        press(&mut session, Key::Enter);
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            "C\t1800000000\t\tかいぎ\t\t\tかいぎ\nC\t1800000000\t\tです\t\t\tです\n"
        );
        // 「かいぎ」は、予測の候補になる。
        assert_eq!(
            type_keys(&mut session, "ka").candidates,
            [Candidate::described("かいぎ", "")]
        );
    }

    #[test]
    fn clear_context_empties_the_context() {
        let mut session = with_context();
        session.context.clear();
        assert_eq!(context_seen(&mut session, "ka"), "");
        // 空にした後に確定した文字は、直前の文に入る。
        type_keys(&mut session, "ki");
        press(&mut session, Key::Enter);
        assert_eq!(context_seen(&mut session, "ka"), "き");
    }

    #[test]
    fn clear_context_keeps_the_reading_and_the_conversion() {
        // 入力中に呼ばれても、読みは変わらない。
        let mut session = with_context();
        type_keys(&mut session, "ki");
        session.context.clear();
        assert_eq!(press(&mut session, Key::Enter), committed("き"));

        // 変換中に呼ばれても、表記は変わらない。
        let mut session = with_context();
        type_keys(&mut session, "ki");
        session.handle_key(KeyEvent::plain(Key::Space), &mut katakana());
        session.context.clear();
        assert_eq!(press(&mut session, Key::Enter), committed("キ"));
        assert_eq!(context_seen(&mut session, "ka"), "キ");
    }

    /// 入力先の app `app` で、「かき」を確定した状態。
    fn committed_in(app: &str) -> Typing {
        let mut session = Typing::new();
        session.context.read(app, None);
        type_keys(&mut session, "kaki");
        assert_eq!(press(&mut session, Key::Enter).commit, "かき");
        session
    }

    /// 入力先の app `app` が、「かき」を cursor の左の文字として返したことがある状態。
    fn reliable(app: &str) -> Typing {
        let mut session = committed_in(app);
        session.context.read(app, Some("かき"));
        session
    }

    #[test]
    fn left_text_is_not_used_before_the_app_returns_the_committed_text() {
        let mut session = Typing::new();
        session.context.read("app", Some("時刻が"));
        assert_eq!(context_seen(&mut session, "ka"), "");

        // 確定した表記と違う文字を返した app の文字は、使わない。
        let mut session = committed_in("app");
        session.context.read("app", Some("時刻が"));
        assert_eq!(context_seen(&mut session, "ka"), "かき");
    }

    #[test]
    fn left_text_is_used_after_the_app_returned_the_last_committed_text() {
        let mut session = committed_in("app");
        session.context.read("app", Some("前の文かき"));
        assert_eq!(context_seen(&mut session, "ka"), "前の文かき");

        // cursor を動かした後は、動かした先の文字を使う。
        session.context.read("app", Some("時刻が"));
        assert_eq!(context_seen(&mut session, "ka"), "時刻が");
    }

    #[test]
    fn left_text_is_used_after_the_front_app_changed() {
        let mut session = committed_in("app");
        // 別の app に移って戻った後の、最初の入力である。
        session.context.clear();
        session.context.read("app", Some("かき"));
        assert_eq!(context_seen(&mut session, "ka"), "かき");

        let mut session = reliable("app");
        session.context.clear();
        session.context.read("app", Some("変換の"));
        assert_eq!(context_seen(&mut session, "ka"), "変換の");
    }

    #[test]
    fn left_text_is_checked_for_each_app() {
        let mut session = reliable("app");
        session.context.read("other", Some("時刻が"));
        assert_eq!(context_seen(&mut session, "ka"), "かき");
        // 確かめた app の文字は、ほかの app に移った後も使う。
        session.context.read("app", Some("時刻が"));
        assert_eq!(context_seen(&mut session, "ka"), "時刻が");
    }

    #[test]
    fn left_text_is_checked_against_two_or_more_characters() {
        let mut session = Typing::new();
        session.context.read("app", None);
        type_keys(&mut session, "ki");
        assert_eq!(press(&mut session, Key::Enter).commit, "き");
        session.context.read("app", Some("前の文き"));
        assert_eq!(context_seen(&mut session, "ka"), "き");
    }

    #[test]
    fn left_text_is_checked_without_the_blanks_and_line_breaks_after_the_committed_text() {
        for left in ["かき ", "かき\n", "かき　\r\n  ", "前の文\nかき\t"] {
            let mut session = committed_in("app");
            session.context.read("app", Some(left));
            session.context.read("app", Some("時刻が"));
            assert_eq!(context_seen(&mut session, "ka"), "時刻が", "{left:?}");
        }
    }

    #[test]
    fn left_text_missing_or_blank_falls_back_to_the_committed_text() {
        for left in [None, Some(""), Some(" "), Some("\n"), Some(" \r\n\t　")] {
            let mut session = reliable("app");
            session.context.read("app", left);
            assert_eq!(context_seen(&mut session, "ka"), "かき", "{left:?}");
        }
    }

    #[test]
    fn left_text_loses_line_breaks_and_the_blanks_next_to_them() {
        let cases = [
            ("電話を\n", "電話を"),
            ("電話を\n今すぐ", "電話を今すぐ"),
            ("電話を  \n\t　今すぐ", "電話を今すぐ"),
            ("電話を\r\n今すぐ", "電話を今すぐ"),
            (
                "電話を\u{2028}今\u{2029}す\u{85}ぐ\u{b}\u{c}",
                "電話を今すぐ",
            ),
            ("\n\n電話を\n\n\n今すぐ\n\n", "電話を今すぐ"),
            // 行の中の空白は残る。末尾の空白は除く。
            ("USB の", "USB の"),
            ("USB ", "USB"),
            ("USB\t　 ", "USB"),
            ("  USB", "  USB"),
        ];
        for (left, expected) in cases {
            let mut session = reliable("app");
            session.context.read("app", Some(left));
            assert_eq!(context_seen(&mut session, "ka"), expected, "{left:?}");
        }
    }

    #[test]
    fn left_text_keeps_only_the_last_characters() {
        let mut session = reliable("app");
        let left = format!("{}\n{}", "前".repeat(30), "後".repeat(CONTEXT_CHARS - 1));
        session.context.read("app", Some(&left));
        let expected = format!("前{}", "後".repeat(CONTEXT_CHARS - 1));
        assert_eq!(context_seen(&mut session, "ka"), expected);
    }

    #[test]
    fn left_text_is_followed_by_the_text_committed_while_typing_goes_on() {
        // 変換中に次の文字を打つと、入力先に聞かずに、次の読みが始まる。
        let mut session = reliable("app");
        session.context.read("app", Some("時刻が "));
        let mut model = words(&[("せいかくに", "正確に")]);
        type_keys(&mut session, "seikakuni");
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(press(&mut session, Key::Char('a')).commit, "正確に");
        press(&mut session, Key::Escape);
        assert_eq!(context_seen(&mut session, "ka"), "時刻が 正確に");
    }

    #[test]
    fn left_text_is_dropped_when_a_key_is_passed_to_the_app() {
        // 入力先に渡した key の後は、cursor の左の文字が変わっている。次に聞くまでは、確定した表記をつないだ文字を使う。
        let mut session = reliable("app");
        session.context.read("app", Some("時刻が"));
        press(&mut session, Key::Backspace);
        assert_eq!(context_seen(&mut session, "ka"), "か");

        let mut session = reliable("app");
        session.context.read("app", Some("時刻が"));
        press(&mut session, Key::Space);
        assert_eq!(context_seen(&mut session, "ka"), "かき");

        let mut session = reliable("app");
        session.context.read("app", Some("時刻が"));
        press(&mut session, Key::Left);
        assert_eq!(context_seen(&mut session, "ka"), "");
    }

    #[test]
    fn left_text_does_not_change_the_committed_text() {
        // 入力先から読んだ文字を使った後に、文字を返さない欄に移る。
        let mut session = reliable("app");
        session.context.read("app", Some("時刻が"));
        type_keys(&mut session, "ki");
        assert_eq!(press(&mut session, Key::Enter).commit, "き");
        session.context.read("app", None);
        assert_eq!(context_seen(&mut session, "ka"), "かきき");
    }

    #[test]
    fn starts_input_is_true_only_for_a_character_that_starts_a_reading() {
        let plain = |key| KeyEvent::plain(key);
        let session = Typing::new();
        assert!(session.session.starts_input(plain(Key::Char('k'))));
        assert!(session.session.starts_input(plain(Key::Char('1'))));
        assert!(
            session
                .session
                .starts_input(with(Key::Char('K'), |m| m.shift = true))
        );
        // 入力先の app に渡す key では、聞かない。
        for key in SPECIAL_KEYS {
            assert!(!session.session.starts_input(plain(key)), "{key:?}");
        }
        assert!(
            !session
                .session
                .starts_input(with(Key::Char('v'), |m| m.command = true))
        );
        assert!(
            !session
                .session
                .starts_input(with(Key::Char('a'), |m| m.control = true))
        );

        // 入力中と変換中は、聞かない。入力中の文字があると、入力先が返す位置が app ごとに違う。
        let mut session = typed("ka");
        assert!(!session.session.starts_input(plain(Key::Char('k'))));
        press(&mut session, Key::Space);
        assert!(!session.session.starts_input(plain(Key::Char('k'))));
        press(&mut session, Key::Enter);
        assert!(session.session.starts_input(plain(Key::Char('k'))));
    }

    #[test]
    fn starts_input_is_false_while_a_prediction_is_chosen() {
        let mut session = Typing::new();
        type_keys(&mut session, "arigatou");
        press(&mut session, Key::Enter);
        type_keys(&mut session, "ari");
        assert!(press(&mut session, Key::Tab).candidate.is_some());
        assert!(
            !session
                .session
                .starts_input(KeyEvent::plain(Key::Char('k')))
        );
    }

    #[test]
    fn context_stays_when_the_session_is_made_again() {
        // 入力ソースを切り替えて戻すと、入力の状態は作り直される。直前の文は残る。
        let mut session = with_context();
        session.commit();
        session.reopen();
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議で");

        // 入力中に切り替えて確定した読みも、作り直した後の直前の文に入っている。
        type_keys(&mut session, "ki");
        assert_eq!(session.commit().commit, "き");
        session.reopen();
        assert_eq!(context_seen(&mut session, "ka"), "昨日の会議でき");
    }

    #[test]
    fn sessions_given_the_same_context_share_the_committed_text() {
        let mut context = Context::new();
        let mut learning = Learning::new();
        let mut first = Session::new();
        let mut second = Session::new();
        let mut press = |session: &mut Session, key, model: &mut dyn Model| {
            session.handle_key(KeyEvent::plain(key), model, &mut context, &mut learning)
        };
        press(&mut first, Key::Char('a'), &mut NoModel);
        press(&mut first, Key::Enter, &mut NoModel);

        let mut model = katakana();
        press(&mut second, Key::Char('i'), &mut model);
        press(&mut second, Key::Space, &mut model);
        assert_eq!(model.calls, [("あ".to_owned(), "い".to_owned())]);
    }

    #[test]
    fn separate_contexts_do_not_share_the_committed_text() {
        let mut first = with_context();
        let mut second = Typing::new();
        assert_eq!(context_seen(&mut second, "ka"), "");
        assert_eq!(context_seen(&mut first, "ka"), "昨日の会議で");
    }

    proptest! {
        #[test]
        fn any_keys_keep_the_response_consistent(
            events in proptest::collection::vec(any_event(), 0..80)
        ) {
            let mut session = Typing::new();
            // 「か」「き」を漢字にして、文節が 2 つ以上できるようにする。
            let mut model = words(&[("か", "火"), ("き", "木")]).listing(&["一", "二", "三"]);
            let mut before = Response::default();
            for event in events {
                let response = session.handle_key(event, &mut model);
                let length = response.preedit.chars().count();
                prop_assert!(response.cursor <= length);
                if let Some(selected) = &response.selected {
                    // 変換中は、文節が 1 つ選ばれていて、cursor は、選ばれている文節の右端にある。
                    prop_assert!(selected.start < selected.end);
                    prop_assert!(selected.end <= length);
                    prop_assert_eq!(response.cursor, selected.end);
                }
                match response.candidate {
                    // 選ばれている候補が無いのは、候補の一覧を表示していないときと、入力中に予測の候補を表示しているときである。
                    None => prop_assert!(response.candidates.is_empty() || response.selected.is_none()),
                    Some(index) => {
                        // 選ばれている候補が、選ばれている文節に表示されている。
                        let selected = response.selected.clone().expect("候補を選んでいない");
                        let shown: String = response
                            .preedit
                            .chars()
                            .skip(selected.start)
                            .take(selected.len())
                            .collect();
                        prop_assert_eq!(&response.candidates[index].surface, &shown);
                    }
                }
                for (index, candidate) in response.candidates.iter().enumerate() {
                    prop_assert!(!response.candidates[..index].contains(candidate));
                }
                if !response.handled {
                    // 処理しなかった key は、表示も確定も変えない。
                    prop_assert_eq!(&response.commit, "");
                    prop_assert_eq!(&response.preedit, &before.preedit);
                    prop_assert_eq!(response.cursor, before.cursor);
                    prop_assert_eq!(&response.selected, &before.selected);
                    prop_assert_eq!(&response.candidates, &before.candidates);
                    prop_assert_eq!(response.candidate, before.candidate);
                }
                if before.preedit.is_empty() {
                    // 読みが空のときは、文字を入れる key だけを処理する。
                    prop_assert_eq!(response.handled, !response.preedit.is_empty());
                    prop_assert_eq!(&response.commit, "");
                    prop_assert_eq!(&response.selected, &None);
                } else {
                    prop_assert_eq!(response.handled, !event.modifiers.command);
                }
                if !response.commit.is_empty() {
                    prop_assert_eq!(&response.selected, &None);
                    prop_assert_eq!(
                        response.commit.chars().count(),
                        before.preedit.chars().count()
                    );
                    if before.selected.is_some() {
                        // 変換中に確定する文字は、表示されていた表記である。
                        prop_assert_eq!(&response.commit, &before.preedit);
                        prop_assert!(length <= 1);
                    } else {
                        prop_assert_eq!(length, 0);
                    }
                }
                before = response;
            }
        }

        #[test]
        fn any_keys_pass_only_the_last_committed_characters_as_the_context(
            events in proptest::collection::vec(proptest::option::weighted(0.9, any_event()), 0..80)
        ) {
            let mut session = Typing::new();
            let mut model = katakana();
            let mut committed = String::new();
            for (index, event) in events.into_iter().enumerate() {
                // `None` は、入力ソースが切り替わるときである。表示されている文字を確定して、入力の状態を作り直す。
                let response = match event {
                    Some(event) => session.handle_key(event, &mut model),
                    None => {
                        let response = session.commit();
                        session.reopen();
                        response
                    }
                };
                committed.push_str(&response.commit);
                if index % 17 == 16 {
                    // 前面の app が変わったときである。
                    session.context.clear();
                }
            }
            for (context, reading) in &model.calls {
                prop_assert!(context.chars().count() <= CONTEXT_CHARS);
                prop_assert!(!reading.is_empty());
                // 直前の文は、確定した文字の中に、同じ順番で並んでいる。
                let mut rest = committed.chars();
                prop_assert!(context.chars().all(|c| rest.any(|d| d == c)));
            }
        }

        #[test]
        fn any_left_text_passes_only_the_last_characters_without_line_breaks_at_the_end(
            lefts in proptest::collection::vec(proptest::option::of("[あ-お a\\n\\r\\t　]{0,60}"), 1..12),
            keys in "(ka|si|su|te|no|a|i){1,4}",
        ) {
            let mut session = reliable("app");
            for left in &lefts {
                session.context.read("app", left.as_deref());
                let context = context_seen(&mut session, &keys);
                prop_assert!(context.chars().count() <= CONTEXT_CHARS);
                prop_assert!(!context.contains(['\n', '\r']));
                prop_assert!(!context.ends_with([' ', '\t', '　']));
                type_keys(&mut session, &keys);
                press(&mut session, Key::Enter);
            }
        }

        #[test]
        fn conversion_keys_keep_the_reading(
            keys in "[akstnie]{1,16}",
            operations in proptest::collection::vec(0usize..6, 0..24),
        ) {
            let mut session = Typing::new();
            let mut model = words(&[("か", "火"), ("き", "木"), ("た", "田")]).listing(&["一", "二"]);
            let reading = type_keys(&mut session, &keys);
            session.handle_key(KeyEvent::plain(Key::Space), &mut model);
            let read_before = model.calls.len();
            for operation in operations {
                let event = match operation {
                    0 => KeyEvent::plain(Key::Left),
                    1 => KeyEvent::plain(Key::Right),
                    2 => shifted(Key::Left),
                    3 => shifted(Key::Right),
                    4 => KeyEvent::plain(Key::Space),
                    _ => shifted(Key::Space),
                };
                let response = session.handle_key(event, &mut model);
                prop_assert!(response.handled);
                prop_assert_eq!(&response.commit, "");
                prop_assert!(response.selected.is_some());
            }
            // model に渡す読みは、打った読みの余分な「ん」を消した読みの一部である。
            let whole = corrected(&session.session.composition.reading());
            for (_, part) in &model.calls[read_before..] {
                prop_assert!(!part.is_empty());
                prop_assert!(whole.contains(part.as_str()));
            }
            // 文節の読みをつなぐと、変換に使った読みになる。
            let joined: String = session.session.conversion
                .as_ref()
                .expect("変換中でない")
                .segments
                .iter()
                .map(|segment| segment.reading.as_str())
                .collect();
            prop_assert_eq!(joined, whole);
            // 変換を取り消すと、変換する前の表示に戻る。
            prop_assert_eq!(press(&mut session, Key::Escape), reading);
        }

        #[test]
        fn date_candidates_are_selected_and_committed_like_other_candidates(
            keys in "(kyou|asita|asu|kinou|ototoi|asatte)",
            presses in 1usize..14,
            day in 0i32..800,
        ) {
            let today = Date::new(2026, 12, 30).map(|date| date.add_days(day));
            let mut session = typed(&keys);
            session.set_today(today);
            let mut model = katakana().listing(&["一", "二"]);
            let mut response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
            for _ in 0..presses {
                response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
                // 表示されている表記は、選ばれている候補である。
                let index = response.candidate.expect("候補を選んでいない");
                prop_assert_eq!(&response.candidates[index].surface, &response.preedit);
                prop_assert_eq!(response.selected.clone(), Some(0..response.preedit.chars().count()));
            }
            // 日付の候補は 3 個で、同じ候補は並ばない。
            let dates = response
                .candidates
                .iter()
                .filter(|candidate| candidate.description.ends_with("の日付"))
                .count();
            prop_assert_eq!(dates, 3);
            for (index, candidate) in response.candidates.iter().enumerate() {
                prop_assert!(!response.candidates[..index].contains(candidate));
            }
            let shown = response.preedit.clone();
            prop_assert_eq!(press(&mut session, Key::Enter), committed(&shown));
        }

        #[test]
        fn enter_commits_what_was_shown_except_the_letter_n(
            keys in "[a-z]{0,20}",
            // cursor を左に動かして打つ key。子音の隣に子音が並ぶ。
            moves in 0usize..4,
            more in "[a-z]{0,3}",
        ) {
            let mut session = Typing::new();
            type_keys(&mut session, &keys);
            for _ in 0..moves {
                press(&mut session, Key::Left);
            }
            if session.session.composition.is_empty() {
                return Ok(());
            }
            let shown = match more.is_empty() {
                true => session.session.composition.text(),
                false => type_keys(&mut session, &more).preedit,
            };
            let committed = press(&mut session, Key::Enter).commit;
            // ひらがなにならなかった「n」は、「ん」になる。ほかの文字は、表示のとおりである。
            prop_assert_eq!(committed.chars().count(), shown.chars().count());
            for (committed, shown) in committed.chars().zip(shown.chars()) {
                let expected = if committed == 'ん' && shown == 'ｎ' { 'ん' } else { shown };
                prop_assert_eq!(committed, expected);
            }
        }
    }

    /// `keys` を打って、space を `spaces` 回押す。最後の表示を返す。
    fn convert_keys(
        session: &mut Typing,
        model: &mut dyn Model,
        keys: &str,
        spaces: usize,
    ) -> Response {
        let mut last = type_keys(session, keys);
        for _ in 0..spaces {
            last = session.handle_key(KeyEvent::plain(Key::Space), model);
        }
        last
    }

    /// 「きのう」を「昨日」に変換して、「機能」を選んで確定した状態。
    fn kinou_learned() -> Typing {
        let mut session = Typing::new();
        let mut model = kinou_model();
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 2),
            listed(&KINOU, 1)
        );
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        session
    }

    #[test]
    fn chosen_candidate_is_shown_first_and_the_model_surface_is_second() {
        let mut session = kinou_learned();
        let mut model = kinou_model();
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("機能")
        );
        // space を 1 回押すと、model が作った表記に戻せる。
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            listed(&["機能", "昨日", "帰納", "きのう", "キノウ"], 1)
        );
        assert_eq!(press(&mut session, Key::Enter), committed("昨日"));
        // 戻して確定したので、次は、model が作った表記を表示する。
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("昨日")
        );
    }

    #[test]
    fn chosen_candidate_is_not_shown_where_the_model_finds_it_unnatural() {
        // 直前の文が「かくにん」で終わる場面では、「機能」の確率がとても低い。
        fn score(context: &str, _: &str, surface: &str) -> f64 {
            match (surface.contains("機能"), context.ends_with("かくにん")) {
                (false, _) => 0.0,
                (true, false) => -3.3,
                (true, true) => -13.2,
            }
        }
        let mut session = Typing::new();
        let mut model = kinou_model().scoring(score);
        convert_keys(&mut session, &mut model, "kinou", 2);
        // 選んだ場面の確率は、確定のときに、model が計算する。
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Enter), &mut model),
            committed("機能")
        );

        type_keys(&mut session, "kakuninn");
        assert_eq!(press(&mut session, Key::Enter), committed("かくにん"));
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("昨日")
        );
        assert_eq!(press(&mut session, Key::Enter), committed("昨日"));
        // 直前の文が変わると、また「機能」を表示する。
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("機能")
        );
    }

    #[test]
    fn backspace_right_after_the_commit_forgets_the_learned_surface() {
        let mut session = kinou_learned();
        let mut model = kinou_model();
        convert_keys(&mut session, &mut model, "kinou", 1);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        // 確定した 2 文字を、backspace で消す。key は、入力先の app に渡す。
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(press(&mut session, Key::Backspace), Response::default());
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("昨日")
        );
    }

    #[test]
    fn backspace_after_another_key_keeps_the_learned_surface() {
        let mut session = kinou_learned();
        let mut model = kinou_model();
        convert_keys(&mut session, &mut model, "kinou", 1);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        // 矢印の後の backspace が消す文字は、確定した文字とは限らない。
        press(&mut session, Key::Left);
        press(&mut session, Key::Backspace);
        press(&mut session, Key::Backspace);
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("機能")
        );
        // 1 文字だけ消したときも、覚えたままである。
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        press(&mut session, Key::Backspace);
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("機能")
        );
    }

    #[test]
    fn date_fullwidth_and_typed_reading_candidates_are_not_learned() {
        let mut session = Typing::new();
        session.set_today(Date::new(2026, 12, 30));
        let mut model = kinou_model();
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 4).preedit,
            "2026/12/29"
        );
        assert_eq!(press(&mut session, Key::Enter), committed("2026/12/29"));
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("昨日")
        );
        press(&mut session, Key::Escape);
        press(&mut session, Key::Escape);

        // 全角にした候補は、候補の一覧の末尾にある。
        convert_keys(&mut session, &mut NoModel, "100enn", 1);
        let response = session.handle_key(shifted(Key::Space), &mut NoModel);
        assert_eq!(response.preedit, "１００えん");
        assert_eq!(press(&mut session, Key::Enter), committed("１００えん"));
        assert_eq!(
            convert_keys(&mut session, &mut NoModel, "100enn", 1).preedit,
            "100えん"
        );
        press(&mut session, Key::Escape);
        press(&mut session, Key::Escape);

        // 打ったままの読みは、直した読みの表記として覚えない。
        let mut model = words(&[("すっごい", "凄い")]);
        convert_keys(&mut session, &mut model, "sugggoi", 1);
        let response = session.handle_key(shifted(Key::Space), &mut model);
        assert_eq!(response.preedit, "すっっごい");
        assert_eq!(press(&mut session, Key::Enter), committed("すっっごい"));
        assert_eq!(
            convert_keys(&mut session, &mut model, "suggoi", 1),
            converted("凄い")
        );
    }

    #[test]
    fn resized_segment_keeps_the_surface_that_the_rest_was_converted_after() {
        // 「機能」は、文節の読みだけで調べると合い、右の読みも含めて調べると合わない。
        fn score(_: &str, reading: &str, surface: &str) -> f64 {
            match (surface.contains("機能"), reading) {
                (false, _) | (true, "きのう") => 0.0,
                (true, _) => -9.0,
            }
        }
        let mut session = kinou_learned();
        let mut model = words(&[("きのう", "昨日"), ("よる", "夜")]).scoring(score);
        convert_keys(&mut session, &mut model, "kinounoyoru", 1);
        let response = session.handle_key(shifted(Key::Left), &mut model);
        assert_eq!(
            model.calls.last(),
            Some(&("機能機能".to_owned(), "のよる".to_owned()))
        );
        assert_eq!(response.preedit, "機能の夜");
    }

    #[test]
    fn list_after_the_learned_surface_follows_the_shown_surface() {
        // 「100円」に選び直した後は、「100円」の全角の表記を選べる。
        let mut session = Typing::new();
        let mut model = words(&[("ひゃくえん", "百円")]).listing(&["百円", "100円"]);
        convert_keys(&mut session, &mut model, "hyakuenn", 2);
        assert_eq!(press(&mut session, Key::Enter), committed("100円"));
        let response = convert_keys(&mut session, &mut model, "hyakuenn", 2);
        assert_eq!(
            rows(&response),
            [
                ("100円", ""),
                ("百円", ""),
                ("ひゃくえん", "ひらがな"),
                ("ヒャクエン", "カタカナ"),
                ("１００円", "全角"),
            ]
        );
        assert_eq!(response.candidate, Some(1));

        // 日付の候補は、覚えた表記が先頭のときも、4 番目から並ぶ。表記と model の候補は、合わせて 8 個までである。
        let surfaces = [
            "昨日", "帰納", "気の", "木の", "黄の", "紀の", "器の", "機能",
        ];
        let mut model = words(&[("きのう", "昨日")]).listing(&surfaces);
        let mut session = Typing::new();
        session.set_today(Date::new(2026, 12, 30));
        convert_keys(&mut session, &mut model, "kinou", 1);
        while convert_keys(&mut session, &mut model, "", 1).preedit != "機能" {}
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        let response = convert_keys(&mut session, &mut model, "kinou", 2);
        let shown: Vec<&str> = rows(&response)
            .iter()
            .map(|&(surface, _)| surface)
            .collect();
        assert_eq!(shown[..4], ["機能", "昨日", "帰納", "2026/12/29"]);
        let made = shown.iter().filter(|surface| surfaces.contains(surface));
        assert_eq!(made.count(), CANDIDATE_COUNT);
    }

    #[test]
    fn resized_segments_are_converted_with_the_shown_surface_on_the_left() {
        // 「きのう」を「機能」に選び直した後に、文節を短くする。
        let mut session = kinou_learned();
        let mut model = words(&[("きのう", "昨日"), ("よる", "夜")]);
        convert_keys(&mut session, &mut model, "kinounoyoru", 1);
        while session.session.conversion.as_ref().unwrap().segments[0].reading != "きのう" {
            session.handle_key(shifted(Key::Left), &mut model);
        }
        // 左の文節には、覚えた「機能」が表示されている。右の「のよる」は、「機能」の続きとして変換する。
        assert_eq!(
            session.session.conversion.as_ref().unwrap().surface(),
            "機能の夜"
        );
        assert_eq!(
            model.calls.last(),
            Some(&("機能機能".to_owned(), "のよる".to_owned()))
        );
    }

    #[test]
    fn english_spelling_chosen_once_is_shown_with_spaces() {
        let mut session = Typing::new();
        let mut model = words(&[("あたらしい", "新しい"), ("こみっと", "コミット")]).listing(&[
            "コミット",
            "Comit",
            "こみっと",
        ]);
        assert_eq!(
            convert_keys(&mut session, &mut model, "komitto", 2).preedit,
            "commit"
        );
        assert_eq!(press(&mut session, Key::Enter), committed("commit"));

        assert_eq!(
            convert_keys(&mut session, &mut model, "komitto", 1),
            converted("commit")
        );
        let response = session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(
            rows(&response),
            [
                ("commit", ""),
                ("コミット", "カタカナ"),
                ("Commit", ""),
                ("こみっと", "ひらがな"),
                // 表示した表記に半角の英字があるので、全角にした表記も並ぶ。
                ("ｃｏｍｍｉｔ", "全角"),
                ("COMMIT", "")
            ]
        );
        press(&mut session, Key::Escape);
        press(&mut session, Key::Escape);

        // 隣のかなと漢字の間に、空白が入る。
        assert_eq!(
            convert_keys(&mut session, &mut model, "atarasiikomittowo", 1),
            segmented(&["新しい", " commit を"], 0)
        );
        assert_eq!(
            press(&mut session, Key::Enter),
            committed("新しい commit を")
        );

        // カタカナに戻して確定すると、次は、カタカナを表示する。
        assert_eq!(
            convert_keys(&mut session, &mut model, "komitto", 2).preedit,
            "コミット"
        );
        assert_eq!(press(&mut session, Key::Enter), committed("コミット"));
        assert_eq!(
            convert_keys(&mut session, &mut model, "komitto", 1),
            converted("コミット")
        );
    }

    #[test]
    fn commit_while_converting_learns_the_selected_candidate() {
        let mut session = Typing::new();
        let mut model = kinou_model();
        convert_keys(&mut session, &mut model, "kinou", 2);
        assert_eq!(session.commit_with(&mut model), committed("機能"));
        assert_eq!(
            convert_keys(&mut session, &mut model, "kinou", 1),
            converted("機能")
        );
    }

    /// 「きのう」を「昨日」にして、「機能」の確率を、ほかの読みの中では替えないくらい低くする model。
    fn unlikely_kinou_model() -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        kinou_model().scoring(|_, _, surface| {
            if surface.contains("機能") {
                -3.3
            } else {
                0.0
            }
        })
    }

    #[test]
    fn commit_and_late_commit_learn_the_surface_for_the_reading() {
        for late in [false, true] {
            let mut session = with_context();
            let mut model = unlikely_kinou_model();
            convert_keys(&mut session, &mut model, "kinou", 2);
            model.score_calls.clear();
            let response = if late {
                let mut previous = std::mem::take(&mut session.session);
                previous.commit_late(&mut model, &mut session.learning)
            } else {
                session.commit_with(&mut model)
            };
            assert_eq!(response, committed("機能"));
            // 確率は、変換に使った直前の文で計算する。
            assert_eq!(model.score_calls.len(), 1, "{late}");
            assert_eq!(model.score_calls[0].0, "昨日の会議で", "{late}");
            assert_eq!(
                convert_keys(&mut session, &mut model, "kinou", 1),
                converted("機能"),
                "{late}"
            );
        }
    }

    #[test]
    fn context_of_the_conversion_is_kept_after_command_keys() {
        let dir = crate::store::testing::TempDir::new();
        let mut session = Typing {
            learning: Learning::open(&dir.0, 1_800_000_000),
            ..Typing::default()
        };
        type_keys(&mut session, "kaigide");
        press(&mut session, Key::Enter);
        let mut model = unlikely_kinou_model();
        convert_keys(&mut session, &mut model, "kinou", 1);
        send(&mut session, with(Key::Char('c'), |m| m.command = true));
        // 候補の一覧も、確率も、変換に使った直前の文で作る。
        session.handle_key(KeyEvent::plain(Key::Space), &mut model);
        assert_eq!(model.list_calls[0].0, "かいぎで");
        session.handle_key(shifted(Key::Left), &mut model);
        assert_eq!(
            model.calls.last(),
            Some(&("かいぎできの".to_owned(), "う".to_owned()))
        );
        session.handle_key(KeyEvent::plain(Key::Enter), &mut model);
        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        // 確定した表記をつないだ文字は、cmd を使う key で空になっている。model に渡した文字と違うことを記録する。
        assert_eq!(
            record,
            "C\t1800000000\t\tかいぎで\t\t\tかいぎで\nL\t1800000000\t4\nC\t1800000000\t\tきの\tきの\tきの\tきの\tう\tう\tう\tう\n"
        );
    }

    #[test]
    fn learned_surface_of_one_segment_keeps_the_other_segments() {
        let mut session = kinou_learned();
        press(&mut session, Key::Left);
        let mut model = words(&[
            ("あたらしい", "新しい"),
            ("きのう", "昨日"),
            ("つくる", "作る"),
        ])
        .listing(&["昨日を", "機能を"]);
        assert_eq!(
            convert_keys(&mut session, &mut model, "atarasiikinouwotukuru", 1),
            segmented(&["新しい", "機能を", "作る"], 0)
        );
        // 文節の長さを変えて変換し直した表記も、覚えた表記に替える。
        press(&mut session, Key::Right);
        assert_eq!(
            session.handle_key(shifted(Key::Left), &mut model),
            segmented(&["新しい", "機能", "を作る"], 1)
        );
        assert_eq!(
            press(&mut session, Key::Enter),
            committed("新しい機能を作る")
        );
    }

    #[test]
    fn commits_are_recorded_with_the_reading_and_the_surfaces() {
        let dir = crate::store::testing::TempDir::new();
        let mut session = Typing {
            learning: Learning::open(&dir.0, 1_800_000_000),
            ..Typing::default()
        };
        let mut model = kinou_model();
        convert_keys(&mut session, &mut model, "kinou", 2);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));
        type_keys(&mut session, "desu");
        assert_eq!(press(&mut session, Key::Enter), committed("です"));
        press(&mut session, Key::Backspace);
        press(&mut session, Key::Backspace);
        // 数字だけの読みは、記録しない。
        type_keys(&mut session, "090");
        assert_eq!(press(&mut session, Key::Enter), committed("０９０"));
        convert_keys(&mut session, &mut model, "kinou", 1);
        assert_eq!(press(&mut session, Key::Enter), committed("機能"));

        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            "C\t1800000000\t\tきのう\t昨日\t昨日\t機能\n\
             C\t1800000000\t機能\tです\t\t\tです\n\
             X\t1800000000\t2\n\
             C\t1800000000\t\tきのう\t昨日\t機能\t機能\n"
        );
        let learned = std::fs::read_to_string(dir.0.join("learned.tsv")).unwrap();
        assert_eq!(
            learned,
            "1800000000\tR\tきのう\t機能\t0\t1\n1800000000\tP\t昨日\t機能\t1\n"
        );
    }

    #[test]
    fn text_without_kana_is_not_recorded_as_the_context_after_any_erasing_key() {
        // shift を押しながら押した backspace も、入力先の文字を 1 文字消す。
        let erasing = [
            KeyEvent::plain(Key::Backspace),
            with(Key::Backspace, |m| m.shift = true),
        ];
        for event in erasing {
            let dir = crate::store::testing::TempDir::new();
            let mut session = Typing {
                learning: Learning::open(&dir.0, 1_800_000_000),
                ..Typing::default()
            };
            type_keys(&mut session, "Secret99");
            assert_eq!(press(&mut session, Key::Enter), committed("Secret99"));
            type_keys(&mut session, "desu");
            assert_eq!(press(&mut session, Key::Enter), committed("です"));
            assert_eq!(send(&mut session, event), Response::default());
            assert_eq!(send(&mut session, event), Response::default());
            assert_eq!(session.context.as_str(), "Secret99");
            type_keys(&mut session, "masu");
            assert_eq!(press(&mut session, Key::Enter), committed("ます"));

            let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
            // `L` の行は、model に渡した文字の数である。確定の行に、保存しない文字は入らない。
            assert!(!record.contains("99"), "{event:?}: {record}");
            assert!(record.contains("X\t1800000000\t2\n"), "{event:?}: {record}");
        }
    }

    /// 「あたらしいきかく」を「新しい企画」に変換して、確定した状態。
    fn atarasii_kikaku_committed() -> Typing {
        let mut session = Typing::new();
        let mut model = words(&[("あたらしい", "新しい"), ("きかく", "企画")]);
        assert_eq!(
            convert_keys(&mut session, &mut model, "atarasiikikaku", 1),
            segmented(&["新しい", "企画"], 0)
        );
        assert_eq!(press(&mut session, Key::Enter), committed("新しい企画"));
        session
    }

    /// 「あた」の予測の候補。
    const ATARASII: [&str; 2] = ["新しい", "新しい企画"];

    #[test]
    fn typing_shows_the_predictions_and_keeps_the_reading() {
        let mut session = atarasii_kikaku_committed();
        assert_eq!(type_keys(&mut session, "a"), predicting("あ", 1, &ATARASII));
        assert_eq!(
            type_keys(&mut session, "t"),
            predicting("あｔ", 2, &ATARASII)
        );
        assert_eq!(
            type_keys(&mut session, "a"),
            predicting("あた", 2, &ATARASII)
        );
        // 同じ読みの組と、残りが 1 文字の組は、候補にしない。
        assert_eq!(
            type_keys(&mut session, "rasii"),
            predicting("あたらしい", 5, &["新しい企画"])
        );
        assert_eq!(type_keys(&mut session, "kika"), shown("あたらしいきか", 7));
        assert_eq!(
            press(&mut session, Key::Backspace),
            predicting("あたらしいき", 6, &["新しい企画"])
        );
    }

    #[test]
    fn pending_letters_are_read_as_the_kana_they_can_become() {
        let mut session = atarasii_kikaku_committed();
        assert_eq!(type_keys(&mut session, "k"), predicting("ｋ", 1, &["企画"]));
        assert_eq!(type_keys(&mut session, "i"), predicting("き", 1, &["企画"]));
        assert_eq!(
            type_keys(&mut session, "k"),
            predicting("きｋ", 2, &["企画"])
        );
        assert_eq!(type_keys(&mut session, "a"), shown("きか", 2));
        // 「s」から入るかなで続く読みは無い。
        let mut session = atarasii_kikaku_committed();
        assert_eq!(type_keys(&mut session, "kis"), shown("きｓ", 2));
    }

    #[test]
    fn tab_chooses_the_first_prediction_and_then_the_next() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        assert_eq!(press(&mut session, Key::Tab), choosing(&ATARASII, 0));
        assert_eq!(press(&mut session, Key::Tab), choosing(&ATARASII, 1));
        // 末尾の候補の次は、先頭の候補である。
        assert_eq!(press(&mut session, Key::Tab), choosing(&ATARASII, 0));
        assert_eq!(press(&mut session, Key::Space), choosing(&ATARASII, 1));
        assert_eq!(press(&mut session, Key::Down), choosing(&ATARASII, 0));
        // 先頭の候補の前は、末尾の候補である。
        assert_eq!(
            send(&mut session, shifted(Key::Tab)),
            choosing(&ATARASII, 1)
        );
        assert_eq!(
            send(&mut session, shifted(Key::Space)),
            choosing(&ATARASII, 0)
        );
        assert_eq!(press(&mut session, Key::Up), choosing(&ATARASII, 1));
    }

    #[test]
    fn down_arrow_chooses_the_first_prediction() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        assert_eq!(press(&mut session, Key::Down), choosing(&ATARASII, 0));
    }

    #[test]
    fn tab_and_down_arrow_do_nothing_without_predictions() {
        let mut session = typed("ata");
        for event in [
            KeyEvent::plain(Key::Tab),
            KeyEvent::plain(Key::Down),
            shifted(Key::Tab),
        ] {
            assert_eq!(send(&mut session, event), shown("あた", 2), "{event:?}");
        }
        // 予測の候補が表示されていても、shift+tab、上の矢印、ctrl+tab は、候補を選ばない。
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        for event in [
            shifted(Key::Tab),
            KeyEvent::plain(Key::Up),
            with(Key::Tab, |m| m.control = true),
            with(Key::Down, |m| m.option = true),
        ] {
            assert_eq!(
                send(&mut session, event),
                predicting("あた", 2, &ATARASII),
                "{event:?}"
            );
        }
    }

    #[test]
    fn empty_reading_passes_tab_to_the_app_after_a_prediction_was_committed() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        assert_eq!(press(&mut session, Key::Enter), committed("新しい"));
        assert_eq!(press(&mut session, Key::Tab), Response::default());
    }

    #[test]
    fn enter_commits_the_chosen_prediction() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        press(&mut session, Key::Tab);
        assert_eq!(press(&mut session, Key::Enter), committed("新しい企画"));
        // 確定した表記は、直前の文に入る。
        assert_eq!(session.context.as_str(), "新しい企画新しい企画");
        assert_eq!(press(&mut session, Key::Enter), Response::default());
    }

    #[test]
    fn character_commits_the_chosen_prediction_and_starts_the_next_reading() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        assert_eq!(
            press(&mut session, Key::Char('n')),
            Response {
                commit: "新しい".to_string(),
                ..shown("ｎ", 1)
            }
        );
        assert_eq!(press(&mut session, Key::Char('o')), shown("の", 1));
        assert_eq!(session.context.as_str(), "新しい企画新しい");
    }

    #[test]
    fn escape_and_backspace_return_to_the_typed_reading() {
        for key in [Key::Escape, Key::Backspace] {
            let mut session = atarasii_kikaku_committed();
            type_keys(&mut session, "ata");
            press(&mut session, Key::Tab);
            press(&mut session, Key::Tab);
            assert_eq!(
                press(&mut session, key),
                predicting("あた", 2, &ATARASII),
                "{key:?}"
            );
            // 候補を選び直すと、1 番目の候補が選ばれる。
            assert_eq!(press(&mut session, Key::Tab), choosing(&ATARASII, 0));
            press(&mut session, key);
            assert_eq!(
                press(&mut session, Key::Backspace),
                predicting("あ", 1, &ATARASII)
            );
        }
    }

    #[test]
    fn space_converts_the_typed_reading_while_predictions_are_shown() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        let mut model = katakana();
        assert_eq!(
            session.handle_key(KeyEvent::plain(Key::Space), &mut model),
            converted("アタ")
        );
        assert_eq!(model.calls, [("新しい企画".to_owned(), "あた".to_owned())]);
        // 変換中の tab は、何もしない。
        for event in [KeyEvent::plain(Key::Tab), shifted(Key::Tab)] {
            assert_eq!(session.handle_key(event, &mut model), converted("アタ"));
        }
        // 変換を取り消すと、入力中に戻って、予測の候補を表示し直す。
        assert_eq!(
            press(&mut session, Key::Escape),
            predicting("あた", 2, &ATARASII)
        );
    }

    #[test]
    fn predictions_are_shown_only_while_the_cursor_is_at_the_end() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        assert_eq!(press(&mut session, Key::Left), shown("あた", 1));
        assert_eq!(press(&mut session, Key::Tab), shown("あた", 1));
        assert_eq!(
            press(&mut session, Key::Right),
            predicting("あた", 2, &ATARASII)
        );
    }

    #[test]
    fn other_keys_do_nothing_while_a_prediction_is_chosen() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        for event in [
            KeyEvent::plain(Key::Left),
            KeyEvent::plain(Key::Right),
            shifted(Key::Left),
            shifted(Key::Right),
            KeyEvent::plain(Key::Other),
            with(Key::Tab, |m| m.control = true),
            with(Key::Enter, |m| m.option = true),
        ] {
            assert_eq!(
                send(&mut session, event),
                choosing(&ATARASII, 0),
                "{event:?}"
            );
        }
        // cmd を押しながら打った key は、入力先の app に渡す。表示は変わらない。
        assert_eq!(
            send(&mut session, with(Key::Char('a'), |m| m.command = true)),
            Response {
                handled: false,
                ..choosing(&ATARASII, 0)
            }
        );
    }

    #[test]
    fn chosen_prediction_is_committed_when_the_input_source_changes() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        assert_eq!(session.commit(), committed("新しい"));
        assert_eq!(session.context.as_str(), "新しい企画新しい");
        // 入力中の読みは、そのまま確定する。予測の候補は消える。
        type_keys(&mut session, "ata");
        assert_eq!(session.commit(), committed("あた"));
    }

    #[test]
    fn committed_prediction_comes_first_the_next_time() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        press(&mut session, Key::Tab);
        assert_eq!(press(&mut session, Key::Enter), committed("新しい企画"));
        assert_eq!(
            type_keys(&mut session, "ata"),
            predicting("あた", 2, &["新しい企画", "新しい"])
        );
    }

    #[test]
    fn prediction_erased_right_after_the_commit_is_not_counted() {
        let mut session = atarasii_kikaku_committed();
        type_keys(&mut session, "ata");
        press(&mut session, Key::Tab);
        press(&mut session, Key::Tab);
        assert_eq!(press(&mut session, Key::Enter), committed("新しい企画"));
        for _ in 0..5 {
            assert_eq!(press(&mut session, Key::Backspace), Response::default());
        }
        assert_eq!(
            type_keys(&mut session, "ata"),
            predicting("あた", 2, &ATARASII)
        );
    }

    #[test]
    fn conversion_erased_right_after_the_commit_is_not_predicted() {
        let mut session = atarasii_kikaku_committed();
        // 「企画」の 1 文字を消すと、「企画」と「新しい企画」は覚えない。「新しい」は覚える。
        press(&mut session, Key::Backspace);
        assert_eq!(
            type_keys(&mut session, "ata"),
            predicting("あた", 2, &["新しい"])
        );
        press(&mut session, Key::Escape);
        assert_eq!(type_keys(&mut session, "ki"), shown("き", 1));
    }

    #[test]
    fn readings_committed_without_conversion_are_predicted_without_descriptions() {
        let mut session = typed("arigatou");
        assert_eq!(press(&mut session, Key::Enter), committed("ありがとう"));
        let response = type_keys(&mut session, "ari");
        assert_eq!(response, predicting("あり", 2, &["ありがとう"]));
        assert_eq!(response.candidates[0].description, "");
        assert_eq!(press(&mut session, Key::Tab), choosing(&["ありがとう"], 0));
    }

    #[test]
    fn reading_committed_with_a_letter_that_did_not_become_kana_is_not_predicted() {
        // 母音を打ち損ねたまま、enter で確定した。
        let mut session = typed("arigatougozaimas");
        assert_eq!(
            press(&mut session, Key::Enter),
            committed("ありがとうございまｓ")
        );
        assert_eq!(type_keys(&mut session, "ari"), shown("あり", 2));
        press(&mut session, Key::Escape);
        // space で変換して確定したときも、覚えない。
        let mut model = words(&[]);
        convert_keys(&mut session, &mut model, "arigatougozaimas", 1);
        press(&mut session, Key::Enter);
        assert_eq!(type_keys(&mut session, "ari"), shown("あり", 2));
        press(&mut session, Key::Escape);
        // 打ち直した読みは、覚える。
        type_keys(&mut session, "arigatougozaimasu");
        press(&mut session, Key::Enter);
        assert_eq!(
            type_keys(&mut session, "ari"),
            predicting("あり", 2, &["ありがとうございます"])
        );
    }

    #[test]
    fn chosen_prediction_is_recorded_with_the_typed_reading() {
        let dir = crate::store::testing::TempDir::new();
        let mut session = Typing {
            learning: Learning::open(&dir.0, 1_800_000_000),
            ..Typing::default()
        };
        let mut model = words(&[("あたらしい", "新しい"), ("きかく", "企画")]);
        convert_keys(&mut session, &mut model, "atarasiikikaku", 1);
        press(&mut session, Key::Enter);
        type_keys(&mut session, "at");
        press(&mut session, Key::Tab);
        assert_eq!(press(&mut session, Key::Enter), committed("新しい"));
        // 確定した組は、次の key を処理するときに、予測の候補の file に足す。
        type_keys(&mut session, "a");

        let record = std::fs::read_to_string(dir.0.join("2027-01-15.tsv")).unwrap();
        assert_eq!(
            record,
            "C\t1800000000\t\tあたらしい\t新しい\t新しい\t新しい\tきかく\t企画\t企画\t企画\n\
             P\t1800000000\t新しい企画\tあｔ\tあたらしい\t新しい\n"
        );
        let predictions = std::fs::read_to_string(dir.0.join("predictions.tsv")).unwrap();
        assert_eq!(
            predictions,
            "1800000000\t1\tあたらしい\t新しい\n\
             1800000000\t1\tきかく\t企画\n\
             1800000000\t1\tあたらしいきかく\t新しい企画\n\
             1800000000\t1\tあたらしい\t新しい\n"
        );
    }

    proptest! {
        #[test]
        fn tab_then_escape_returns_to_the_typing_and_enter_commits_the_chosen(
            keys in "[atkrsi]{1,8}",
            tabs in 1usize..6,
            escape in any::<bool>(),
        ) {
            let mut session = atarasii_kikaku_committed();
            let typing = type_keys(&mut session, &keys);
            prop_assert!(typing.candidates.len() <= 3);
            prop_assert_eq!(typing.candidate, None);
            // 予測の候補を表示しても、下線付きの読みは、候補が無いときと同じである。
            let plain = type_keys(&mut Typing::new(), &keys);
            prop_assert_eq!(&typing.preedit, &plain.preedit);
            prop_assert_eq!(typing.cursor, plain.cursor);

            let mut last = typing.clone();
            for _ in 0..tabs {
                last = press(&mut session, Key::Tab);
            }
            if typing.candidates.is_empty() {
                prop_assert_eq!(&last, &typing);
                return Ok(());
            }
            let index = (tabs - 1) % typing.candidates.len();
            prop_assert_eq!(last.candidate, Some(index));
            prop_assert_eq!(&last.preedit, &typing.candidates[index].surface);
            prop_assert_eq!(&last.candidates, &typing.candidates);
            if escape {
                prop_assert_eq!(press(&mut session, Key::Escape), typing);
            } else {
                let surface = typing.candidates[index].surface.clone();
                prop_assert_eq!(press(&mut session, Key::Enter), committed(&surface));
            }
        }
    }
}
