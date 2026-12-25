//! One group made and one joined on this device's own processor, with dilla-core's test fixtures: `Relay` is the server,
//! and both people are in-memory cores in this process. The open store of the app has no part in it.

#[path = "../../../../../core/dilla-core/tests/client_support/mod.rs"]
mod client_support;

use crate::{M0Error, guard};
use client_support::{
    CHANNEL, COMMUNITY, Core, GROUP, Instance, NOW, OTHER_CHANNEL, OTHER_GROUP, Relay,
    ingest_core_list, ready_core,
};

/// What one round did. A group counts only when a message went both ways in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SelfTest {
    /// Groups this device made and the other joined.
    pub created: u32,
    /// Groups the other made and this device joined.
    pub joined: u32,
    /// How many of the two read the other's message in both groups.
    pub read_back: u32,
}

/// `E_PANICKED` when any step is refused: the fixtures assert.
#[uniffi::export]
pub fn selftest_group_round() -> Result<SelfTest, M0Error> {
    guard(|| Ok(round()))
}

fn round() -> SelfTest {
    let instance = Instance::generate();
    let (mut own, mut other) = (ready_core(0xa1, "own"), ready_core(0xb2, "other"));
    let made = group_of_two(&instance, (GROUP, CHANNEL), &mut own, &mut other);
    let entered = group_of_two(
        &instance,
        (OTHER_GROUP, OTHER_CHANNEL),
        &mut other,
        &mut own,
    );
    let own_read = made.creator_read && entered.joiner_read;
    let other_read = made.joiner_read && entered.creator_read;
    SelfTest {
        created: u32::from(made.both()),
        joined: u32::from(entered.both()),
        read_back: u32::from(own_read) + u32::from(other_read),
    }
}

struct Round {
    creator_read: bool,
    joiner_read: bool,
}

impl Round {
    fn both(&self) -> bool {
        self.creator_read && self.joiner_read
    }
}

/// `creator` makes the group, `joiner` joins it by external commit, both take the other's signed device list, and each
/// sends one message that the other takes in from the server.
fn group_of_two(
    instance: &Instance,
    (group, channel): ([u8; 16], [u8; 16]),
    creator: &mut Core,
    joiner: &mut Core,
) -> Round {
    let mut relay = Relay::new(group);
    creator.create_and_register_in(&mut relay, instance, Some(&COMMUNITY), &channel);
    joiner.join_external_in(&mut relay, Some(&COMMUNITY), &channel);
    creator.sync(&relay);
    ingest_core_list(creator, &relay, joiner);
    ingest_core_list(joiner, &relay, creator);
    creator.send(&mut relay, &group, "from the creator", NOW);
    joiner.sync(&relay);
    joiner.send(&mut relay, &group, "from the joiner", NOW);
    creator.sync(&relay);
    Round {
        creator_read: reads(creator, &group, joiner, "from the joiner"),
        joiner_read: reads(joiner, &group, creator, "from the creator"),
    }
}

fn reads(reader: &Core, group: &[u8; 16], sender: &Core, body: &str) -> bool {
    let rows = reader.timeline(group);
    rows.iter()
        .any(|r| r.sender_device == sender.device && r.body == body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_makes_one_group_and_joins_one() {
        let wanted = SelfTest {
            created: 1,
            joined: 1,
            read_back: 2,
        };
        assert_eq!(round(), wanted); // Not through `guard`: its hook would hide which step was refused.
        assert_eq!(selftest_group_round(), Ok(wanted));
    }
}
