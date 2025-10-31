use async_trait::async_trait;
use crate::plugins::configurable::NoConfig;
use crate::package::{Content, ContentBasedHandler, Package};
use crate::package::handler::CanHandle;

#[derive(Clone)]
pub struct ZipHandler {}
impl NoConfig for ZipHandler {}
#[async_trait]
impl ContentBasedHandler for ZipHandler {
    fn handles(&self, file_name: &str) -> CanHandle {
        todo!()
    }

    fn handles_content(&self, file_name: &str, content: &dyn Content) -> bool {
        todo!()
    }

    async fn open(&self, path: &str, content: &dyn Content) -> Box<dyn Package> {
        todo!()
    }
}
