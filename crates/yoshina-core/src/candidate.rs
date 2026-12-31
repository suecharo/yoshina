//! 候補の一覧に並べる候補と、候補の説明。

use crate::convert::{candidates, convert};
use crate::date::{Date, dated};
use crate::english::add_english;
use crate::kana::{is_hiragana, is_kanji};
use crate::model::Model;
use crate::segment::is_closer;
use crate::symbol::fullwidth;

/// 日付の候補を入れる、候補の一覧の中の位置。先頭が 0 である。
///
/// 先頭から `DATE_POSITION` 個の候補を選ぶ space の回数を、日付の候補があっても変えないためである。
const DATE_POSITION: usize = 3;

/// 全角にした候補の説明。
const FULLWIDTH: &str = "全角";

/// 「ー」を波線にした候補の説明。
const WAVE: &str = "波線";

/// 読みが「ー」の 1 文字のときに並べる、「ー」と形が似た記号の、表記と説明。
///
/// 形で見分けられないので、すべてに説明を付ける。全角ハイフンは、数字の右に打った `-` と同じ文字である。
const LONG_MARKS: [(&str, &str); 5] = [
    ("ー", "長音"),
    ("\u{301C}", WAVE),
    ("-", "半角ハイフン"),
    ("\u{2212}", "全角ハイフン"),
    ("\u{2014}", "ダッシュ"),
];

/// 候補の一覧の 1 つの候補。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// 表記。
    pub surface: String,
    /// 候補の右に表示する説明。説明が無いときは空である。
    pub description: String,
}

impl Candidate {
    /// 表記から候補を作る。説明は、表記の文字の種類で決める。
    ///
    /// ひらがなだけの表記は「ひらがな」、カタカナだけの表記は「カタカナ」である。「ー」と記号は、どちらにも数えない。
    pub fn new(surface: impl Into<String>) -> Self {
        let surface = surface.into();
        let description = script_description(&surface).to_owned();
        Candidate {
            surface,
            description,
        }
    }

    /// 表記と説明から候補を作る。
    pub fn described(surface: impl Into<String>, description: &str) -> Self {
        Candidate {
            surface: surface.into(),
            description: description.to_owned(),
        }
    }

    /// その 1 回の入力のために選ぶ候補か。学習で覚えない。
    ///
    /// 日付の候補、全角にした候補、「ー」を波線にした候補と、「ー」と形が似た記号である。
    pub(crate) fn is_for_one_input(&self) -> bool {
        self.description == FULLWIDTH
            || self.description.ends_with("の日付")
            || LONG_MARKS[1..]
                .iter()
                .any(|&(_, description)| self.description == description)
    }
}

/// 表記の文字の種類から決まる説明を返す。説明が無いときは、空の文字列を返す。
fn script_description(surface: &str) -> &'static str {
    let mut hiragana = false;
    let mut katakana = false;
    for c in surface.chars() {
        match c {
            'ー' => {}
            'ぁ'..='ゖ' | 'ゝ' | 'ゞ' => hiragana = true,
            'ァ'..='ヺ' | 'ヽ' | 'ヾ' => katakana = true,
            _ if c.is_alphanumeric() => return "",
            _ => {}
        }
    }
    match (hiragana, katakana) {
        (true, false) => "ひらがな",
        (false, true) => "カタカナ",
        _ => "",
    }
}

/// 候補の一覧を作る文節。
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    /// model に渡す直前の文。同じ変換の中で、文節より左にある表記も入っている。
    pub context: &'a str,
    /// 変換に使った読み。打ち間違いを直してある。
    pub reading: &'a str,
    /// 打ったままの読み。
    pub typed: &'a str,
    /// 変換で最初に表示した表記。model が作った表記か、学習で替えた表記である。
    pub first: &'a str,
    /// model が作った表記。
    pub model: &'a str,
    /// 同じ変換の中で、左にある表記。
    pub left: &'a str,
    /// 同じ変換の中で、右にある表記。
    pub right: &'a str,
}

/// 画面に表示する候補の一覧を作る。
///
/// `candidate_list` の一覧に、英語の候補（`add_english`）と、「ー」を波線にした候補と、打ったままの読みを足す。
/// 読みが「ー」の 1 文字のときは、形が似た記号の一覧（`LONG_MARKS`）にする。
/// 先頭は、変換で最初に表示した表記である。学習で替えた表記のときは、2 番目に model が作った表記を置く。
/// `count` は、`first` と model が作った候補の、合わせた数の上限である。`today` は今日の日付である。
pub fn shown_candidates(
    model: &mut dyn Model,
    target: Target,
    count: usize,
    today: Option<Date>,
) -> Vec<Candidate> {
    let Target {
        context,
        reading,
        typed,
        first,
        model: made,
        left,
        right,
    } = target;
    if reading == LONG_MARKS[0].0 {
        return long_marks(first);
    }
    let leading: &[&str] = if first == made {
        &[first]
    } else {
        &[first, made]
    };
    let mut list = candidate_list(model, context, reading, leading, count, today);
    add_english(&mut list, leading.len(), left, right);
    add_wave(&mut list, leading.len());
    push_typed_reading(&mut list, reading, typed);
    list
}

/// 英語の候補と、打ったままの読みのほかの、候補の一覧を作る。
///
/// 並びは `candidates` と同じである。`context` があるときは、`context` を渡さずに変換した表記も並べる。
/// model が作った候補に無いときは、`leading` の表記のすぐ後ろに入れる。model は、直前の文にある語をくり返して、
/// ほかの語を候補に出さないことがある。`today` があり、`reading` が日付の語と同じときは、
/// `DATE_POSITION` の位置に、日付の候補を入れる。候補が `DATE_POSITION` 個より少ないときは、末尾に入れる。
/// 先頭の表記に半角の英字、数字、記号があるときは、末尾に、先頭の表記を全角にした候補を足す。
fn candidate_list(
    model: &mut dyn Model,
    context: &str,
    reading: &str,
    leading: &[&str],
    count: usize,
    today: Option<Date>,
) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = candidates(model, context, reading, leading, count)
        .into_iter()
        .map(Candidate::new)
        .collect();
    if !context.is_empty() {
        let plain = convert(model, "", reading);
        if !plain.is_empty() && list.iter().all(|listed| listed.surface != plain) {
            list.insert(leading.len().min(list.len()), Candidate::new(plain));
        }
    }
    if let Some((date, description)) = today.and_then(|today| dated(reading, today)) {
        let dates: Vec<Candidate> = date
            .surfaces()
            .into_iter()
            .filter(|surface| list.iter().all(|listed| &listed.surface != surface))
            .map(|surface| Candidate::described(surface, description))
            .collect();
        let at = DATE_POSITION.min(list.len());
        list.splice(at..at, dates);
    }
    let wide = fullwidth(leading[0]);
    if list.iter().all(|listed| listed.surface != wide) {
        list.push(Candidate::described(wide, FULLWIDTH));
    }
    list
}

/// 「ー」と形が似た記号の一覧を作る。先頭は、変換で表示した表記の `first` である。
fn long_marks(first: &str) -> Vec<Candidate> {
    let mut list = vec![Candidate::new(first)];
    for (surface, description) in LONG_MARKS {
        let mark = Candidate::described(surface, description);
        if surface == first {
            list[0] = mark;
        } else {
            list.push(mark);
        }
    }
    list
}

/// 先頭の表記の末尾の「ー」を波線にした候補を、先頭の `leading` 個のすぐ後ろに入れる。
///
/// `leading` 個は、変換で表示した表記と、model が作った表記で、位置を変えない。
fn add_wave(list: &mut Vec<Candidate>, leading: usize) {
    let Some(wave) = list.first().and_then(|first| with_wave(&first.surface)) else {
        return;
    };
    let at = leading.min(list.len());
    if list[..at].iter().any(|listed| listed.surface == wave) {
        return;
    }
    list.retain(|listed| listed.surface != wave);
    list.insert(at, Candidate::described(wave, WAVE));
}

/// 末尾の「ー」を波線にした表記を返す。末尾の句読点と閉じる括弧は、除いて見る。
///
/// ひらがなか漢字に続く「ー」だけを波線にする。カタカナに続く「ー」は、語の一部である（「サーバー」）。
fn with_wave(surface: &str) -> Option<String> {
    let body = surface.trim_end_matches(is_closer);
    let stem = body.trim_end_matches('ー');
    let count = body[stem.len()..].chars().count();
    let left = stem.chars().next_back()?;
    (count > 0 && (is_hiragana(left) || is_kanji(left))).then(|| {
        let wave = LONG_MARKS[1].0.repeat(count);
        format!("{stem}{wave}{}", &surface[body.len()..])
    })
}

/// 打ったままの読みを、候補の一覧の末尾に足す。
///
/// `reading` は、打ち間違いを直した読みで、`typed` は、打ったままの読みである。
/// わざと重ねた文字（「すっっごい」）を、候補から選べるようにするためである。
/// 2 つが同じときと、打ったままの読みが一覧にあるときは、足さない。
fn push_typed_reading(list: &mut Vec<Candidate>, reading: &str, typed: &str) {
    if typed != reading && list.iter().all(|listed| listed.surface != typed) {
        list.push(Candidate::new(typed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelError;
    use crate::model::testing::Fake;
    use proptest::prelude::*;

    fn today() -> Date {
        Date::new(2026, 12, 30).unwrap()
    }

    /// 読みをそのまま返し、候補に `listed` を返す test 用の model。
    fn listing(listed: &[&str]) -> Fake<impl FnMut(&str, &str) -> Result<String, ModelError>> {
        Fake::new(|_, reading| Ok(reading.to_owned())).listing(listed)
    }

    fn surfaces(list: &[Candidate]) -> Vec<&str> {
        list.iter()
            .map(|candidate| candidate.surface.as_str())
            .collect()
    }

    fn descriptions(list: &[Candidate]) -> Vec<&str> {
        list.iter()
            .map(|candidate| candidate.description.as_str())
            .collect()
    }

    #[test]
    fn new_describes_kana_only_surfaces() {
        for (surface, description) in [
            ("きのう", "ひらがな"),
            ("らーめん", "ひらがな"),
            ("きのうは、", "ひらがな"),
            ("（かり）", "ひらがな"),
            ("キノウ", "カタカナ"),
            ("ラーメン", "カタカナ"),
            ("ヴァイオリン", "カタカナ"),
        ] {
            assert_eq!(
                Candidate::new(surface).description,
                description,
                "{surface}"
            );
        }
    }

    #[test]
    fn new_does_not_describe_other_surfaces() {
        for surface in [
            "昨日",
            "機能する",
            "アした",
            "100えん",
            "PCを",
            "5kg",
            "ｋ",
            "ー",
            "、。",
            "",
            "１",
            "Ａ",
        ] {
            assert_eq!(Candidate::new(surface).description, "", "{surface}");
        }
    }

    #[test]
    fn candidate_list_without_a_date_follows_the_model_candidates() {
        let mut model = listing(&["昨日", "機能"]);
        let list = candidate_list(&mut model, "", "きのう", &["昨日"], 8, None);
        assert_eq!(surfaces(&list), ["昨日", "機能", "きのう", "キノウ"]);
        assert_eq!(descriptions(&list), ["", "", "ひらがな", "カタカナ"]);
    }

    #[test]
    fn candidate_list_has_no_surface_with_part_of_the_reading_made_into_marks() {
        // model が「まる」を「○」に、「の」を「、」にした候補は、かなだけの表記ではない。
        let mut model = listing(&["困る", "こまる", "コ○", "こ○"]);
        let list = candidate_list(&mut model, "", "こまる", &["困る"], 8, None);
        assert_eq!(surfaces(&list), ["困る", "こまる", "コマル"]);
        assert_eq!(descriptions(&list), ["", "ひらがな", "カタカナ"]);

        let mut model = listing(&["望ましい", "、ぞましい"]);
        let list = candidate_list(&mut model, "", "のぞましい", &["望ましい"], 8, None);
        assert_eq!(surfaces(&list), ["望ましい", "のぞましい", "ノゾマシイ"]);
        assert_eq!(descriptions(&list), ["", "ひらがな", "カタカナ"]);
    }

    #[test]
    fn candidate_list_with_a_context_has_the_surface_converted_without_the_context() {
        // 直前の文があると「機能」を作り、候補にも「機能」だけを返す model。
        let model = || {
            Fake::new(|context, _| {
                let surface = if context.is_empty() {
                    "昨日"
                } else {
                    "機能"
                };
                Ok(surface.to_owned())
            })
        };
        let mut repeating = model().listing(&["機能"]);
        let list = candidate_list(&mut repeating, "機能", "きのう", &["機能"], 8, None);
        assert_eq!(surfaces(&list), ["機能", "昨日", "きのう", "キノウ"]);
        assert_eq!(repeating.calls, [(String::new(), "きのう".to_owned())]);

        // model が作った候補にあるときは、並びを変えない。
        let mut listing_both = model().listing(&["機能", "帰納", "昨日"]);
        let list = candidate_list(&mut listing_both, "機能", "きのう", &["機能"], 8, None);
        assert_eq!(
            surfaces(&list),
            ["機能", "帰納", "昨日", "きのう", "キノウ"]
        );

        // 直前の文が無いときは、もう 1 回変換しない。
        let mut plain = model().listing(&["昨日"]);
        let list = candidate_list(&mut plain, "", "きのう", &["昨日"], 8, None);
        assert_eq!(surfaces(&list), ["昨日", "きのう", "キノウ"]);
        assert!(plain.calls.is_empty());
    }

    #[test]
    fn candidate_list_puts_dates_at_the_fourth_position() {
        let mut model = listing(&["昨日", "きのう", "機能"]);
        let list = candidate_list(&mut model, "", "きのう", &["昨日"], 8, Some(today()));
        assert_eq!(
            surfaces(&list),
            [
                "昨日",
                "きのう",
                "機能",
                "2026/12/29",
                "2026-12-29",
                "2026年12月29日",
                "キノウ"
            ]
        );
        assert_eq!(
            descriptions(&list),
            [
                "",
                "ひらがな",
                "",
                "昨日の日付",
                "昨日の日付",
                "昨日の日付",
                "カタカナ"
            ]
        );
    }

    #[test]
    fn candidate_list_puts_dates_at_the_end_of_a_short_list() {
        // model が候補を返さないと、一覧は、表記、ひらがな、カタカナになる。
        let mut model = listing(&[]);
        let list = candidate_list(&mut model, "", "あす", &["明日"], 8, Some(today()));
        assert_eq!(
            surfaces(&list),
            [
                "明日",
                "あす",
                "アス",
                "2026/12/31",
                "2026-12-31",
                "2026年12月31日"
            ]
        );
        // 候補が 2 個のとき。
        let list = candidate_list(&mut model, "", "あす", &["あす"], 8, Some(today()));
        assert_eq!(
            surfaces(&list),
            ["あす", "アス", "2026/12/31", "2026-12-31", "2026年12月31日"]
        );
    }

    #[test]
    fn candidate_list_puts_dates_into_a_long_list() {
        let mut model = listing(&["今日", "きょう", "共", "教", "強", "京", "狂", "響"]);
        let list = candidate_list(&mut model, "", "きょう", &["今日"], 8, Some(today()));
        assert_eq!(
            surfaces(&list),
            [
                "今日",
                "きょう",
                "共",
                "2026/12/30",
                "2026-12-30",
                "2026年12月30日",
                "教",
                "強",
                "京",
                "狂",
                "響",
                "キョウ"
            ]
        );
        assert_eq!(list[3].description, "今日の日付");
    }

    #[test]
    fn candidate_list_ends_with_the_fullwidth_surface() {
        // かなの無い読みは、変換で表示した表記と、全角にした表記が並ぶ。
        let mut model = listing(&[]);
        let list = candidate_list(&mut model, "", "3.5", &["3.5"], 8, None);
        assert_eq!(surfaces(&list), ["3.5", "３．５"]);
        assert_eq!(descriptions(&list), ["", "全角"]);

        let mut model = listing(&["100円", "百円"]);
        let list = candidate_list(&mut model, "", "100えん", &["100円"], 8, None);
        assert_eq!(surfaces(&list), ["100円", "100えん", "100エン", "１００円"]);
        assert_eq!(descriptions(&list), ["", "", "", "全角"]);

        let mut model = listing(&[]);
        let list = candidate_list(&mut model, "", "2026/12/29", &["2026/12/29"], 8, None);
        assert_eq!(surfaces(&list), ["2026/12/29", "２０２６／１２／２９"]);
    }

    #[test]
    fn candidate_list_has_no_fullwidth_surface_without_halfwidth_characters() {
        let mut model = listing(&["昨日", "機能"]);
        let list = candidate_list(&mut model, "", "きのう", &["昨日"], 8, Some(today()));
        // 日付の候補の半角の数字は、全角の候補にしない。
        assert!(descriptions(&list).iter().all(|&d| d != "全角"));

        let mut model = listing(&[]);
        let list = candidate_list(&mut model, "", "！", &["！"], 8, None);
        assert_eq!(surfaces(&list), ["！"]);
    }

    #[test]
    fn candidate_list_fullwidth_surface_follows_the_first_candidate() {
        // 全角にするのは、変換で表示した表記である。読みではない。
        let mut model = listing(&[]);
        let list = candidate_list(&mut model, "", "5kgのこめ", &["5kgの米"], 8, None);
        assert_eq!(
            surfaces(&list),
            ["5kgの米", "5kgのこめ", "5kgノコメ", "５ｋｇの米"]
        );
    }

    #[test]
    fn push_typed_reading_adds_the_typed_reading_at_the_end() {
        let mut model = listing(&["凄い"]);
        let mut list = candidate_list(&mut model, "", "すっごい", &["すっごい"], 8, None);
        push_typed_reading(&mut list, "すっごい", "すっっごい");
        assert_eq!(
            surfaces(&list),
            ["すっごい", "凄い", "スッゴイ", "すっっごい"]
        );
        assert_eq!(
            descriptions(&list),
            ["ひらがな", "", "カタカナ", "ひらがな"]
        );

        // 全角にした候補があるときは、全角にした候補の後ろに足す。
        let mut model = listing(&[]);
        let mut list = candidate_list(&mut model, "", "100えん", &["100円"], 8, None);
        push_typed_reading(&mut list, "100えん", "100えんん");
        assert_eq!(
            surfaces(&list),
            ["100円", "100えん", "100エン", "１００円", "100えんん"]
        );
    }

    #[test]
    fn push_typed_reading_adds_nothing_when_the_reading_is_as_typed() {
        let mut model = listing(&["昨日", "機能"]);
        let mut list = candidate_list(&mut model, "", "きのう", &["昨日"], 8, None);
        let before = list.clone();
        push_typed_reading(&mut list, "きのう", "きのう");
        assert_eq!(list, before);
        // 打ったままの読みが一覧にあるときは、足さない。
        let mut model = listing(&["きょてんん"]);
        let mut list = candidate_list(&mut model, "", "きょてん", &["拠点"], 8, None);
        let before = list.clone();
        push_typed_reading(&mut list, "きょてん", "きょてんん");
        assert_eq!(list, before);
    }

    #[test]
    fn candidate_list_has_no_dates_for_other_readings() {
        for reading in ["きのうの", "きかく", "100えん", "きのう。"] {
            let mut model = listing(&[]);
            let with_today = candidate_list(&mut model, "", reading, &[reading], 8, Some(today()));
            let without = candidate_list(&mut model, "", reading, &[reading], 8, None);
            assert_eq!(with_today, without, "{reading}");
        }
    }

    #[test]
    fn candidate_list_passes_the_context_and_the_count_to_the_model() {
        let mut model = listing(&["昨日"]);
        candidate_list(
            &mut model,
            "直前の文",
            "きのう",
            &["昨日"],
            5,
            Some(today()),
        );
        assert_eq!(
            model.list_calls,
            [("直前の文".to_owned(), "きのう".to_owned(), 5)]
        );
    }

    /// 直前の文が無い文節の候補の一覧。`first` は変換で表示した表記、`made` は model が作った表記である。
    fn shown(listed: &[&str], reading: &str, first: &str, made: &str) -> Vec<Candidate> {
        let target = Target {
            context: "",
            reading,
            typed: reading,
            first,
            model: made,
            left: "",
            right: "",
        };
        shown_candidates(&mut listing(listed), target, 8, None)
    }

    #[test]
    fn long_mark_lists_the_marks_of_similar_shape_with_descriptions() {
        let list = shown(&["ーー", "あ"], "ー", "ー", "ー");
        assert_eq!(
            surfaces(&list),
            ["ー", "\u{301C}", "-", "\u{2212}", "\u{2014}"]
        );
        assert_eq!(
            descriptions(&list),
            ["長音", "波線", "半角ハイフン", "全角ハイフン", "ダッシュ"]
        );
    }

    #[test]
    fn long_mark_list_starts_with_the_shown_surface() {
        // 先頭は、変換で表示した表記である。
        let list = shown(&[], "ー", "〜", "ー");
        assert_eq!(surfaces(&list), ["〜", "ー", "-", "\u{2212}", "\u{2014}"]);
        assert_eq!(list[0].description, "波線");
        let list = shown(&[], "ー", "棒", "ー");
        assert_eq!(surfaces(&list)[..3], ["棒", "ー", "〜"]);
    }

    #[test]
    fn long_marks_are_listed_only_for_the_single_mark() {
        for reading in ["ーー", "ー。", "3ー"] {
            let list = shown(&[], reading, reading, reading);
            assert_eq!(list[0].surface, reading);
            assert!(
                descriptions(&list)
                    .iter()
                    .all(|&d| d.is_empty() || d == "全角"),
                "{reading}"
            );
        }
    }

    #[test]
    fn surface_that_ends_with_a_long_mark_has_the_wave_second() {
        let list = shown(
            &["いいですねー", "良いですねー"],
            "いいですねー",
            "いいですねー",
            "いいですねー",
        );
        assert_eq!(
            surfaces(&list),
            [
                "いいですねー",
                "いいですね〜",
                "良いですねー",
                "イイデスネー"
            ]
        );
        assert_eq!(descriptions(&list), ["ひらがな", "波線", "", "カタカナ"]);
    }

    #[test]
    fn wave_follows_the_learned_and_the_model_surface() {
        // 波線にするのは、変換で表示した表記である。
        let list = shown(
            &["いいですねー"],
            "いいですねー",
            "良いですねー",
            "いいですねー",
        );
        assert_eq!(
            surfaces(&list),
            [
                "良いですねー",
                "いいですねー",
                "良いですね〜",
                "イイデスネー"
            ]
        );
    }

    #[test]
    fn wave_precedes_the_english_candidates() {
        let list = shown(&[], "こみっとしたー", "コミットしたー", "コミットしたー");
        assert_eq!(
            surfaces(&list)[..3],
            ["コミットしたー", "コミットした〜", "commit したー"]
        );
    }

    #[test]
    fn with_wave_changes_long_marks_at_the_end() {
        for (surface, wave) in [
            ("いいですねー", "いいですね〜"),
            ("最高ー", "最高〜"),
            ("そうだねー。", "そうだね〜。"),
            ("やったー！？", "やった〜！？"),
            ("（やったー）", "（やった〜）"),
            // 続いた「ー」は、すべて波線にする。
            ("すごいーー", "すごい〜〜"),
            // 途中の「ー」は変えない。
            ("すごーいー", "すごーい〜"),
        ] {
            assert_eq!(with_wave(surface).as_deref(), Some(wave), "{surface}");
        }
    }

    #[test]
    fn with_wave_leaves_other_surfaces() {
        for surface in [
            "",
            "ー",
            "ーー",
            "。",
            "いいですね",
            "お疲れ様でーす",
            "サーバー",
            "サーバー。",
            "Aー",
            "3ー",
            "。ー",
            "いいですね〜",
        ] {
            assert_eq!(with_wave(surface), None, "{surface}");
        }
    }

    proptest! {
        #[test]
        fn wave_is_only_inserted_into_the_list(
            reading in "[あいねー]{1,5}[。！]{0,2}",
            listed in proptest::collection::vec("[あいね良〜ー]{1,5}", 0..8),
        ) {
            let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
            let list = shown(&listed, &reading, &reading, &reading);
            prop_assert_eq!(&list[0].surface, &reading);
            let unique: std::collections::HashSet<&str> = surfaces(&list).into_iter().collect();
            prop_assert_eq!(unique.len(), list.len());
            if let Some(wave) = with_wave(&reading) {
                prop_assert_eq!(&list[1], &Candidate::described(wave.clone(), "波線"));
                // 波線を「ー」に戻すと、元の表記になる。
                prop_assert_eq!(wave.replace('〜', "ー"), reading);
            }
        }

        #[test]
        fn dates_are_only_inserted_into_the_list_without_dates(
            reading in "(きょう|あした|あす|きのう|おととい|あさって|きのうの|かく)",
            listed in proptest::collection::vec("[あ-お昨日機能今明]{1,3}", 0..8),
            count in 1usize..9,
            day in 0i32..3000,
        ) {
            let today = today().add_days(day);
            let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
            let mut model = listing(&listed);
            let first = reading.clone();
            let without = candidate_list(&mut model, "", &reading, &[&first], count, None);
            let with_today = candidate_list(&mut model, "", &reading, &[&first], count, Some(today));

            // 先頭の候補は変わらない。
            prop_assert_eq!(&with_today[0], &without[0]);
            // 日付の候補を除くと、日付が無いときの一覧になる。
            let rest: Vec<Candidate> = with_today
                .iter()
                .filter(|candidate| !candidate.description.ends_with("の日付"))
                .cloned()
                .collect();
            prop_assert_eq!(&rest, &without);
            // 日付の候補は、日付の語のときだけ 3 個入り、続けて並ぶ。
            let positions: Vec<usize> = with_today
                .iter()
                .enumerate()
                .filter(|(_, candidate)| candidate.description.ends_with("の日付"))
                .map(|(index, _)| index)
                .collect();
            if dated(&reading, today).is_some() {
                let start = DATE_POSITION.min(without.len());
                prop_assert_eq!(positions, vec![start, start + 1, start + 2]);
            } else {
                prop_assert!(positions.is_empty());
            }
        }
    }
}
