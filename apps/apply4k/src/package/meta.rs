use regex::Regex;
use std::cmp::Ordering;

#[derive(Clone, Debug)]
pub struct PackageMeta {
  pub name: String,
  pub options: PackageOptions,
}

// todo: force_apply for individual files(?) manifests(?)
#[derive(Clone, Debug, PartialEq)]
pub struct PackageOptions {
  pub sort: SortOptions,
  pub parallel_by: Extractor,
  pub skip_unknown_files: bool,
  pub extra_configuration: serde_json::Value,
}
impl PackageOptions {
  /// # Errors
  ///
  /// Returns an error when `separator_regex` is not a valid regular expression.
  pub fn with_parallelism_prefix(self, separator_regex: &str) -> Result<Self, regex::Error> {
    Ok(Self {
      parallel_by: Extractor::Alphabetical(Regex::new(format!("^(.*){separator_regex}").as_str())?),
      ..self
    })
  }

  #[must_use]
  pub fn with_sort(self, options: SortOptions) -> Self {
    Self {
      sort: options,
      ..self
    }
  }
}
impl Default for PackageOptions {
  fn default() -> Self {
    Self {
      sort: SortOptions::default(),
      parallel_by: Extractor::Alphabetical(Regex::new("(.*)").unwrap()),
      skip_unknown_files: true,
      extra_configuration: serde_json::Value::Object(serde_json::Map::new()),
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SortOptions {
  pub by: Extractor,
  pub ascending: bool,
  pub nulls_first: bool,
}
impl SortOptions {
  #[must_use]
  pub fn compare(&self, left: &str, right: &str) -> Ordering {
    // `nulls_first` fixes where unkeyed values sort regardless of `ascending`.
    // When descending, flip it before the ascending comparison and then
    // reverse the whole result: the reversal restores the configured null
    // placement while flipping the keyed comparison.
    let nulls_first = if self.ascending {
      self.nulls_first
    } else {
      !self.nulls_first
    };
    let ordering = self.by.compare_with_nulls(left, right, nulls_first);
    if self.ascending {
      ordering
    } else {
      ordering.reverse()
    }
  }
}
impl Default for SortOptions {
  fn default() -> Self {
    Self {
      by: Extractor::Alphabetical(Regex::new("(.*)").unwrap()),
      ascending: true,
      nulls_first: true,
    }
  }
}

#[derive(Clone, Debug)]
pub enum Extractor {
  Alphabetical(Regex),
  Numeric(Regex),
}
impl PartialEq for Extractor {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Alphabetical(left), Self::Alphabetical(right))
      | (Self::Numeric(left), Self::Numeric(right)) => left.as_str() == right.as_str(),
      _ => false,
    }
  }
}
impl Extractor {
  /// # Errors
  ///
  /// Returns an error when `separator_regex` is not a valid regular expression.
  pub fn prefix(separator_regex: &str, numeric: bool) -> Result<Self, regex::Error> {
    let prefix_regex = Regex::new(format!("^(.*){separator_regex}").as_str())?;
    if numeric {
      Ok(Self::Numeric(prefix_regex))
    } else {
      Ok(Self::Alphabetical(prefix_regex))
    }
  }

  #[must_use]
  pub fn extract(&self, value: &str) -> String {
    self.extract_opt(value).unwrap_or_default()
  }

  fn extract_opt(&self, value: &str) -> Option<String> {
    let regex = match self {
      Self::Alphabetical(regex) | Self::Numeric(regex) => regex,
    };
    regex
      .captures(value)
      .and_then(|c| c.get(1))
      .map(|v| v.as_str().to_string())
  }

  #[must_use]
  pub fn compare(&self, left: &str, right: &str) -> Ordering {
    // Nulls first, ascending keys.
    self.compare_with_nulls(left, right, true)
  }

  /// Compare `left` and `right` by extracted keys. `nulls_first` fixes the place of
  /// null keys (missing, or unparseable for `Numeric`); keys always compare ascending.
  fn compare_with_nulls(&self, left: &str, right: &str, nulls_first: bool) -> Ordering {
    let left_key = self.extract_opt(left);
    let right_key = self.extract_opt(right);

    let (left_key, right_key) = match (left_key, right_key) {
      (Some(left_value), Some(right_value)) => (left_value, right_value),
      (Some(_), None) if nulls_first => return Ordering::Greater,
      (Some(_), None) if !nulls_first => return Ordering::Less,
      (None, Some(_)) if nulls_first => return Ordering::Less,
      (None, Some(_)) if !nulls_first => return Ordering::Greater,
      (None, None) => return Ordering::Equal,
      _ => unreachable!(),
    };

    let (left_num, right_num) = match self {
      Self::Alphabetical(_) => return left_key.cmp(&right_key),
      Self::Numeric(_) => (left_key.parse::<i64>().ok(), right_key.parse::<i64>().ok()),
    };

    match (left_num, right_num) {
      (Some(left_value), Some(right_value)) => left_value.cmp(&right_value),
      (Some(_), None) if nulls_first => Ordering::Greater,
      (Some(_), None) if !nulls_first => Ordering::Less,
      (None, Some(_)) if nulls_first => Ordering::Less,
      (None, Some(_)) if !nulls_first => Ordering::Greater,
      (None, None) => Ordering::Equal,
      _ => unreachable!("ordering invariant violated"),
    }
  }

  pub fn as_comparator(&self) -> impl Fn(&str, &str) -> Ordering {
    let extractor = self.clone();
    move |left: &str, right: &str| {
      let left_key = extractor.extract(left);
      let right_key = extractor.extract(right);

      match extractor {
        Self::Alphabetical(_) => left_key.cmp(&right_key),
        Self::Numeric(_) => left_key
          .parse::<i64>()
          .unwrap_or(0)
          .cmp(&right_key.parse::<i64>().unwrap_or(0)),
      }
    }
  }
}
