use crate::package::handler::CanHandle;
use crate::package::{Content, ContentBasedHandler, Package};
use crate::plugins::configurable::NoConfig;
use async_trait::async_trait;

#[derive(Clone)]
pub struct TarHandler {}
impl NoConfig for TarHandler {}
#[async_trait]
impl ContentBasedHandler for TarHandler {
  // Placeholder implementation for archive support: not implemented yet.
  fn handles(&self, _file_name: &str) -> CanHandle {
    todo!()
  }

  fn handles_content(&self, _file_name: &str, _content: &dyn Content) -> bool {
    todo!()
  }

  async fn open(&self, _path: &str, _content: &dyn Content) -> Box<dyn Package> {
    todo!()
  }
}
