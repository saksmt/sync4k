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
    pub fn with_parallelism_prefix(self, separator_regex: &str) -> Result<Self, regex::Error> {
        Ok(Self {
            parallel_by: Extractor::Alphabetical(Regex::new(
                format!("^(.*){separator_regex}").as_str(),
            )?),
            ..self
        })
    }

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
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        // `nulls_first` fixes where unkeyed values sort regardless of `ascending`.
        // When descending, flip it before the ascending comparison and then
        // reverse the whole result: the reversal restores the configured null
        // placement while flipping the keyed comparison.
        let nulls_first = if self.ascending {
            self.nulls_first
        } else {
            !self.nulls_first
        };
        let ordering = self.by.compare_with_nulls(a, b, nulls_first);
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
            (Extractor::Alphabetical(a), Extractor::Alphabetical(b))
            | (Extractor::Numeric(a), Extractor::Numeric(b)) => a.as_str() == b.as_str(),
            _ => false,
        }
    }
}
impl Extractor {
    pub fn prefix(separator_regex: &str, numeric: bool) -> Result<Self, regex::Error> {
        let prefix_regex = Regex::new(format!("^(.*){separator_regex}").as_str())?;
        if numeric {
            Ok(Extractor::Numeric(prefix_regex))
        } else {
            Ok(Extractor::Alphabetical(prefix_regex))
        }
    }

    pub fn extract(&self, value: &str) -> String {
        self.extract_opt(value).unwrap_or(String::new())
    }

    fn extract_opt(&self, value: &str) -> Option<String> {
        let regex = match self {
            Extractor::Alphabetical(regex) => regex,
            Extractor::Numeric(regex) => regex,
        };
        regex
            .captures(value)
            .and_then(|c| c.get(1))
            .map(|v| v.as_str().to_string())
    }

    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        // Nulls first, ascending keys.
        self.compare_with_nulls(a, b, true)
    }

    /// Compare `a` and `b` by extracted keys. `nulls_first` fixes the place of null
    /// keys (missing, or unparseable for `Numeric`); keys always compare ascending.
    fn compare_with_nulls(&self, a: &str, b: &str, nulls_first: bool) -> Ordering {
        let a = self.extract_opt(a);
        let b = self.extract_opt(b);

        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (Some(_), None) if nulls_first => return Ordering::Greater,
            (Some(_), None) if !nulls_first => return Ordering::Less,
            (None, Some(_)) if nulls_first => return Ordering::Less,
            (None, Some(_)) if !nulls_first => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
            _ => unreachable!(),
        };

        let (a, b) = match self {
            Extractor::Alphabetical(_) => return a.cmp(&b),
            Extractor::Numeric(_) => (a.parse::<i64>().ok(), b.parse::<i64>().ok()),
        };

        match (a, b) {
            (Some(a), Some(b)) => a.cmp(&b),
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
        move |a: &str, b: &str| {
            let a = extractor.extract(a);
            let b = extractor.extract(b);

            match extractor {
                Extractor::Alphabetical(_) => a.cmp(&b),
                Extractor::Numeric(_) => a
                    .parse::<i64>()
                    .unwrap_or(0)
                    .cmp(&b.parse::<i64>().unwrap_or(0)),
            }
        }
    }
}
