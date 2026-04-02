#![feature(error_generic_member_access)]
#![feature(backtrace_frames)]
#![feature(never_type)]
#![feature(duration_constructors)]
#![feature(duration_constructors_lite)]

pub mod k8s;
pub mod package;
pub mod plugins;
pub mod api_definitions;
pub mod k8s_parse;
pub mod package_path;
pub mod util;
pub mod history;
pub mod apply_context;

#[cfg(test)]
mod tests;

