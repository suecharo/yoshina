//! カタカナの語と英語のつづりの表と、候補の一覧に入れる英語の候補。

use std::ops::Range;
use std::sync::OnceLock;

use crate::candidate::Candidate;
use crate::kana::{is_japanese, is_kanji};

/// カタカナの語と英語のつづりの表。先にある表から引く。
///
/// 1 行は、カタカナの語と、英語のつづりを tab で区切ってある。同じ語の行は、先に使うつづりが先にある。
/// `#` で始まる行は、説明である。つづりが空の行は、英語のつづりが無い語である（「パン」）。
const SOURCES: [&str; 3] = [
    include_str!("../data/english/yoshina.tsv"),
    include_str!("../data/english/unidic.tsv"),
    include_str!("../data/english/jmdict.tsv"),
];

/// 表に無い語を分けるときの、語の数の上限。語の数が多い分け方は、別の語のつづりになりやすい。
const MAX_PARTS: usize = 3;

/// 表の語に分ける語の、文字の数の上限。
const MAX_SPLIT_CHARS: usize = 24;

/// 候補に並べる、同じ読みの別のつづりの数の上限。
const MAX_OTHER_SPELLINGS: usize = 2;

/// カタカナの語と、英語のつづりの組。語の順に並べてある。
type Table = Vec<(&'static str, &'static str)>;

fn tables() -> &'static [Table; 3] {
    static TABLES: OnceLock<[Table; 3]> = OnceLock::new();
    TABLES.get_or_init(|| SOURCES.map(parse))
}

fn parse(source: &'static str) -> Table {
    let mut rows: Table = source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .collect();
    // 同じ語の行の順番は変えない。
    rows.sort_by_key(|&(word, _)| word);
    rows
}

/// カタカナの語の、英語のつづりを返す。先頭が、先に使うつづりである。表から決まらないときは、空である。
///
/// 表に無い語は、表の語に分けて、つづりを空白でつなぐ。
pub(crate) fn spellings(word: &str) -> Vec<String> {
    let rows = whole(word);
    if !rows.is_empty() {
        // 英語のつづりが無い語は、つづりが空である。語を分けない。
        return rows
            .iter()
            .filter(|(_, spelling)| !spelling.is_empty())
            .map(|&(_, spelling)| spelling.to_owned())
            .collect();
    }
    match split(word) {
        Some(parts) => vec![parts.join(" ")],
        None => Vec::new(),
    }
}

/// 表にある語の行を返す。先にある表の行だけを返す。
///
/// 3 文字以上の語は、語尾の「ー」の有無を区別しない（「サーバ」と「サーバー」）。
/// 短い語は、「ー」の有無で別の語になる（「ア」と「アー」）。
fn whole(word: &str) -> &'static [(&'static str, &'static str)] {
    let other = match word.strip_suffix('ー') {
        Some(stem) => stem.to_owned(),
        None => format!("{word}ー"),
    };
    let long = |form: &str| form.chars().count() >= 3;
    let forms = if long(word) && long(&other) {
        vec![word, other.as_str()]
    } else {
        vec![word]
    };
    for table in tables() {
        for &form in &forms {
            let start = table.partition_point(|&(key, _)| key < form);
            let end = start + table[start..].partition_point(|&(key, _)| key == form);
            if start < end {
                return &table[start..end];
            }
        }
    }
    &[]
}

/// 表に無い語を、表の語に分けて、語ごとの、先に使うつづりを返す。分けられないときは `None` を返す。
///
/// 語の数が最も少ない分け方を選ぶ。語の数が同じときは、左の語が長い分け方を選ぶ。
/// 分けた語が短いと、別の語のつづりになる（「アップストリーム」が「up strike ream」）。
/// 1 文字の語には分けない。2 文字の語は、2 つに分けるときに、1 つだけ使う。
fn split(word: &str) -> Option<Vec<&'static str>> {
    // 文字の境界の位置（byte）。
    let bounds: Vec<usize> = word
        .char_indices()
        .map(|(at, _)| at)
        .chain([word.len()])
        .collect();
    if bounds.len() - 1 > MAX_SPLIT_CHARS {
        return None;
    }
    let mut best: Option<Vec<Range<usize>>> = None;
    walk(word, &bounds, 0, &mut Vec::new(), &mut best);
    let parts = best?;
    Some(
        parts
            .into_iter()
            .map(|part| whole(&word[bounds[part.start]..bounds[part.end]])[0].1)
            .collect(),
    )
}

/// `start` の位置から右を、表の語に分ける。`parts` は、左にある語の範囲（文字の位置）である。
fn walk(
    word: &str,
    bounds: &[usize],
    start: usize,
    parts: &mut Vec<Range<usize>>,
    best: &mut Option<Vec<Range<usize>>>,
) {
    // 語の数が、見つけた分け方より少なくならない分け方は、調べない。
    if best
        .as_ref()
        .is_some_and(|found| parts.len() >= found.len())
    {
        return;
    }
    let end = bounds.len() - 1;
    if start == end {
        let short = parts.iter().filter(|part| part.len() == 2).count();
        if parts.len() >= 2 && (short == 0 || (short == 1 && parts.len() == 2)) {
            *best = Some(parts.clone());
        }
        return;
    }
    if parts.len() == MAX_PARTS {
        return;
    }
    // 左の語が長い分け方を、先に調べる。
    for next in (start + 2..=end).rev() {
        let rows = whole(&word[bounds[start]..bounds[next]]);
        if rows
            .first()
            .is_some_and(|(_, spelling)| !spelling.is_empty())
        {
            parts.push(start..next);
            walk(word, bounds, next, parts, best);
            parts.pop();
        }
    }
}

/// 候補の一覧に、英語の候補を入れる。
///
/// `list` の先頭の `leading` 個は、変換で表示した表記と、model が作った表記で、位置を変えない。
/// 表記の中のカタカナの並びが 1 つで、並びのつづりが表から決まるときに、カタカナの並びをつづりにした候補を入れる。
/// 変換で表示した表記から決まらないときは、model が作った表記から決める。
/// `left` と `right` は、同じ変換の中で、左と右にある表記である。
/// つづりと、隣のかなと漢字の間には、半角の空白を入れる。
///
/// - `leading` 個のすぐ後ろに、表のつづりの候補を入れる。空白を入れない候補は、その次に入れる
/// - model が作った英字だけの候補は、表のつづりと違うときに、大文字と小文字の形が同じ、表のつづりに置き換える。
///   model が直前の文に合わせて選んだ形の順番を、残すためである。つづりの略（「television」の「TV」）は、置き換えない
/// - 一覧に無い形と、同じ読みの別のつづりを、末尾に足す
pub(crate) fn add_english(list: &mut Vec<Candidate>, leading: usize, left: &str, right: &str) {
    let leading = leading.min(list.len());
    let spelled = list[..leading].iter().find_map(|candidate| {
        let surface = candidate.surface.clone();
        let run = katakana_run(&surface)?;
        let found = spellings(&surface[run.clone()]);
        (!found.is_empty()).then_some((surface, run, found))
    });
    let Some((surface, run, found)) = spelled else {
        return;
    };
    let base = &found[0];
    let frame = Frame::around(&surface, run, left, right);

    let mut out: Vec<Candidate> = Vec::with_capacity(list.len() + 6);
    out.extend_from_slice(&list[..leading]);
    push_new(&mut out, Candidate::new(frame.spaced(base)));
    push_new(&mut out, Candidate::new(frame.plain(base)));
    for candidate in &list[leading..] {
        let replaced = match frame.middle(&candidate.surface) {
            // model が作った、表のつづり。大文字と小文字の形は、model が作った形のままにする。
            Some(middle) if is_spelling(middle, &found) => Candidate::new(frame.spaced(middle)),
            Some(middle) if abbreviates(middle, &found) => candidate.clone(),
            Some(middle) => Candidate::new(frame.spaced(&same_case(middle, base))),
            None => candidate.clone(),
        };
        push_new(&mut out, replaced);
    }
    let forms = [lower(base), capital(base), upper(base)];
    let others = found.iter().skip(1).take(MAX_OTHER_SPELLINGS);
    for spelling in forms.iter().chain(others) {
        push_new(&mut out, Candidate::new(frame.spaced(spelling)));
    }
    *list = out;
}

/// 表記の中の、カタカナの語を返す。カタカナの並びが 1 つのときだけ返す。
pub(crate) fn katakana_word(surface: &str) -> Option<&str> {
    katakana_run(surface).map(|run| &surface[run])
}

/// 表記の中のカタカナの語を、英語のつづりにした表記を返す。
///
/// `left` と `right` は、同じ変換の中で、左と右にある表記である。
/// `spaced` のときは、つづりと、隣のかなと漢字の間に、半角の空白を入れる。
pub(crate) fn spelled(
    surface: &str,
    spelling: &str,
    spaced: bool,
    left: &str,
    right: &str,
) -> Option<String> {
    let run = katakana_run(surface)?;
    let frame = Frame::around(surface, run, left, right);
    Some(if spaced {
        frame.spaced(spelling)
    } else {
        frame.plain(spelling)
    })
}

/// `confirmed` が、`surface` の中のカタカナの語を英語のつづりにした表記のときに、つづりと、空白を入れた表記かを返す。
///
/// つづりの隣に、かなも漢字も無いときは、空白を入れた表記と数える。空白を入れる所が無いためである。
pub(crate) fn spelling_of(
    surface: &str,
    confirmed: &str,
    left: &str,
    right: &str,
) -> Option<(String, bool)> {
    let run = katakana_run(surface)?;
    let frame = Frame::around(surface, run, left, right);
    let spelling = frame.middle(confirmed)?;
    let spaced = confirmed == frame.spaced(spelling);
    Some((spelling.to_owned(), spaced))
}

/// 英語のつづりの左と右にある、表記の文字。
struct Frame<'a> {
    /// 同じ文節の中で、つづりの左にある文字。
    prefix: &'a str,
    /// 同じ文節の中で、つづりの右にある文字。
    suffix: &'a str,
    /// つづりの左に、空白を入れるか。
    space_before: bool,
    /// つづりの右に、空白を入れるか。
    space_after: bool,
}

impl<'a> Frame<'a> {
    /// `surface` の中の、`run` の範囲にあるつづりの、左と右の文字を調べる。
    ///
    /// つづりの隣の文字は、同じ文節の中に文字が無いときは、隣の文節（`left` と `right`）の文字である。
    fn around(surface: &'a str, run: Range<usize>, left: &str, right: &str) -> Self {
        let (prefix, suffix) = (&surface[..run.start], &surface[run.end..]);
        let before = prefix.chars().next_back().or(left.chars().next_back());
        let after = suffix.chars().next().or(right.chars().next());
        Frame {
            prefix,
            suffix,
            space_before: before.is_some_and(is_japanese),
            space_after: after.is_some_and(is_japanese),
        }
    }

    /// つづりと、隣のかなと漢字の間に、空白を入れた表記。
    fn spaced(&self, spelling: &str) -> String {
        let before = if self.space_before { " " } else { "" };
        let after = if self.space_after { " " } else { "" };
        format!("{}{before}{spelling}{after}{}", self.prefix, self.suffix)
    }

    /// 空白を入れない表記。
    fn plain(&self, spelling: &str) -> String {
        format!("{}{spelling}{}", self.prefix, self.suffix)
    }

    /// `surface` が、つづりの所だけが違う表記で、その所が英語のつづりの文字だけのときに、その所を返す。
    fn middle<'s>(&self, surface: &'s str) -> Option<&'s str> {
        let middle = surface
            .strip_prefix(self.prefix)?
            .strip_suffix(self.suffix)?
            .trim_matches(' ');
        is_english(middle).then_some(middle)
    }
}

/// `candidate` と同じ表記が `list` に無いときに、`list` の末尾に足す。
fn push_new(list: &mut Vec<Candidate>, candidate: Candidate) {
    if list
        .iter()
        .all(|listed| listed.surface != candidate.surface)
    {
        list.push(candidate);
    }
}

/// `letters` が、大文字と小文字の違いを除いて、表のつづりと同じか。
fn is_spelling(letters: &str, spellings: &[String]) -> bool {
    spellings
        .iter()
        .any(|spelling| spelling.eq_ignore_ascii_case(letters))
}

/// `letters` が、表のつづりの略か。3 文字以下で、文字が、つづりの中に同じ順番で並ぶ（「television」の「TV」）。
fn abbreviates(letters: &str, spellings: &[String]) -> bool {
    letters.len() <= 3
        && spellings.iter().any(|spelling| {
            let mut rest = spelling.chars();
            letters
                .chars()
                .all(|c| rest.any(|s| s.eq_ignore_ascii_case(&c)))
        })
}

/// `spelling` を、`letters` と同じ、大文字と小文字の形にする。
fn same_case(letters: &str, spelling: &str) -> String {
    let has_upper = letters.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = letters.chars().any(|c| c.is_ascii_lowercase());
    match (has_upper, has_lower) {
        (false, _) => lower(spelling),
        (true, false) if letters.len() > 1 => upper(spelling),
        _ => capital(spelling),
    }
}

fn lower(spelling: &str) -> String {
    spelling.to_ascii_lowercase()
}

fn upper(spelling: &str) -> String {
    spelling.to_ascii_uppercase()
}

/// 先頭の文字だけを大文字にする。ほかの文字は変えない（「GitHub」は「GitHub」のまま）。
fn capital(spelling: &str) -> String {
    let mut chars = spelling.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// 表記の中の、カタカナの並びの範囲（byte）を返す。並びが 1 つのときだけ返す。
///
/// 「ー」は、カタカナの隣にあるときに、並びに入る。「3ヶ月」の「ヶ」は、漢字と同じに扱うので、入らない。
fn katakana_run(surface: &str) -> Option<Range<usize>> {
    let mut found: Option<Range<usize>> = None;
    // 調べている並びの範囲と、並びにカタカナがあるか。
    let mut current: Option<(Range<usize>, bool)> = None;
    let ends = surface.char_indices().map(Some).chain([None]);
    for item in ends {
        let in_run = item.is_some_and(|(_, c)| matches!(c, 'ァ'..='ヺ' | 'ー') && !is_kanji(c));
        if let (Some((at, c)), true) = (item, in_run) {
            let (range, katakana) = current.get_or_insert((at..at, false));
            range.end = at + c.len_utf8();
            *katakana |= c != 'ー';
            continue;
        }
        if let Some((range, true)) = current.take() {
            if found.is_some() {
                return None;
            }
            found = Some(range);
        }
    }
    found
}

/// 英語のつづりの文字だけの文字列か。英字で始まり、英字、数字、空白、つづりの中の記号だけが並ぶ。
fn is_english(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " .'&+/-".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn found(word: &str) -> Vec<String> {
        spellings(word)
    }

    fn listed(surfaces: &[&str]) -> Vec<Candidate> {
        surfaces.iter().map(|&s| Candidate::new(s)).collect()
    }

    /// 英語の候補を入れた一覧の表記。
    fn english(surfaces: &[&str], left: &str, right: &str) -> Vec<String> {
        let mut list = listed(surfaces);
        add_english(&mut list, 1, left, right);
        list.into_iter().map(|c| c.surface).collect()
    }

    #[test]
    fn tables_have_katakana_words_and_ascii_spellings() {
        for (index, table) in tables().iter().enumerate() {
            assert!(!table.is_empty(), "{index}");
            for &(word, spelling) in table {
                assert!(
                    word.chars().all(|c| matches!(c, 'ァ'..='ヺ' | 'ー')),
                    "{index}: {word}"
                );
                // つづりが空の行は、英語のつづりが無い語である。
                assert!(
                    spelling.is_empty() || (is_english(spelling) && spelling.trim() == spelling),
                    "{index}: {word} {spelling}"
                );
            }
            // 同じ行は無い。つづりが空の語に、ほかの行は無い。
            for pair in table.windows(2) {
                assert!(pair[0].0 <= pair[1].0);
                if pair[0].0 == pair[1].0 {
                    assert_ne!(pair[0].1, pair[1].1, "{index}: {}", pair[0].0);
                    assert!(
                        !pair[0].1.is_empty() && !pair[1].1.is_empty(),
                        "{index}: {}",
                        pair[0].0
                    );
                }
            }
        }
    }

    #[test]
    fn spellings_word_in_the_tables_is_found() {
        // UniDic の表にある語。
        assert_eq!(found("コミット"), ["commit"]);
        assert_eq!(found("マージ"), ["merge"]);
        assert_eq!(found("デプロイ"), ["deploy"]);
        assert_eq!(found("イシュー"), ["issue"]);
        assert_eq!(found("ブランチ"), ["branch", "brunch"]);
        // JMdict の表にある複合語。
        assert_eq!(found("パスワード"), ["password"]);
        assert_eq!(found("ログイン"), ["login"]);
        assert_eq!(found("プルリクエスト"), ["pull request"]);
        // yoshina の表にある語は、ほかの表を引かない。
        assert_eq!(found("キャッシュ"), ["cache", "cash"]);
        assert_eq!(found("リファクタリング"), ["refactoring"]);
        assert_eq!(found("ギットハブ"), ["GitHub"]);
    }

    #[test]
    fn spellings_ignore_the_long_vowel_mark_at_the_end() {
        assert_eq!(found("サーバー"), ["server"]);
        assert_eq!(found("サーバ"), ["server"]);
        assert_eq!(found("リマインダ"), ["reminder"]);
        assert_eq!(found("リマインダー"), ["reminder"]);
        assert_eq!(found("ユーザ"), found("ユーザー"));
    }

    #[test]
    fn spellings_word_not_in_the_tables_is_split_into_words() {
        assert_eq!(found("コミットメッセージ"), ["commit message"]);
        assert_eq!(found("ユーザーストーリー"), ["user story"]);
        assert_eq!(found("コードレビュー"), ["code review"]);
        // 分けた語のつづりは、先に使うつづりである。
        assert_eq!(found("ソースコード"), ["source code"]);
        assert_eq!(found("キャッシュサーバー"), ["cache server"]);
        // 2 つに分けるときは、2 文字の語が 1 つあってよい。
        assert_eq!(found("ログレベル"), ["log level"]);
        assert_eq!(found("コミットログ"), ["commit log"]);
        // 3 つに分ける。
        assert_eq!(found("テストコードレビュー"), ["test code review"]);
    }

    #[test]
    fn spellings_unknown_word_has_no_spelling() {
        for word in [
            "",
            "ー",
            "ア",
            "キノウ",
            "ホゲホゲ",
            "コミットホゲ",
            // 1 文字の語には分けない。
            "アコミット",
            // 3 つに分けるときは、2 文字の語を使わない。
            "コミットログレベル",
            // 4 つ以上には分けない。
            "テストコードレビューコメント",
            "commit",
            "こみっと",
            // 英語のほかの言語から来た語は、つづりが無い。短い語に分けない。
            "パン",
            "アルバイト",
            "アンケート",
            "アルバイトリーダー",
        ] {
            assert_eq!(found(word), Vec::<String>::new(), "{word}");
        }
    }

    #[test]
    fn katakana_run_single_run_is_found() {
        for (surface, run) in [
            ("コミット", "コミット"),
            ("コミットメッセージを", "コミットメッセージ"),
            ("テスト環境", "テスト"),
            ("本番サーバーに", "サーバー"),
            ("新しいコミットを書く", "コミット"),
            ("5kgのコメ", "コメ"),
            // 「ヶ」「ヵ」は、漢字と同じに扱う。
            ("3ヶ月プラン", "プラン"),
            ("一ヵ月テスト", "テスト"),
        ] {
            let range = katakana_run(surface).unwrap_or_else(|| panic!("{surface}"));
            assert_eq!(&surface[range], run, "{surface}");
        }
    }

    #[test]
    fn katakana_run_other_surfaces_have_no_run() {
        for surface in [
            "",
            "昨日",
            "きのう",
            "らーめん",
            "ー",
            "commit",
            // カタカナの並びが 2 つある。
            "テスト用サーバー",
            "テスト・デバッグ",
        ] {
            assert_eq!(katakana_run(surface), None, "{surface}");
        }
    }

    #[test]
    fn add_english_puts_the_spelling_after_the_shown_and_the_model_surface() {
        // 学習で替えた表記が先頭で、model が作った表記が 2 番目の一覧。
        let after_two = |surfaces: &[&str]| -> Vec<String> {
            let mut list = listed(surfaces);
            add_english(&mut list, 2, "", "");
            list.into_iter().map(|c| c.surface).collect()
        };
        assert_eq!(
            after_two(&["コミット", "COMIT", "Comit", "こみっと"]),
            [
                "コミット",
                "COMIT",
                "commit",
                "Commit",
                "こみっと",
                "COMMIT"
            ]
        );
        // 表示した表記が英語のつづりのときは、model が作ったカタカナの表記から、ほかの形を作る。
        assert_eq!(
            after_two(&["commit", "コミット", "こみっと"]),
            ["commit", "コミット", "こみっと", "Commit", "COMMIT"]
        );
        // どちらの表記にもカタカナの語が無いときは、入れない。
        assert_eq!(after_two(&["機能", "昨日"]), ["機能", "昨日"]);
    }

    #[test]
    fn add_english_puts_the_spelling_second() {
        assert_eq!(
            english(&["コミット", "こみっと"], "", ""),
            ["コミット", "commit", "こみっと", "Commit", "COMMIT"]
        );
        assert_eq!(
            english(&["コミットメッセージ", "こみっとめっせーじ"], "", ""),
            [
                "コミットメッセージ",
                "commit message",
                "こみっとめっせーじ",
                "Commit message",
                "COMMIT MESSAGE"
            ]
        );
        // 先頭の候補の説明は変えない。英語の候補に、説明は無い。
        let mut list = listed(&["コミット", "こみっと"]);
        add_english(&mut list, 1, "", "");
        let descriptions: Vec<&str> = list.iter().map(|c| c.description.as_str()).collect();
        assert_eq!(descriptions, ["カタカナ", "", "ひらがな", "", ""]);
    }

    #[test]
    fn add_english_replaces_misspelled_candidates_with_the_same_case() {
        // model が作った、つづりの誤った候補は、同じ形の、表のつづりになる。順番は変えない。
        assert_eq!(
            english(
                &["コミット", "COMITE", "Comit", "COMIT", "comit", "こみっと"],
                "",
                ""
            ),
            ["コミット", "commit", "COMMIT", "Commit", "こみっと"]
        );
        assert_eq!(
            english(
                &[
                    "コミット",
                    "comit",
                    "こみっと",
                    "個ミット",
                    "comits",
                    "Comit"
                ],
                "",
                ""
            ),
            [
                "コミット",
                "commit",
                "こみっと",
                "個ミット",
                "Commit",
                "COMMIT"
            ]
        );
        // model が作った、表のつづりは、そのまま残す。別のつづりも残す。
        assert_eq!(
            english(
                &[
                    "ブランチ",
                    "Branch",
                    "ぶらんち",
                    "Brunch",
                    "BRANCH",
                    "branch",
                    "blanch"
                ],
                "",
                ""
            ),
            [
                "ブランチ",
                "branch",
                "Branch",
                "ぶらんち",
                "Brunch",
                "BRANCH",
                "brunch"
            ]
        );
        // 表のつづりの形が大文字を含むときは、表の形を 2 番目に置く。
        assert_eq!(
            english(&["ギットハブ", "githab", "Githab"], "", ""),
            ["ギットハブ", "GitHub", "github", "GITHUB"]
        );
    }

    #[test]
    fn add_english_keeps_abbreviations_and_mixed_candidates() {
        // 3 文字以下で、文字がつづりの中に同じ順番で並ぶ候補は、略として残す。
        assert_eq!(
            english(&["データベース", "DB", "db", "でーたべーす"], "", ""),
            [
                "データベース",
                "database",
                "DB",
                "db",
                "でーたべーす",
                "Database",
                "DATABASE"
            ]
        );
        // カタカナと英字が混じった候補は、置き換えない。
        assert_eq!(
            english(&["コミットメッセージ", "Comitメッセージ"], "", ""),
            [
                "コミットメッセージ",
                "commit message",
                "Comitメッセージ",
                "Commit message",
                "COMMIT MESSAGE"
            ]
        );
    }

    #[test]
    fn add_english_puts_spaces_next_to_kana_and_kanji() {
        // 同じ文節の中の、右の文字。空白を入れない候補が、すぐ後ろに並ぶ。
        assert_eq!(
            english(&["コミットメッセージを", "こみっとめっせーじを"], "", ""),
            [
                "コミットメッセージを",
                "commit message を",
                "commit messageを",
                "こみっとめっせーじを",
                "Commit message を",
                "COMMIT MESSAGE を"
            ]
        );
        // 同じ文節の中の、左の文字と右の文字。
        assert_eq!(
            english(&["本番サーバーに", "本番Serverに"], "", ""),
            [
                "本番サーバーに",
                "本番 server に",
                "本番serverに",
                "本番 Server に",
                "本番 SERVER に"
            ]
        );
        assert_eq!(
            english(
                &["テスト環境", "test環境", "テスト関況", "Test環境"],
                "",
                ""
            ),
            [
                "テスト環境",
                "test 環境",
                "test環境",
                "テスト関況",
                "Test 環境",
                "TEST 環境"
            ]
        );
        // 左右の文節の表記。
        assert_eq!(
            english(&["コミット", "こみっと"], "新しい", ""),
            [
                "コミット",
                " commit",
                "commit",
                "こみっと",
                " Commit",
                " COMMIT"
            ]
        );
        assert_eq!(
            english(&["コミット"], "新しい", "を書く"),
            ["コミット", " commit ", "commit", " Commit ", " COMMIT "]
        );
        // 同じ文節の中に文字があるときは、隣の文節を見ない。
        assert_eq!(
            english(&["コミットを"], "新しい", "書く")[..3],
            ["コミットを", " commit を", "commitを"]
        );
    }

    #[test]
    fn add_english_puts_no_space_next_to_other_characters() {
        // 記号、数字、英字、空白の隣には、空白を入れない。
        assert_eq!(
            english(&["コミット、"], "", "")[..2],
            ["コミット、", "commit、"]
        );
        assert_eq!(
            english(&["「コミット」"], "", "")[..2],
            ["「コミット」", "「commit」"]
        );
        assert_eq!(
            english(&["コミット"], "新しい、", "。")[..2],
            ["コミット", "commit"]
        );
        assert_eq!(
            english(&["コミット"], "git ", "100")[..2],
            ["コミット", "commit"]
        );
        // 空白を入れない候補は、空白を入れる候補と同じなので、1 つだけ並ぶ。
        assert_eq!(
            english(&["コミット、"], "", ""),
            ["コミット、", "commit、", "Commit、", "COMMIT、"]
        );
    }

    #[test]
    fn add_english_leaves_other_lists_unchanged() {
        for surfaces in [
            &["昨日", "きのう", "機能", "キノウ"][..],
            // 変換で表示した表記が英語のとき。
            &["PUSH", "プッシュ", "push", "Push", "ぷっしゅ"],
            // 表に無い語。
            &["ホゲホゲ", "ほげほげ", "HOGEHOGE"],
            // カタカナの並びが 2 つあるとき。
            &["テスト用サーバー", "test用server"],
            &["コミット"][..0],
        ] {
            assert_eq!(english(surfaces, "新しい", "を"), surfaces, "{surfaces:?}");
        }
    }

    proptest! {
        #[test]
        fn add_english_keeps_the_first_and_the_other_candidates_in_order(
            first in "(コミット|コミットメッセージを|テスト環境|本番サーバーに|ブランチ|キャッシュ|ホゲ|昨日)",
            rest in proptest::collection::vec(
                "(こみっと|個ミット|Comit|COMIT|comit|commit|Commit|test環境|Test環境|本番Serverに|ぶらんち|Brunch|cash|CASH|昨日|機能|TV|キノウ)",
                0..8,
            ),
            left in "(|新しい|git |。)",
            right in "(|を書く|100|、)",
        ) {
            let mut list = vec![Candidate::new(first.clone())];
            for surface in rest {
                if list.iter().all(|c| c.surface != surface) {
                    list.push(Candidate::new(surface));
                }
            }
            let before = list.clone();
            add_english(&mut list, 1, &left, &right);

            // 先頭の候補は変わらない。同じ表記は並ばない。
            prop_assert_eq!(&list[0], &before[0]);
            for (index, candidate) in list.iter().enumerate() {
                prop_assert!(list[..index].iter().all(|c| c.surface != candidate.surface));
            }
            // 英字が無い候補は、同じ順番で残る。
            let kana_or_kanji = |list: &[Candidate]| -> Vec<Candidate> {
                list.iter()
                    .filter(|c| !c.surface.chars().any(|ch| ch.is_ascii_alphabetic()))
                    .cloned()
                    .collect()
            };
            prop_assert_eq!(kana_or_kanji(&list), kana_or_kanji(&before));
            // 表にある語は、2 番目が、表のつづりの候補になる。
            if !["ホゲ", "昨日"].contains(&first.as_str()) {
                prop_assert!(list.len() >= 4);
                prop_assert!(list[1].surface.chars().any(|ch| ch.is_ascii_alphabetic()));
            } else {
                prop_assert_eq!(&list, &before);
            }
            // もう一度入れても、一覧は変わらない。
            let once = list.clone();
            add_english(&mut list, 1, &left, &right);
            prop_assert_eq!(list, once);
        }

        #[test]
        fn spellings_never_fail(word in "[ァ-ヺー]{0,30}") {
            for spelling in spellings(&word) {
                prop_assert!(is_english(&spelling), "{}", spelling);
            }
        }
    }
}
