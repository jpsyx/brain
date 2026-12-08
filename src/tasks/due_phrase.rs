//! The one grammar for a due date a person types.
//!
//! `tasks add --due`, `tasks set --due`, every `tasks defer` target except
//! `+Nd`, and the view selector's weekday tokens all read dates here, so one
//! phrase names one day everywhere. `+Nd` is deliberately not part of it: in
//! `defer` it counts from the task's current due date, and a shared spelling
//! that counted from today elsewhere would mean two different days.

use anyhow::{Result, anyhow};
use chrono::{Datelike, Days, Duration, NaiveDate, Weekday};

/// Every accepted spelling, quoted by each refusal so a caller can correct
/// itself in one try.
pub const DUE_PHRASES: &str = "YYYY-MM-DD, today, tomorrow, a weekday (friday or fri), \
     next <weekday>, in N days, or in N weeks";

/// Resolve what a person typed for a due date against `today`.
///
/// Empty (or blank) means no date: `None`. An ISO date is itself; `today` and
/// `tomorrow` are today and today plus one; a weekday is the next such day
/// with today included; `next <weekday>` excludes today; `in N days` and
/// `in N weeks` add to today. Case and surrounding spaces do not matter.
/// Anything else is an error that lists [`DUE_PHRASES`].
pub fn resolve_due_phrase(raw: &str, today: NaiveDate) -> Result<Option<NaiveDate>> {
    let phrase = raw.trim().to_ascii_lowercase();
    if phrase.is_empty() {
        return Ok(None);
    }
    let resolved = match phrase.as_str() {
        "today" => Some(today),
        "tomorrow" => today.checked_add_days(Days::new(1)),
        _ => NaiveDate::parse_from_str(&phrase, "%Y-%m-%d")
            .ok()
            .or_else(|| resolve_weekday_phrase(&phrase, today))
            .or_else(|| resolve_in_phrase(&phrase, today)),
    };
    resolved.map(Some).ok_or_else(|| {
        anyhow!(
            "invalid due date '{}'; expected {DUE_PHRASES}, or empty for none",
            raw.trim()
        )
    })
}

/// `in N day(s)` or `in N week(s)`, already lower-cased.
fn resolve_in_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let mut words = phrase.split_whitespace();
    if words.next()? != "in" {
        return None;
    }
    let count: u64 = words.next()?.parse().ok()?;
    let days_per_unit = match words.next()? {
        "day" | "days" => 1,
        "week" | "weeks" => 7,
        _ => return None,
    };
    if words.next().is_some() {
        return None;
    }
    today.checked_add_days(Days::new(count.checked_mul(days_per_unit)?))
}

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
    let today_weekday_number = i64::from(today.weekday().num_days_from_monday());
    let target_weekday_number = i64::from(weekday.num_days_from_monday());
    let mut days_ahead = target_weekday_number - today_weekday_number;
    if days_ahead < 0 {
        days_ahead += 7;
    }
    if skip_today && days_ahead == 0 {
        days_ahead = 7;
    }
    today.checked_add_signed(Duration::days(days_ahead))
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
    use super::{DUE_PHRASES, resolve_due_phrase, resolve_weekday_phrase};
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

    #[test]
    fn every_documented_form_resolves_against_today() {
        // 2026-08-07 is a Friday.
        let friday = d(2026, 8, 7);
        for (phrase, expected) in [
            ("2026-08-20", d(2026, 8, 20)),
            ("today", friday),
            ("TODAY", friday),
            ("tomorrow", d(2026, 8, 8)),
            ("friday", friday),
            ("fri", friday),
            ("Monday", d(2026, 8, 10)),
            ("next friday", d(2026, 8, 14)),
            ("next mon", d(2026, 8, 10)),
            ("in 1 day", d(2026, 8, 8)),
            ("in 3 days", d(2026, 8, 10)),
            ("in 2 weeks", d(2026, 8, 21)),
            ("  In 1 Week  ", d(2026, 8, 14)),
        ] {
            assert_eq!(
                resolve_due_phrase(phrase, friday).expect(phrase),
                Some(expected),
                "{phrase:?}"
            );
        }
    }

    #[test]
    fn an_empty_phrase_means_no_date() {
        let friday = d(2026, 8, 7);
        for phrase in ["", "   "] {
            assert_eq!(
                resolve_due_phrase(phrase, friday).expect("empty is valid"),
                None
            );
        }
    }

    #[test]
    fn anything_else_is_refused_with_every_accepted_form() {
        let friday = d(2026, 8, 7);
        for phrase in [
            "someday",
            "+3d",
            "in days",
            "in -1 days",
            "in 3 months",
            "2026-13-01",
            "next",
            "next week",
        ] {
            let error = resolve_due_phrase(phrase, friday)
                .expect_err(phrase)
                .to_string();
            assert!(error.contains(&format!("'{phrase}'")), "{error}");
            assert!(error.contains(DUE_PHRASES), "{error}");
        }
    }

    #[test]
    fn a_count_past_the_calendar_is_refused_rather_than_a_panic() {
        assert!(resolve_due_phrase("in 99999999999 weeks", d(2026, 8, 7)).is_err());
    }
}
