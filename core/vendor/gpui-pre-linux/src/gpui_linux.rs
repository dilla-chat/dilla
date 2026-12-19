#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform};
// DILLA PATCH: AltGr's state (linux/platform.rs).
pub use linux::{level3_shift_active, set_level3_shift_active};
// DILLA PATCH (global menu): KDE's appmenu address for a Wayland window (linux/wayland.rs).
pub use linux::set_kde_appmenu_address;
