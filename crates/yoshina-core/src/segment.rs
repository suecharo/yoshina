//! 表記を文節に分けて、文節ごとの読みを求める。辞書は使わない。

use std::ops::Range;

/// 文節。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// 文節の読み。
    pub reading: String,
    /// 文節の表記。
    pub surface: String,
}

/// 文字の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Hiragana,
    Katakana,
    Kanji,
    /// 数字と英字。
    Alnum,
    /// 記号。
    Mark,
}

/// 漢字と漢字の間に 1 文字だけあるときに、複合語の送りがなであることが多い文字。
///
/// 動詞の連用形の語尾である。助詞と同じ文字（「に」「て」「で」）と、形容詞の語尾と同じ文字（「い」）は入れない。
const OKURIGANA: &str = "っりきしちみびぎえけせべめれげ";

/// 読みの区切りの直後に来ない文字。小さいかな、「ん」、「ー」である。
const NOT_AT_START: &str = "ぁぃぅぇぉゃゅょゎっゕゖんー";

/// 表記の 1 文字に当てる読みの文字数の上限。
const MAX_SPAN: usize = 8;

/// 漢字 1 文字に当てる読みの文字数ごとの cost。漢字 1 文字の読みは、2 文字が最も多く、次に 1 文字が多い。
const KANJI_COST: [u32; MAX_SPAN + 1] = [16, 1, 0, 4, 12, 16, 20, 24, 28];
/// 読みと合わない数字、英字に当てる読みの文字数ごとの cost。読みと合う文字に当てるほうを選ぶように、大きくしてある。
const OTHER_COST: [u32; MAX_SPAN + 1] = [22, 22, 24, 26, 28, 30, 32, 34, 36];
/// 読みと合わないかなに当てる読みの文字数ごとの cost。model は、かなを、読みの 1 文字と違うかなにすることがある。
///
/// 読みの 2 文字以上に当てる cost は、記号 3 つを読みに当てる cost より大きい。
/// かなの両側の記号を、model がかなから作った記号として扱うためである（「○と×」の読みが「まるとばつ」のとき）。
const KANA_COST: [u32; MAX_SPAN + 1] = [22, 22, 120, 122, 124, 126, 128, 130, 132];
/// 読みに無い記号に当てる読みの文字数ごとの cost。model が足した記号は、読みのどの文字にも当たらない。
///
/// 読みの 1 文字以上に当てる cost は、漢字 1 文字に 5 文字の読みを当てる cost より大きい。
/// 漢字の隣の記号を、model が足した記号として扱うためである（「志。」の読みが「こころざし」のとき）。
const MARK_COST: [u32; MAX_SPAN + 1] = [20, 38, 38, 38, 38, 38, 38, 38, 38];
/// 読みの区切りが、`NOT_AT_START` の文字の直前に来るときに足す cost。
const BAD_START_COST: u32 = 12;
/// 漢字に、かなでない読みの文字（打った数字、記号、英字）を当てるときに、1 文字ごとに足す cost。
const NOT_KANA_COST: u32 = 30;

/// 読みが決まっている記号と、その読み。数字や語につないで使う、単位の記号である。
///
/// model がかなから作ったときに、読みの同じ並びに当てる。数字の隣で、model が足した記号と区別するためである。
const MARK_READINGS: [(char, &str); 2] = [('%', "ぱーせんと"), ('％', "ぱーせんと")];
/// model が、かなの代わりに出すことがある句読点。
const PUNCTUATION: &str = "、。，．？！?!,.・…‥";

/// 半角の数字と、その数字から始まる数の、読みの先頭。
///
/// 右が漢字の数字を、読みの中の同じ並びに当てる。右の漢字が、数字の分の読みも取る当て方と区別するためである。
const DIGIT_READINGS: [(char, &[&str]); 10] = [
    ('0', &["ぜろ", "れい", "まる"]),
    (
        '1',
        &[
            "いち",
            "いっ",
            "ひと",
            "じゅう",
            "じゅっ",
            "じっ",
            "とお",
            "ひゃく",
            "ひゃっ",
            "せん",
            "つい",
        ],
    ),
    ('2', &["に", "ふた", "ふつ", "はつ", "はた"]),
    ('3', &["さん", "みっ"]),
    ('4', &["よん", "よっ", "よ", "し"]),
    ('5', &["ご", "いつ"]),
    ('6', &["ろく", "ろっ", "むっ", "むい"]),
    ('7', &["なな", "しち", "なの"]),
    ('8', &["はち", "はっ", "やっ", "よう"]),
    ('9', &["きゅう", "く", "ここの"]),
];
/// 数字を、その数字の読みに当てる cost。読みと合わない数字を当てる cost より小さい。
const DIGIT_COST: u32 = 2;

/// 半角の数字の、読みの先頭。
fn digit_readings(c: char) -> &'static [&'static str] {
    DIGIT_READINGS
        .iter()
        .find(|&&(digit, _)| digit == c)
        .map_or(&[], |&(_, readings)| readings)
}

/// 読みが決まっている記号の、読み。
fn mark_reading(c: char) -> Option<&'static str> {
    MARK_READINGS
        .iter()
        .find(|&&(mark, _)| mark == c)
        .map(|&(_, reading)| reading)
}

/// `reading` が、`name` と同じ文字の並びか。
fn reads(reading: &[char], name: &str) -> bool {
    reading.iter().copied().eq(name.chars())
}

/// 絵文字か。絵で表示する文字と、左の文字を絵文字にする印である。
fn is_emoji(c: char) -> bool {
    matches!(c,
        '\u{1f000}'..='\u{1faff}'
        | '\u{fe0f}'
        | '\u{20e3}'
        | '\u{231a}'..='\u{231b}'
        | '\u{23e9}'..='\u{23ec}'
        | '\u{23f0}'
        | '\u{23f3}'
        | '\u{25fd}'..='\u{25fe}'
        | '\u{2614}'..='\u{2615}'
        | '\u{2648}'..='\u{2653}'
        | '\u{267f}'
        | '\u{2693}'
        | '\u{26a1}'
        | '\u{26aa}'..='\u{26ab}'
        | '\u{26bd}'..='\u{26be}'
        | '\u{26c4}'..='\u{26c5}'
        | '\u{26ce}'
        | '\u{26d4}'
        | '\u{26ea}'
        | '\u{26f2}'..='\u{26f3}'
        | '\u{26f5}'
        | '\u{26fa}'
        | '\u{26fd}'
        | '\u{2705}'
        | '\u{270a}'..='\u{270b}'
        | '\u{2728}'
        | '\u{274c}'
        | '\u{274e}'
        | '\u{2753}'..='\u{2755}'
        | '\u{2757}'
        | '\u{2795}'..='\u{2797}'
        | '\u{27b0}'
        | '\u{27bf}'
        | '\u{2b1b}'..='\u{2b1c}'
        | '\u{2b50}'
        | '\u{2b55}')
}

fn is_closer(c: char) -> bool {
    "、。？！」』）］｝〉》】".contains(c)
}

fn is_opener(c: char) -> bool {
    "「『（［｛〈《【".contains(c)
}

/// 読みの中の、かなの文字か。
fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ゝ' | 'ゞ' | 'ァ'..='ヺ' | 'ー' | 'ヽ' | 'ヾ')
}

/// カタカナをひらがなにする。読みと表記のかなを比べるときに使う。
fn to_hiragana(c: char) -> char {
    match c {
        'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

/// 表記の文字ごとの、文字の種類を返す。「ー」は、左の文字がかなのときは、左の文字の種類にする。
fn kinds(surface: &[char]) -> Vec<Kind> {
    let mut kinds: Vec<Kind> = Vec::with_capacity(surface.len());
    for &c in surface {
        let kind = match c {
            'ぁ'..='ゖ' | 'ゝ' | 'ゞ' => Kind::Hiragana,
            // 「1ヶ月」の「ヶ」は、読みが「か」である。漢字と同じに扱う。
            'ヶ' | 'ヵ' => Kind::Kanji,
            'ァ'..='ヺ' | 'ヽ' | 'ヾ' | 'ｦ'..='ﾟ' => Kind::Katakana,
            'ー' => match kinds.last() {
                Some(Kind::Hiragana) => Kind::Hiragana,
                _ => Kind::Katakana,
            },
            '々'
            | '〆'
            | '〇'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{3ffff}' => Kind::Kanji,
            // 全角の英数字と、ほかの言語の文字（「Ζ」など）も、英数字と同じに扱う。
            _ if c.is_alphanumeric() => Kind::Alnum,
            _ => Kind::Mark,
        };
        kinds.push(kind);
    }
    kinds
}

/// 表記の文字の境目ごとに、文節の区切りかを返す。長さは、表記の文字数 + 1 である。先頭と末尾は偽である。
fn boundaries(surface: &[char], kinds: &[Kind]) -> Vec<bool> {
    let count = surface.len();
    let mut cut = vec![false; count + 1];
    for at in 1..count {
        let (left, right) = (surface[at - 1], surface[at]);
        let (left_kind, right_kind) = (kinds[at - 1], kinds[at]);
        cut[at] = if is_opener(left) || is_closer(right) {
            // 開く括弧は右の文節に付け、句読点と閉じる括弧は左の文節に付ける。
            false
        } else if is_closer(left) || is_opener(right) {
            true
        } else if left_kind == Kind::Mark || right_kind == Kind::Mark {
            // ほかの記号は、両側の文字とつなぐ。
            false
        } else {
            left_kind == Kind::Hiragana && (right_kind != Kind::Hiragana || left == 'を')
        };
    }
    for at in 1..count {
        // 「お願い」「ご確認」の「お」「ご」を、右の漢字に付ける。
        if cut[at] && matches!(surface[at - 1], 'お' | 'ご') && kinds[at] == Kind::Kanji {
            if at == 1 || cut[at - 1] {
                cut[at] = false;
            } else if kinds[at - 2] == Kind::Hiragana {
                cut[at] = false;
                cut[at - 1] = true;
            }
        }
    }
    for at in 2..count {
        // 「取り消し」「引っ越し」の、1 文字の送りがなの直後。
        if cut[at]
            && kinds[at - 2] == Kind::Kanji
            && kinds[at - 1] == Kind::Hiragana
            && kinds[at] == Kind::Kanji
            && OKURIGANA.contains(surface[at - 1])
        {
            cut[at] = false;
        }
    }
    // 記号だけの文節は、左の文節につなぐ。左に文節が無いときは、右の文節につなぐ。
    let mut start = 0;
    for end in 1..=count {
        if end < count && !cut[end] {
            continue;
        }
        if kinds[start..end].iter().all(|&kind| kind == Kind::Mark) {
            if start > 0 {
                cut[start] = false;
            } else if end < count {
                cut[end] = false;
                // 右の文節とつないだので、次の文節の先頭は変えない。
                continue;
            }
        }
        start = end;
    }
    cut
}

/// 表記の文字の境目ごとに、読みの何文字めに当たるかを返す。長さは、表記の文字数 + 1 である。
///
/// 表記の中のかな、数字、記号、英字は、読みの中の同じ文字に当てる。漢字と、読みに無い文字は、読みの 0 文字以上に当てる。
/// 当て方が 2 つ以上あるときは、cost の合計が最も小さい当て方を選ぶ。cost も同じときは、かなを読みの右の位置に当てる。
/// 当て方が無いときは、`None` を返す。
fn align(reading: &[char], surface: &[char], kinds: &[Kind]) -> Option<Vec<usize>> {
    const UNREACHED: (u32, i64) = (u32::MAX, 0);
    let (count, length) = (surface.len(), reading.len());
    let width = length + 1;
    // best[表記の文字数 * width + 読みの文字数] は、そこまでを当てたときの (cost, cost が同じときに比べる値) である。
    let mut best = vec![UNREACHED; (count + 1) * width];
    let mut from = vec![0usize; (count + 1) * width];
    best[0] = (0, 0);
    for index in 0..count {
        let c = to_hiragana(surface[index]);
        for at in 0..=length {
            let (cost, tie) = best[index * width + at];
            if cost == u32::MAX {
                continue;
            }
            if at < length && to_hiragana(reading[at]) == c {
                let cell = (index + 1) * width + at + 1;
                let value = (cost, tie - at as i64);
                if value < best[cell] {
                    best[cell] = value;
                    from[cell] = at;
                }
                continue;
            }
            // 読みが決まっている記号は、読みの同じ並びに、cost なしで当てる。
            if let Some(name) = mark_reading(surface[index]) {
                let end = at + name.chars().count();
                if end <= length && reads(&reading[at..end], name) {
                    let cell = (index + 1) * width + end;
                    if (cost, tie) < best[cell] {
                        best[cell] = (cost, tie);
                        from[cell] = at;
                    }
                }
            }
            // 右が漢字の数字は、その数字の読みで始まる所に、小さい cost で当てる。数える語の左の数字である。
            // 右が漢字でない数字（「企画2」）は、助詞を数字にした表記のことが多いので、当てない。
            let counted = surface[index].is_ascii_digit()
                && surface[index..]
                    .iter()
                    .zip(&kinds[index..])
                    .find(|&(c, _)| !c.is_ascii_digit())
                    .is_some_and(|(_, &kind)| kind == Kind::Kanji);
            if counted {
                for name in digit_readings(surface[index]) {
                    let end = at + name.chars().count();
                    if end <= length && reads(&reading[at..end], name) {
                        let cell = (index + 1) * width + end;
                        let value = (cost + DIGIT_COST, tie);
                        if value < best[cell] {
                            best[cell] = value;
                            from[cell] = at;
                        }
                    }
                }
            }
            let table = match kinds[index] {
                Kind::Kanji => &KANJI_COST,
                Kind::Mark => &MARK_COST,
                Kind::Hiragana | Kind::Katakana => &KANA_COST,
                Kind::Alnum => &OTHER_COST,
            };
            let mut extra = 0;
            for span in 0..=MAX_SPAN.min(length - at) {
                if span == 1 && NOT_AT_START.contains(reading[at]) {
                    extra += BAD_START_COST;
                }
                if span > 0 && kinds[index] == Kind::Kanji && !is_kana(reading[at + span - 1]) {
                    extra += NOT_KANA_COST;
                }
                let cell = (index + 1) * width + at + span;
                let value = (cost + table[span] + extra, tie);
                if value < best[cell] {
                    best[cell] = value;
                    from[cell] = at;
                }
            }
        }
    }
    if best[count * width + length].0 == u32::MAX {
        return None;
    }
    let mut positions = vec![0; count + 1];
    let mut at = length;
    for index in (1..=count).rev() {
        positions[index] = at;
        at = from[index * width + at];
    }
    Some(positions)
}

/// 表記を文節に分けて、文節ごとの読みを返す。
///
/// 文節の読みをつなぐと `reading` になり、文節の表記をつなぐと `surface` になる。
/// 読みを表記に当てられないときは、全体を 1 つの文節にする。
pub fn segments(reading: &str, surface: &str) -> Vec<Segment> {
    let whole = || {
        vec![Segment {
            reading: reading.to_owned(),
            surface: surface.to_owned(),
        }]
    };
    let reading_chars: Vec<char> = reading.chars().collect();
    let surface_chars: Vec<char> = surface.chars().collect();
    if reading_chars.is_empty() || surface_chars.is_empty() {
        return whole();
    }
    let kinds = kinds(&surface_chars);
    let Some(positions) = align(&reading_chars, &surface_chars, &kinds) else {
        return whole();
    };
    let cut = boundaries(&surface_chars, &kinds);
    let count = surface_chars.len();
    let mut segments: Vec<Segment> = Vec::new();
    let mut start = 0;
    for end in 1..=count {
        if end < count && !cut[end] {
            continue;
        }
        let part: String = reading_chars[positions[start]..positions[end]]
            .iter()
            .collect();
        let text: String = surface_chars[start..end].iter().collect();
        match segments.last_mut() {
            // 読みが空の文節は、左の文節につなぐ。
            Some(last) if part.is_empty() => last.surface.push_str(&text),
            _ => segments.push(Segment {
                reading: part,
                surface: text,
            }),
        }
        start = end;
    }
    if segments.len() > 1 && segments[0].reading.is_empty() {
        // 先頭の文節の読みが空のときは、右の文節につなぐ。
        let first = segments.remove(0);
        segments[0].surface.insert_str(0, &first.surface);
    }
    segments
}

/// 読みのどの文字にも当たらない記号を、表記から消す。
///
/// model は、読みに無い記号を表記に足すことがある。読みに打った記号と、model がかなから作った記号は残す。
/// model が出した記号が続く所は、まとめて見る。かなから作った括弧の、片方だけを消さないためである。
pub fn drop_added_marks(reading: &str, surface: &str) -> String {
    let reading_chars: Vec<char> = reading.chars().collect();
    let surface_chars: Vec<char> = surface.chars().collect();
    let kinds = kinds(&surface_chars);
    if !kinds.contains(&Kind::Mark) {
        return surface.to_owned();
    }
    let Some(positions) = align(&reading_chars, &surface_chars, &kinds) else {
        return surface.to_owned();
    };
    // 読みに打った記号か。読みの中の同じ文字に当たっている。
    let typed = |index: usize| {
        positions[index + 1] == positions[index] + 1
            && to_hiragana(reading_chars[positions[index]]) == to_hiragana(surface_chars[index])
    };
    // model が出した記号か。読みに打った記号ではない。
    let made = |index: usize| kinds[index] == Kind::Mark && !typed(index);
    let count = surface_chars.len();
    let mut kept = String::with_capacity(surface.len());
    let mut start = 0;
    while start < count {
        if !made(start) {
            kept.push(surface_chars[start]);
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < count && made(end) {
            end += 1;
        }
        // model がかなから作った記号は、読みの 1 文字以上に当たる。
        if positions[end] > positions[start] {
            kept.extend(&surface_chars[start..end]);
        }
        start = end;
    }
    if kept.is_empty() {
        surface.to_owned()
    } else {
        kept
    }
}

/// 表記の中の、model がかなから作った記号を調べた結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MadeMarks {
    /// 記号を、記号に当たる読みに戻した表記。
    pub restored: String,
    /// 表記が、記号だけか。読みに打った記号は、記号に数える。
    pub whole: bool,
    /// かなから作った記号の中に、句読点があるか。
    pub punctuation: bool,
    /// かなから作った記号の中に、絵文字があるか。
    pub emoji: bool,
}

/// 表記の中の、model がかなから作った記号を調べる。かなから作った記号が無いときは、`None` を返す。
///
/// model が出した記号が続く所は、まとめて見る。読みに打った記号、model が足した、読みのどの文字にも当たらない記号、
/// 読みが決まっている記号（「ぱーせんと」に当たる「%」）は、かなから作った記号に数えない。
pub(crate) fn made_marks(reading: &str, surface: &str) -> Option<MadeMarks> {
    let reading_chars: Vec<char> = reading.chars().collect();
    let surface_chars: Vec<char> = surface.chars().collect();
    let kinds = kinds(&surface_chars);
    if !kinds.contains(&Kind::Mark) {
        return None;
    }
    let positions = align(&reading_chars, &surface_chars, &kinds)?;
    // 読みに打った記号か。読みの中の同じ文字に当たっている。
    let typed = |index: usize| {
        positions[index + 1] == positions[index] + 1
            && to_hiragana(reading_chars[positions[index]]) == to_hiragana(surface_chars[index])
    };
    // model が出した記号か。読みに打った記号ではない。
    let made = |index: usize| kinds[index] == Kind::Mark && !typed(index);
    let count = surface_chars.len();
    let mut restored = String::with_capacity(reading.len().max(surface.len()));
    let (mut found, mut punctuation, mut emoji) = (false, false, false);
    let mut start = 0;
    while start < count {
        if !made(start) {
            restored.push(surface_chars[start]);
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < count && made(end) {
            end += 1;
        }
        let marks = &surface_chars[start..end];
        let read = &reading_chars[positions[start]..positions[end]];
        let own_reading = match marks {
            [mark] => mark_reading(*mark).is_some_and(|name| reads(read, name)),
            _ => false,
        };
        if read.is_empty() || own_reading {
            restored.extend(marks);
        } else {
            found = true;
            punctuation |= marks.iter().any(|&c| PUNCTUATION.contains(c));
            emoji |= marks.iter().any(|&c| is_emoji(c));
            restored.extend(read);
        }
        start = end;
    }
    found.then(|| MadeMarks {
        restored,
        whole: kinds.iter().all(|&kind| kind == Kind::Mark),
        punctuation,
        emoji,
    })
}

/// 表記の中の、半角の数字の並びの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DigitRun {
    /// 読みに打った数字。読みの中の同じ数字に当たる。
    Typed,
    /// model がかなから作った数字。読みの 1 文字以上に当たる。
    Made,
    /// model が足した数字。読みのどの文字にも当たらない。
    Added,
}

/// 表記の中の、半角の数字の並びを、範囲（byte）と種類の組で返す。左から順に並ぶ。
///
/// 読みを表記に当てられないときは、空を返す。
fn digit_runs(reading: &str, surface: &str) -> Vec<(Range<usize>, DigitRun)> {
    if !surface.bytes().any(|b| b.is_ascii_digit()) {
        return Vec::new();
    }
    let reading_chars: Vec<char> = reading.chars().collect();
    let surface_chars: Vec<char> = surface.chars().collect();
    let kinds = kinds(&surface_chars);
    let Some(positions) = align(&reading_chars, &surface_chars, &kinds) else {
        return Vec::new();
    };
    // 読みに打った文字か。読みの中の同じ文字に当たっている。
    let typed = |index: usize| {
        positions[index + 1] == positions[index] + 1
            && reading_chars[positions[index]] == surface_chars[index]
    };
    let mut runs = Vec::new();
    let mut at = 0;
    let mut index = 0;
    while index < surface_chars.len() {
        if !surface_chars[index].is_ascii_digit() {
            at += surface_chars[index].len_utf8();
            index += 1;
            continue;
        }
        let first = index;
        while index < surface_chars.len() && surface_chars[index].is_ascii_digit() {
            index += 1;
        }
        let kind = if (first..index).any(typed) {
            DigitRun::Typed
        } else if positions[index] > positions[first] {
            DigitRun::Made
        } else {
            DigitRun::Added
        };
        // 半角の数字は、1 文字が 1 byte である。
        runs.push((at..at + (index - first), kind));
        at += index - first;
    }
    runs
}

/// 表記の中の、model がかなから作った半角の数字の並びを、範囲（byte）で返す。左から順に並ぶ。
///
/// 読みに打った数字と、model が足した、読みのどの文字にも当たらない数字は、入らない。
pub(crate) fn made_digits(reading: &str, surface: &str) -> Vec<Range<usize>> {
    digit_runs(reading, surface)
        .into_iter()
        .filter(|&(_, kind)| kind == DigitRun::Made)
        .map(|(range, _)| range)
        .collect()
}

/// 表記の中に、model が足した、読みのどの文字にも当たらない半角の数字があるか。
///
/// model は、直前の文の語をくり返して、読みに無い数字を足すことがある（「1かい」が「1回1回」）。
pub(crate) fn adds_digits(reading: &str, surface: &str) -> bool {
    digit_runs(reading, surface)
        .iter()
        .any(|&(_, kind)| kind == DigitRun::Added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// 範囲が 1 つの並び。
    fn one(start: usize, end: usize) -> Vec<Range<usize>> {
        vec![Range { start, end }]
    }

    #[test]
    fn made_digits_digits_made_from_kana_are_found() {
        assert_eq!(made_digits("いっかい", "1回"), one(0, 1));
        assert_eq!(made_digits("ひゃくえん", "100円"), one(0, 3));
        assert_eq!(made_digits("もういっかいやる", "もう1回やる"), one(6, 7));
        assert_eq!(
            made_digits("じゅうにがつさんじゅうにち", "12月30日"),
            [0..2, 5..7]
        );
    }

    #[test]
    fn made_digits_typed_digits_are_not_found() {
        assert_eq!(made_digits("1かい", "1回"), []);
        assert_eq!(made_digits("100えん", "100円"), []);
        assert_eq!(made_digits("だい3しょう", "第3章"), []);
        // 数字が無い表記と、全角の数字。
        assert_eq!(made_digits("いっかい", "一回"), []);
        assert_eq!(made_digits("いっかい", "１回"), []);
        assert_eq!(made_digits("", ""), []);
    }

    #[test]
    fn adds_digits_digits_that_match_no_reading_are_found() {
        // model が、直前の文の語をくり返して、読みに無い数字を足した表記。
        assert!(adds_digits("1かい", "1回1回"));
        assert!(adds_digits("4かい", "4回4回"));
        assert!(adds_digits("ごにん", "5人3人"));
        assert!(adds_digits("かい", "回1回"));
        assert!(adds_digits("1かい", "1回2"));
    }

    #[test]
    fn adds_digits_typed_digits_and_digits_made_from_kana_are_not_added() {
        for (reading, surface) in [
            ("1かい", "1回"),
            ("いっかい", "1回"),
            ("いっこ", "1個"),
            ("ふたり", "2人"),
            ("みっか", "3日"),
            ("よっか", "4日"),
            ("はつか", "20日"),
            ("とおか", "10日"),
            ("ついたち", "1日"),
            ("ひゃくえん", "100円"),
            ("ひゃくぱーせんと", "100%"),
            ("じゅうにがつさんじゅうにち", "12月30日"),
            ("3がつみっか", "3月3日"),
            ("だいいち", "第1"),
            ("いっかい", "一回"),
            ("きょう", "今日"),
            ("", ""),
        ] {
            assert!(!adds_digits(reading, surface), "{reading} {surface}");
        }
    }

    #[test]
    fn made_digits_digit_read_in_one_kana_left_of_a_kanji_read_in_one_kana_is_found() {
        // 漢字が、数字の分の読みも取る当て方（「時」が「にじ」）を選ばない。
        for (reading, surface) in [
            ("にじかん", "2時間"),
            ("ごじに", "5時に"),
            ("くじから", "9時から"),
            ("にじはん", "2時半"),
            ("ごこ", "5個"),
            ("よじまで", "4時まで"),
            ("にじ", "2次"),
        ] {
            assert_eq!(
                made_digits(reading, surface),
                one(0, 1),
                "{reading} {surface}"
            );
            assert!(!adds_digits(reading, surface), "{reading} {surface}");
        }
        assert_eq!(made_digits("ごごにじに", "午後2時に"), one(6, 7));
        assert_eq!(made_digits("じゅうにじ", "12時"), one(0, 2));
    }

    #[test]
    fn adds_digits_digit_that_does_not_read_as_the_reading_is_added() {
        // 数字の読みが、読みの中の位置に無い。
        assert!(adds_digits("かい", "1回"));
        assert!(adds_digits("じかん", "2時間"));
        // 右が漢字でない数字は、数える語の左の数字ではない。助詞の「に」を数字にした表記である。
        assert!(adds_digits("きかくに", "企画2"));
        assert!(adds_digits("ふろに", "風呂2"));
    }

    #[test]
    fn made_digits_digits_that_match_no_reading_are_not_made_from_kana() {
        assert_eq!(made_digits("1かい", "1回1回"), []);
        assert_eq!(made_digits("かい", "回1回"), []);
    }

    #[test]
    fn made_digits_typed_and_made_digits_are_told_apart_by_the_position_in_the_reading() {
        assert_eq!(made_digits("3がつみっか", "3月3日"), one(4, 5));
        assert_eq!(made_digits("みっか3じ", "3日3時"), one(0, 1));
        assert_eq!(made_digits("3がつ3か", "3月3日"), []);
    }

    /// 文節を「表記（読み）」の形で並べる。
    fn split(reading: &str, surface: &str) -> Vec<String> {
        segments(reading, surface)
            .into_iter()
            .map(|segment| format!("{}（{}）", segment.surface, segment.reading))
            .collect()
    }

    /// 文節の表記だけを並べる。
    fn surfaces(reading: &str, surface: &str) -> Vec<String> {
        segments(reading, surface)
            .into_iter()
            .map(|segment| segment.surface)
            .collect()
    }

    #[test]
    fn segments_split_after_hiragana_followed_by_other_characters() {
        assert_eq!(
            split("あたらしいがめんについかする", "新しい画面に追加する"),
            [
                "新しい（あたらしい）",
                "画面に（がめんに）",
                "追加する（ついかする）"
            ]
        );
        assert_eq!(
            split("あたらしいきかく", "新しい企画"),
            ["新しい（あたらしい）", "企画（きかく）"]
        );
        // カタカナ、数字、英字の前でも区切る。
        assert_eq!(
            split(
                "あたらしいさーばーの100だいをSlackで",
                "新しいサーバーの100台をSlackで"
            ),
            [
                "新しい（あたらしい）",
                "サーバーの（さーばーの）",
                "100台を（100だいを）",
                "Slackで（Slackで）"
            ]
        );
    }

    #[test]
    fn segments_do_not_split_between_other_character_kinds() {
        // ひらがなが続く所と、漢字が続く所では、区切らない。
        assert_eq!(
            split("かくにんしてください", "確認してください"),
            ["確認してください（かくにんしてください）"]
        );
        assert_eq!(
            split("きのうがっこうにいきました", "昨日学校に行きました"),
            ["昨日学校に（きのうがっこうに）", "行きました（いきました）"]
        );
        assert_eq!(
            split("だい3しょうをよむ", "第3章を読む"),
            ["第3章を（だい3しょうを）", "読む（よむ）"]
        );
        // 「ー」は、左のカタカナとつながる。
        assert_eq!(
            split("めーるをおくる", "メールを送る"),
            ["メールを（めーるを）", "送る（おくる）"]
        );
        assert_eq!(split("らーめん", "らーめん"), ["らーめん（らーめん）"]);
    }

    #[test]
    fn segments_split_after_the_particle_wo() {
        assert_eq!(
            split("てつづきをする", "手続きをする"),
            ["手続きを（てつづきを）", "する（する）"]
        );
        assert_eq!(
            split("これをください", "これをください"),
            ["これを（これを）", "ください（ください）"]
        );
    }

    #[test]
    fn segments_keep_the_honorific_prefix_with_the_next_kanji() {
        assert_eq!(surfaces("おねがいします", "お願いします"), ["お願いします"]);
        assert_eq!(
            surfaces("とりけしをおねがいします", "取り消しをお願いします"),
            ["取り消しを", "お願いします"]
        );
        // 「お」「ご」の左がひらがなのときは、「お」「ご」の直前で区切る。
        assert_eq!(
            split(
                "しりょうのごかくにんをおねがいします",
                "資料のご確認をお願いします"
            ),
            [
                "資料の（しりょうの）",
                "ご確認を（ごかくにんを）",
                "お願いします（おねがいします）"
            ]
        );
        // 「お」「ご」の右が漢字でないときは、変えない。
        assert_eq!(surfaces("しておく", "しておく"), ["しておく"]);
        assert_eq!(surfaces("かいご", "介ご"), ["介ご"]);
    }

    #[test]
    fn segments_keep_one_okurigana_between_kanji() {
        for (reading, surface) in [
            ("とりけし", "取り消し"),
            ("ひっこし", "引っ越し"),
            ("うちあわせ", "打ち合わせ"),
            ("うけとる", "受け取る"),
            ("たべもの", "食べ物"),
        ] {
            assert_eq!(surfaces(reading, surface), [surface], "{surface}");
        }
        // 助詞と同じ文字と、2 文字以上のひらがなの後ろでは、区切る。
        assert_eq!(surfaces("わたしのほん", "私の本"), ["私の", "本"]);
        assert_eq!(surfaces("たかいやま", "高い山"), ["高い", "山"]);
        assert_eq!(surfaces("みてまわる", "見て回る"), ["見て", "回る"]);
        assert_eq!(surfaces("はなしたひと", "話した人"), ["話した", "人"]);
    }

    #[test]
    fn segments_attach_punctuation_and_brackets_to_a_neighbor() {
        assert_eq!(
            split("きょうは、あめがふるらしい。", "今日は、雨が降るらしい。"),
            [
                "今日は、（きょうは、）",
                "雨が（あめが）",
                "降るらしい。（ふるらしい。）"
            ]
        );
        // 開く括弧は右の文節に付き、閉じる括弧は左の文節に付く。
        assert_eq!(
            split("「てすと」です。", "「テスト」です。"),
            ["「テスト」（「てすと」）", "です。（です。）"]
        );
        assert_eq!(
            split("かれは（たぶん）こない", "彼は（多分）来ない"),
            [
                "彼は（かれは）",
                "（多分）（（たぶん））",
                "来ない（こない）"
            ]
        );
        // 表記の先頭の句読点は、右の文節に付く。
        assert_eq!(
            split("、つぎのしりょう", "、次の資料"),
            ["、次の（、つぎの）", "資料（しりょう）"]
        );
        assert_eq!(split("。", "。"), ["。（。）"]);
        assert_eq!(
            split("ほんとう？！", "本当？！"),
            ["本当？！（ほんとう？！）"]
        );
        // ほかの記号は、両側の文字とつながる。
        assert_eq!(split("やま／かわ", "山／川"), ["山／川（やま／かわ）"]);
        assert_eq!(split("100％です", "100％です"), ["100％です（100％です）"]);
    }

    #[test]
    fn segments_never_make_a_segment_of_marks_only() {
        assert_eq!(surfaces("あ（「い", "あ（「い"), ["あ", "（「い"]);
        assert_eq!(surfaces("あ」「い", "あ」「い"), ["あ」", "「い"]);
        assert_eq!(surfaces("あ（、）い", "あ（、）い"), ["あ（、）", "い"]);
        assert_eq!(surfaces("あ「", "あ「"), ["あ「"]);
        assert_eq!(surfaces("「」", "「」"), ["「」"]);
        assert_eq!(surfaces("、。あ", "、。亜"), ["、。亜"]);
    }

    #[test]
    fn segments_choose_the_usual_reading_length_when_kana_repeat() {
        // 同じかなが続く所は、読みの位置が 2 つ以上ありうる。
        assert_eq!(
            split("えいががおわって", "映画が終わって"),
            ["映画が（えいがが）", "終わって（おわって）"]
        );
        assert_eq!(
            split("もののみかたがかわる", "物の見方が変わる"),
            ["物の（ものの）", "見方が（みかたが）", "変わる（かわる）"]
        );
        assert_eq!(
            split("そのひととはなす", "その人と話す"),
            ["その（その）", "人と（ひとと）", "話す（はなす）"]
        );
        // 読みの区切りは、「ん」と小さいかなの前に来ない。
        assert_eq!(
            split("しんぶんをよんだ", "新聞を読んだ"),
            ["新聞を（しんぶんを）", "読んだ（よんだ）"]
        );
        assert_eq!(
            split("きょうはしゃちょうがくる", "今日は社長が来る"),
            [
                "今日は（きょうは）",
                "社長が（しゃちょうが）",
                "来る（くる）"
            ]
        );
    }

    #[test]
    fn segments_align_characters_the_model_made() {
        // model がかなから作った数字。
        assert_eq!(
            split("きょうはさんにんでいく", "今日は3人で行く"),
            ["今日は（きょうは）", "3人で（さんにんで）", "行く（いく）"]
        );
        // 読みと違うかな。
        assert_eq!(
            split("いっかげつもたった", "1ヶ月も経った"),
            ["1ヶ月も（いっかげつも）", "経った（たった）"]
        );
        assert_eq!(
            split("こんぴゅーたをかう", "コンピュータを買う"),
            ["コンピュータを（こんぴゅーたを）", "買う（かう）"]
        );
        // 読みに無い記号は、左の文節に付く。
        assert_eq!(
            split("げんきです", "元気です。"),
            ["元気です。（げんきです）"]
        );
        assert_eq!(
            split("にゅーよーくだうがあがる", "ニューヨーク・ダウが上がる"),
            [
                "ニューヨーク・ダウが（にゅーよーくだうが）",
                "上がる（あがる）"
            ]
        );
    }

    #[test]
    fn segments_typed_digits_and_letters_are_not_read_as_kanji_readings() {
        assert_eq!(
            split("3がつ3かにあう", "3月3日に会う"),
            ["3月3日に（3がつ3かに）", "会う（あう）"]
        );
        assert_eq!(
            split("しゃないのWi-Fiにつなぐ", "社内のWi-Fiにつなぐ"),
            ["社内の（しゃないの）", "Wi-Fiにつなぐ（Wi-Fiにつなぐ）"]
        );
        assert_eq!(
            split("かいぎは10じからです", "会議は10時からです"),
            ["会議は（かいぎは）", "10時からです（10じからです）"]
        );
    }

    #[test]
    fn segments_without_an_alignment_are_one_segment() {
        assert_eq!(split("", ""), ["（）"]);
        assert_eq!(split("あ", ""), ["（あ）"]);
        assert_eq!(split("", "亜"), ["亜（）"]);
        // 表記が短すぎて、読みを当てきれない。
        let long = "あ".repeat(40);
        assert_eq!(split(&long, "亜の亜"), [format!("亜の亜（{long}）")]);
    }

    #[test]
    fn segments_with_no_reading_are_joined_to_a_neighbor() {
        // 表記が、読みより長い。
        assert_eq!(split("あ", "亜の亜の亜"), ["亜の亜の亜（あ）"]);
        assert_eq!(split("か", "これは蚊"), ["これは蚊（か）"]);
    }

    #[test]
    fn drop_added_marks_removes_marks_that_match_no_reading() {
        assert_eq!(drop_added_marks("げんきです", "元気です。"), "元気です");
        assert_eq!(drop_added_marks("あたらしい", "新しい!"), "新しい");
        assert_eq!(drop_added_marks("きかく", "企画!"), "企画");
        assert_eq!(drop_added_marks("きのう", "昨日！？"), "昨日");
        assert_eq!(
            drop_added_marks("にゅーよーくだうが", "ニューヨーク・ダウが"),
            "ニューヨークダウが"
        );
        assert_eq!(drop_added_marks("こころざし", "志。"), "志");
        assert_eq!(drop_added_marks("いただき", "頂!"), "頂");
        assert_eq!(drop_added_marks("わたしのほん", "私の本。"), "私の本");
    }

    #[test]
    fn drop_added_marks_keeps_marks_made_from_kana_on_both_sides_of_a_kana() {
        assert_eq!(drop_added_marks("まるとばつ", "○と×"), "○と×");
        assert_eq!(drop_added_marks("かっことかっこ", "()と()"), "()と()");
        assert_eq!(drop_added_marks("ねこのほし", "🐱の⭐"), "🐱の⭐");
        assert_eq!(
            drop_added_marks("まるとばつとさんかく", "○と×と△"),
            "○と×と△"
        );
    }

    #[test]
    fn drop_added_marks_keeps_typed_marks_and_marks_made_from_kana() {
        for (reading, surface) in [
            ("きょうは、さんにん。", "今日は、3人。"),
            ("げんきです。", "元気です。"),
            ("100％たっせい", "100％達成"),
            ("やま／かわ", "山／川"),
            ("「かっこ」", "「括弧」"),
            ("かっこ", "()"),
            ("かっこでくくる", "()でくくる"),
            ("みぎやじるし", "右→"),
            // model がかなから作った、ほかの言語の文字と全角の英数字は、記号ではない。
            ("きどうせんしぜーたがんだむ", "機動戦士Ζガンダム"),
            ("えーびーしー", "ＡＢＣ"),
            ("ぱーせんと", "％"),
            ("100ぱーせんと", "100％"),
            // model がかなから作った数字の隣の「%」。
            ("ひゃくぱーせんと", "100%"),
            ("ひゃくぱーせんと", "100％"),
            ("ごぱーせんと", "5%"),
            ("じゅっぱーせんと", "10%"),
            ("なんぱーせんと", "何%"),
            ("きゅうじゅうきゅうぱーせんとです", "99%です"),
            ("ごぱーせんと", "五%"),
            ("、つぎの", "、次の"),
            ("きょうとではたらく", "京都で働く"),
            ("", ""),
            ("あ", "!"),
            ("", "。"),
        ] {
            assert_eq!(drop_added_marks(reading, surface), surface, "{reading}");
        }
        // 読みに「ぱーせんと」が無いときの「%」は、model が足した記号である。
        assert_eq!(drop_added_marks("ひゃく", "100%"), "100");
        assert_eq!(drop_added_marks("ひゃくえん", "100%円"), "100円");
        // 打った記号の隣に model が足した記号は、消える。
        assert_eq!(drop_added_marks("げんき。", "元気。！"), "元気。");
        assert_eq!(drop_added_marks("「てすと」", "「テスト」。"), "「テスト」");
        assert_eq!(drop_added_marks("（かっこ）", "（()）。"), "（()）");
    }

    /// かなから作った記号を調べた結果を、かなに戻した表記、全体が記号か、句読点があるか、絵文字があるかの組で返す。
    fn made(reading: &str, surface: &str) -> Option<(String, bool, bool, bool)> {
        made_marks(reading, surface)
            .map(|made| (made.restored, made.whole, made.punctuation, made.emoji))
    }

    /// `made` が返す組を作る。
    fn restored(
        surface: &str,
        whole: bool,
        punctuation: bool,
        emoji: bool,
    ) -> Option<(String, bool, bool, bool)> {
        Some((surface.to_owned(), whole, punctuation, emoji))
    }

    #[test]
    fn made_marks_surface_without_marks_made_from_kana_has_none() {
        for (reading, surface) in [
            ("かな", "仮名"),
            ("きょうは、さんにん。", "今日は、3人。"),
            ("げんきです。", "元気です。"),
            ("「かっこ」", "「括弧」"),
            ("やま／かわ", "山／川"),
            ("100％たっせい", "100％達成"),
            // 「%」は、読みが決まっている記号で、かなから作った記号に数えない。
            ("ひゃくぱーせんと", "100%"),
            ("ごぱーせんと", "5%"),
            ("ぱーせんと", "%"),
            ("なんぱーせんと", "何％"),
            // model が足した、読みのどの文字にも当たらない記号は、かなから作った記号ではない。
            ("げんきです", "元気です。"),
            ("", "。"),
            ("", ""),
        ] {
            assert_eq!(made(reading, surface), None, "{reading} {surface}");
        }
    }

    #[test]
    fn made_marks_whole_reading_made_into_marks_is_whole() {
        assert_eq!(made("かける", "×"), restored("かける", true, false, false));
        assert_eq!(made("まる", "○"), restored("まる", true, false, false));
        assert_eq!(made("ひく", "−"), restored("ひく", true, false, false));
        assert_eq!(made("かっこ", "()"), restored("かっこ", true, false, false));
        assert_eq!(
            made("まるまる", "○○"),
            restored("まるまる", true, false, false)
        );
        // 読みに打った記号は、記号に数える。
        assert_eq!(
            made("かっこ。", "()。"),
            restored("かっこ。", true, false, false)
        );
        assert_eq!(
            made("「まる」", "「○」"),
            restored("「まる」", true, false, false)
        );
    }

    #[test]
    fn made_marks_part_of_the_reading_made_into_marks_is_restored_to_kana() {
        assert_eq!(
            made("こまる", "コ○"),
            restored("コまる", false, false, false)
        );
        assert_eq!(
            made("こまる", "こ○"),
            restored("こまる", false, false, false)
        );
        assert_eq!(
            made("かけるが", "×が"),
            restored("かけるが", false, false, false)
        );
        assert_eq!(
            made("かけるなら", "×なら"),
            restored("かけるなら", false, false, false)
        );
        assert_eq!(
            made("かっこでかこむ", "()で囲む"),
            restored("かっこで囲む", false, false, false)
        );
        assert_eq!(
            made("やせいみにかけるが、", "野生ミニ×が、"),
            restored("野生ミニかけるが、", false, false, false)
        );
        // 数字と英字の隣の記号も、表記の一部である。
        assert_eq!(
            made("5かける3", "5×3"),
            restored("5かける3", false, false, false)
        );
        // 記号が 2 か所にあるときは、どちらもかなに戻す。
        assert_eq!(
            made("まるとばつ", "○と×"),
            restored("まるとばつ", false, false, false)
        );
        assert_eq!(
            made("かっことかっこ", "()と()"),
            restored("かっことかっこ", false, false, false)
        );
    }

    #[test]
    fn made_marks_punctuation_made_from_kana_is_found() {
        assert_eq!(
            made("のぞましい", "、ぞましい"),
            restored("のぞましい", false, true, false)
        );
        assert_eq!(
            made("うんん", "う？？"),
            restored("うんん", false, true, false)
        );
        assert_eq!(
            made("だとおもいますけど", "だと思います。"),
            restored("だと思いますけど", false, true, false)
        );
        assert_eq!(made("んー", "？"), restored("んー", true, true, false));
        // かなから作った記号に、model が句読点を混ぜた表記。
        assert_eq!(
            made("かっこ", "()!)"),
            restored("かっこ", true, true, false)
        );
        assert_eq!(made("かっこ", "()!"), restored("かっこ", true, true, false));
        // 読みに打った句読点は、かなから作った記号ではない。
        assert_eq!(
            made("まる。", "○。"),
            restored("まる。", true, false, false)
        );
    }

    #[test]
    fn made_marks_emoji_made_from_kana_is_found() {
        assert_eq!(made("ほし", "⭐"), restored("ほし", true, false, true));
        assert_eq!(made("ねこ", "🐱"), restored("ねこ", true, false, true));
        assert_eq!(
            made("ちゅうごく", "🇨🇳"),
            restored("ちゅうごく", true, false, true)
        );
        assert_eq!(
            made("けいかい", "⚠\u{fe0f}"),
            restored("けいかい", true, false, true)
        );
        assert_eq!(
            made("ねこの", "🐱の"),
            restored("ねこの", false, false, true)
        );
        // 文字の記号は、絵文字ではない。
        assert_eq!(made("ほし", "☆"), restored("ほし", true, false, false));
        assert_eq!(
            made("やじるし", "→"),
            restored("やじるし", true, false, false)
        );
        assert_eq!(made("こめ", "※"), restored("こめ", true, false, false));
    }

    #[test]
    fn is_emoji_pictographs_are_emoji_and_text_symbols_are_not() {
        for c in "⭐⭕🐱🐈🌟🇯🇵🀄🫣✅❗☔⌚\u{fe0f}\u{20e3}".chars() {
            assert!(is_emoji(c), "{c}");
        }
        for c in "×○☆★→※〒♪−%()・、。⚠♨☝©あ亜aA1\u{fe0e}".chars() {
            assert!(!is_emoji(c), "{c}");
        }
    }

    /// 読みに入る文字。ひらがな、数字、記号、英字を混ぜる。
    fn any_reading() -> impl Strategy<Value = String> {
        "[あ-おかきしのをんっゃーおご0-9A-Za-z、。？！％「」（）・]{0,24}"
    }

    /// model が返す文字。かな、漢字、数字、記号、英字を混ぜる。
    fn any_surface() -> impl Strategy<Value = String> {
        "[あ-おかきしのをんっゃーおごア-オヶ一-十0-9A-Za-z、。？！％「」（）・!]{0,24}"
    }

    proptest! {
        #[test]
        fn segments_join_back_to_the_reading_and_the_surface(
            reading in any_reading(), surface in any_surface()
        ) {
            let parts = segments(&reading, &surface);
            let joined_reading: String = parts.iter().map(|part| part.reading.as_str()).collect();
            let joined_surface: String = parts.iter().map(|part| part.surface.as_str()).collect();
            prop_assert_eq!(joined_reading, reading.clone());
            prop_assert_eq!(joined_surface, surface.clone());
            prop_assert!(!parts.is_empty());
            if parts.len() > 1 {
                for part in &parts {
                    prop_assert!(!part.reading.is_empty(), "{:?}", parts);
                    prop_assert!(!part.surface.is_empty(), "{:?}", parts);
                    // 記号だけの文節は無い。
                    let chars: Vec<char> = part.surface.chars().collect();
                    prop_assert!(kinds(&chars).iter().any(|&kind| kind != Kind::Mark), "{:?}", parts);
                }
            }
        }

        #[test]
        fn segments_any_text_does_not_panic(reading in "\\PC{0,20}", surface in "\\PC{0,20}") {
            let parts = segments(&reading, &surface);
            let joined_reading: String = parts.iter().map(|part| part.reading.as_str()).collect();
            let joined_surface: String = parts.iter().map(|part| part.surface.as_str()).collect();
            prop_assert_eq!(joined_reading, reading);
            prop_assert_eq!(joined_surface, surface);
        }

        #[test]
        fn segments_surface_equal_to_the_reading_keeps_every_position(reading in any_reading()) {
            // 表記が読みと同じときは、文節の読みと表記が同じになる。
            for part in segments(&reading, &reading) {
                prop_assert_eq!(part.reading, part.surface);
            }
        }

        #[test]
        fn drop_added_marks_only_removes_marks(reading in any_reading(), surface in any_surface()) {
            let kept = drop_added_marks(&reading, &surface);
            // 残った文字は、表記の中に、同じ順番で並んでいる。
            let mut rest = surface.chars();
            prop_assert!(kept.chars().all(|c| rest.any(|d| d == c)));
            // 記号でない文字は、すべて残る。
            let chars: Vec<char> = surface.chars().collect();
            let kinds = kinds(&chars);
            let others: String = chars.iter().zip(&kinds).filter(|(_, kind)| **kind != Kind::Mark).map(|(c, _)| *c).collect();
            let kept_chars: Vec<char> = kept.chars().collect();
            let kept_kinds = super::kinds(&kept_chars);
            let kept_others: String = kept_chars.iter().zip(&kept_kinds).filter(|(_, kind)| **kind != Kind::Mark).map(|(c, _)| *c).collect();
            prop_assert_eq!(kept_others, others);
            prop_assert_eq!(kept.is_empty(), surface.is_empty());
        }

        #[test]
        fn drop_added_marks_keeps_a_surface_equal_to_the_reading(reading in any_reading()) {
            prop_assert_eq!(drop_added_marks(&reading, &reading), reading);
        }

        #[test]
        fn made_marks_only_replaces_marks_with_kana_of_the_reading(
            reading in any_reading(), surface in "[あ-おかきしのをんっゃーア-オ一-十0-9A-Za-z、。？！％「」（）・!×○%🐱⭐]{0,24}"
        ) {
            let Some(made) = made_marks(&reading, &surface) else {
                return Ok(());
            };
            // 記号でない文字は、すべて、同じ順番で残る。
            let others = |text: &str| -> String {
                let chars: Vec<char> = text.chars().collect();
                let kinds = kinds(&chars);
                chars.iter().zip(&kinds).filter(|(_, kind)| **kind != Kind::Mark).map(|(c, _)| *c).collect()
            };
            let mut rest = made.restored.chars();
            prop_assert!(others(&surface).chars().all(|c| rest.any(|d| d == c)), "{:?}", made);
            prop_assert_ne!(&made.restored, &surface);
            prop_assert_eq!(made.whole, others(&surface).is_empty());
            prop_assert_eq!(made.emoji && !surface.chars().any(is_emoji), false);
        }

        #[test]
        fn made_marks_surface_equal_to_the_reading_has_none(reading in any_reading()) {
            prop_assert_eq!(made_marks(&reading, &reading), None);
        }

        #[test]
        fn made_marks_any_text_does_not_panic(reading in "\\PC{0,20}", surface in "\\PC{0,20}") {
            let _ = made_marks(&reading, &surface);
        }
    }
}
