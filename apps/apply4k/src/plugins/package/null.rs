use crate::package::handler::CanHandle;
use crate::package::{Content, ContentBasedHandler, Package};
use crate::plugins::configurable::NoConfig;
use async_trait::async_trait;

#[derive(Clone, Copy, Debug, Default)]
pub struct NullContentHandler;

impl NoConfig for NullContentHandler {}

#[async_trait]
impl ContentBasedHandler for NullContentHandler {
    fn handles(&self, _file_name: &str) -> CanHandle {
        CanHandle::No
    }

    fn handles_content(&self, _file_name: &str, _content: &dyn Content) -> bool {
        false
    }

    async fn open(&self, _path: &str, _content: &dyn Content) -> Box<dyn Package> {
        unreachable!("NullContentHandler never opens a package")
    }
}
