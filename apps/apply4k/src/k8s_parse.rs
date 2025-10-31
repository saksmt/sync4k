
use itertools::Itertools;
use kube::api::{DynamicObject, GroupVersionKind};
use serde::de::Deserialize;
use thiserror::Error;
use tokio::io::AsyncReadExt;
use crate::package::Content;

#[derive(Debug, Clone)]
pub struct KubeObject {
    pub gvk: GroupVersionKind,
    pub raw_object: DynamicObject,
    pub source_document_name: String,
}

#[derive(Error, Debug)]
#[error("Happened in {origin:?}")]
pub struct ParseError {
    #[source]
    kind: ParseErrorKind,
    origin: Option<String>,
}
impl ParseError {
    pub fn happened_in(self, origin: &str) -> Self {
        Self {
            origin: Some(origin.to_string()),
            ..self
        }
    }
    pub fn kind(&self) -> &ParseErrorKind {
        &self.kind
    }
    pub fn origin(&self) -> &Option<String> {
        &self.origin
    }
}
impl From<ParseErrorKind> for ParseError {
    fn from(kind: ParseErrorKind) -> Self {
        Self { kind, origin: None }
    }
}
#[derive(Error, Debug)]
pub enum ParseErrorKind {
    #[error("Manifest is missing GroupVersionKind")]
    MissingGvk(),
    #[error("Can't deduce format from extension \"{extension}\"")]
    UnknownFormat { extension: String },
    #[error("IO error")]
    IoError(#[from] std::io::Error),
    #[error("Serde error")]
    SerdeYamlError(#[from] serde_yaml::Error),
    #[error("Serde error")]
    SerdeJsonError(#[from] serde_json::Error),
    #[error("Unknown error")]
    UnknownError,
    #[error("Multiple errors: {0:?}")]
    MultiErrors(Vec<ParseError>),
}

impl From<Vec<ParseError>> for ParseErrorKind {
    fn from(errors: Vec<ParseError>) -> Self {
        Self::MultiErrors(errors)
    }
}

impl ParseErrorKind {
    pub fn missing_gvk() -> ParseErrorKind {
        ParseErrorKind::MissingGvk()
    }

    pub fn unknown_format(extension: &str) -> ParseErrorKind {
        ParseErrorKind::UnknownFormat {
            extension: extension.to_string(),
        }
    }
}

pub enum SupportedManifestFormat {
    YAML,
    JSON,
}
impl SupportedManifestFormat {
    pub fn from_extension(extension: &str) -> Option<SupportedManifestFormat> {
        if extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml") {
            Some(SupportedManifestFormat::YAML)
        } else if extension.eq_ignore_ascii_case("json") {
            Some(SupportedManifestFormat::JSON)
        } else {
            None
        }
    }

    fn parse_manifests(
        &self,
        source_name: &str,
        bytes: &[u8],
    ) -> Result<Vec<KubeObject>, ParseError> {
        let objects: Vec<Result<DynamicObject, ParseError>> = match self {
            Self::JSON => vec![
                DynamicObject::deserialize(&mut serde_json::Deserializer::from_slice(bytes))
                    .map_err(|e| ParseErrorKind::from(e).into()),
            ],
            Self::YAML => serde_yaml::Deserializer::from_slice(bytes)
                .map(|t| DynamicObject::deserialize(t).map_err(|e| ParseErrorKind::from(e).into()))
                .collect(),
        };

        let (results, errors): (Vec<KubeObject>, Vec<ParseError>) = objects
            .into_iter()
            .map(|result| result.and_then(|v| Self::parse_single_kube_object(v, source_name)))
            .partition_result();

        if errors.is_empty() {
            Ok(results)
        } else {
            Err(ParseError::from(ParseErrorKind::from(errors)).happened_in(source_name))
        }
    }

    fn parse_single_kube_object(
        object: DynamicObject,
        source_name: &str,
    ) -> Result<KubeObject, ParseError> {
        let type_meta = object.clone().types.ok_or(ParseErrorKind::missing_gvk())?;
        let gvk =
            GroupVersionKind::try_from(type_meta).map_err(|_| ParseErrorKind::missing_gvk())?;
        Ok(KubeObject {
            gvk,
            raw_object: object,
            source_document_name: String::from(source_name),
        })
    }
}

pub trait KubeObjectParser {
    async fn parse(&self) -> Result<Vec<KubeObject>, ParseError>;
}

impl<S: Content + ?Sized> KubeObjectParser for S {
    async fn parse(&self) -> Result<Vec<KubeObject>, ParseError> {
        let ext = self.extension();
        let name = self.symbolic_name();
        let mut reader = self.open().await.map_err(ParseErrorKind::from)?;
        let mut content: Vec<u8> = Vec::new();
        reader
            .read_to_end(&mut content)
            .await
            .map_err(ParseErrorKind::from)?;
        let manifest_format = SupportedManifestFormat::from_extension(ext.as_str()).ok_or(
            ParseError::from(ParseErrorKind::unknown_format(ext.as_str()))
                .happened_in(name.as_str()),
        )?;
        manifest_format.parse_manifests(name.as_str(), &content)
    }
}
