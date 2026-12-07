//! The one grammar for a due date a person types.
//!
//! `tasks add --due`, `tasks set --due`, every `tasks defer` target except
//! `+Nd`, and the view selector's weekday tokens all read dates here, so one
//! phrase names one day everywhere.

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// A weekday by its full name or a common abbreviation, lower-case.
fn parse_weekday(day: &str) -> Option<Weekday> {
    match day {
        "monday" | "mon" => Some(Weekday::Mon),
        "tuesday" | "tue" | "tues" => Some(Weekday::Tue),
        "wednesday" | "wed" => Some(Weekday::Wed),
        "thursday" | "thu" | "thur" | "thurs" => Some(Weekday::Thu),
        "friday" | "fri" => Some(Weekday::Fri),
        "saturday" | "sat" => Some(Weekday::Sat),
        "sunday" | "sun" => Some(Weekday::Sun),
        _ => None,
    }
}

/// The next `weekday` from `today`; today itself counts unless `skip_today`.
fn next_weekday(today: NaiveDate, weekday: Weekday, skip_today: bool) -> Option<NaiveDate> {
    let today_idx = i64::from(today.weekday().num_days_from_monday());
    let target_idx = i64::from(weekday.num_days_from_monday());
    let mut diff = target_idx - today_idx;
    if diff < 0 {
        diff += 7;
    }
    if skip_today && diff == 0 {
        diff = 7;
    }
    today.checked_add_signed(Duration::days(diff))
}

/// `friday`, `fri`, or `next friday`, already trimmed and lower-cased. A bare
/// weekday includes today; `next <weekday>` excludes it.
#[must_use]
pub fn resolve_weekday_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (skip_today, day) = phrase
        .strip_prefix("next ")
        .map_or((false, phrase), |rest| (true, rest.trim()));
    next_weekday(today, parse_weekday(day)?, skip_today)
}

#[cfg(test)]
mod tests {
    use super::resolve_weekday_phrase;
    use chrono::NaiveDate;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn a_weekday_is_the_next_such_day_with_today_included() {
        // 2026-06-23 is a Tuesday.
        let tuesday = d(2026, 6, 23);
        assert_eq!(
            resolve_weekday_phrase("friday", tuesday),
            Some(d(2026, 6, 26))
        );
        assert_eq!(
            resolve_weekday_phrase("thurs", tuesday),
            Some(d(2026, 6, 25))
        );
        assert_eq!(resolve_weekday_phrase("tue", tuesday), Some(tuesday));
    }

    #[test]
    fn next_weekday_skips_today_and_nothing_else() {
        let tuesday = d(2026, 6, 23);
        assert_eq!(
            resolve_weekday_phrase("next tuesday", tuesday),
            Some(d(2026, 6, 30))
        );
        assert_eq!(
            resolve_weekday_phrase("next friday", tuesday),
            Some(d(2026, 6, 26))
        );
        assert_eq!(
            resolve_weekday_phrase("next  mon", tuesday),
            Some(d(2026, 6, 29))
        );
    }

    #[test]
    fn anything_else_is_not_a_weekday_phrase() {
        let tuesday = d(2026, 6, 23);
        for phrase in ["someday", "next", "next week", "fridays", ""] {
            assert_eq!(resolve_weekday_phrase(phrase, tuesday), None, "{phrase:?}");
        }
    }
}
