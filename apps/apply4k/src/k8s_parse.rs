use crate::package::Content;
use itertools::Itertools;
use kube::api::{DynamicObject, GroupVersionKind};
use serde::de::Deserialize;
use thiserror::Error;
use tokio::io::AsyncReadExt;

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
  #[must_use]
  pub fn happened_in(self, origin: &str) -> Self {
    Self {
      origin: Some(origin.to_string()),
      ..self
    }
  }
  #[must_use]
  pub const fn kind(&self) -> &ParseErrorKind {
    &self.kind
  }
  #[must_use]
  pub const fn origin(&self) -> &Option<String> {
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
  SerdeYamlError(#[from] yaml_serde::Error),
  #[error("Serde error")]
  SerdeJsonError(#[from] serde_json::Error),
  #[error("Unknown error")]
  UnknownError,
  #[error("Malformed YAML document: {0}")]
  MalformedDocument(String),
  #[error("Multiple errors: {0:?}")]
  MultiErrors(Vec<ParseError>),
}

impl From<Vec<ParseError>> for ParseErrorKind {
  fn from(errors: Vec<ParseError>) -> Self {
    Self::MultiErrors(errors)
  }
}

impl ParseErrorKind {
  #[must_use]
  pub const fn missing_gvk() -> Self {
    Self::MissingGvk()
  }

  #[must_use]
  pub fn unknown_format(extension: &str) -> Self {
    Self::UnknownFormat {
      extension: extension.to_string(),
    }
  }
}

pub enum SupportedManifestFormat {
  YAML,
  JSON,
}
impl SupportedManifestFormat {
  #[must_use]
  pub const fn from_extension(extension: &str) -> Option<Self> {
    if extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml") {
      Some(Self::YAML)
    } else if extension.eq_ignore_ascii_case("json") {
      Some(Self::JSON)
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
      Self::YAML => Self::parse_yaml_documents(bytes),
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

  /// Deserializes every document of a YAML stream.
  ///
  /// Two defenses keep a scanner-level syntax error from iterating forever:
  /// once a failure message repeats, the underlying stream is stuck yielding
  /// the same failure for every further document, so iteration stops; and a
  /// well-formed stream cannot yield more documents than the input has bytes,
  /// which bounds memory even if the iterator misbehaves in some new way.
  fn parse_yaml_documents(bytes: &[u8]) -> Vec<Result<DynamicObject, ParseError>> {
    let mut objects: Vec<Result<DynamicObject, ParseError>> = Vec::new();
    let mut last_failure: Option<String> = None;
    for document in yaml_serde::Deserializer::from_slice(bytes) {
      if objects.len() > bytes.len() {
        break;
      }
      let (object, failure) = Self::deserialize_document(document);
      let Some(message) = failure else {
        // A successful document proves the stream is alive again, so only
        // back-to-back identical failures count as a stuck stream.
        last_failure = None;
        objects.push(object);
        continue;
      };
      if last_failure.as_deref() == Some(message.as_str()) {
        break;
      }
      last_failure = Some(message);
      objects.push(object);
    }
    objects
  }

  /// Deserializes one document, turning the panics that `yaml_serde` raises on
  /// documents whose event list was truncated by a scanner failure into parse
  /// errors. Returns the failure message alongside the result when the
  /// document failed, so the caller can detect a stuck stream.
  fn deserialize_document(
    document: yaml_serde::Deserializer<'_>,
  ) -> (Result<DynamicObject, ParseError>, Option<String>) {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      DynamicObject::deserialize(document)
    }));
    match outcome {
      Ok(Ok(object)) => (Ok(object), None),
      Ok(Err(error)) => {
        let message = error.to_string();
        (Err(ParseErrorKind::from(error).into()), Some(message))
      }
      Err(panic) => {
        let message = panic_message(panic.as_ref());
        let error = ParseError::from(ParseErrorKind::MalformedDocument(message.clone()));
        (Err(error), Some(message))
      }
    }
  }

  fn parse_single_kube_object(
    object: DynamicObject,
    source_name: &str,
  ) -> Result<KubeObject, ParseError> {
    let type_meta = object.clone().types.ok_or(ParseErrorKind::missing_gvk())?;
    let gvk = GroupVersionKind::try_from(type_meta).map_err(|_| ParseErrorKind::missing_gvk())?;
    Ok(KubeObject {
      gvk,
      raw_object: object,
      source_document_name: String::from(source_name),
    })
  }
}

/// Extracts a human-readable message from a caught panic payload.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
  panic.downcast_ref::<&str>().map_or_else(
    || {
      panic
        .downcast_ref::<String>()
        .map_or_else(|| String::from("unknown panic"), String::clone)
    },
    |message| (*message).to_string(),
  )
}

pub trait KubeObjectParser {
  fn parse(&self) -> impl Future<Output = Result<Vec<KubeObject>, ParseError>> + Send;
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
    let manifest_format =
      SupportedManifestFormat::from_extension(ext.as_str()).ok_or_else(|| {
        ParseError::from(ParseErrorKind::unknown_format(ext.as_str())).happened_in(name.as_str())
      })?;
    manifest_format.parse_manifests(name.as_str(), &content)
  }
}
