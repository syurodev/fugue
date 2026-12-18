//! The streaming transcript: a virtualised list of synthetic items plus the timers that make it live.

mod generator;
mod links;
mod live;
mod map;
mod model;
mod row;
mod row_diff;
mod row_markdown;
mod row_plain;
mod row_tool;
mod row_user;
mod stream;
mod view;

pub use view::Transcript;
