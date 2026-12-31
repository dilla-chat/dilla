//! The reports queue of the people who run the host (moderation plan Task 1.5, boards q01 to q24).
#![cfg(feature = "automation")]

#[path = "settings_redesign/support.rs"]
mod settings_support;

#[path = "live_support/mod.rs"]
mod live_support;

#[path = "host_reports/files.rs"]
mod files;
#[path = "host_reports/list.rs"]
mod list;
#[path = "host_reports/live.rs"]
mod live;
#[path = "host_reports/notes.rs"]
mod notes;
#[path = "host_reports/open.rs"]
mod open;
#[path = "host_reports/pictures.rs"]
mod pictures;
#[path = "host_reports/support.rs"]
mod support;
