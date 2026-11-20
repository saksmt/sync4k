use crate::package::content::{FromBytes, Metadata};
use crate::package::handler::CanHandle;
use crate::package::{Content, ContentBasedHandler};
use crate::plugins::configurable::ImmutableConfigurable;
use crate::plugins::package::NullContentHandler;

#[test]
fn handles_returns_no_for_every_file_name() {
    let handler = NullContentHandler;

    assert!(matches!(handler.handles("archive.tar"), CanHandle::No));
    assert!(matches!(handler.handles("archive.zip"), CanHandle::No));
    assert!(matches!(handler.handles("manifest.yaml"), CanHandle::No));
}

#[test]
fn handles_content_returns_false() {
    let handler = NullContentHandler;
    let content: Box<dyn Content> = Box::new(FromBytes::new(
        "archive.tar".to_string(),
        "tar".to_string(),
        Metadata { permissions: 0o644 },
        Vec::new(),
    ));

    assert!(!handler.handles_content("archive.tar", content.as_ref()));
}

#[test]
fn satisfies_base_apply_context_handler_bounds() {
    fn assert_bounds<T: ContentBasedHandler + ImmutableConfigurable + Send + Sync>() {}

    assert_bounds::<NullContentHandler>();
}
