
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum RelativePathElement {
    Element(String),
    Parent
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub(crate) struct ResolvedPathElement(pub(crate) String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct ResolvedPath(pub(crate) Vec<ResolvedPathElement>);
impl ResolvedPath {
    pub fn start_with(&self, prefix: ResolvedPath) -> bool {
        self.0.starts_with(&prefix.0)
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelativePath (pub(crate) Vec<RelativePathElement>);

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
}

impl RelativePath {
    
    pub fn resolve_against(&self, base: &ResolvedPath) -> ResolvedPath {
        let mut result = ResolvedPath(base.0.clone());
        for element in self.0.iter() {
            match element {
                RelativePathElement::Element(element) => {
                    result.0.push(ResolvedPathElement(element.clone()));
                },
                RelativePathElement::Parent => {
                    result.0.pop();
                }
            }
        }
        result
    }
}
