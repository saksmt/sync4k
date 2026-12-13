use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum RelativePathElement {
  Element(String),
  Parent,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub(crate) struct ResolvedPathElement(pub(crate) String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct ResolvedPath(pub(crate) Vec<ResolvedPathElement>);
impl ResolvedPath {
  #[must_use]
  pub fn start_with(&self, prefix: &Self) -> bool {
    self.0.starts_with(&prefix.0)
  }
  #[must_use]
  pub fn resolve(&self, child: &RelativePath) -> Self {
    child.resolve_against(self)
  }
}

impl From<ResolvedPath> for String {
  fn from(path: ResolvedPath) -> Self {
    path
      .0
      .into_iter()
      .map(|element| element.0)
      .collect::<Vec<_>>()
      .join("/")
  }
}

#[derive(Debug, Clone, Default)]
pub struct PathBuilder(pub(crate) Vec<ResolvedPathElement>);

impl PathBuilder {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn add_child(&self, element: &str) -> Self {
    let mut child = self.0.clone();
    child.push(ResolvedPathElement(element.to_string()));
    Self(child)
  }

  #[must_use]
  pub fn build(self) -> ResolvedPath {
    ResolvedPath(self.0)
  }
}

/// Reference to a file or package relative to the current file being applied
/// Absolute paths are not allowed
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(into = "String")]
#[schemars(with = "String")]
pub struct RelativePath(pub(crate) Vec<RelativePathElement>);

impl<'de> Deserialize<'de> for RelativePath {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: serde::Deserializer<'de>,
  {
    let raw = String::deserialize(deserializer)?;
    Self::parse(&raw).map_err(serde::de::Error::custom)
  }
}

impl RelativePath {
  /// # Errors
  ///
  /// Currently never fails; the signature reserves failure for future
  /// validation of path syntax.
  pub fn parse(str: &str) -> Result<Self, String> {
    let mut elements = Vec::new();
    for segment in str.split('/') {
      match segment {
        "" | "." => {}
        ".." => elements.push(RelativePathElement::Parent),
        part => elements.push(RelativePathElement::Element(part.to_string())),
      }
    }
    Ok(Self(elements))
  }

  #[must_use]
  pub fn resolve_against(&self, base: &ResolvedPath) -> ResolvedPath {
    let mut result = ResolvedPath(base.0.clone());
    for element in &self.0 {
      match element {
        RelativePathElement::Element(element) => {
          result.0.push(ResolvedPathElement(element.clone()));
        }
        RelativePathElement::Parent => {
          result.0.pop();
        }
      }
    }
    result
  }
}

impl TryFrom<&str> for RelativePath {
  type Error = String;

  fn try_from(value: &str) -> Result<Self, Self::Error> {
    Self::parse(value)
  }
}

impl From<RelativePath> for String {
  fn from(path: RelativePath) -> Self {
    path
      .0
      .iter()
      .map(|element| match element {
        RelativePathElement::Element(segment) => segment.clone(),
        RelativePathElement::Parent => "..".to_string(),
      })
      .collect::<Vec<Self>>()
      .join("/")
  }
}
