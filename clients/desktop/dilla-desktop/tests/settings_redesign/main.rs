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
