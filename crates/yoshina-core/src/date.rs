//! 日付と、日付の語。

/// 西暦の日付。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: i32,
    month: u32,
    day: u32,
}

/// 日付の語。読み、今日から数えた日数、候補の説明の組である。
const WORDS: [(&str, i32, &str); 6] = [
    ("きょう", 0, "今日の日付"),
    ("あした", 1, "明日の日付"),
    ("あす", 1, "明日の日付"),
    ("きのう", -1, "昨日の日付"),
    ("おととい", -2, "一昨日の日付"),
    ("あさって", 2, "明後日の日付"),
];

/// 1970-01-01 から 0000-03-01 までさかのぼる日数。
const DAYS_TO_EPOCH: i64 = 719_468;
/// 400 年の日数。
const DAYS_IN_ERA: i64 = 146_097;

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

impl Date {
    /// 年、月、日から日付を作る。暦に無い日付と、1 年から 9999 年の外の日付は、`None` を返す。
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        let valid = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day);
        valid.then_some(Date { year, month, day })
    }

    /// `YYYY-MM-DD` の形の日付を読む。月と日は、2 桁である。
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let year = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        let day = parts.next()?.parse().ok()?;
        let date = Date::new(year, month, day)?;
        (date.hyphenated() == text).then_some(date)
    }

    /// `YYYY-MM-DD` の形にする。
    pub fn hyphenated(self) -> String {
        let Date { year, month, day } = self;
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// `days` 日後の日付。負の数を渡すと、前の日付を返す。
    pub fn add_days(self, days: i32) -> Self {
        Self::from_days(self.to_days() + i64::from(days))
    }

    /// 日付の表記を、候補の一覧に並べる順に返す。
    pub fn surfaces(self) -> [String; 3] {
        let Date { year, month, day } = self;
        [
            format!("{year}/{month:02}/{day:02}"),
            format!("{year}-{month:02}-{day:02}"),
            format!("{year}年{month}月{day}日"),
        ]
    }

    /// 1970-01-01 から数えた日数。
    ///
    /// 年を 3 月から数えて、うるう日を年の末尾に置く。
    fn to_days(self) -> i64 {
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month_from_march = (i64::from(self.month) + 9) % 12;
        let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * DAYS_IN_ERA + day_of_era - DAYS_TO_EPOCH
    }

    /// 1970-01-01 から数えた日数から、日付を作る。
    pub(crate) fn from_days(days: i64) -> Self {
        let days = days + DAYS_TO_EPOCH;
        let era = days.div_euclid(DAYS_IN_ERA);
        let day_of_era = days.rem_euclid(DAYS_IN_ERA);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
        let month = (month_from_march + 2) % 12 + 1;
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Date {
            year: i32::try_from(year).unwrap_or(i32::MAX),
            month: u32::try_from(month).unwrap_or(1),
            day: u32::try_from(day).unwrap_or(1),
        }
    }
}

/// 読みが日付の語のときに、その日の日付と、候補の説明を返す。`today` は今日の日付である。
///
/// 読みの全体が日付の語と同じときだけ返す。助詞が付いた読み（「きのうの」）には返さない。
pub fn dated(reading: &str, today: Date) -> Option<(Date, &'static str)> {
    WORDS
        .iter()
        .find(|&&(word, _, _)| word == reading)
        .map(|&(_, days, description)| (today.add_days(days), description))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn date(year: i32, month: u32, day: u32) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn new_accepts_dates_on_the_calendar() {
        assert!(Date::new(2026, 12, 30).is_some());
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2000, 2, 29).is_some());
        assert!(Date::new(1, 1, 1).is_some());
        assert!(Date::new(9999, 12, 31).is_some());
    }

    #[test]
    fn new_rejects_dates_off_the_calendar() {
        for (year, month, day) in [
            (2026, 2, 29),
            (1900, 2, 29),
            (2026, 4, 31),
            (2026, 0, 1),
            (2026, 13, 1),
            (2026, 1, 0),
            (2026, 1, 32),
            (0, 1, 1),
            (10000, 1, 1),
            (-1, 1, 1),
        ] {
            assert_eq!(Date::new(year, month, day), None, "{year}-{month}-{day}");
        }
    }

    #[test]
    fn parse_reads_only_the_padded_form() {
        assert_eq!(Date::parse("2027-01-05"), Date::new(2027, 1, 5));
        assert_eq!(Date::parse("0001-01-01"), Date::new(1, 1, 1));
        for text in [
            "",
            "2027-1-5",
            "2027-01-5",
            "2027-1-005",
            "27-01-05",
            "2027-02-29",
            "2027-01-05-",
            "2027-01",
            "2027/01/05",
            "+2027-01-05",
            " 2027-01-05",
        ] {
            assert_eq!(Date::parse(text), None, "{text}");
        }
    }

    #[test]
    fn to_days_counts_from_1970() {
        assert_eq!(date(1970, 1, 1).to_days(), 0);
        assert_eq!(date(1969, 12, 31).to_days(), -1);
        assert_eq!(date(2000, 1, 1).to_days(), 10_957);
        assert_eq!(date(2024, 2, 29).to_days(), 19_782);
        assert_eq!(date(2026, 12, 30).to_days(), 20_817);
        assert_eq!(date(1, 1, 1).to_days(), -719_162);
        assert_eq!(date(9999, 12, 31).to_days(), 2_932_896);
    }

    #[test]
    fn add_days_crosses_months_and_years() {
        assert_eq!(date(2026, 12, 30).add_days(-1), date(2026, 12, 29));
        assert_eq!(date(2026, 12, 30).add_days(2), date(2027, 1, 1));
        assert_eq!(date(2027, 1, 1).add_days(-2), date(2026, 12, 30));
        assert_eq!(date(2026, 3, 1).add_days(-1), date(2026, 2, 28));
        assert_eq!(date(2024, 2, 28).add_days(1), date(2024, 2, 29));
        assert_eq!(date(2024, 2, 28).add_days(2), date(2024, 3, 1));
        assert_eq!(date(1900, 2, 28).add_days(1), date(1900, 3, 1));
        assert_eq!(date(2026, 12, 30).add_days(0), date(2026, 12, 30));
    }

    #[test]
    fn surfaces_pad_the_month_and_the_day_only_between_separators() {
        assert_eq!(
            date(2026, 12, 29).surfaces(),
            ["2026/12/29", "2026-12-29", "2026年12月29日"]
        );
        assert_eq!(
            date(2027, 1, 5).surfaces(),
            ["2027/01/05", "2027-01-05", "2027年1月5日"]
        );
    }

    #[test]
    fn dated_returns_the_day_of_the_word() {
        let today = date(2026, 12, 30);
        for (reading, expected, description) in [
            ("きょう", date(2026, 12, 30), "今日の日付"),
            ("あした", date(2026, 12, 31), "明日の日付"),
            ("あす", date(2026, 12, 31), "明日の日付"),
            ("きのう", date(2026, 12, 29), "昨日の日付"),
            ("おととい", date(2026, 12, 28), "一昨日の日付"),
            ("あさって", date(2027, 1, 1), "明後日の日付"),
        ] {
            assert_eq!(
                dated(reading, today),
                Some((expected, description)),
                "{reading}"
            );
        }
    }

    #[test]
    fn dated_needs_the_whole_reading_to_be_the_word() {
        let today = date(2026, 12, 30);
        for reading in [
            "",
            "きのうの",
            "きのう。",
            "のきのう",
            "キノウ",
            "昨日",
            "きの",
        ] {
            assert_eq!(dated(reading, today), None, "{reading}");
        }
    }

    /// 1 年 1 月 1 日から 9999 年 12 月 31 日までの日数。
    fn days() -> impl Strategy<Value = i64> {
        -719_162i64..=2_932_896
    }

    proptest! {
        #[test]
        fn from_days_and_to_days_are_inverse(days in days()) {
            let date = Date::from_days(days);
            prop_assert_eq!(date.to_days(), days);
            prop_assert_eq!(Date::parse(&date.hyphenated()), Some(date));
            prop_assert_eq!(Date::new(date.year, date.month, date.day), Some(date));
        }

        #[test]
        fn next_day_is_the_next_date_on_the_calendar(days in -719_162i64..2_932_896) {
            let date = Date::from_days(days);
            let next = date.add_days(1);
            prop_assert!(next > date);
            if next.day != 1 {
                prop_assert_eq!((next.year, next.month, next.day), (date.year, date.month, date.day + 1));
            } else {
                prop_assert_eq!(date.day, days_in_month(date.year, date.month));
                let (year, month) = if date.month == 12 {
                    (date.year + 1, 1)
                } else {
                    (date.year, date.month + 1)
                };
                prop_assert_eq!((next.year, next.month), (year, month));
            }
        }

        #[test]
        fn add_days_back_returns_the_same_date(days in days(), step in -100_000i32..100_000) {
            let date = Date::from_days(days);
            prop_assert_eq!(date.add_days(step).add_days(-step), date);
        }

        #[test]
        fn surfaces_show_the_same_date_in_three_forms(days in days()) {
            let date = Date::from_days(days);
            let [slash, hyphen, kanji] = date.surfaces();
            prop_assert_eq!(slash.replace('/', "-"), hyphen.clone());
            let parts: Vec<u32> = hyphen.split('-').map(|part| part.parse().unwrap()).collect();
            prop_assert_eq!(&parts, &[date.year as u32, date.month, date.day]);
            prop_assert_eq!(kanji, format!("{}年{}月{}日", parts[0], parts[1], parts[2]));
        }
    }
}
