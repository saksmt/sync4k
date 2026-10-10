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
    pub fn start_with(&self, prefix: &ResolvedPath) -> bool {
        self.0.starts_with(&prefix.0)
    }
    pub fn resolve(&self, child: &RelativePath) -> ResolvedPath {
        child.resolve_against(self)
    }
}

impl From<ResolvedPath> for String {
    fn from(path: ResolvedPath) -> String {
        path.0
            .into_iter()
            .map(|element| element.0)
            .collect::<Vec<_>>()
            .join("/")
    }
}

#[derive(Debug, Clone, Default)]
pub struct PathBuilder(pub(crate) std::collections::LinkedList<ResolvedPathElement>);

impl PathBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_child(&self, element: &str) -> PathBuilder {
        let mut child = self.0.clone();
        child.push_front(ResolvedPathElement(element.to_string()));
        PathBuilder(child)
    }

    pub fn build(self) -> ResolvedPath {
        let mut path_vec: Vec<ResolvedPathElement> = self.0.into_iter().collect();
        path_vec.reverse();
        ResolvedPath(path_vec)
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
        let s = String::deserialize(deserializer)?;
        RelativePath::parse(&s).map_err(serde::de::Error::custom)
    }
}

impl RelativePath {
    pub fn parse(str: &str) -> Result<RelativePath, String> {
        let mut elements = Vec::new();
        for segment in str.split('/') {
            match segment {
                "" | "." => continue,
                ".." => elements.push(RelativePathElement::Parent),
                s => elements.push(RelativePathElement::Element(s.to_string())),
            }
        }
        Ok(RelativePath(elements))
    }

    pub fn resolve_against(&self, base: &ResolvedPath) -> ResolvedPath {
        let mut result = ResolvedPath(base.0.clone());
        for element in self.0.iter() {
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
    fn from(path: RelativePath) -> String {
        path.0
            .iter()
            .map(|element| match element {
                RelativePathElement::Element(s) => s.clone(),
                RelativePathElement::Parent => "..".to_string(),
            })
            .collect::<Vec<String>>()
            .join("/")
    }
}
