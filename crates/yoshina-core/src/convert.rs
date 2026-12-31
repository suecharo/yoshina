//! 読みを model に渡して、表記を作る。

use crate::kana::{is_japanese, is_kanji, is_katakana, to_katakana};
use crate::model::{Model, ModelError};
use crate::number::{is_kanji_form, kanji_numeral};
use crate::segment::{adds_digits, drop_added_marks, made_digits, made_marks, misread_numbers};
use crate::symbol::to_halfwidth_digits;

/// 候補の一覧に並べる、変換で表示した表記と model が作った候補の数の上限。
pub const CANDIDATE_COUNT: usize = 8;

/// model の候補に漢数字の表記が無いときに、変換の本体が漢数字に書き換える数字の、桁の数の上限。
const REWRITTEN_DIGITS: usize = 3;

/// 長い読みを分ける位置の目印にする文字。目印の直後で分ける。
const BREAKS: [char; 4] = ['、', '。', '？', '！'];

/// 読みを表記に変換する。
///
/// 読みの中の数字、記号、英字は、表記の中でも同じ文字で、同じ順番に並ぶ。
/// かなで打った数は、漢数字になる。
/// model が足した、読みに無い記号は、表記に入らない。model が、読みの一部だけを記号にした所は、かなに戻る。
/// model が error か空の表記を返した所は、読みをそのまま表記にする。
pub fn convert(model: &mut dyn Model, context: &str, reading: &str) -> String {
    // 最初に、読みの全体を渡す。model が、数字、記号、英字の隣の語を、隣の文字と一緒に見て選べる。
    let whole = convert_part(model, context, reading);
    if accepted(reading, &whole) {
        return whole;
    }
    // model が数字、記号、英字を変えたときと、読みに無い数字を足したときは、かなの並びだけを渡す。
    let parts = runs(reading);
    let mut surface = String::new();
    for (index, &(japanese, part)) in parts.iter().enumerate() {
        if !japanese {
            surface.push_str(part);
            continue;
        }
        let left = format!("{context}{surface}");
        let converted = convert_part(model, &left, part);
        // model が作った数字が、読みの中の数字とつながると、別の数になる。
        let joins_left = ends_with_digit(&surface) && starts_with_digit(&converted);
        let joins_right = ends_with_digit(&converted)
            && parts
                .get(index + 1)
                .is_some_and(|&(_, next)| starts_with_digit(next));
        surface.push_str(
            if joins_left || joins_right || adds_digits(part, &converted) {
                part
            } else {
                &converted
            },
        );
    }
    surface
}

/// 読みを model に渡して、表記を作る。
///
/// model が足した記号を消す。model がかなから作った記号のうち、変換で表示する表記に使わない記号を、かなに戻す。
/// model が読みに無い数字を足したときは、model の候補の中から、足していない表記を選ぶ。
/// model が値を誤った数を、読みの値に直す。かなで打った数を、漢数字にする。
/// 数字を足していない候補が無いときは、数字を足した表記を返す。呼ぶ側が `accepted` で確かめる。
fn convert_part(model: &mut dyn Model, context: &str, reading: &str) -> String {
    let (surface, divided) = convert_long(model, context, reading);
    // model の候補。使うときに、1 回だけ作る。
    // 読みを分けて渡したときは、全体の候補も長さの error になるので、作らない。
    let mut listed: Option<Vec<String>> = divided.then(Vec::new);
    let surface = if adds_marks(reading, &surface) {
        let cleaned = drop_added_marks(reading, &surface);
        let candidates =
            listed.get_or_insert_with(|| made_by(model, context, reading, CANDIDATE_COUNT));
        // 漢字の隣の記号は、読みに当たるかが、文字の当て方では決まらない。
        // model は、記号を足した表記を作るときに、記号が無い表記も候補にする。
        // 記号を消した表記が候補に無いときは、消した記号を、model がかなから作った記号と見て、表記を使わない。
        // 候補を作れないときは、確かめられないので、記号を消した表記を使う。
        if candidates.is_empty() || candidates.contains(&cleaned) {
            cleaned
        } else {
            candidates
                .iter()
                .find(|candidate| listed_as_is(reading, candidate))
                .cloned()
                .unwrap_or_else(|| reading.to_owned())
        }
    } else {
        surface
    };
    let surface = correct_numbers(reading, restore_marks(reading, surface));
    let added = adds_digits(reading, &surface);
    if !added && kana_numbers(reading, &surface).is_empty() {
        return surface;
    }
    let listed: Vec<String> = listed
        .unwrap_or_else(|| made_by(model, context, reading, CANDIDATE_COUNT))
        .into_iter()
        .filter(|candidate| !adds_marks(reading, candidate))
        .map(|candidate| restore_marks(reading, candidate))
        .collect();
    let surface = if added {
        match listed.iter().find(|candidate| accepted(reading, candidate)) {
            Some(candidate) => correct_numbers(reading, candidate.clone()),
            None => return surface,
        }
    } else {
        surface
    };
    // かなで打った数を、漢数字にした表記を選ぶ。数の表記を、打つ key で選べるようにするためである。
    let made = kana_numbers(reading, &surface);
    listed
        .into_iter()
        .find(|candidate| is_kanji_form(&surface, &made, candidate))
        .unwrap_or_else(|| rewrite_numbers(&surface, &made))
}

/// model が作った候補を、確率の高い順に返す。model が error を返したときは、空を返す。
///
/// 候補の中の、model がかなから作った全角の数字は、半角にする。
fn made_by(model: &mut dyn Model, context: &str, reading: &str, count: usize) -> Vec<String> {
    model
        .candidates(context, reading, count)
        .unwrap_or_default()
        .iter()
        .map(|candidate| halfwidth_made_digits(reading, candidate))
        .collect()
}

/// model がかなから作った全角の数字を、半角にする。
///
/// yoshina が変換する読みの中の数字は、半角である。読みに全角の数字があるときは、
/// 打った数字と見分けられないので、変えない。
fn halfwidth_made_digits(reading: &str, surface: &str) -> String {
    if reading.contains(|c| ('０'..='９').contains(&c)) {
        return surface.to_owned();
    }
    to_halfwidth_digits(surface)
}

/// `surface` の中の、読みと値が違う数を、読みの値の、半角の数字にする。
fn correct_numbers(reading: &str, mut surface: String) -> String {
    for one in misread_numbers(reading, &surface).into_iter().rev() {
        surface.replace_range(one.range, &one.value.to_string());
    }
    surface
}

/// 表記の中の、漢数字にする数字の並びを、範囲（byte）で返す。
///
/// model がかなから作った半角の数字である。数字の key で打った数字は入らない。
/// 英字の隣の数字も入らない。名前の一部だからである（「4K」「Windows11」）。
/// 「%」の左の数字も入らない。「%」の左の数は、漢数字で書かないためである（「5%」）。
fn kana_numbers(reading: &str, surface: &str) -> Vec<std::ops::Range<usize>> {
    let is_letter = |c: char| c.is_alphabetic() && !is_japanese(c);
    let mut made = made_digits(reading, surface);
    made.retain(|range| {
        let left = surface[..range.start].chars().next_back();
        let right = surface[range.end..].chars().next();
        !left.is_some_and(is_letter)
            && !right.is_some_and(|c| is_letter(c) || matches!(c, '%' | '％'))
    });
    made
}

/// `surface` の中の `made` の数字を、位取りの漢数字に書き換える。model の候補に、漢数字の表記が無いときに使う。
///
/// 書き換えるのは、右が漢字で、左がカタカナでない数字である。
/// 英語の数（「ナンバー1」「ベスト10入り」）を書き換えないためである。
/// `made` の中に、`REWRITTEN_DIGITS` 桁を超える数字があるときは、どの数字も書き換えない。
/// 1 つの表記に、2 つの書き方を混ぜないためである（「2005年9月26日」）。
/// `made` は、左から順に並んでいて、重ならない。
fn rewrite_numbers(surface: &str, made: &[std::ops::Range<usize>]) -> String {
    if made.iter().any(|range| range.len() > REWRITTEN_DIGITS) {
        return surface.to_owned();
    }
    let mut rewritten = String::with_capacity(surface.len());
    let mut start = 0;
    for range in made {
        let digits = &surface[range.clone()];
        let left = surface[..range.start].chars().next_back();
        let right = surface[range.end..].chars().next();
        let counted =
            right.is_some_and(is_kanji) && !left.is_some_and(|c| is_katakana(c) || c == 'ー');
        let kanji = if counted { kanji_numeral(digits) } else { None };
        rewritten.push_str(&surface[start..range.start]);
        rewritten.push_str(kanji.as_deref().unwrap_or(digits));
        start = range.end;
    }
    rewritten.push_str(&surface[start..]);
    rewritten
}

/// model がかなから作った記号のうち、変換で表示する表記に使わない記号を、かなに戻す。
///
/// 読みの一部だけが記号になった表記、かなが句読点になった表記、絵文字がある表記である。
/// 読みの全体が記号になった表記（「かける」の「×」）は、そのまま返す。
fn restore_marks(reading: &str, surface: String) -> String {
    match made_marks(reading, &surface) {
        Some(made) if !made.whole || made.punctuation || made.emoji => made.restored,
        _ => surface,
    }
}

/// 候補の一覧に並べる表記か。
///
/// 読みの一部だけが記号になった表記と、かなが句読点になった表記は、並べない。
fn listable(reading: &str, surface: &str) -> bool {
    made_marks(reading, surface).is_none_or(|made| made.whole && !made.punctuation)
}

/// `surface` を、`reading` の表記として使えるか。
///
/// 読みの中の数字、記号、英字が同じ順番で並んでいて、model が足した、読みに無い数字が無い表記である。
fn accepted(reading: &str, surface: &str) -> bool {
    keeps_typed(reading, surface) && !adds_digits(reading, surface)
}

/// `surface` に、読みのどの文字にも当たらない記号があるか。
///
/// 記号を消すと、読みに打った記号が消える表記は、数えない。
fn adds_marks(reading: &str, surface: &str) -> bool {
    let cleaned = drop_added_marks(reading, surface);
    cleaned != surface && keeps_typed(reading, &cleaned)
}

/// model の候補を、そのまま候補の一覧に並べるか。
///
/// 読みの中の数字、記号、英字が同じ順番で並んでいない候補、model が読みに無い数字を足した候補、
/// 読みと値が違う数がある候補、読みのどの文字にも当たらない記号がある候補、
/// 読みの一部だけが記号になった候補、かなが句読点になった候補は、並べない。
fn listed_as_is(reading: &str, candidate: &str) -> bool {
    accepted(reading, candidate)
        && misread_numbers(reading, candidate)
            .iter()
            .all(|one| one.joined)
        && !adds_marks(reading, candidate)
        && listable(reading, candidate)
}

/// 候補の一覧に並べる表記を作る。
///
/// 先頭は `leading` の表記である。変換で最初に表示した表記と、違うときは model が作った表記を渡す。
/// 続けて、model の候補を、確率の高い順に並べる。`leading` と model の候補は、合わせて `count` 個までである。最後に、ひらがなの表記とカタカナの表記を並べる。
/// 同じ表記は、先に出たほうだけを並べる。読みの中の数字、記号、英字が同じ順番で並んでいない候補、
/// model が読みに無い数字を足した候補、読みの一部だけが記号になった候補、かなが句読点になった候補は、並べない。
/// 読みのどの文字にも当たらない記号がある候補も、並べない。記号を消した表記は、model の別の候補として並ぶ。
pub(crate) fn candidates(
    model: &mut dyn Model,
    context: &str,
    reading: &str,
    leading: &[&str],
    count: usize,
) -> Vec<String> {
    let mut list: Vec<String> = leading.iter().map(|&surface| surface.to_owned()).collect();
    // model に渡さない読みは、表記が 1 つしか無い。
    if !is_converted(reading) {
        push_new(&mut list, reading);
        return list;
    }
    if count > 1 {
        for candidate in made_by(model, context, reading, count) {
            if list.len() >= count {
                break;
            }
            if listed_as_is(reading, &candidate) {
                push_new(&mut list, &candidate);
            }
        }
    }
    push_new(&mut list, reading);
    push_new(&mut list, &to_katakana(reading));
    list
}

/// `candidate` が空でなく、`list` にまだ無いときに、`list` の末尾に足す。
fn push_new(list: &mut Vec<String>, candidate: &str) {
    if !candidate.is_empty() && !list.iter().any(|listed| listed == candidate) {
        list.push(candidate.to_owned());
    }
}

/// 読みを model に渡す。model が長さの error を返すと、読みを 2 つに分けて、左から順に渡す。
///
/// 表記と、読みを分けて渡したかを返す。表記の中の、model がかなから作った全角の数字は、半角にする。
/// 右の部分を渡すときは、左の部分の表記を、直前の文の後ろに足す。
fn convert_long(model: &mut dyn Model, context: &str, reading: &str) -> (String, bool) {
    if !is_converted(reading) {
        return (reading.to_owned(), false);
    }
    match model.convert(context, reading) {
        Ok(surface) if !surface.is_empty() => (halfwidth_made_digits(reading, &surface), false),
        Ok(_) => (reading.to_owned(), false),
        Err(ModelError::TooLong) => {
            let Some(at) = split_point(reading) else {
                return (reading.to_owned(), true);
            };
            let (left, right) = reading.split_at(at);
            let (mut surface, _) = convert_long(model, context, left);
            let context = format!("{context}{surface}");
            surface.push_str(&convert_long(model, &context, right).0);
            (surface, true)
        }
    }
}

/// model に渡して変換する読みか。「ー」のほかのかなか、漢字がある読みである。
///
/// 「ー」だけを渡すと、model が「ー」を足すことがある（「ーー」が「ーーー」）。
fn is_converted(reading: &str) -> bool {
    reading.chars().any(|c| is_japanese(c) && c != 'ー')
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn ends_with_digit(text: &str) -> bool {
    text.ends_with(|c: char| c.is_ascii_digit())
}

/// 読みを、かなと漢字の並びと、数字、記号、英字の並びに分ける。真は、かなと漢字の並びである。
fn runs(reading: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut current = None;
    for (at, c) in reading.char_indices() {
        let japanese = is_japanese(c);
        if current.is_some_and(|kind| kind != japanese) {
            parts.push((!japanese, &reading[start..at]));
            start = at;
        }
        current = Some(japanese);
    }
    if let Some(kind) = current {
        parts.push((kind, &reading[start..]));
    }
    parts
}

/// 文字列の中の数字、記号、英字を、順に並べる。続いた半角の数字は、1 つにまとめる。
fn typed_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    // 続いている半角の数字の、先頭の位置。
    let mut digits = None;
    for (at, c) in text.char_indices() {
        if c.is_ascii_digit() {
            digits.get_or_insert(at);
            continue;
        }
        if let Some(start) = digits.take() {
            tokens.push(&text[start..at]);
        }
        if !is_japanese(c) {
            tokens.push(&text[at..at + c.len_utf8()]);
        }
    }
    if let Some(start) = digits {
        tokens.push(&text[start..]);
    }
    tokens
}

/// `reading` の中の数字、記号、英字が、`surface` の中に同じ順番で並んでいるか。
///
/// `surface` には、model がかなから作った数字、記号、英字が入っていてよい。
fn keeps_typed(reading: &str, surface: &str) -> bool {
    let mut shown = typed_tokens(surface).into_iter();
    typed_tokens(reading)
        .into_iter()
        .all(|typed| shown.any(|token| token == typed))
}

/// 長い読みを 2 つに分ける位置を、byte の数で返す。2 文字より短い読みは分けない。
///
/// 位置は、読みの中央に最も近い `BREAKS` の文字の直後である。どれも無いときは、中央である。
fn split_point(reading: &str) -> Option<usize> {
    // 文字の境目の位置。先頭と末尾を除く。
    let boundaries: Vec<(usize, char)> = reading.char_indices().skip(1).collect();
    let middle = boundaries.len().checked_sub(1)? / 2;
    let after_break = boundaries
        .iter()
        .enumerate()
        .filter(|&(index, _)| {
            let before = if index == 0 {
                reading.chars().next()
            } else {
                Some(boundaries[index - 1].1)
            };
            before.is_some_and(|c| BREAKS.contains(&c))
        })
        .min_by_key(|&(index, _)| index.abs_diff(middle))
        .map(|(_, &(at, _))| at);
    Some(after_break.unwrap_or(boundaries[middle].0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::{Fake, replace_words};
    use proptest::prelude::*;

    fn call(context: &str, reading: &str) -> (String, String) {
        (context.to_owned(), reading.to_owned())
    }

    #[test]
    fn convert_kana_reading_is_passed_to_the_model_once() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("きょうと", "京都"), ("はたらく", "働く")],
            ))
        });
        assert_eq!(
            convert(&mut model, "直前の文", "きょうとではたらく"),
            "京都で働く"
        );
        assert_eq!(model.calls, [call("直前の文", "きょうとではたらく")]);
    }

    #[test]
    fn convert_reading_with_digits_is_passed_whole_when_the_model_keeps_them() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("だい", "第"), ("しょう", "章"), ("えん", "円")],
            ))
        });
        assert_eq!(convert(&mut model, "", "だい3しょう"), "第3章");
        assert_eq!(convert(&mut model, "", "100えん"), "100円");
        assert_eq!(model.calls, [call("", "だい3しょう"), call("", "100えん")]);
    }

    #[test]
    fn convert_dropped_digit_makes_the_kana_parts_converted_separately() {
        // 表記の最初の「0」を落とす model。
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(reading, &[("えんをはらう", "円を払う")]).replacen('0', "", 1))
        });
        assert_eq!(
            convert(&mut model, "前", "1000000えんをはらう"),
            "1000000円を払う"
        );
        // 分けた後は、左にある表記を、直前の文の後ろに足して渡す。
        assert_eq!(
            model.calls,
            [
                call("前", "1000000えんをはらう"),
                call("前1000000", "えんをはらう"),
            ]
        );
    }

    #[test]
    fn convert_added_digit_is_not_accepted() {
        let mut model =
            Fake::new(|_, reading| Ok(reading.replace("10", "100").replace("えん", "円")));
        assert_eq!(convert(&mut model, "", "10えん"), "10円");
    }

    #[test]
    fn convert_changed_symbols_and_letters_are_restored() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("うりあげは", "売上は"),
                    ("たっせい", "達成"),
                    ("かん", "缶"),
                    ("％", "覧"),
                    ("＠", "："),
                    ("ｋ", "緯"),
                ],
            ))
        });
        assert_eq!(
            convert(&mut model, "", "うりあげは100％たっせい"),
            "売上は100％達成"
        );
        assert_eq!(convert(&mut model, "", "かんｋ"), "缶ｋ");
        assert_eq!(convert(&mut model, "", "あ＠い"), "あ＠い");
    }

    #[test]
    fn convert_digits_made_from_kana_are_accepted() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("きょうは", "今日は"), ("さんにん", "3人")],
            ))
        });
        // 候補に漢数字の表記が無いので、変換の本体が、数字を漢数字に書き換える。
        assert_eq!(
            convert(&mut model, "", "きょうは、さんにん。"),
            "今日は、三人。"
        );
        assert_eq!(model.calls.len(), 1);
    }

    #[test]
    fn convert_marks_the_model_added_are_removed() {
        let mut model = Fake::new(|_, reading| {
            Ok(match reading {
                "げんきです" | "げんきです。" => "元気です。".to_owned(),
                "にゅーよーくだう" => "ニューヨーク・ダウ".to_owned(),
                "きのう" => "昨日!".to_owned(),
                _ => reading.to_owned(),
            })
        });
        assert_eq!(convert(&mut model, "", "げんきです"), "元気です");
        assert_eq!(
            convert(&mut model, "", "にゅーよーくだう"),
            "ニューヨークダウ"
        );
        assert_eq!(convert(&mut model, "", "きのう"), "昨日");
        // 読みに打った記号は残る。
        assert_eq!(convert(&mut model, "", "げんきです。"), "元気です。");
        assert_eq!(model.calls.len(), 4);
    }

    #[test]
    fn convert_marks_the_model_added_to_a_separately_converted_part_are_removed() {
        // 数字が入った読みには桁を落とした表記を返し、かなだけの読みには句点を足す model。
        let mut model = Fake::new(|_, reading| {
            Ok(if reading.contains('1') {
                "1円です".to_owned()
            } else {
                format!("{}。", reading.replace("えんです", "円です"))
            })
        });
        assert_eq!(convert(&mut model, "", "10えんです"), "10円です");
    }

    /// 「まる」を「○」にして、隣の語を、読みに合わない漢字にする model。
    fn circles(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("まるとばつ", "○賭罰"),
                    ("まるばつ", "○罰"),
                    ("げんきです", "元気です。"),
                ],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_marks_are_removed_when_the_surface_without_them_is_listed() {
        let mut model = circles(&["元気です。", "元気です", "ゲンキです"]);
        assert_eq!(convert(&mut model, "", "げんきです"), "元気です");
        assert_eq!(
            model.list_calls,
            [(String::new(), "げんきです".to_owned(), CANDIDATE_COUNT)]
        );
    }

    #[test]
    fn convert_surface_without_marks_that_is_not_listed_is_replaced_by_a_listed_candidate() {
        // 「○」を消した「賭罰」は、候補に無い。「○」は、model が「まる」から作った記号である。
        let mut model = circles(&["マルトバツ", "○賭罰", "○とバツ", "まるとばつ"]);
        assert_eq!(convert(&mut model, "", "まるとばつ"), "マルトバツ");
        assert_eq!(model.list_calls.len(), 1);
        // 記号を消す候補と、読みの一部だけが記号になった候補は、使わない。読みの全体が記号になった候補は、使う。
        let mut model = circles(&["○罰", "○バツ", "○×", "マルバツ"]);
        assert_eq!(convert(&mut model, "", "まるばつ"), "○×");
    }

    #[test]
    fn convert_surface_without_marks_returns_to_the_reading_when_no_candidate_can_be_used() {
        let mut model = circles(&["○賭罰", "○賭博", "○とバツ"]);
        assert_eq!(convert(&mut model, "", "まるとばつ"), "まるとばつ");
    }

    #[test]
    fn convert_marks_are_removed_when_the_model_lists_nothing() {
        let mut model = circles(&[]);
        assert_eq!(convert(&mut model, "", "げんきです"), "元気です");
        let mut model = circles(&[]).failing_to_list();
        assert_eq!(convert(&mut model, "", "げんきです"), "元気です");
    }

    #[test]
    fn convert_reading_without_kana_is_not_passed_to_the_model() {
        let mut model = Fake::new(|_, _| Ok("別の文字".to_owned()));
        for reading in ["", "100", "API", "。", "＠", "A1,.-[]/?!~", "ｋ", "3。5"] {
            assert_eq!(convert(&mut model, "直前の文", reading), reading);
        }
        assert!(model.calls.is_empty());
    }

    #[test]
    fn convert_long_marks_without_other_kana_are_not_passed_to_the_model() {
        // 「ー」を 1 つ足す model。
        let mut model = Fake::new(|_, reading| Ok(format!("{reading}ー"))).listing(&["ーーー"]);
        for reading in ["ー", "ーー", "ーー。", "3ー", "10ー20"] {
            assert_eq!(convert(&mut model, "直前の文", reading), reading);
            assert_eq!(
                candidates(&mut model, "直前の文", reading, &[reading], 8),
                [reading]
            );
        }
        assert!(model.calls.is_empty());
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn convert_error_and_empty_surface_fall_back_to_the_reading() {
        let mut failing = Fake::new(|_, _| Err(ModelError::TooLong));
        assert_eq!(convert(&mut failing, "", "あ"), "あ");
        assert_eq!(convert(&mut failing, "", "かな3かな"), "かな3かな");

        let mut empty = Fake::new(|_, _| Ok(String::new()));
        assert_eq!(convert(&mut empty, "", "かな"), "かな");
        assert_eq!(convert(&mut empty, "", "1かな"), "1かな");
    }

    /// 読みが `limit` 文字を超えると、長さの error を返す model。表記は、読みをカタカナにしたものである。
    fn limited(limit: usize) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(move |_, reading| {
            if reading.chars().count() > limit {
                Err(ModelError::TooLong)
            } else {
                Ok(to_katakana(reading))
            }
        })
    }

    #[test]
    fn convert_long_reading_is_split_after_the_punctuation_nearest_the_middle() {
        let mut model = limited(8);
        assert_eq!(
            convert(&mut model, "前", "あいうえ、おかきくけこさ"),
            "アイウエ、オカキクケコサ"
        );
        assert_eq!(
            model.calls,
            [
                call("前", "あいうえ、おかきくけこさ"),
                call("前", "あいうえ、"),
                call("前アイウエ、", "おかきくけこさ"),
            ]
        );
    }

    /// 読みごとに決めた表記を返して、候補に `listed` を返す model。
    fn amounts(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("にひゃくはちえん", "2008円"),
                    ("ごひゃくはちえん", "五百円"),
                    ("いちまんごひゃくえん", "1500円"),
                    ("（いち）", "（１）"),
                    ("さんねんくがつ", "３年九月"),
                ],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_number_with_another_value_becomes_the_value_of_the_reading() {
        // 同じ値の漢数字の候補があるときは、その候補にする。
        for (reading, listed, expected) in [
            (
                "にひゃくはちえん",
                ["2008円", "208円", "二百八円"],
                "二百八円",
            ),
            (
                "ごひゃくはちえん",
                ["五百円", "500円", "五百八円"],
                "五百八円",
            ),
            (
                "いちまんごひゃくえん",
                ["1500円", "一万五百円", "13500円"],
                "一万五百円",
            ),
        ] {
            assert_eq!(convert(&mut amounts(&listed), "", reading), expected);
        }
        // 候補に無いときは、3 桁までの数を漢数字にして、4 桁以上の数を半角の数字にする。
        for (reading, expected) in [
            ("にひゃくはちえん", "二百八円"),
            ("いちまんごひゃくえん", "10500円"),
        ] {
            assert_eq!(convert(&mut amounts(&[]), "", reading), expected);
        }
    }

    #[test]
    fn candidates_have_no_number_with_another_value() {
        let mut model = amounts(&["2008円", "208円", "二百八円", "に108円", "に百八円"]);
        assert_eq!(
            candidates(&mut model, "", "にひゃくはちえん", &["二百八円"], 8),
            [
                "二百八円",
                "208円",
                "に108円",
                "に百八円",
                "にひゃくはちえん",
                "ニヒャクハチエン"
            ]
        );
    }

    #[test]
    fn word_that_reads_like_a_number_is_shown_as_the_number_and_stays_in_the_list() {
        let mut model =
            Fake::new(|_, _| Ok("八幡五百円".to_owned())).listing(&["八幡五百円", "八万五百円"]);
        assert_eq!(
            convert(&mut model, "", "はちまんごひゃくえん"),
            "八万五百円"
        );
        assert_eq!(
            candidates(&mut model, "", "はちまんごひゃくえん", &["八万五百円"], 8)[..2],
            ["八万五百円", "八幡五百円"]
        );
    }

    #[test]
    fn fullwidth_digits_made_from_kana_are_handled_like_halfwidth_digits() {
        let mut model = amounts(&["（１）", "（一）", "（いち）"]);
        assert_eq!(convert(&mut model, "", "（いち）"), "（一）");
        assert_eq!(
            candidates(&mut model, "", "（いち）", &["（一）"], 8),
            ["（一）", "（1）", "（いち）", "（イチ）"]
        );
        assert_eq!(convert(&mut amounts(&[]), "", "さんねんくがつ"), "三年九月");
        // 読みにある全角の数字は、変えない。
        let mut same = Fake::new(|_, reading| Ok(reading.replace("かい", "回")));
        assert_eq!(convert(&mut same, "", "１かい"), "１回");
    }

    #[test]
    fn convert_long_reading_does_not_ask_for_candidates_that_do_not_fit() {
        // 3 文字までの読みを変換して、「ひゃく」を「100」にする model。読みの全体の候補は、長さの error になる。
        let mut model = Fake::new(|_, reading| {
            if reading.chars().count() > 3 {
                return Err(ModelError::TooLong);
            }
            Ok(reading.replace("ひゃく", "100").replace("えん", "円"))
        })
        .failing_to_list();
        assert_eq!(convert(&mut model, "", "ひゃくえん。"), "百円。");
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn convert_long_reading_is_split_again_until_every_part_fits() {
        let mut model = limited(3);
        let reading = "あいうえおかきくけこ";
        assert_eq!(convert(&mut model, "", reading), "アイウエオカキクケコ");
        let converted: Vec<&str> = model
            .calls
            .iter()
            .map(|(_, part)| part.as_str())
            .filter(|part| part.chars().count() <= 3)
            .collect();
        assert_eq!(converted, ["あい", "うえお", "かき", "くけこ"]);
        // 右の部分には、左の部分の表記を、直前の文の後ろに足して渡す。
        assert_eq!(model.calls.last(), Some(&call("アイウエオカキ", "くけこ")));
    }

    #[test]
    fn convert_made_digit_next_to_a_typed_digit_is_not_used() {
        // 数字が入った読みには違う表記を返し、ひらがなだけの読みには、両端が数字の表記を返す model。
        let mut model = Fake::new(|_, reading| {
            if reading.chars().any(|c| c.is_ascii_digit()) {
                Ok("違う表記".to_owned())
            } else {
                Ok("0円0".to_owned())
            }
        });
        assert_eq!(
            convert(&mut model, "", "10ぜろえんぜろ5"),
            "10ぜろえんぜろ5"
        );
        assert_eq!(convert(&mut model, "", "10ぜろえんぜろ"), "10ぜろえんぜろ");
        assert_eq!(convert(&mut model, "", "ぜろえんぜろ5"), "ぜろえんぜろ5");
        // 隣が数字でないときは、model が作った数字を使う。
        assert_eq!(convert(&mut model, "", "1Aぜろえんぜろ"), "1A0円0");
    }

    /// 「いっかい」を「1回」にして、`listed` を候補として返す model。
    fn counter(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("いっかい", "1回"), ("かい", "回")],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_number_typed_in_kana_becomes_kanji_numerals() {
        let mut model = counter(&["1回", "一回", "1階", "一階"]);
        assert_eq!(convert(&mut model, "前", "いっかい"), "一回");
        // 候補は、同じ直前の文と読みで作る。
        assert_eq!(
            model.list_calls,
            [("前".to_owned(), "いっかい".to_owned(), CANDIDATE_COUNT)]
        );
        // 数字のほかの文字が同じ候補だけを選ぶ。
        let mut model = Fake::new(|_, reading| Ok(reading.replace("みっつ", "3つ"))).listing(&[
            "3つ",
            "三ツ",
            "みっつ",
            "三つめ",
            "二つ",
        ]);
        assert_eq!(convert(&mut model, "", "みっつ"), "3つ");
        // 漢数字の表記は、確率が低い候補からも選ぶ。
        let mut model = counter(&["もう1回", "もう1階", "もう一階", "もう一回"]);
        assert_eq!(convert(&mut model, "", "もういっかい"), "もう一回");
    }

    #[test]
    fn convert_number_read_in_one_kana_left_of_a_kanji_becomes_kanji_numerals() {
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("にじかん", "2時間"), ("ごじに", "5時に")],
            ))
        })
        .listing_for("にじかん", &["2時間", "に時間", "二時間"])
        .listing_for("ごじに", &["5時に", "誤字に", "五時に"]);
        assert_eq!(convert(&mut model, "", "にじかん"), "二時間");
        assert_eq!(convert(&mut model, "", "ごじに"), "五時に");
    }

    #[test]
    fn convert_number_typed_with_digit_keys_stays_in_digits() {
        let mut model = counter(&["一回"]);
        assert_eq!(convert(&mut model, "", "1かい"), "1回");
        // model が数字を作っていないときは、候補を作らない。
        assert_eq!(model.list_calls, []);
    }

    #[test]
    fn convert_number_without_a_kanji_candidate_stays_in_digits() {
        let year = |_: &str, reading: &str| Ok(reading.replace("にせんにじゅうろくねん", "2026年"));
        let mut model = Fake::new(year).listing(&["2026年", "2023年", "にせんにじゅうろくねん"]);
        assert_eq!(convert(&mut model, "", "にせんにじゅうろくねん"), "2026年");
        let mut model = Fake::new(year).failing_to_list();
        assert_eq!(convert(&mut model, "", "にせんにじゅうろくねん"), "2026年");
    }

    /// 「ついたち」を「1日」にするような、かなを半角の数字にする model。候補は `listed` である。
    fn digits(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("ついたち", "1日"),
                    ("じゅうごや", "15夜"),
                    ("ひゃくにじゅうえん", "120円"),
                    ("せんきゅうひゃくねん", "1900年"),
                    ("にせんごねんくがつにじゅうろくにち", "2005年9月26日"),
                    ("なんばーわん", "ナンバー1"),
                    ("べすとてんいり", "ベスト10入り"),
                    ("じゅう", "10"),
                    ("みっつ", "3つ"),
                    ("ぜろえん", "0円"),
                ],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_number_without_a_kanji_candidate_is_rewritten_when_a_kanji_follows() {
        let mut model = digits(&["1日", "ついたち", "2日"]);
        assert_eq!(convert(&mut model, "", "ついたち"), "一日");
        assert_eq!(convert(&mut model, "", "ついたちから"), "一日から");
        assert_eq!(convert(&mut model, "", "じゅうごや"), "十五夜");
        assert_eq!(convert(&mut model, "", "ひゃくにじゅうえん"), "百二十円");
        // model が候補を返せないときも、書き換える。
        let mut model = digits(&[]).failing_to_list();
        assert_eq!(convert(&mut model, "", "ついたち"), "一日");
    }

    #[test]
    fn convert_number_without_a_kanji_candidate_stays_in_digits_in_other_places() {
        let mut model = digits(&[]);
        // 4 桁以上の数字。
        assert_eq!(convert(&mut model, "", "せんきゅうひゃくねん"), "1900年");
        // 4 桁以上の数字がある表記は、ほかの数字も書き換えない。1 つの表記に、2 つの書き方を混ぜないためである。
        assert_eq!(
            convert(&mut model, "", "にせんごねんくがつにじゅうろくにち"),
            "2005年9月26日"
        );
        // 右が漢字でない数字。
        assert_eq!(convert(&mut model, "", "なんばーわん"), "ナンバー1");
        assert_eq!(convert(&mut model, "", "じゅう"), "10");
        assert_eq!(convert(&mut model, "", "みっつ"), "3つ");
        // 左がカタカナの数字。
        assert_eq!(convert(&mut model, "", "べすとてんいり"), "ベスト10入り");
        // 0 は、位取りの漢数字が無い。
        assert_eq!(convert(&mut model, "", "ぜろえん"), "0円");
    }

    #[test]
    fn convert_kanji_candidate_is_chosen_before_the_digits_are_rewritten() {
        // 候補に、数字を 1 文字ずつ書いた漢数字があるときは、候補を選ぶ。
        let mut model = digits(&["15夜", "一五夜"]);
        assert_eq!(convert(&mut model, "", "じゅうごや"), "一五夜");
    }

    /// 「ひゃくぱーせんと」を「100%」にするような、「ぱーせんと」を「%」にする model。候補は `listed` である。
    fn percent(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("ひゃく", "100"),
                    ("じゅっ", "10"),
                    ("ご", "5"),
                    ("なん", "何"),
                    ("ぱーせんと", "%"),
                ],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_percent_made_from_kana_is_kept() {
        let mut model = percent(&["100%", "100パーセント", "百パーセント"]);
        assert_eq!(convert(&mut model, "", "ひゃくぱーせんと"), "100%");
        assert_eq!(convert(&mut model, "", "じゅっぱーせんと"), "10%");
        assert_eq!(convert(&mut model, "", "なんぱーせんと"), "何%");
        assert_eq!(convert(&mut model, "", "ぱーせんと"), "%");
        assert_eq!(model.calls.len(), 4);
    }

    #[test]
    fn convert_digits_left_of_percent_stay_in_digits() {
        // 「%」の左の数は、漢数字の候補があっても、選ばない。候補も作らない。
        let mut model = percent(&["5%", "5パーセント", "五%", "五パーセント"]);
        assert_eq!(convert(&mut model, "", "ごぱーせんと"), "5%");
        assert_eq!(model.list_calls, []);
    }

    /// かなを記号にする model。候補は `listed` である。
    fn symbols(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[
                    ("こまる", "コ○"),
                    ("かける", "×"),
                    ("まる", "○"),
                    ("かっこ", "()"),
                    ("かこむ", "囲む"),
                    ("のぞましい", "、ぞましい"),
                    ("おもいますけど", "思います。"),
                    ("ほし", "⭐"),
                    ("ねこ", "🐱"),
                ],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_whole_reading_made_into_marks_is_kept() {
        let mut model = symbols(&[]);
        assert_eq!(convert(&mut model, "", "かける"), "×");
        assert_eq!(convert(&mut model, "", "まる"), "○");
        assert_eq!(convert(&mut model, "", "かっこ"), "()");
        // 読みに打った記号は、記号に数える。
        assert_eq!(convert(&mut model, "", "「まる」"), "「○」");
    }

    #[test]
    fn convert_part_of_the_reading_made_into_marks_returns_to_kana() {
        let mut model = symbols(&[]);
        assert_eq!(convert(&mut model, "", "かけるが"), "かけるが");
        assert_eq!(convert(&mut model, "", "かっこでかこむ"), "かっこで囲む");
        assert_eq!(convert(&mut model, "", "こまる"), "コまる");
        // model に渡すのは 1 回である。
        assert_eq!(model.calls.len(), 3);
    }

    #[test]
    fn convert_punctuation_made_from_kana_returns_to_kana() {
        let mut model = symbols(&[]);
        assert_eq!(convert(&mut model, "", "のぞましい"), "のぞましい");
        assert_eq!(
            convert(&mut model, "", "だとおもいますけど"),
            "だと思いますけど"
        );
    }

    #[test]
    fn convert_emoji_made_from_kana_returns_to_kana() {
        let mut model = symbols(&[]);
        assert_eq!(convert(&mut model, "", "ほし"), "ほし");
        assert_eq!(convert(&mut model, "", "ねこのほし"), "ねこのほし");
    }

    #[test]
    fn candidates_with_part_of_the_reading_made_into_marks_are_not_listed() {
        let mut model = lister(&["困る", "コ○", "コマル", "こ○", "小○"]);
        assert_eq!(
            candidates(&mut model, "", "こまる", &["困る"], CANDIDATE_COUNT),
            ["困る", "コマル", "こまる"]
        );
        let mut model = lister(&["かけるなら", "×なら", "書けるなら", "🐱なら"]);
        assert_eq!(
            candidates(
                &mut model,
                "",
                "かけるなら",
                &["かけるなら"],
                CANDIDATE_COUNT
            ),
            ["かけるなら", "書けるなら", "カケルナラ"]
        );
    }

    #[test]
    fn candidates_with_the_whole_reading_made_into_marks_are_listed() {
        let mut model = lister(&["×", "カケル", "書ける"]);
        assert_eq!(
            candidates(&mut model, "", "かける", &["×"], CANDIDATE_COUNT),
            ["×", "カケル", "書ける", "かける"]
        );
        // 絵文字も、読みの全体が絵文字になった候補は並べる。
        let mut model = lister(&["猫", "🐱", "🐈"]);
        assert_eq!(
            candidates(&mut model, "", "ねこ", &["猫"], CANDIDATE_COUNT),
            ["猫", "🐱", "🐈", "ねこ", "ネコ"]
        );
        // 「%」は、数字や語につないだ候補も並べる。
        let mut model = lister(&["100パーセント", "百パーセント", "百%"]);
        assert_eq!(
            candidates(
                &mut model,
                "",
                "ひゃくぱーせんと",
                &["100%"],
                CANDIDATE_COUNT
            ),
            [
                "100%",
                "100パーセント",
                "百パーセント",
                "百%",
                "ひゃくぱーせんと",
                "ヒャクパーセント"
            ]
        );
    }

    #[test]
    fn candidates_with_punctuation_made_from_kana_are_not_listed() {
        let mut model = lister(&["望ましい", "、ぞましい", "臨ましい"]);
        assert_eq!(
            candidates(&mut model, "", "のぞましい", &["望ましい"], CANDIDATE_COUNT),
            ["望ましい", "臨ましい", "のぞましい", "ノゾマシイ"]
        );
        let mut model = lister(&["()", "()!)", "カッコ", "()!", "括弧"]);
        assert_eq!(
            candidates(&mut model, "", "かっこ", &["()"], CANDIDATE_COUNT),
            ["()", "カッコ", "括弧", "かっこ"]
        );
        let mut model = lister(&["うん？", "う？", "運？"]);
        assert_eq!(
            candidates(&mut model, "", "うん？", &["うん？"], CANDIDATE_COUNT),
            ["うん？", "運？", "ウン？"]
        );
    }

    #[test]
    fn convert_kanji_candidate_with_another_value_or_other_text_is_not_chosen() {
        let mut model = Fake::new(|_, reading| Ok(reading.replace("にじゅうにち", "20日")))
            .listing(&[
                "20日",
                "に10日",
                "二十二日",
                "二重にち",
                "二十日目",
                "二十日",
            ]);
        assert_eq!(convert(&mut model, "", "にじゅうにち"), "二十日");
    }

    #[test]
    fn convert_typed_digits_stay_when_a_made_digit_becomes_kanji() {
        let mut model = Fake::new(|_, reading| Ok(reading.replace("がつみっか", "月3日")))
            .listing(&["3月3日", "三月三日", "三月3日", "3月三日"]);
        assert_eq!(convert(&mut model, "", "3がつみっか"), "3月三日");
    }

    #[test]
    fn convert_digits_next_to_letters_stay_in_digits() {
        let reply = |_: &str, reading: &str| {
            Ok(replace_words(
                reading,
                &[("よんけー", "4K"), ("えーよん", "A4"), ("さんにん", "3人")],
            ))
        };
        // 英字の隣の数字は、名前の一部である。漢数字の候補があっても、選ばない。
        let mut model = Fake::new(reply).listing(&["4K", "四K"]);
        assert_eq!(convert(&mut model, "", "よんけー"), "4K");
        assert_eq!(model.list_calls, []);
        let mut model = Fake::new(reply).listing(&["A4", "A四"]);
        assert_eq!(convert(&mut model, "", "えーよん"), "A4");
        // 同じ表記の中の、英字の隣でない数字は、漢数字にする。
        let mut model = Fake::new(reply).listing(&["4Kで3人", "四Kで三人", "4Kで三人"]);
        assert_eq!(convert(&mut model, "", "よんけーでさんにん"), "4Kで三人");
    }

    /// 「1かい」を「1回1回」にする model。直前の文の語をくり返して、読みに無い数字を足す。
    fn repeater(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| {
            Ok(replace_words(
                reading,
                &[("1かい", "1回1回"), ("ごにん", "5人3人"), ("かい", "回")],
            ))
        })
        .listing(listed)
    }

    #[test]
    fn convert_surface_with_added_digits_is_replaced_by_a_candidate_without_them() {
        let mut model = repeater(&["1回1回", "1回2回", "1回", "1階"]);
        assert_eq!(convert(&mut model, "一回1回", "1かい"), "1回");
        // 選んだ候補の中の、かなで打った数は、漢数字にする。
        let mut model = repeater(&["5人3人", "5人", "五人"]);
        assert_eq!(convert(&mut model, "", "ごにん"), "五人");
    }

    #[test]
    fn convert_surface_with_added_digits_and_no_good_candidate_is_converted_part_by_part() {
        // 候補が無いときは、かなの並びだけを渡し直す。
        let mut model = repeater(&["1回1回", "1回2回"]);
        assert_eq!(convert(&mut model, "前", "1かい"), "1回");
        assert_eq!(model.calls, [call("前", "1かい"), call("前1", "かい")]);
        // かなの並びの表記にも数字を足す model のときは、読みのままにする。
        let mut model = Fake::new(|_, reading| Ok(reading.replace("かい", "回1回")));
        assert_eq!(convert(&mut model, "", "1かい"), "1かい");
        let mut model = Fake::new(|_, _| Ok("5人3人".to_owned()));
        assert_eq!(convert(&mut model, "", "ごにん"), "ごにん");
    }

    #[test]
    fn candidates_with_added_digits_are_not_listed() {
        let mut model = repeater(&["1回1回", "1回", "1回2回", "1階"]);
        assert_eq!(
            candidates(&mut model, "", "1かい", &["1回"], CANDIDATE_COUNT),
            ["1回", "1階", "1かい", "1カイ"]
        );
    }

    #[test]
    fn convert_number_in_a_separately_converted_part_becomes_kanji_numerals() {
        // 記号を別の文字にする model。記号の所で分けて、かなの並びごとに、漢数字の表記を選ぶ。
        let mut model = Fake::new(|_, reading| {
            Ok(replace_words(reading, &[("＠", "："), ("いっかい", "1回")]))
        })
        .listing_for("いっかい", &["1回", "一回"]);
        assert_eq!(convert(&mut model, "", "＠いっかい"), "＠一回");
    }

    #[test]
    fn candidates_after_kanji_numerals_list_the_digits() {
        let mut model = counter(&["1回", "一回", "1階"]);
        let first = convert(&mut model, "", "いっかい");
        assert_eq!(
            candidates(&mut model, "", "いっかい", &[&first], CANDIDATE_COUNT),
            ["一回", "1回", "1階", "いっかい", "イッカイ"]
        );
    }

    /// 何も変換しない model に、候補を持たせる。
    fn lister(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| Ok(reading.to_owned())).listing(listed)
    }

    #[test]
    fn candidates_start_with_the_first_surface_and_end_with_kana() {
        let mut model = lister(&["昨日", "機能", "帰納", "紀の", "木野"]);
        assert_eq!(
            candidates(&mut model, "直前の文", "きのう", &["昨日"], 4),
            ["昨日", "機能", "帰納", "紀の", "きのう", "キノウ"]
        );
        assert_eq!(
            model.list_calls,
            [("直前の文".to_owned(), "きのう".to_owned(), 4)]
        );
        assert!(model.calls.is_empty());
    }

    #[test]
    fn candidates_first_surface_outside_the_model_list_counts_as_one() {
        let mut model = lister(&["下", "舌", "仕立", "した"]);
        assert_eq!(
            candidates(&mut model, "", "した", &["した"], 3),
            ["した", "下", "舌", "シタ"]
        );
    }

    #[test]
    fn candidates_same_surface_is_listed_once() {
        let mut model = lister(&["きのう", "機能", "キノウ", "機能", "昨日"]);
        assert_eq!(
            candidates(&mut model, "", "きのう", &["機能"], 5),
            ["機能", "きのう", "キノウ", "昨日"]
        );
        // 変換した表記が、ひらがなの表記と同じとき。
        let mut model = lister(&["した"]);
        assert_eq!(
            candidates(&mut model, "", "した", &["した"], 5),
            ["した", "シタ"]
        );
    }

    #[test]
    fn candidates_that_change_typed_characters_are_not_listed() {
        let mut model = lister(&["100円", "10円", "100縁", "百円", "１００円", "", "1000円"]);
        assert_eq!(
            candidates(&mut model, "", "100えん", &["100円"], 8),
            ["100円", "100縁", "100えん", "100エン"]
        );
    }

    #[test]
    fn candidates_with_marks_the_model_added_are_not_listed() {
        // 記号を消した表記は、model の別の候補として並ぶ。別の候補に無い表記（「新らしい」）は、並べない。
        let mut model = lister(&[
            "新しい!",
            "新しい",
            "新らしい。",
            "アタラシイ",
            "新しい！？",
        ]);
        assert_eq!(
            candidates(&mut model, "", "あたらしい", &["新しい"], 8),
            ["新しい", "アタラシイ", "あたらしい"]
        );
        // 漢字の隣の記号を消した表記（「山」）は、読みの一部が無い。
        let mut model = lister(&["丸山", "○山", "円山"]);
        assert_eq!(
            candidates(&mut model, "", "まるやま", &["丸山"], 8),
            ["丸山", "円山", "まるやま", "マルヤマ"]
        );
        // 読みに打った記号は残る。
        let mut model = lister(&["本当？", "本当?", "本当？。"]);
        assert_eq!(
            candidates(&mut model, "", "ほんとう？", &["本当？"], 8),
            ["本当？", "ほんとう？", "ホントウ？"]
        );
    }

    #[test]
    fn candidates_model_error_leaves_the_first_surface_and_kana() {
        let mut model = lister(&[]).failing_to_list();
        assert_eq!(
            candidates(&mut model, "", "きのう", &["昨日"], 5),
            ["昨日", "きのう", "キノウ"]
        );
    }

    #[test]
    fn candidates_small_count_does_not_ask_the_model() {
        for count in [0, 1] {
            let mut model = lister(&["機能", "帰納"]);
            assert_eq!(
                candidates(&mut model, "", "きのう", &["昨日"], count),
                ["昨日", "きのう", "キノウ"]
            );
            assert!(model.list_calls.is_empty());
        }
    }

    #[test]
    fn candidates_reading_without_kana_has_only_the_reading() {
        let mut model = lister(&["別の文字"]);
        assert_eq!(candidates(&mut model, "", "100", &["100"], 5), ["100"]);
        assert_eq!(candidates(&mut model, "", "API", &["API"], 5), ["API"]);
        assert!(model.list_calls.is_empty());
    }

    #[test]
    fn is_japanese_kana_and_kanji_are_japanese() {
        for c in "あゖんーァヶヺ漢々〆〇𠮷ゝヾｶﾞ".chars() {
            assert!(is_japanese(c), "{c}");
        }
        for c in "1aA、。・「」％＠ｋＡ１… \n←〜".chars() {
            assert!(!is_japanese(c), "{c}");
        }
    }

    #[test]
    fn typed_tokens_join_only_consecutive_halfwidth_digits() {
        assert_eq!(typed_tokens(""), Vec::<&str>::new());
        assert_eq!(typed_tokens("きょうとではたらく"), Vec::<&str>::new());
        assert_eq!(typed_tokens("1000000えん"), ["1000000"]);
        assert_eq!(typed_tokens("3。5ばい"), ["3", "。", "5"]);
        assert_eq!(typed_tokens("Wi-Fi"), ["W", "i", "-", "F", "i"]);
        assert_eq!(typed_tokens("今日は、3人。"), ["、", "3", "。"]);
        assert_eq!(typed_tokens("10円と20円"), ["10", "20"]);
        assert_eq!(typed_tokens("A12b3"), ["A", "12", "b", "3"]);
        // 全角の数字は、1 文字ずつ並べる。
        assert_eq!(typed_tokens("ｋ１２"), ["ｋ", "１", "２"]);
    }

    #[test]
    fn keeps_typed_compares_digits_as_whole_numbers() {
        assert!(keeps_typed("100えん", "100円"));
        assert!(keeps_typed("きょうは、さんにん。", "今日は、3人。"));
        assert!(keeps_typed("かな", "仮名"));
        assert!(keeps_typed("", ""));
        assert!(!keeps_typed("1000000えん", "100000円"));
        assert!(!keeps_typed("10えん", "100円"));
        assert!(!keeps_typed("100％", "100覧"));
        assert!(!keeps_typed("5にんと10にん", "10人と5人"));
        assert!(!keeps_typed("1かい", "一回"));
        assert!(!keeps_typed("1かい", "１回"));
    }

    #[test]
    fn split_point_is_after_the_punctuation_nearest_the_middle() {
        let chars = |reading: &str| split_point(reading).map(|at| reading[..at].chars().count());
        assert_eq!(chars(""), None);
        assert_eq!(chars("あ"), None);
        assert_eq!(chars("あい"), Some(1));
        assert_eq!(chars("あいうえお"), Some(2));
        assert_eq!(chars("あいうえおか"), Some(3));
        // 中央は 4 文字めの後である。
        assert_eq!(chars("あ。いうえおかき"), Some(2));
        assert_eq!(chars("あ。いうえ、かきくけ"), Some(6));
        assert_eq!(chars("あい？うえ！かき"), Some(3));
        // 中央からの距離が同じときは、左で分ける。
        assert_eq!(chars("あ。いうえ、かき"), Some(2));
        // 先頭と末尾では分けない。
        assert_eq!(chars("あいうえおかき。"), Some(4));
        assert_eq!(chars("。。"), Some(1));
    }

    /// 読みに入る文字。ひらがな、数字、記号、英字を混ぜる。
    fn any_reading() -> impl Strategy<Value = String> {
        "[あ-んー0-9A-Za-z、。？！％＠ｋｎ「」・ 　]{0,40}"
    }

    /// model が返す文字。かな、漢字、数字、記号、英字を混ぜる。
    fn any_surface() -> impl Strategy<Value = String> {
        "[あ-んァ-ヶー一-十0-9A-Za-z、。％＠ｋ]{0,20}"
    }

    proptest! {
        #[test]
        fn convert_any_model_keeps_typed_characters(
            context in "\\PC{0,10}",
            reading in any_reading(),
            replies in proptest::collection::vec(proptest::option::weighted(0.8, any_surface()), 1..6),
        ) {
            let mut index = 0;
            let mut model = Fake::new(|_, _| {
                index += 1;
                replies[index % replies.len()].clone().ok_or(ModelError::TooLong)
            });
            let surface = convert(&mut model, &context, &reading);
            prop_assert!(keeps_typed(&reading, &surface), "{reading} -> {surface}");
            prop_assert_eq!(surface.is_empty(), reading.is_empty());
            // model に渡す回数は、読みの長さに比例する回数で終わる。
            prop_assert!(model.calls.len() <= 4 * reading.chars().count() + 2);
            for (_, part) in &model.calls {
                prop_assert!(!part.is_empty());
                prop_assert!(reading.contains(part.as_str()));
            }
        }

        #[test]
        fn candidates_any_model_list_is_distinct_and_keeps_typed_characters(
            reading in any_reading(),
            listed in proptest::collection::vec(any_surface(), 0..12),
            count in 0usize..10,
        ) {
            prop_assume!(!reading.is_empty());
            let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
            let mut model = lister(&listed);
            let first = to_katakana(&reading);
            let list = candidates(&mut model, "", &reading, &[&first], count);
            prop_assert_eq!(&list[0], &first);
            prop_assert!(list.len() <= count.max(1) + 2);
            prop_assert!(list.contains(&reading));
            for (index, candidate) in list.iter().enumerate() {
                prop_assert!(!candidate.is_empty());
                prop_assert!(!list[..index].contains(candidate));
                prop_assert!(keeps_typed(&reading, candidate), "{reading} -> {candidate}");
            }
            // model の候補は、model が返した順に並ぶ。読みに無い記号がある候補は、並ばない。
            let from_model: Vec<&String> = list[1..]
                .iter()
                .filter(|candidate| listed.contains(&candidate.as_str()))
                .collect();
            let mut rest = listed.iter();
            prop_assert!(from_model.iter().all(|candidate| rest.any(|one| one == *candidate)));
            for candidate in &list[1..] {
                prop_assert!(!adds_marks(&reading, candidate), "{reading} -> {candidate}");
            }
        }

        #[test]
        fn convert_model_that_keeps_every_character_is_called_once(
            context in "\\PC{0,10}", reading in any_reading()
        ) {
            let mut model = Fake::new(|_, reading| Ok(to_katakana(reading)));
            let surface = convert(&mut model, &context, &reading);
            // 「ー」のほかにかなが無い読みは、model に渡さない。
            if reading.chars().any(|c| is_japanese(c) && c != 'ー') {
                prop_assert_eq!(surface, to_katakana(&reading));
                prop_assert_eq!(&model.calls, &[call(&context, &reading)]);
            } else {
                prop_assert_eq!(surface, reading);
                prop_assert!(model.calls.is_empty());
            }
        }

        #[test]
        fn convert_failing_model_returns_the_reading(reading in any_reading()) {
            let mut model = Fake::new(|_, _| Err(ModelError::TooLong));
            prop_assert_eq!(convert(&mut model, "", &reading), reading);
        }

        #[test]
        fn convert_limited_model_converts_every_part(reading in "[あ-ん、。]{0,60}", limit in 1usize..12) {
            let mut model = limited(limit);
            prop_assert_eq!(convert(&mut model, "", &reading), to_katakana(&reading));
        }

        #[test]
        fn typed_tokens_are_in_order_and_cover_every_typed_character(text in "\\PC{0,30}") {
            let joined: String = typed_tokens(&text).concat();
            let typed: String = text.chars().filter(|&c| !is_japanese(c)).collect();
            prop_assert_eq!(joined, typed);
            prop_assert!(keeps_typed(&text, &text));
        }

        #[test]
        fn split_point_leaves_two_parts(reading in "\\PC{0,30}") {
            match split_point(&reading) {
                Some(at) => {
                    prop_assert!(reading.is_char_boundary(at));
                    prop_assert!(0 < at && at < reading.len());
                }
                None => prop_assert!(reading.chars().count() < 2),
            }
        }
    }
}
