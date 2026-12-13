use async_trait::async_trait;
use std::io::Error;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::pin::Pin;
use tokio::fs;
use tokio::io::AsyncRead;

#[async_trait]
pub trait Content: Send + Sync {
  async fn open(&self) -> Result<Pin<Box<dyn AsyncRead + Send>>, Error>;

  fn extension(&self) -> String;
  fn symbolic_name(&self) -> String;
  async fn attributes(&self) -> Result<Metadata, Error>;

  fn fs_path(&self) -> Option<PathBuf> {
    None
  }
}

#[derive(Debug, Clone)]
pub struct Metadata {
  pub permissions: u32,
}
impl Metadata {
  #[must_use]
  pub const fn with_permissions_mask(self, mask: u32) -> Self {
    Self {
      permissions: self.permissions & mask,
    }
  }

  pub const fn set_permissions_mask(&mut self, mask: u32) -> &mut Self {
    self.permissions &= mask;
    self
  }
}
impl From<std::fs::Metadata> for Metadata {
  fn from(value: std::fs::Metadata) -> Self {
    Self {
      permissions: value.mode(),
    }
  }
}

#[derive(Debug, Clone)]
pub struct FromBytes {
  name: String,
  extension: String,
  attributes: Metadata,
  bytes: Vec<u8>,
}
impl FromBytes {
  #[must_use]
  pub const fn new(name: String, extension: String, attributes: Metadata, bytes: Vec<u8>) -> Self {
    Self {
      name,
      extension,
      attributes,
      bytes,
    }
  }
}
#[async_trait]
impl Content for FromBytes {
  async fn open(&self) -> Result<Pin<Box<dyn AsyncRead + Send>>, Error> {
    Ok(Box::pin(std::io::Cursor::new(self.bytes.clone())))
  }

  fn extension(&self) -> String {
    self.extension.clone()
  }

  fn symbolic_name(&self) -> String {
    self.name.clone()
  }

  async fn attributes(&self) -> Result<Metadata, Error> {
    Ok(self.attributes.clone())
  }
}

#[derive(Clone)]
pub struct FromFile(PathBuf);
impl FromFile {
  #[must_use]
  pub const fn from(path: PathBuf) -> Self {
    Self(path)
  }
}

#[async_trait]
impl Content for FromFile {
  async fn open(&self) -> Result<Pin<Box<dyn AsyncRead + Send>>, Error> {
    let reader = fs::File::open(self.clone().0).await?;
    Ok(Box::pin(reader))
  }

  fn extension(&self) -> String {
    self
      .0
      .extension()
      .map_or_else(String::new, |ext| ext.to_string_lossy().into_owned())
  }

  fn symbolic_name(&self) -> String {
    self
      .0
      .file_name()
      .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
  }

  async fn attributes(&self) -> Result<Metadata, Error> {
    fs::metadata(self.0.clone()).await.map(Metadata::from)
  }

  fn fs_path(&self) -> Option<PathBuf> {
    Some(self.0.clone())
  }
}
