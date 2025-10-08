use crate::source::{FileSource, Source};
use async_trait::async_trait;
use either::Either;
use futures::StreamExt;
use itertools::Itertools;
use regex::Regex;
use serde_json::Value;
use std::cmp::Ordering;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::pin::Pin;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("IO Error: {0}")]
    IOError(#[from] std::io::Error),
    #[error("Error: {0:?}")]
    MultiError(Vec<Error>),
}
impl From<Vec<Error>> for Error {
    fn from(e: Vec<Error>) -> Self {
        Self::MultiError(e)
    }
}

pub enum CanHandle {
    Yes,
    No,
    DependsOnContent,
}

#[async_trait]
pub trait ContentBasedHandler: Sync + Send {
    fn handles(&self, file_name: &str) -> CanHandle;
    fn handles_content(&self, file_name: &str, content: &dyn Source) -> bool;

    async fn open(&self, path: &str, content: &dyn Source) -> Box<dyn Package>;
}

#[async_trait]
impl<A: ContentBasedHandler> ContentBasedHandler for Box<A> {
    fn handles(&self, file_name: &str) -> CanHandle {
        self.deref().handles(file_name)
    }

    fn handles_content(&self, file_name: &str, content: &dyn Source) -> bool {
        self.deref().handles_content(file_name, content)
    }

    async fn open(&self, path: &str, content: &dyn Source) -> Box<dyn Package> {
        self.deref().open(path, content).await
    }
}

#[async_trait]
impl<A: ContentBasedHandler, B: ContentBasedHandler> ContentBasedHandler for (A, B) {
    fn handles(&self, file_name: &str) -> CanHandle {
        match (self.0.handles(file_name), self.1.handles(file_name)) {
            (CanHandle::Yes, CanHandle::Yes) => CanHandle::Yes,
            (CanHandle::Yes, CanHandle::No) => CanHandle::Yes,
            (CanHandle::No, CanHandle::Yes) => CanHandle::Yes,
            (CanHandle::No, CanHandle::No) => CanHandle::No,
            _ => CanHandle::DependsOnContent,
        }
    }

    fn handles_content(&self, file_name: &str, content: &dyn Source) -> bool {
        self.0.handles_content(file_name, content) || self.1.handles_content(file_name, content)
    }

    async fn open(&self, path: &str, content: &dyn Source) -> Box<dyn Package> {
        self.0.open(path, content).await
    }
}

#[derive(Clone, Debug)]
pub enum Extractor {
    Alphabetical(Regex),
    Numeric(Regex),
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
        self.compare_with_nulls(a, b, true)
    }

    fn compare_with_nulls(&self, a: &str, b: &str, nulls_first: bool) -> Ordering {
        let a = self.extract_opt(a);
        let b = self.extract_opt(b);

        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (Some(_), None) => {
                return if nulls_first {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            (None, Some(_)) => {
                return if nulls_first {
                    Ordering::Greater
                } else {
                    Ordering::Less
                };
            }
            (None, None) => return Ordering::Equal,
        };

        let (a, b) = match self {
            Extractor::Alphabetical(_) => return a.cmp(&b),
            Extractor::Numeric(_) => (a.parse::<i64>().ok(), b.parse::<i64>().ok()),
        };

        match (a, b) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => {
                return if nulls_first {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            (None, Some(_)) => {
                return if nulls_first {
                    Ordering::Greater
                } else {
                    Ordering::Less
                };
            }
            (None, None) => return Ordering::Equal,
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

#[derive(Clone, Debug)]
pub struct SortOptions {
    pub by: Extractor,
    pub ascending: bool,
    pub nulls_first: bool,
}
impl SortOptions {
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        let result = self.by.compare_with_nulls(a, b, self.nulls_first);
        if self.ascending {
            result
        } else {
            result.reverse()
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

#[derive(Clone, Debug)]
pub struct PackageMeta {
    pub name: String,
    pub options: PackageOptions,
}
#[async_trait]
pub trait Package: Send + Sync {
    async fn package_meta(&self) -> PackageMeta;
    async fn list(&self) -> Result<Vec<String>, Error>;

    async fn open_source(&self, path: &str) -> Box<dyn Source>;

    async fn open(
        &self,
        registry: &dyn ContentBasedHandler,
        path: &str,
    ) -> Either<Box<dyn Source>, Box<dyn Package>>;
}

pub async fn package_default_open<T: Package>(
    s: &T,
    registry: &dyn ContentBasedHandler,
    path: &str,
) -> Either<Box<dyn Source>, Box<dyn Package>> {
    let content = s.open_source(path).await;
    match registry.handles(path) {
        CanHandle::Yes => {
            let result = registry.open(path, content.deref()).await;
            Either::Right(result)
        }
        CanHandle::No => Either::Left(content),
        CanHandle::DependsOnContent => {
            if registry.handles_content(path, content.deref()) {
                let content = s.open_source(path).await;
                Either::Right(registry.open(path, content.deref()).await)
            } else {
                let content = s.open_source(path).await;
                Either::Left(content)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct FSPackage {
    dir: PathBuf,
    package_meta: PackageMeta,
}
impl FSPackage {
    pub fn from(dir: PathBuf) -> Self {
        Self {
            dir: dir.clone(),
            package_meta: PackageMeta {
                name: dir.file_name().unwrap().to_str().unwrap().to_string(),
                options: PackageOptions::default(),
            },
        }
    }

    pub fn new(dir: PathBuf, package_meta: PackageMeta) -> Box<dyn Package> {
        Box::new(Self { dir, package_meta })
    }
}
#[async_trait]
impl Package for FSPackage {
    async fn package_meta(&self) -> PackageMeta {
        self.package_meta.clone()
    }

    async fn list(&self) -> Result<Vec<String>, Error> {
        let dir_stream = tokio_stream::wrappers::ReadDirStream::new(
            tokio::fs::read_dir(self.dir.clone()).await?,
        );

        let (results, errors): (Vec<String>, Vec<std::io::Error>) = dir_stream
            .map(|it| it.map(|t| t.file_name().to_string_lossy().to_string()))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .partition_result();

        if !errors.is_empty() {
            Err(Error::MultiError(errors.into_iter().map(Error::from).collect()))
        } else {
            Ok(results)
        }
    }

    async fn open_source(&self, path: &str) -> Box<dyn Source> {
        Box::new(FileSource::from(self.dir.join(path)))
    }

    async fn open(
        &self,
        registry: &dyn ContentBasedHandler,
        path_str: &str,
    ) -> Either<Box<dyn Source>, Box<dyn Package>> {
        let path = self.dir.join(path_str);
        if path.exists() && path.is_dir() {
            Either::Right(Self::new(
                path,
                PackageMeta {
                    name: self.package_meta.name.clone(),
                    options: self.package_meta.options.clone(),
                },
            ))
        } else {
            package_default_open(self, registry, path_str).await
        }
    }
}
