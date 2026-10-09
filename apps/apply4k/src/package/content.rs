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
    pub fn with_permissions_mask(self, mask: u32) -> Self {
        Self {
            permissions: self.permissions & mask,
        }
    }

    pub fn set_permissions_mask(&mut self, mask: u32) -> &mut Self {
        self.permissions = self.permissions & mask;
        self
    }
}
impl From<std::fs::Metadata> for Metadata {
    fn from(value: std::fs::Metadata) -> Self {
        Metadata {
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
    pub fn new(name: String, extension: String, attributes: Metadata, bytes: Vec<u8>) -> Self {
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
    pub fn from(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn new(path: PathBuf) -> Box<impl Content> {
        Box::new(Self::from(path))
    }
}

#[async_trait]
impl Content for FromFile {
    async fn open(&self) -> Result<Pin<Box<dyn AsyncRead + Send>>, Error> {
        let reader = fs::File::open(self.clone().0).await?;
        Ok(Box::pin(reader))
    }

    fn extension(&self) -> String {
        match self.0.extension() {
            Some(ext) => ext.to_string_lossy().into_owned(),
            None => String::from(""),
        }
    }

    fn symbolic_name(&self) -> String {
        match self.0.file_name() {
            None => String::from(""),
            Some(name) => name.to_string_lossy().into_owned(),
        }
    }

    async fn attributes(&self) -> Result<Metadata, Error> {
        fs::metadata(self.0.clone()).await.map(Metadata::from)
    }

    fn fs_path(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}
