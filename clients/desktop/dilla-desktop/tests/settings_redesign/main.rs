//! The settings redesign's tests (plan 2026-12-17-settings-redesign, pre-flight ruling F18): one test binary, one module
//! per task, so the parallel tasks never edit one test file and the app links once. Helpers more than one task uses live
//! in [`support`].

mod support;

mod section_map;

// Task 5: both hosts on the redesigned frame (several tests drive the app over a fixture: automation).
#[cfg(feature = "automation")]
mod frame_app;

// Task 6: search inside the frame (both audiences, open at a row, Esc order, no secrets).
#[cfg(feature = "automation")]
mod search;

// Task 7: Profile and Appearance.
#[cfg(feature = "automation")]
mod profile_appearance;

// Task 8: Devices & sync.
#[cfg(feature = "automation")]
mod devices;

// Task 9: Sign-in.
#[cfg(feature = "automation")]
mod signin;

// Task 10: Notifications and Voice & audio.
#[cfg(feature = "automation")]
mod notify_voice;

// Task 11: Keyboard.
#[cfg(feature = "automation")]
mod keyboard;

// Task 12: Privacy and Safety numbers.
#[cfg(feature = "automation")]
mod privacy;

// Task 13: About & updates and Diagnostics.
#[cfg(feature = "automation")]
mod about_diag;

// Task 14: Overview, Invites and Ownership / Leave server.
#[cfg(feature = "automation")]
mod overview_invites;

// Task 15: Channels and Emoji & GIFs.
#[cfg(feature = "automation")]
mod channels_emoji;

// Moderation, task 2.1: the permission grid of a channel.
#[cfg(feature = "automation")]
mod channel_grid;

// Moderation, task 2.1: a Save of a channel's permissions that stops half way, and somebody who left.
#[cfg(feature = "automation")]
mod channel_save;

// Task 16: New members.
#[cfg(feature = "automation")]
mod new_members;

// Task 17: Members, Bans and Moderation log.
#[cfg(feature = "automation")]
mod members_bans;

// Task 18: Roles accordions.
#[cfg(feature = "automation")]
mod roles;

// Task 19: Self-service roles.
#[cfg(feature = "automation")]
mod self_roles;

// Task 20: Bot and Music.
#[cfg(feature = "automation")]
mod bot_music;
