#![feature(error_generic_member_access)]
#![feature(backtrace_frames)]
#![feature(never_type)]
#![feature(duration_constructors)]
#![feature(duration_constructors_lite)]

pub mod api_definitions;
pub mod apply_context;
pub mod cli;
pub mod history;
pub mod k8s;
pub mod k8s_parse;
pub mod package;
pub mod package_path;
pub mod plugins;
pub mod service;
pub mod util;

#[cfg(test)]
mod tests;
