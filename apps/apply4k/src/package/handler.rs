use crate::package::{Content, Package};

use async_trait::async_trait;
use std::ops::Deref;

pub enum CanHandle {
  Yes,
  No,
  DependsOnContent,
}

#[async_trait]
pub trait ContentBasedHandler: Sync + Send {
  fn handles(&self, file_name: &str) -> CanHandle;
  fn handles_content(&self, file_name: &str, content: &dyn Content) -> bool;

  async fn open(&self, path: &str, content: &dyn Content) -> Box<dyn Package>;
}

#[async_trait]
impl<T: ContentBasedHandler> ContentBasedHandler for Box<T> {
  fn handles(&self, file_name: &str) -> CanHandle {
    self.deref().handles(file_name)
  }

  fn handles_content(&self, file_name: &str, content: &dyn Content) -> bool {
    self.deref().handles_content(file_name, content)
  }

  async fn open(&self, path: &str, content: &dyn Content) -> Box<dyn Package> {
    self.deref().open(path, content).await
  }
}

#[async_trait]
impl<A: ContentBasedHandler, B: ContentBasedHandler> ContentBasedHandler for (A, B) {
  #[expect(
    clippy::match_same_arms,
    reason = "one row per combination reads better as a table"
  )]
  fn handles(&self, file_name: &str) -> CanHandle {
    match (self.0.handles(file_name), self.1.handles(file_name)) {
      (CanHandle::Yes, CanHandle::Yes) => CanHandle::Yes,
      (CanHandle::Yes, CanHandle::No) => CanHandle::Yes,
      (CanHandle::No, CanHandle::Yes) => CanHandle::Yes,
      (CanHandle::No, CanHandle::No) => CanHandle::No,
      _ => CanHandle::DependsOnContent,
    }
  }

  fn handles_content(&self, file_name: &str, content: &dyn Content) -> bool {
    self.0.handles_content(file_name, content) || self.1.handles_content(file_name, content)
  }

  async fn open(&self, path: &str, content: &dyn Content) -> Box<dyn Package> {
    self.0.open(path, content).await
  }
}
