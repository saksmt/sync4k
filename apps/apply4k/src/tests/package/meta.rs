use crate::package::meta::{Extractor, SortOptions};
use std::cmp::Ordering;

#[test]
fn test_extractor_prefix_extract() {
    let extractor = Extractor::prefix("-", false).unwrap();

    assert_eq!(extractor.extract("10-deploy.yaml"), "10");
    // The prefix is greedy: the last separator wins.
    assert_eq!(extractor.extract("a-b-c.yaml"), "a-b");
    // No separator at all: nothing to extract.
    assert_eq!(extractor.extract("plain.yaml"), "");
}

#[test]
fn test_extractor_compare_alphabetical_vs_numeric() {
    let alphabetical = Extractor::prefix("-", false).unwrap();
    let numeric = Extractor::prefix("-", true).unwrap();

    // "2" > "10" alphabetically, but 2 < 10 numerically.
    assert_eq!(alphabetical.compare("2-b", "10-a"), Ordering::Greater);
    assert_eq!(numeric.compare("2-b", "10-a"), Ordering::Less);
    // Same prefix: no difference between the files' keys.
    assert_eq!(alphabetical.compare("2-a", "2-b"), Ordering::Equal);
    assert_eq!(numeric.compare("2-a", "2-b"), Ordering::Equal);
}

#[test]
fn test_sort_options_nulls_first_flag() {
    let mut options = SortOptions {
        by: Extractor::prefix("-", false).unwrap(),
        ascending: true,
        nulls_first: true,
    };

    assert_eq!(options.compare("plain.yaml", "1-x.yaml"), Ordering::Less);
    assert_eq!(options.compare("1-x.yaml", "plain.yaml"), Ordering::Greater);

    options.nulls_first = false;
    assert_eq!(options.compare("plain.yaml", "1-x.yaml"), Ordering::Greater);
    assert_eq!(options.compare("1-x.yaml", "plain.yaml"), Ordering::Less);

    // Two unkeyed values are always equal.
    assert_eq!(options.compare("plain.yaml", "other.yaml"), Ordering::Equal);
}

#[test]
fn test_sort_options_ascending_flag() {
    let mut options = SortOptions {
        by: Extractor::prefix("-", false).unwrap(),
        ascending: true,
        nulls_first: true,
    };

    assert_eq!(options.compare("1-x.yaml", "10-y.yaml"), Ordering::Less);
    assert_eq!(options.compare("10-y.yaml", "1-x.yaml"), Ordering::Greater);

    options.ascending = false;
    assert_eq!(options.compare("1-x.yaml", "10-y.yaml"), Ordering::Greater);
    assert_eq!(options.compare("10-y.yaml", "1-x.yaml"), Ordering::Less);
}

#[test]
fn test_sort_options_nulls_placement_with_descending() {
    // `nulls_first` decides where unkeyed values sort regardless of `ascending`:
    // reversing the order flips only the keyed comparison, never null placement.
    let mut options = SortOptions {
        by: Extractor::prefix("-", false).unwrap(),
        ascending: false,
        nulls_first: true,
    };

    // Nulls stay first even though keys sort descending.
    assert_eq!(options.compare("plain.yaml", "1-x.yaml"), Ordering::Less);
    assert_eq!(options.compare("1-x.yaml", "plain.yaml"), Ordering::Greater);
    assert_eq!(options.compare("1-x.yaml", "10-y.yaml"), Ordering::Greater);
    assert_eq!(options.compare("10-y.yaml", "1-x.yaml"), Ordering::Less);

    options.nulls_first = false;
    // Nulls stay last even though keys sort descending.
    assert_eq!(options.compare("plain.yaml", "1-x.yaml"), Ordering::Greater);
    assert_eq!(options.compare("1-x.yaml", "plain.yaml"), Ordering::Less);
    assert_eq!(options.compare("1-x.yaml", "10-y.yaml"), Ordering::Greater);
    assert_eq!(options.compare("10-y.yaml", "1-x.yaml"), Ordering::Less);

    // Two unkeyed values are always equal.
    assert_eq!(options.compare("plain.yaml", "other.yaml"), Ordering::Equal);
}

#[test]
fn test_sort_options_numeric_nulls_placement_with_descending() {
    // A key that does not parse as a number is null-keyed too: its placement
    // follows `nulls_first` even when `ascending` is false.
    let mut options = SortOptions {
        by: Extractor::prefix("-", true).unwrap(),
        ascending: false,
        nulls_first: true,
    };

    // "abc" does not parse, so "abc-x.yaml" is null-keyed and sorts first.
    assert_eq!(options.compare("abc-x.yaml", "2-y.yaml"), Ordering::Less);
    assert_eq!(options.compare("2-y.yaml", "abc-x.yaml"), Ordering::Greater);
    // Numeric keys still sort descending.
    assert_eq!(options.compare("2-y.yaml", "10-z.yaml"), Ordering::Greater);
    assert_eq!(options.compare("10-z.yaml", "2-y.yaml"), Ordering::Less);

    options.nulls_first = false;
    // Null-keyed values sort last even though keys sort descending.
    assert_eq!(options.compare("abc-x.yaml", "2-y.yaml"), Ordering::Greater);
    assert_eq!(options.compare("2-y.yaml", "abc-x.yaml"), Ordering::Less);
    assert_eq!(options.compare("2-y.yaml", "10-z.yaml"), Ordering::Greater);
    assert_eq!(options.compare("10-z.yaml", "2-y.yaml"), Ordering::Less);
}
