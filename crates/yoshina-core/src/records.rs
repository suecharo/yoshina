//! 確定の記録から、ユーザーが、変換で表示された表記をどう扱ったかを数える。

use crate::store::{CommittedSegment, Record};

/// 確定の記録を数えた値。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    /// 確定。予測の候補を選んだ確定は入らない。
    pub commits: usize,
    /// 変換して確定した確定。
    pub converted: usize,
    /// 変換せずに確定した確定。
    pub plain: usize,
    /// 変換して確定した確定のうち、どの文節も、変換で表示した表記のまま確定した確定。
    pub kept: usize,
    /// 変換して確定した確定のうち、1 つ以上の文節を、候補から選び直した確定。
    pub chosen: usize,
    /// 変換して確定した文節。
    pub segments: usize,
    /// 変換で表示した表記のまま確定した文節。
    pub kept_segments: usize,
    /// 候補から選び直した文節。
    pub chosen_segments: usize,
    /// 学習が、model が作った表記を替えて表示した文節。
    pub learned_segments: usize,
    /// 学習が替えた表記のまま確定した文節。
    pub learned_kept: usize,
    /// 学習が替えた表記を、model が作った表記に戻して確定した文節。
    pub learned_reverted: usize,
    /// 学習が替えた表記を、ほかの表記に選び直して確定した文節。
    pub learned_other: usize,
    /// 変換して確定した直後に、ユーザーが backspace で文字を消した確定。
    pub erased_converted: usize,
    /// そのうち、確定した表記の全体を消した確定。
    pub erased_converted_whole: usize,
    /// 変換せずに確定した直後に、文字を消した確定。
    pub erased_plain: usize,
    /// 予測の候補を選んで確定した直後に、文字を消した確定。
    pub erased_predicted: usize,
    /// 予測の候補を選んだ確定。
    pub predicted: usize,
    /// 入力先の app から読んだ文字を、直前の文として model に渡した確定。
    pub read: usize,
}

/// 直前の確定の種類と、確定した表記の文字数。
enum Last {
    Converted(usize),
    Plain,
    Predicted,
}

/// 確定の記録を、書かれた順に数える。
pub fn count(records: &[Record]) -> Counts {
    let mut counts = Counts::default();
    let mut last = None;
    for record in records {
        match record {
            Record::Commit { segments, .. } => {
                counts.commits += 1;
                // 変換せずに確定した文節は、model が作った表記が空である。
                let converted: Vec<_> = segments.iter().filter(|s| !s.model.is_empty()).collect();
                if converted.is_empty() {
                    counts.plain += 1;
                    last = Some(Last::Plain);
                    continue;
                }
                counts.converted += 1;
                let mut kept = true;
                for segment in converted {
                    counts.segments += 1;
                    if segment.shown == segment.confirmed {
                        counts.kept_segments += 1;
                    } else {
                        counts.chosen_segments += 1;
                        kept = false;
                    }
                    if segment.model != segment.shown {
                        counts.learned_segments += 1;
                        if segment.confirmed == segment.shown {
                            counts.learned_kept += 1;
                        } else if segment.confirmed == segment.model {
                            counts.learned_reverted += 1;
                        } else {
                            counts.learned_other += 1;
                        }
                    }
                }
                if kept {
                    counts.kept += 1;
                } else {
                    counts.chosen += 1;
                }
                let length = segments.iter().map(|s| s.confirmed.chars().count()).sum();
                last = Some(Last::Converted(length));
            }
            Record::Erased { count, .. } => {
                // 1 つの確定に、消した文字の行は 1 つである。
                match last.take() {
                    Some(Last::Converted(length)) if *count > 0 => {
                        counts.erased_converted += 1;
                        if *count >= length {
                            counts.erased_converted_whole += 1;
                        }
                    }
                    Some(Last::Plain) if *count > 0 => counts.erased_plain += 1,
                    Some(Last::Predicted) if *count > 0 => counts.erased_predicted += 1,
                    _ => {}
                }
            }
            Record::Read { .. } => counts.read += 1,
            Record::Predicted { .. } => {
                counts.predicted += 1;
                last = Some(Last::Predicted);
            }
        }
    }
    counts
}

/// 今の変換で測り直す、1 つの確定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    /// 変換のときに model に渡した、直前の文。
    pub context: String,
    /// 文節の読みをつないだ読み。
    pub reading: String,
    /// 記録のときに、model が作った表記。
    pub model: String,
    /// 確定した表記。
    pub confirmed: String,
}

/// 確定の記録から、今の変換で測り直す確定を取り出す。使わなかった確定の数も返す。
///
/// 測り直すのは、変換して確定した確定である。入力先の app から読んだ文字を model に渡した確定は、
/// 渡した文字が記録に無いので、使わない。
pub fn replays(records: &[Record]) -> (Vec<Replay>, usize) {
    let mut replays = Vec::new();
    let mut unknown = 0;
    // 次の確定で、model に渡した直前の文が、記録に無いか。
    let mut read = false;
    for record in records {
        match record {
            Record::Read { .. } => read = true,
            Record::Commit {
                context, segments, ..
            } => {
                let converted = segments.iter().all(|segment| !segment.model.is_empty());
                if converted && read {
                    unknown += 1;
                } else if converted {
                    let join = |part: fn(&CommittedSegment) -> &str| -> String {
                        segments.iter().map(part).collect()
                    };
                    replays.push(Replay {
                        context: context.clone(),
                        reading: join(|segment| &segment.reading),
                        model: join(|segment| &segment.model),
                        confirmed: join(|segment| &segment.confirmed),
                    });
                }
                read = false;
            }
            Record::Predicted { .. } => read = false,
            Record::Erased { .. } => {}
        }
    }
    (replays, unknown)
}

/// ユーザーが候補から選び直した文節を、回数、読み、変換で表示した表記、確定した表記の組で返す。
///
/// 回数が多い順に並べる。
pub fn chosen_segments(records: &[Record]) -> Vec<(usize, &str, &str, &str)> {
    let mut counts: std::collections::BTreeMap<(&str, &str, &str), usize> = Default::default();
    for record in records {
        let Record::Commit { segments, .. } = record else {
            continue;
        };
        for segment in segments {
            if !segment.model.is_empty() && segment.shown != segment.confirmed {
                let key = (
                    segment.reading.as_str(),
                    segment.shown.as_str(),
                    segment.confirmed.as_str(),
                );
                *counts.entry(key).or_default() += 1;
            }
        }
    }
    let mut chosen: Vec<_> = counts
        .into_iter()
        .map(|((reading, shown, confirmed), count)| (count, reading, shown, confirmed))
        .collect();
    // 同じ回数の組の順は、変えない。
    chosen.sort_by_key(|&(count, ..)| std::cmp::Reverse(count));
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::CommittedSegment;

    fn segment(reading: &str, model: &str, shown: &str, confirmed: &str) -> CommittedSegment {
        CommittedSegment {
            reading: reading.to_owned(),
            model: model.to_owned(),
            shown: shown.to_owned(),
            confirmed: confirmed.to_owned(),
        }
    }

    fn commit(segments: Vec<CommittedSegment>) -> Record {
        Record::Commit {
            time: 0,
            context: String::new(),
            segments,
        }
    }

    fn erased(count: usize) -> Record {
        Record::Erased { time: 0, count }
    }

    fn predicted() -> Record {
        Record::Predicted {
            time: 0,
            context: String::new(),
            typed: "あた".to_owned(),
            reading: "あたらしい".to_owned(),
            surface: "新しい".to_owned(),
        }
    }

    #[test]
    fn count_no_records_counts_nothing() {
        assert_eq!(count(&[]), Counts::default());
    }

    #[test]
    fn count_converted_commits_are_split_by_whether_the_shown_surface_was_confirmed() {
        let counts = count(&[
            // 表示された表記のまま確定した。
            commit(vec![
                segment("あたらしい", "新しい", "新しい", "新しい"),
                segment("きかく", "企画", "企画", "企画"),
            ]),
            // 1 つの文節を、候補から選び直した。
            commit(vec![
                segment("あたらしい", "新しい", "新しい", "新しい"),
                segment("きかく", "企画", "企画", "規格"),
            ]),
            // 変換せずに確定した。
            commit(vec![segment("はい", "", "", "はい")]),
        ]);
        assert_eq!(
            counts,
            Counts {
                commits: 3,
                converted: 2,
                plain: 1,
                kept: 1,
                chosen: 1,
                segments: 4,
                kept_segments: 3,
                chosen_segments: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn count_segments_replaced_by_learning_are_split_by_the_confirmed_surface() {
        let counts = count(&[
            // 学習が替えた表記のまま確定した。
            commit(vec![segment("きのう", "昨日", "機能", "機能")]),
            // model が作った表記に戻した。
            commit(vec![segment("きのう", "昨日", "機能", "昨日")]),
            // ほかの表記を選んだ。
            commit(vec![segment("きのう", "昨日", "機能", "帰納")]),
        ]);
        assert_eq!(
            (
                counts.learned_segments,
                counts.learned_kept,
                counts.learned_reverted,
                counts.learned_other
            ),
            (3, 1, 1, 1)
        );
        assert_eq!((counts.kept, counts.chosen), (1, 2));
    }

    #[test]
    fn count_erased_counts_the_commit_right_before() {
        let counts = count(&[
            commit(vec![segment("きのう", "昨日", "昨日", "昨日")]),
            // 表記の全体（2 文字）を消した。
            erased(2),
            commit(vec![segment("あたらしい", "新しい", "新しい", "新しい")]),
            // 表記の一部を消した。
            erased(1),
            commit(vec![segment("はい", "", "", "はい")]),
            erased(2),
            predicted(),
            erased(3),
            // 消した文字が無い行と、確定が前に無い行は、数えない。
            commit(vec![segment("きのう", "昨日", "昨日", "昨日")]),
            erased(0),
        ]);
        assert_eq!(
            (
                counts.erased_converted,
                counts.erased_converted_whole,
                counts.erased_plain,
                counts.erased_predicted
            ),
            (2, 1, 1, 1)
        );
        assert_eq!(count(&[erased(2)]), Counts::default());
    }

    #[test]
    fn replays_are_the_converted_commits_whose_context_is_in_the_record() {
        let records = [
            Record::Commit {
                time: 0,
                context: "直前の文".to_owned(),
                segments: vec![
                    segment("あたらしい", "新しい", "新しい", "新しい"),
                    segment("きかく", "企画", "規格", "規格"),
                ],
            },
            // 変換せずに確定した確定と、予測の候補を選んだ確定は、測り直さない。
            commit(vec![segment("はい", "", "", "はい")]),
            predicted(),
            // 入力先の app から読んだ文字を model に渡した確定は、渡した文字が記録に無い。
            Record::Read { time: 0, count: 12 },
            commit(vec![segment("きのう", "昨日", "昨日", "昨日")]),
            // 次の確定は、測り直す。
            commit(vec![segment("きのう", "昨日", "昨日", "機能")]),
        ];
        let (replays, unknown) = replays(&records);
        assert_eq!(
            replays,
            [
                Replay {
                    context: "直前の文".to_owned(),
                    reading: "あたらしいきかく".to_owned(),
                    model: "新しい企画".to_owned(),
                    confirmed: "新しい規格".to_owned(),
                },
                Replay {
                    context: String::new(),
                    reading: "きのう".to_owned(),
                    model: "昨日".to_owned(),
                    confirmed: "機能".to_owned(),
                },
            ]
        );
        assert_eq!(unknown, 1);
        assert_eq!(super::replays(&[]), (Vec::new(), 0));
    }

    #[test]
    fn chosen_segments_are_counted_by_reading_and_surfaces() {
        let records = [
            commit(vec![
                segment("きのう", "昨日", "昨日", "機能"),
                segment("あたらしい", "新しい", "新しい", "新しい"),
            ]),
            commit(vec![segment("いい", "いい", "いい", "良い")]),
            commit(vec![segment("きのう", "昨日", "昨日", "機能")]),
            commit(vec![segment("はい", "", "", "はい")]),
        ];
        // 回数が多い順に並ぶ。回数が同じ組は、読み、表示した表記、確定した表記の順に並ぶ。
        assert_eq!(
            chosen_segments(&records),
            [(2, "きのう", "昨日", "機能"), (1, "いい", "いい", "良い"),]
        );
    }

    #[test]
    fn count_predicted_and_read_lines_are_counted() {
        let counts = count(&[
            predicted(),
            Record::Read { time: 0, count: 12 },
            commit(vec![segment("きのう", "昨日", "昨日", "昨日")]),
            predicted(),
        ]);
        assert_eq!((counts.predicted, counts.read, counts.commits), (2, 1, 1));
    }
}
