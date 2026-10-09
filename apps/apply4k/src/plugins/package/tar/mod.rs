use crate::package::handler::CanHandle;
use crate::package::{Content, ContentBasedHandler, Package};
use crate::plugins::configurable::NoConfig;
use async_trait::async_trait;

#[derive(Clone)]
pub struct TarHandler {}
impl NoConfig for TarHandler {}
#[async_trait]
impl ContentBasedHandler for TarHandler {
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
