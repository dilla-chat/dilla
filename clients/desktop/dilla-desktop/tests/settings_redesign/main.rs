//! The settings redesign's tests (plan 2026-12-17-settings-redesign, pre-flight ruling F18): one test binary, one module
//! per task, so the parallel tasks never edit one test file and the app links once. Helpers more than one task uses live
//! in [`support`].

mod support;

mod section_map;
