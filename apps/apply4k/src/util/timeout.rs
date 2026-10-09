use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt::Formatter;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "&str", into = "String")]
/// Timeout/duration in either:
///  - ISO8601 - limited to weeks (i.e. you can not specify months or years) with fractional values allowed only for seconds
///  - freeform human-readable format with units specified after amount as:
///    - hour, hours, h
///    - minute, minutes, m
///    - second, seconds, s
///    - milli, millis, millisecond, milliseconds, ms
///    - micro, micros, microsecond, microseconds, us
///    - nano, nanos, nanosecond, nanoseconds, ns
#[schemars(
    extend("examples" = [
        "P1W25DT12H31.5S",
        "1h 2s3micro 7 minutes 5nanoseconds"
    ]),
    extend("pattern" = timeout_regex_pattern())
)]
pub struct Timeout(pub Duration);
impl Into<Duration> for Timeout {
    fn into(self) -> Duration {
        self.0
    }
}

pub fn timeout_regex_pattern() -> &'static str {
    TIMEOUT_REGEX.as_str()
}

static TIMEOUT_REGEX: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(&format!(
        "{}|{}",
        ISO8601_TIMEOUT_REGEX.as_str(),
        FREEFORM_TIMEOUT_REGEX.as_str()
    ))
    .unwrap()
});

static ISO8601_TIMEOUT_REGEX: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    let p = |unit: &str| format!(r"((?<{unit}>\d+){})?", &unit[0..1].to_ascii_uppercase());
    let period_units = [p("weeks"), p("days")];
    let time_units = [p("hours"), p("minutes")];
    let seconds = r"((?<seconds>\d+(\.\d+)?)S)?";

    let period = period_units.join("");
    let time = format!("{}{}", time_units.join(""), seconds);
    let r = format!("P{}(T{})?", period, time);
    Regex::new(&format!("^(?<iso8601>{r})$")).unwrap()
});

static FREEFORM_TIMEOUT_PART_REGEX: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    let p = |unit: &str| format!("(?<{unit}>{}({}s?)?)", &unit[0..1], &unit[1..]);
    let subsecond = |prefix: &str, short: &str| {
        let r = format!("{short}|({prefix}s?(econds?)?)");
        format!("(?<{prefix}>{r})")
    };

    // order matters!
    // first try units which have no overlapping with other units in their shortened names
    // this is only important since we can't use full match and traverse instances of names matches
    // we are forced to use captures_iter which will match parts differently since it does not
    // match full string at once, leading to micros/milli being interpreted as minutes.
    let units = [
        subsecond("milli", "ms"),
        subsecond("micro", "us"),
        subsecond("nano", "ns"),
        p("week"),
        p("day"),
        p("hour"),
        p("minute"),
        p("second"),
    ];
    let unit = units.join("|");
    let single_value =
        format!(r"(?<freeform_part>\s*(?<freeform_value>\d+)\s*(?<freeform_unit>{unit})\s*)");
    Regex::new(&single_value).unwrap()
});
static FREEFORM_TIMEOUT_REGEX: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    let single_value = FREEFORM_TIMEOUT_PART_REGEX.as_str();
    Regex::new(&format!(r"^(?<freeform>{single_value}+)$")).unwrap()
});

#[derive(Error, Debug)]
#[error("KEK")]
pub struct TimeoutParseError();

impl Timeout {
    pub fn to_iso8601(&self) -> String {
        let total_seconds = self.0.as_secs();
        let (total_minutes, seconds) = (total_seconds / 60, total_seconds % 60);
        let (total_hours, minutes) = (total_minutes / 60, total_minutes % 60);
        let (total_days, hours) = (total_hours / 24, total_hours % 24);
        let (total_weeks, days) = (total_days / 7, total_days % 7);
        let weeks = total_weeks;

        let subseconds = (self.0.subsec_nanos() as f64) * 10_f64.powi(-9);
        let seconds_with_frac = seconds as f64 + subseconds;

        format!(
            "P{}W{}DT{}H{}M{}S",
            weeks, days, hours, minutes, seconds_with_frac
        )
    }

    pub fn try_from_human_readable(string: &str) -> Result<Timeout, TimeoutParseError> {
        if !FREEFORM_TIMEOUT_REGEX.is_match(string) {
            return Err(TimeoutParseError());
        }

        let mut result = Duration::ZERO;
        for part in FREEFORM_TIMEOUT_PART_REGEX.captures_iter(string) {
            let value = part
                .name("freeform_value")
                .ok_or(TimeoutParseError())?
                .as_str();
            let value = value.parse::<u64>().map_err(|_| TimeoutParseError())?;

            print!("{} GOT {} ", part.get(0).unwrap().as_str(), value);

            if part.name("week").is_some() {
                println!("wrrks");
                result += Duration::from_weeks(value);
            } else if part.name("day").is_some() {
                println!("days");
                result += Duration::from_days(value);
            } else if part.name("hour").is_some() {
                println!("hours");
                result += Duration::from_hours(value);
            } else if part.name("minute").is_some() {
                println!("minutes");
                result += Duration::from_mins(value);
            } else if part.name("second").is_some() {
                println!("seconds");
                result += Duration::from_secs(value);
            } else if part.name("milli").is_some() {
                println!("millis");
                result += Duration::from_millis(value);
            } else if part.name("micro").is_some() {
                println!("micros");
                result += Duration::from_micros(value);
            } else if part.name("nano").is_some() {
                println!("nanos");
                result += Duration::from_nanos(value);
            } else {
                return Err(TimeoutParseError());
            }
        }

        Ok(Timeout(result))
    }

    pub fn try_from_iso8601(string: &str) -> Result<Timeout, TimeoutParseError> {
        let captures = ISO8601_TIMEOUT_REGEX
            .captures(string)
            .ok_or(TimeoutParseError())?;

        let mut result = Duration::ZERO;

        result += {
            let weeks = captures.name("weeks").map_or("0", |v| v.as_str());
            let weeks = weeks.parse::<u64>().map_err(|_| TimeoutParseError())?;
            Duration::from_weeks(weeks)
        };

        result += {
            let days = captures.name("days").map_or("0", |v| v.as_str());
            let days = days.parse::<u64>().map_err(|_| TimeoutParseError())?;
            Duration::from_days(days)
        };

        result += {
            let hours = captures.name("hours").map_or("0", |v| v.as_str());
            let hours = hours.parse::<u64>().map_err(|_| TimeoutParseError())?;
            Duration::from_hours(hours)
        };

        result += {
            let minutes = captures.name("minutes").map_or("0", |v| v.as_str());
            let minutes = minutes.parse::<u64>().map_err(|_| TimeoutParseError())?;
            Duration::from_mins(minutes)
        };

        result += {
            let seconds = captures.name("seconds").map_or("0", |v| v.as_str());
            let seconds = seconds.parse::<f64>().map_err(|_| TimeoutParseError())?;
            Duration::from_secs_f64(seconds)
        };

        Ok(Timeout(result))
    }
}

impl TryFrom<&str> for Timeout {
    type Error = TimeoutParseError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Timeout::try_from_iso8601(value).or(Timeout::try_from_human_readable(value))
    }
}

impl std::fmt::Display for Timeout {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let total_seconds = self.0.as_secs();
        let (total_minutes, seconds) = (total_seconds / 60, total_seconds % 60);
        let (total_hours, minutes) = (total_minutes / 60, total_minutes % 60);
        let (total_days, hours) = (total_hours / 24, total_hours % 24);
        let (total_weeks, days) = (total_days / 7, total_days % 7);
        let weeks = total_weeks;

        let millis = self.0.subsec_millis() as u64;
        let micros =
            (self.0.subsec_micros() - Duration::from_millis(millis as u64).subsec_micros()) as u64;
        let nanos = (self.0.subsec_nanos()
            - Duration::from_micros(micros as u64).subsec_nanos()
            - Duration::from_millis(millis as u64).subsec_nanos()) as u64;

        let mut parts = vec![];
        let mut push_part = |value: u64, name: &str| {
            if value > 0 {
                parts.push(format!(
                    "{} {}{}",
                    value,
                    name,
                    if value == 1 { "" } else { "s" }
                ));
            }
        };

        push_part(weeks, "week");
        push_part(days, "day");
        push_part(hours, "hour");
        push_part(minutes, "minute");
        push_part(seconds, "second");
        push_part(millis, "millisecond");
        push_part(micros, "microsecond");
        push_part(nanos, "nanosecond");

        f.write_str(&parts.join(" "))
    }
}

impl Into<String> for Timeout {
    fn into(self) -> String {
        self.to_iso8601()
    }
}
