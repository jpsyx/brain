//! What rc replies mean for the `Remote` trait (errors, listed entries and
//! their timestamps), and the per-call `_config` values sent with copies.

use serde_json::Value;

use super::http::Failure;
use crate::remote::{RemoteEntry, RemoteError};

/// The text rclone gives when `Immutable` refuses different bytes.
pub const IMMUTABLE: &str = "immutable file modified";

/// Maps a failed call to the trait's error.
pub fn classify(failure: Failure) -> RemoteError {
    match failure {
        Failure::Unreachable(text) => RemoteError::Unavailable(text),
        Failure::Malformed(text) => RemoteError::Other(text),
        Failure::Status { error, .. } if error.contains(IMMUTABLE) => RemoteError::Immutable(error),
        Failure::Status { status: 404, error } => RemoteError::NotFound(error),
        Failure::Status { status, error } => RemoteError::Other(format!("HTTP {status}: {error}")),
    }
}

/// `Immutable` refuses different bytes at an existing key and accepts the same
/// bytes. `CheckSum` compares by hash, `NoUpdateModTime` leaves a matching
/// object untouched.
pub fn immutable() -> Value {
    serde_json::json!({"Immutable": true, "CheckSum": true, "NoUpdateModTime": true})
}

/// Without `IgnoreTimes` a copy skips a destination of the same size and time,
/// even when its bytes differ. `NoCheckDest` skips the extra destination stat
/// round-trip before an unconditional overwrite or download.
pub fn always() -> Value {
    serde_json::json!({"IgnoreTimes": true, "NoCheckDest": true})
}

/// With a `FilesFromRaw` list, `NoTraverse` fetches each named object directly
/// instead of listing the source first, which on B2 scans the whole store.
/// The lookups are bounded by the batch (`BATCH_BLOBS`), not the store.
pub fn download() -> Value {
    serde_json::json!({"NoTraverse": true})
}

/// The `opt` of `operations/list` and `operations/stat`.
pub fn list_opt() -> Value {
    serde_json::json!({"filesOnly": true, "showHash": true, "hashTypes": ["sha1"]})
}

/// One item of `operations/list` or `operations/stat`.
pub fn entry(item: &Value) -> Result<RemoteEntry, RemoteError> {
    let bad = || RemoteError::Other(format!("unexpected rclone item {item}"));
    let mod_time = item
        .get("ModTime")
        .and_then(Value::as_str)
        .ok_or_else(bad)?;
    Ok(RemoteEntry {
        key: item
            .get("Path")
            .and_then(Value::as_str)
            .ok_or_else(bad)?
            .to_owned(),
        size: item.get("Size").and_then(Value::as_u64).ok_or_else(bad)?,
        mod_time_ms: time_ms(mod_time).ok_or_else(bad)?,
        sha1: item
            .pointer("/Hashes/sha1")
            .and_then(Value::as_str)
            .filter(|hash| !hash.is_empty())
            .map(str::to_owned),
    })
}

/// Milliseconds since the epoch of an RFC 3339 time with any fraction and
/// offset, as rclone writes `ModTime`.
pub fn time_ms(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let (clock, offset) = if let Some(clock) = rest.strip_suffix('Z') {
        (clock, 0)
    } else {
        let at = rest.rfind(['+', '-'])?;
        let (clock, zone) = rest.split_at(at);
        let (hours, minutes) = zone[1..].split_once(':')?;
        let seconds = number(hours, 0..=23)? * 3_600 + number(minutes, 0..=59)? * 60;
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        (clock, sign * seconds)
    };
    let (whole, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let millis = format!("{:0<3}", &fraction[..fraction.len().min(3)])
        .parse::<i64>()
        .ok()?;

    let mut day = date.splitn(3, '-');
    let year = number(day.next()?, 0..=9_999)?;
    let month = number(day.next()?, 1..=12)?;
    let date_of_month = number(day.next()?, 1..=31)?;
    let mut time = whole.splitn(3, ':');
    let hour = number(time.next()?, 0..=23)?;
    let minute = number(time.next()?, 0..=59)?;
    let second = number(time.next()?, 0..=60)?;

    let days = days_from_civil(year, month, date_of_month);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offset;
    Some(seconds * 1_000 + millis)
}

fn number(text: &str, range: std::ops::RangeInclusive<i64>) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|value| range.contains(value))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// algorithm).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn times_with_an_offset_and_a_fraction_parse_to_milliseconds() {
        assert_eq!(
            time_ms("2025-01-01T00:00:00.000000000-05:00"),
            Some(1_735_707_600_000)
        );
        assert_eq!(
            time_ms("2025-11-18T21:20:00.123456789Z"),
            Some(1_763_500_800_123)
        );
        assert_eq!(
            time_ms("2025-11-18T22:20:00.5+01:00"),
            Some(1_763_500_800_500)
        );
        assert_eq!(time_ms("1969-12-31T23:59:59.250Z"), Some(-750));
        assert_eq!(time_ms("2025-11-18 21:20:00Z"), None);
        assert_eq!(time_ms("2025-13-18T21:20:00Z"), None);
    }

    #[test]
    fn an_item_becomes_an_entry() {
        let item = json!({
            "Path": "heads/x.json", "Name": "x.json", "Size": 6,
            "ModTime": "2025-01-01T00:00:00.000000000-05:00", "IsDir": false,
            "Hashes": {"sha1": "f572d396fae9206628714fb2ce00f72e94f2258f"}
        });
        assert_eq!(
            entry(&item),
            Ok(RemoteEntry {
                key: "heads/x.json".to_owned(),
                size: 6,
                mod_time_ms: 1_735_707_600_000,
                sha1: Some("f572d396fae9206628714fb2ce00f72e94f2258f".to_owned()),
            })
        );
    }

    #[test]
    fn failures_map_to_the_trait_errors() {
        let status = |status, error: &str| Failure::Status {
            status,
            error: error.to_owned(),
        };
        assert!(matches!(
            classify(Failure::Unreachable("x".to_owned())),
            RemoteError::Unavailable(_)
        ));
        assert!(matches!(
            classify(status(500, "objects/aa/k: immutable file modified")),
            RemoteError::Immutable(_)
        ));
        assert!(matches!(
            classify(status(404, "object not found")),
            RemoteError::NotFound(_)
        ));
        assert!(matches!(
            classify(status(500, "boom")),
            RemoteError::Other(_)
        ));
    }
}
