use crate::plugins::manifest::wait::driver::WatchDriver;
use crate::plugins::manifest::wait::{Error, model};
use async_trait::async_trait;
use futures::Stream;
use kube::api::{DynamicObject, GroupVersionKind};
use std::collections::HashMap;
use std::pin::Pin;

pub(crate) struct NoOpWatchDriver;

#[async_trait]
impl WatchDriver for NoOpWatchDriver {
    async fn watch_group(
        &self,
        _gvk: &GroupVersionKind,
        _namespace: Option<&str>,
        _targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        Ok(Box::pin(futures::stream::pending()))
    }
}

pub(crate) type FakeStreamMap = HashMap<
    (GroupVersionKind, Option<String>),
    Vec<Result<kube::runtime::watcher::Event<DynamicObject>, Error>>,
>;

pub(crate) struct FakeWatchDriver {
    streams: std::sync::Mutex<FakeStreamMap>,
    close_after_events: bool,
}

#[allow(dead_code)]
impl FakeWatchDriver {
    pub(crate) fn new(streams: FakeStreamMap) -> Self {
        Self {
            streams: std::sync::Mutex::new(streams),
            close_after_events: false,
        }
    }

    /// Create a driver whose streams terminate after emitting their configured
    /// events instead of pending forever. This is useful for testing stream
    /// closure handling.
    pub(crate) fn new_closing(streams: FakeStreamMap) -> Self {
        Self {
            streams: std::sync::Mutex::new(streams),
            close_after_events: true,
        }
    }
}

#[async_trait]
impl WatchDriver for FakeWatchDriver {
    async fn watch_group(
        &self,
        gvk: &GroupVersionKind,
        namespace: Option<&str>,
        _targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        use futures::StreamExt;
        let key = (gvk.clone(), namespace.map(String::from));
        let events = self
            .streams
            .lock()
            .unwrap()
            .remove(&key)
            .unwrap_or_default();
        let stream: Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        > = if self.close_after_events {
            Box::pin(futures::stream::iter(events))
        } else {
            Box::pin(futures::stream::iter(events).chain(futures::stream::pending()))
        };
        Ok(stream)
    }
}
