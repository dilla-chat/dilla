//! The desktop client's GPUI views.
#![forbid(unsafe_code)]

pub mod a11y;
pub mod components;
pub mod icon;
#[rustfmt::skip]
pub mod icon_names;
pub mod ledge;
pub mod metrics;
pub mod motion;
pub mod picture;
pub mod popover;
pub mod roving;
pub mod text;
pub mod theme;
#[rustfmt::skip]
pub mod tokens;

pub use icon::Icon;
pub use icon_names::IconName;
