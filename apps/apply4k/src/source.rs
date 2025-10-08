use std::io::Error;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::pin::Pin;
use async_trait::async_trait;
use tokio::{fs, io};
use tokio::io::AsyncRead;

#[async_trait]
pub trait Source: Send + Sync {
    async fn open(&self) -> Result<Pin<Box<dyn io::AsyncRead + Send>>, io::Error>;
    fn extension(&self) -> String;
    fn symbolic_name(&self) -> String;
    async fn attributes(&self) -> Result<SourceMetadata, io::Error>;

    fn fs_path(&self) -> Option<PathBuf> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct SourceMetadata {
    pub permissions: u32
}
impl SourceMetadata {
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
impl From<std::fs::Metadata> for SourceMetadata {
    fn from(value: std::fs::Metadata) -> Self {
        SourceMetadata {
            permissions: value.mode(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ByteSource {
    name: String,
    extension: String,
    attributes: SourceMetadata,
    bytes: Vec<u8>,
}
impl ByteSource {
    pub fn new(name: String, extension: String, attributes: SourceMetadata, bytes: Vec<u8>) -> Self {
        Self {
            name,
            extension,
            attributes,
            bytes,
        }
    }
}
#[async_trait]
impl Source for ByteSource {
    async fn open(&self) -> Result<Pin<Box<dyn AsyncRead + Send>>, Error> {
        Ok(Box::pin(std::io::Cursor::new(self.bytes.clone())))
    }

    fn extension(&self) -> String {
        self.extension.clone()
    }

    fn symbolic_name(&self) -> String {
        self.name.clone()
    }

    async fn attributes(&self) -> Result<SourceMetadata, Error> {
        Ok(self.attributes.clone())
    }
}

#[derive(Clone)]
pub struct FileSource(PathBuf);
#[async_trait]
impl Source for FileSource {
    async fn open(&self) -> Result<Pin<Box<dyn io::AsyncRead + Send>>, Error> {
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

    async fn attributes(&self) -> Result<SourceMetadata, Error> {
        fs::metadata(self.0.clone()).await.map(SourceMetadata::from)
    }

    fn fs_path(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}
impl FileSource {
    pub fn from(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn new(path: PathBuf) -> Box<impl Source> {
        Box::new(Self::from(path))
    }
}
