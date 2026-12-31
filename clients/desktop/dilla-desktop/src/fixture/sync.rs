//! The account sync facet (Part C wave 2, Task 10): `AppState::account.sync`, keyed by the fixture's name as `factors` is
//! (the spec has no sync). `user-settings/sync-on` and `messages/restored-history` sync, the last pass five minutes before the frozen clock; every other
//! fixture's device is known not to sync (the section offers to turn it on).

use std::time::{Duration, UNIX_EPOCH};

use dilla_client::state::AppState;
use dilla_client::state::account::{SyncState, SyncStatus};

pub(super) fn apply(name: &str, now: u64, state: &mut AppState) {
    let on = ["user-settings/sync-on", "messages/restored-history"];
    let status = if on.contains(&name) {
        SyncStatus::Idle {
            last: UNIX_EPOCH + Duration::from_secs(now.saturating_sub(5 * 60)),
        }
    } else {
        SyncStatus::Off
    };
    state.account.sync = SyncState {
        status,
        checked: true,
    };
}
