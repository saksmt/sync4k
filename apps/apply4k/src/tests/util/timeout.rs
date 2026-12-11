use crate::util::timeout::Timeout;
use std::time::Duration;

#[test]
fn test_timeout_parsing_iso8601() {
    let t: Timeout = "P1W".try_into().unwrap();
    assert_eq!(t.0, Duration::from_hours(24 * 7));

    let t: Timeout = "P1DT2H".try_into().unwrap();
    assert_eq!(t.0, Duration::from_hours(24) + Duration::from_hours(2));

    let t: Timeout = "PT1H30M".try_into().unwrap();
    assert_eq!(t.0, Duration::from_hours(1) + Duration::from_mins(30));

    let t: Timeout = "PT10.5S".try_into().unwrap();
    assert_eq!(t.0, Duration::from_secs_f64(10.5));

    let t: Timeout = "P1W2DT3H4M5.6S".try_into().unwrap();
    assert_eq!(
        t.0,
        Duration::from_hours(24 * 7)
            + Duration::from_hours(2 * 24)
            + Duration::from_hours(3)
            + Duration::from_mins(4)
            + Duration::from_secs_f64(5.6)
    );
}

#[test]
fn test_timeout_parsing_human_readable() {
    let t: Timeout = "1h 30m".try_into().unwrap();
    assert_eq!(t.0, Duration::from_hours(1) + Duration::from_mins(30));

    let t: Timeout = "10s 500ms".try_into().unwrap();
    assert_eq!(t.0, Duration::from_secs(10) + Duration::from_millis(500));

    let t: Timeout = "1week 2days".try_into().unwrap();
    assert_eq!(
        t.0,
        Duration::from_hours(24 * 7) + Duration::from_hours(2 * 24)
    );

    let t: Timeout = "500us 100ns".try_into().unwrap();
    assert_eq!(t.0, Duration::from_micros(500) + Duration::from_nanos(100));

    let t: Timeout = "1hour 2minutes 3seconds".try_into().unwrap();
    assert_eq!(
        t.0,
        Duration::from_hours(1) + Duration::from_mins(2) + Duration::from_secs(3)
    );
}

#[test]
fn test_timeout_display() {
    let t = Timeout(Duration::from_hours(1) + Duration::from_mins(30));
    assert_eq!(t.to_string(), "1 hour 30 minutes");

    let t = Timeout(
        Duration::from_hours(24 * 7) + Duration::from_hours(2 * 24) + Duration::from_secs(3),
    );
    assert_eq!(t.to_string(), "1 week 2 days 3 seconds");
}

#[test]
fn test_timeout_to_iso8601() {
    let t = Timeout(Duration::from_hours(1) + Duration::from_mins(30));
    assert_eq!(t.to_iso8601(), "P0W0DT1H30M0S");

    let t = Timeout(
        Duration::from_hours(24 * 7)
            + Duration::from_hours(2 * 24)
            + Duration::from_hours(3)
            + Duration::from_mins(4)
            + Duration::from_secs(5),
    );
    assert_eq!(t.to_iso8601(), "P1W2DT3H4M5S");
}

#[test]
fn test_timeout_invalid_parsing() {
    let t: Result<Timeout, _> = "invalid".try_into();
    assert!(t.is_err());

    // Months are invalid time unit for the duration type since they do
    // not translate to fixed time.
    let t: Result<Timeout, _> = "P1M".try_into();
    assert!(t.is_err());
}

#[test]
fn test_timeout_iso8601_week_overflow_returns_error() {
    // u64::MAX weeks must overflow the weeks-to-hours conversion and return
    // the parse error instead of wrapping into a bogus duration.
    let t: Result<Timeout, _> = "P18446744073709551615W".try_into();
    assert!(t.is_err());
}

#[test]
fn test_timeout_human_readable_day_overflow_returns_error() {
    // u64::MAX days must overflow the days-to-hours conversion and return
    // the parse error instead of wrapping into a bogus duration.
    let t: Result<Timeout, _> = "18446744073709551615day".try_into();
    assert!(t.is_err());
}
