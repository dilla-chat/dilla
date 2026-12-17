//! The base components, each the counterpart of a `packages/ui` component and styled from `tokens` only.
//!
//! Every component takes an `id` (the constructor's first argument) that becomes its GPUI element id, stable across renders, for
//! automation and tests. Components are `RenderOnce` and hold no state.

// The shared components (Task 5's base set; Task 6's).
pub mod access_picker;
pub mod action_menu;
pub mod audio_meter;
pub mod avatar;
pub mod badge;
pub mod banner;
pub mod button;
pub mod check_list;
pub mod choice_cards;
pub mod confirm_dialog;
pub mod crop_dialog;
pub mod dialog;
pub mod empty_state;
pub mod icon_button;
pub mod key_hint;
pub mod link_banner;
pub mod pill;
pub mod qr_code;
pub mod quality_popover;
pub mod row;
pub mod segmented;
pub mod select;
pub mod settings;
pub mod share_badge;
// The screen-share picker (GPUI parity plan Package 2).
pub mod share_picker;
pub mod sound_pills;
pub mod state_dot;
pub mod tag;
pub mod text_field;
pub mod toast;
pub mod toggle;
pub mod tooltip;
pub mod trailing_slot;
// One directory per area (clients/desktop/OWNERSHIP.md): each is its task's. The list is Task 1's; no task adds a line.
pub mod attachments;
pub mod bot_admin;
pub mod commands;
pub mod dms;
pub mod factor;
pub mod members;
pub mod messages;
pub mod onboarding;
pub mod reactions;
pub mod ring;
pub mod search;
pub mod server_settings;
pub mod shell;
pub mod threads;
pub mod voice;
pub mod voice_settings;

pub use avatar::{Animate, Avatar, AvatarPicture, AvatarShape, AvatarSize, Presence};
pub use badge::{Badge, BadgeKind};
pub use button::{Button, ButtonSize, ButtonVariant};
pub use row::{Row, RowKind};

/// The layer (`deferred` priority) of a popover drawn inside a settings page or a dialog: an open select's or access picker's list, an action menu. GPUI paints every deferred draw by its
/// priority alone, a nested one too, so a popover deferred inside a dialog (10) or the settings frame (8) at a lower
/// priority is painted under them, while its hitboxes still take the clicks: an open popup nobody sees (Jonas 2026-12-07,
/// Edit channel's Category, Slow mode and History). It sits above every layer a popover is drawn in.
pub const POPOVER_PRIORITY: usize = 20;
