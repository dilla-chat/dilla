//! What `seed-host` leaves for the iPhone test, without a host.

use std::os::unix::fs::PermissionsExt as _;

use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::Keychain as _;
use m0_peer::seed_host::{Plan, save_keys};

#[test]
fn the_phone_plan_is_the_iphone_tests_world() {
    let plan = Plan::PHONE;
    assert_eq!((1 + plan.channels, plan.dms), (30, 20));
    assert_eq!((plan.big_members, plan.big), (200, 500));
    assert_eq!((plan.channel, plan.dm), (60, 60));
}

#[test]
fn saved_keys_are_lines_only_their_owner_can_read() {
    let keys = MemoryKeychain::new();
    keys.set("store of a", &[0, 1, 0xab, 0xff]).unwrap();
    keys.set("session", b"z").unwrap();
    let dir = std::env::temp_dir().join(format!("m0-seed-host-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("phone-keys.txt");
    // Somebody else's file in the way, which all can read, changes nothing.
    std::fs::write(&file, "old").unwrap();

    save_keys(&file, &keys).unwrap();

    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    let mut lines: Vec<_> = text.lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, ["session 7a", "store of a 0001abff"]);
    assert!(text.ends_with('\n'));
}
