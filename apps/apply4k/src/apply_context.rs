use crate::package::{ContentBasedHandler, PackageMeta};
use crate::plugins::ImmutableConfigurable;
use crate::plugins::file::FilePlugin;
use crate::plugins::manifest::ManifestPlugin;
use anyhow::Result;
use std::future::Future;

pub trait ApplyContext: Sized + Send + Sync {
    type Handler: ContentBasedHandler;
    type FilePlugin: FilePlugin;
    type ManifestPlugin: ManifestPlugin;

    fn for_package(&self, package: &PackageMeta) -> impl Future<Output = Result<Self>> + Send;

    fn handler(&self) -> &Self::Handler;
    fn file_plugin(&self) -> &Self::FilePlugin;
    fn manifest_plugin(&self) -> &Self::ManifestPlugin;
}

pub struct BaseApplyContext<
    Handler: ContentBasedHandler + ImmutableConfigurable,
    FPlugin: FilePlugin + ImmutableConfigurable,
    MPlugin: ManifestPlugin + ImmutableConfigurable,
> {
    pub content_handler: Handler,
    pub file_plugin: FPlugin,
    pub manifest_plugin: MPlugin,
}

impl<
    Handler: ContentBasedHandler + ImmutableConfigurable + Send + Sync,
    FPlugin: FilePlugin + ImmutableConfigurable + Send + Sync,
    MPlugin: ManifestPlugin + ImmutableConfigurable + Send + Sync,
> ApplyContext for BaseApplyContext<Handler, FPlugin, MPlugin>
{
    type Handler = Handler;
    type FilePlugin = FPlugin;
    type ManifestPlugin = MPlugin;

    async fn for_package(
        &self,
        package: &PackageMeta,
    ) -> Result<BaseApplyContext<Handler, FPlugin, MPlugin>> {
        let config = &package.options.extra_configuration;

        let content_handler = self.content_handler.with_configuration(&config)?;
        let file_plugin = self.file_plugin.with_configuration(&config)?;
        let manifest_plugin = self.manifest_plugin.with_configuration(&config)?;

        Ok(BaseApplyContext {
            content_handler,
            file_plugin,
            manifest_plugin,
        })
    }

    fn handler(&self) -> &Self::Handler {
        &self.content_handler
    }

    fn file_plugin(&self) -> &Self::FilePlugin {
        &self.file_plugin
    }

    fn manifest_plugin(&self) -> &Self::ManifestPlugin {
        &self.manifest_plugin
    }
}
