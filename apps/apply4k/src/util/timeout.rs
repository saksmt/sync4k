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
impl From<Timeout> for Duration {
  fn from(val: Timeout) -> Self {
    val.0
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
  let p = |unit: &str| format!(r"((?<{unit}>\d+){})?", unit[0..1].to_ascii_uppercase());
  let period_units = [p("weeks"), p("days")];
  let time_units = [p("hours"), p("minutes")];
  let seconds = r"((?<seconds>\d+(\.\d+)?)S)?";

  let period = period_units.join("");
  let time = format!("{}{}", time_units.join(""), seconds);
  let r = format!("P{period}(T{time})?");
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
  #[must_use]
  pub fn to_iso8601(&self) -> String {
    let total_seconds = self.0.as_secs();
    let (total_minutes, seconds) = (total_seconds / 60, total_seconds % 60);
    let (total_hours, minutes) = (total_minutes / 60, total_minutes % 60);
    let (total_days, hours) = (total_hours / 24, total_hours % 24);
    let (total_weeks, days) = (total_days / 7, total_days % 7);
    let weeks = total_weeks;

    let subseconds = f64::from(self.0.subsec_nanos()) * 10_f64.powi(-9);
    let seconds_with_frac = f64::from(u32::try_from(seconds).unwrap_or(0)) + subseconds;

    format!("P{weeks}W{days}DT{hours}H{minutes}M{seconds_with_frac}S")
  }

  /// # Errors
  ///
  /// Returns [`TimeoutParseError`] when `string` is not a valid free-form duration.
  pub fn try_from_human_readable(string: &str) -> Result<Self, TimeoutParseError> {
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

      if part.name("week").is_some() {
        result += Duration::from_hours(value.checked_mul(24 * 7).ok_or(TimeoutParseError())?);
      } else if part.name("day").is_some() {
        result += Duration::from_hours(value.checked_mul(24).ok_or(TimeoutParseError())?);
      } else if part.name("hour").is_some() {
        result += Duration::from_hours(value);
      } else if part.name("minute").is_some() {
        result += Duration::from_mins(value);
      } else if part.name("second").is_some() {
        result += Duration::from_secs(value);
      } else if part.name("milli").is_some() {
        result += Duration::from_millis(value);
      } else if part.name("micro").is_some() {
        result += Duration::from_micros(value);
      } else if part.name("nano").is_some() {
        result += Duration::from_nanos(value);
      } else {
        return Err(TimeoutParseError());
      }
    }

    Ok(Self(result))
  }

  /// # Errors
  ///
  /// Returns [`TimeoutParseError`] when `string` is not a valid ISO 8601 duration.
  pub fn try_from_iso8601(string: &str) -> Result<Self, TimeoutParseError> {
    let captures = ISO8601_TIMEOUT_REGEX
      .captures(string)
      .ok_or(TimeoutParseError())?;

    let mut result = Duration::ZERO;

    result += {
      let weeks = captures.name("weeks").map_or("0", |v| v.as_str());
      let weeks = weeks.parse::<u64>().map_err(|_| TimeoutParseError())?;
      Duration::from_hours(weeks.checked_mul(24 * 7).ok_or(TimeoutParseError())?)
    };

    result += {
      let days = captures.name("days").map_or("0", |v| v.as_str());
      let days = days.parse::<u64>().map_err(|_| TimeoutParseError())?;
      Duration::from_hours(days.checked_mul(24).ok_or(TimeoutParseError())?)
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

    Ok(Self(result))
  }
}

impl TryFrom<&str> for Timeout {
  type Error = TimeoutParseError;

  fn try_from(value: &str) -> Result<Self, Self::Error> {
    Self::try_from_iso8601(value).or_else(|_| Self::try_from_human_readable(value))
  }
}

impl std::fmt::Display for Timeout {
  fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
    let total_seconds = self.0.as_secs();
    let (total_minutes, seconds) = (total_seconds / 60, total_seconds % 60);
    let (total_hours, minutes) = (total_minutes / 60, total_minutes % 60);
    let (total_days, hours) = (total_hours / 24, total_hours % 24);
    let (total_weeks, days) = (total_days / 7, total_days % 7);
    let weeks = total_weeks;

    let millis = u64::from(self.0.subsec_millis());
    let micros = u64::from(self.0.subsec_micros() - Duration::from_millis(millis).subsec_micros());
    let nanos = u64::from(
      self.0.subsec_nanos()
        - Duration::from_micros(micros).subsec_nanos()
        - Duration::from_millis(millis).subsec_nanos(),
    );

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

    formatter.write_str(&parts.join(" "))
  }
}

impl From<Timeout> for String {
  fn from(val: Timeout) -> Self {
    val.to_iso8601()
  }
}
