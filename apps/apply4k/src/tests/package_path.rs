use crate::package_path::*;

#[test]
fn test_parse_simple() {
    let path = RelativePath::parse("a/b/c").unwrap();
    assert_eq!(path.0.len(), 3);
    assert_eq!(path.0[0], RelativePathElement::Element("a".to_string()));
    assert_eq!(path.0[1], RelativePathElement::Element("b".to_string()));
    assert_eq!(path.0[2], RelativePathElement::Element("c".to_string()));
}

#[test]
fn test_parse_parent() {
    let path = RelativePath::parse("a/../b").unwrap();
    assert_eq!(path.0.len(), 3);
    assert_eq!(path.0[0], RelativePathElement::Element("a".to_string()));
    assert_eq!(path.0[1], RelativePathElement::Parent);
    assert_eq!(path.0[2], RelativePathElement::Element("b".to_string()));
}

#[test]
fn test_parse_dot() {
    let path = RelativePath::parse("a/./b").unwrap();
    assert_eq!(path.0.len(), 2);
    assert_eq!(path.0[0], RelativePathElement::Element("a".to_string()));
    assert_eq!(path.0[1], RelativePathElement::Element("b".to_string()));
}

#[test]
fn test_parse_empty_segments() {
    let path = RelativePath::parse("a//b").unwrap();
    assert_eq!(path.0.len(), 2);
    assert_eq!(path.0[0], RelativePathElement::Element("a".to_string()));
    assert_eq!(path.0[1], RelativePathElement::Element("b".to_string()));
}

#[test]
fn test_parse_leading_trailing_slash() {
    let path = RelativePath::parse("/a/b/").unwrap();
    assert_eq!(path.0.len(), 2);
    assert_eq!(path.0[0], RelativePathElement::Element("a".to_string()));
    assert_eq!(path.0[1], RelativePathElement::Element("b".to_string()));
}
