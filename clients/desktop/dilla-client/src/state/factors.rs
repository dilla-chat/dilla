//! `factors`: Task 26's slice of [`super::AppState`]: the account's sign-in factors (Settings, Sign-in), as
//! client-core `factorsState` builds it from `GET /v1/auth/factors`.
//!
//! Nothing here is secret: the TOTP secret, the otpauth URI, the backup codes and the step-up tokens are answered to the
//! caller of [`crate::features::factors::Factors`] and never put in this slice.

use serde::{Deserialize, Serialize};

use super::DeviceId;

/// One passkey of the account (credential id in lower-case hex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyRow {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub created: u64,
    /// Unix seconds; `None` when never used.
    pub last_used: Option<u64>,
}

/// What the instance says the account holds.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Factors {
    /// The account owes a second factor.
    pub owed: bool,
    /// When the authenticator app was confirmed (unix seconds); `None` without one.
    pub totp: Option<u64>,
    pub passkeys: Vec<PasskeyRow>,
    pub backup_codes_left: u32,
    pub has_password: bool,
    /// When the password last changed (unix seconds), when the instance knows it.
    pub password_changed: Option<u64>,
    /// What changed in the last 90 days, newest first; empty from an older instance.
    pub changes: Vec<SignInChange>,
}

impl Factors {
    /// The account holds a second factor (an app or a passkey).
    pub fn holds_factor(&self) -> bool {
        self.totp.is_some() || !self.passkeys.is_empty()
    }

    /// The number of second factors (the app counts as one; each passkey as one).
    pub fn count(&self) -> usize {
        usize::from(self.totp.is_some()) + self.passkeys.len()
    }
}

/// The slice: `None` until the factors were read (web `useSlice('factors')` undefined).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactorState {
    pub factors: Option<Factors>,
    /// What the person said about the changes here; `None` until it was read.
    pub answers: Option<Answers>,
    /// The changes that were listed at the last connect, by number and time.
    pub connected: Vec<ChangeKey>,
    /// When this device was registered (unix seconds), read when it decides something ([`FactorState::notice`]).
    pub registered: Option<u64>,
}

/// What changed in how the account signs in (`GET /v1/auth/factors`, element 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInChangeKind {
    AppAdded,
    AppRemoved,
    PasskeyAdded,
    PasskeyRemoved,
    NewCodes,
    /// Set for the first time, or changed.
    Password,
    /// The host removed every second factor.
    HostReset,
    /// The host put a one-time password in the place of the account's own.
    HostPassword,
    /// A kind this build does not know: something changed all the same.
    Other,
}

impl SignInChange {
    pub fn key(&self) -> ChangeKey {
        (self.id, self.at)
    }

    /// Whether the device `me` made it. One that does not know its own id made none.
    pub fn made_by(&self, me: Option<DeviceId>) -> bool {
        self.device.is_some() && self.device == me
    }

    /// Whether `later` is what somebody does about this change who did not make it.
    ///
    /// Which passkey a removal means is told by its id, never by its name: whoever added one chose that. The account has one
    /// app, one password and one set of backup codes at a time, so a later removal or change ends whatever was before it.
    /// Nobody gets in by a removed factor, so one new factor answers for all that were removed. A password chosen at a
    /// sign-in names no device, so it answers for nothing: it may be the choice of whoever the reset was for.
    fn dealt_with_by(&self, later: &Self) -> bool {
        use SignInChangeKind as K;
        later.id > self.id
            && match self.kind {
                K::PasskeyAdded => {
                    later.kind == K::PasskeyRemoved
                        && self.passkey.is_some()
                        && later.passkey == self.passkey
                }
                K::AppAdded => later.kind == K::AppRemoved,
                K::Password | K::HostPassword => later.kind == K::Password,
                K::NewCodes => later.kind == K::NewCodes,
                K::PasskeyRemoved | K::AppRemoved | K::HostReset => {
                    matches!(later.kind, K::PasskeyAdded | K::AppAdded)
                }
                K::Other => false,
            }
    }
}

impl SignInChangeKind {
    pub fn of(kind: u64) -> Self {
        match kind {
            0 => Self::AppAdded,
            1 => Self::AppRemoved,
            2 => Self::PasskeyAdded,
            3 => Self::PasskeyRemoved,
            4 => Self::NewCodes,
            5 => Self::Password,
            6 => Self::HostReset,
            7 => Self::HostPassword,
            _ => Self::Other,
        }
    }
}

/// One change to how the account signs in, as the instance wrote it down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInChange {
    /// Grows with each change; a restored instance gives numbers a second time.
    pub id: u64,
    pub kind: SignInChangeKind,
    /// A passkey's name, as the device that added it chose it: words of whoever that was.
    pub name: Option<String>,
    /// The device that made the change; `None` for the host, and for a password chosen at a sign-in, before there is a
    /// session.
    pub device: Option<DeviceId>,
    /// Unix seconds, by the instance's clock.
    pub at: u64,
    /// The start of the passkey's id ([`PasskeyRow::id`]), in hex: which one it was, where a name is free.
    pub passkey: Option<String>,
}

/// What the person said about the changes on this device: kept in its preferences, never sent anywhere.
///
/// A change is known by its number and its time: a restored instance gives the numbers again. There is no "all up to
/// here": one answer never covers a change that it did not name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    mine: Vec<ChangeKey>,
    not_mine: Vec<ChangeKey>,
}

/// A change's number and time.
pub type ChangeKey = (u64, u64);

/// More answers than this are kept only for changes that are still listed.
const ANSWERS_MAX: usize = 200;

impl Answers {
    /// Takes the person's word for `change`; the last one counts. `listed`: what the instance lists now.
    pub fn put(&mut self, change: ChangeKey, mine: bool, listed: &[SignInChange]) {
        self.mine.retain(|k| *k != change);
        self.not_mine.retain(|k| *k != change);
        let list = if mine {
            &mut self.mine
        } else {
            &mut self.not_mine
        };
        list.push(change);
        if list.len() > ANSWERS_MAX {
            list.retain(|k| *k == change || listed.iter().any(|c| c.key() == *k));
        }
    }
}

/// How a change stands with the person at this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Nobody said anything about it.
    New,
    /// "Not me", and nothing was done about it here yet.
    NotMine,
    /// "It was me", or it was dealt with, or it is this device's own and waits for its next connect.
    Settled,
}

/// Changes to the sign-in that this device has to tell the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeNotice {
    /// The one to name: the weightiest ([`WEIGHTS`]) that this device did not make, else the weightiest.
    pub named: SignInChange,
    /// How many more there are.
    pub more: usize,
    /// Every one of them was made on this device: the calm words.
    pub own: bool,
}

/// The kinds by weight, the heaviest first; within a row the newest counts. What lets somebody in stands before what
/// keeps somebody out, and new backup codes are last: they are cheap to make, and must not cover an added passkey.
pub const WEIGHTS: [&[SignInChangeKind]; 6] = [
    &[SignInChangeKind::HostReset, SignInChangeKind::HostPassword],
    &[SignInChangeKind::PasskeyAdded, SignInChangeKind::AppAdded],
    &[SignInChangeKind::Password],
    // Nobody knows what it is, so it covers nothing that says more.
    &[SignInChangeKind::Other],
    &[
        SignInChangeKind::PasskeyRemoved,
        SignInChangeKind::AppRemoved,
    ],
    &[SignInChangeKind::NewCodes],
];

/// The row of [`WEIGHTS`] that `kind` stands in.
fn weight(kind: SignInChangeKind) -> usize {
    WEIGHTS
        .iter()
        .position(|row| row.contains(&kind))
        .unwrap_or(0)
}

/// An added factor this soon after the device's own registration is the end of a sign-up.
pub const SIGN_UP_SECS: u64 = 600;

impl FactorState {
    /// What this device (`me`) has to tell the person about the sign-in, if anything: each change that is
    /// [`Standing::New`].
    pub fn notice(&self, me: Option<DeviceId>) -> Option<ChangeNotice> {
        let list = &self.factors.as_ref()?.changes;
        let new: Vec<&SignInChange> = list
            .iter()
            .filter(|c| self.standing(c, me) == Standing::New)
            .collect();
        let heaviest = |own: bool| {
            new.iter()
                .filter(|c| c.made_by(me) == own)
                .min_by_key(|c| (weight(c.kind), std::cmp::Reverse(c.id)))
        };
        let (named, own) = match heaviest(false) {
            Some(c) => (c, false),
            None => (heaviest(true)?, true),
        };
        Some(ChangeNotice {
            named: (*named).clone(),
            more: new.len() - 1,
            own,
        })
    }

    /// How a listed change stands here. The device's own waits for its next connect: whoever just made it knows, and an
    /// alarm that people cause themselves is one they learn to click away.
    pub fn standing(&self, change: &SignInChange, me: Option<DeviceId>) -> Standing {
        let key = change.key();
        let said = |list: fn(&Answers) -> &Vec<ChangeKey>| {
            self.answers
                .as_ref()
                .is_some_and(|a| list(a).contains(&key))
        };
        if said(|a| &a.mine) || self.sign_up(me).is_some() {
            return Standing::Settled;
        }
        if said(|a| &a.not_mine) {
            let listed = self.factors.iter().flat_map(|f| &f.changes);
            let done = !self.still_held(change)
                && listed
                    .filter(|c| c.made_by(me))
                    .any(|c| change.dealt_with_by(c));
            return if done {
                Standing::Settled
            } else {
                Standing::NotMine
            };
        }
        if change.made_by(me) && !self.connected.contains(&key) {
            return Standing::Settled;
        }
        Standing::New
    }

    /// Whether the account may still hold the passkey that `change` added: only the start of its id is known, and two can
    /// share that.
    fn still_held(&self, change: &SignInChange) -> bool {
        let (Some(f), Some(mark)) = (&self.factors, &change.passkey) else {
            return false;
        };
        change.kind == SignInChangeKind::PasskeyAdded
            && f.passkeys.iter().any(|p| p.id.starts_with(mark.as_str()))
    }

    /// The end of a sign-up, which is told to nobody here: the list holds nothing but a factor that this device added
    /// within ten minutes of its own registration. Answers its key, to be put away for good, so that it does not come back
    /// beside the next change.
    pub fn sign_up(&self, me: Option<DeviceId>) -> Option<ChangeKey> {
        let [only] = self.factors.as_ref()?.changes.as_slice() else {
            return None;
        };
        let added = matches!(
            only.kind,
            SignInChangeKind::AppAdded | SignInChangeKind::PasskeyAdded
        );
        let ends = added
            && only.made_by(me)
            && self
                .registered
                .and_then(|r| only.at.checked_sub(r))
                .is_some_and(|after| after <= SIGN_UP_SECS);
        ends.then(|| only.key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: DeviceId = DeviceId([1; 16]);
    const OTHER: DeviceId = DeviceId([2; 16]);

    fn change(id: u64, at: u64, device: Option<DeviceId>) -> SignInChange {
        SignInChange {
            id,
            kind: SignInChangeKind::PasskeyAdded,
            name: Some("Work laptop".into()),
            device,
            at,
            passkey: None,
        }
    }

    fn kind(id: u64, kind: SignInChangeKind, device: Option<DeviceId>) -> SignInChange {
        SignInChange {
            kind,
            ..change(id, id * 1000, device)
        }
    }

    /// The slice after a ready that listed `changes`.
    fn at_ready(changes: Vec<SignInChange>, answers: Option<Answers>) -> FactorState {
        FactorState {
            connected: changes.iter().map(SignInChange::key).collect(),
            factors: Some(Factors {
                changes,
                ..Factors::default()
            }),
            answers,
            registered: Some(1),
        }
    }

    impl FactorState {
        fn say(&mut self, change: ChangeKey, mine: bool) {
            let listed = self.factors.clone().unwrap_or_default().changes;
            self.answers
                .get_or_insert_default()
                .put(change, mine, &listed);
        }

        fn stands(&self, id: u64) -> Standing {
            let list = &self.factors.as_ref().unwrap().changes;
            self.standing(list.iter().find(|c| c.id == id).unwrap(), Some(ME))
        }

        fn add(&mut self, change: SignInChange) {
            self.factors.as_mut().unwrap().changes.insert(0, change);
        }
    }

    fn told(s: &FactorState) -> Option<(u64, usize, bool)> {
        s.notice(Some(ME)).map(|n| (n.named.id, n.more, n.own))
    }

    #[test]
    fn every_kind_has_one_weight() {
        for kind in (0..=8).map(SignInChangeKind::of) {
            let rows = WEIGHTS.iter().filter(|row| row.contains(&kind)).count();
            assert_eq!(rows, 1, "{kind:?}");
        }
        assert_eq!(WEIGHTS.iter().map(|row| row.len()).sum::<usize>(), 9);
        // No number falls through to another's meaning.
        assert_eq!(SignInChangeKind::of(6), SignInChangeKind::HostReset);
        assert_eq!(SignInChangeKind::of(7), SignInChangeKind::HostPassword);
        assert_eq!(SignInChangeKind::of(8), SignInChangeKind::Other);
    }

    #[test]
    fn the_weightiest_change_is_named_and_not_the_newest() {
        use SignInChangeKind as K;
        // Each newer than all that weigh more.
        let falling = [
            K::HostReset,
            K::AppAdded,
            K::PasskeyAdded,
            K::Password,
            K::Other,
            K::PasskeyRemoved,
            K::AppRemoved,
            K::NewCodes,
        ];
        let listed = |from: usize| {
            let rows = falling.iter().enumerate().skip(from).rev();
            rows.map(|(i, k)| kind(i as u64 + 1, *k, Some(OTHER)))
                .collect::<Vec<_>>()
        };
        for (from, named) in [
            (0, 1),
            (1, 3),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 7),
            (6, 7),
            (7, 8),
        ] {
            let s = at_ready(listed(from), None);
            assert_eq!(told(&s), Some((named, 7 - from, false)), "from {from}");
        }
        // Another device's before the device's own, whatever it weighs.
        let s = at_ready(
            vec![
                kind(2, K::PasskeyAdded, Some(ME)),
                kind(1, K::NewCodes, Some(OTHER)),
            ],
            None,
        );
        assert_eq!(told(&s), Some((1, 1, false)));
    }

    /// A name is free, so one removal says nothing of another passkey that has it too.
    #[test]
    fn a_removed_passkey_answers_for_no_other_of_its_name() {
        use SignInChangeKind as K;
        let of = |id, k, passkey: &str, by| SignInChange {
            passkey: Some(passkey.into()),
            ..kind(id, k, by)
        };
        // Which of the changes 1 to 9 is still marked as "not me", with the passkeys `held` by the account.
        let marked = |list: Vec<SignInChange>, held: &[&str]| {
            let ids: Vec<u64> = list
                .iter()
                .filter(|c| !c.made_by(Some(ME)))
                .map(|c| c.id)
                .collect();
            let mut s = at_ready(list, None);
            for id in &ids {
                s.say((*id, id * 1000), false);
            }
            let row = |id: &&str| PasskeyRow {
                id: format!("{id}ffff"),
                name: "Work laptop".into(),
                created: 1,
                last_used: None,
            };
            s.factors.as_mut().unwrap().passkeys = held.iter().map(row).collect();
            ids.into_iter()
                .filter(|id| s.stands(*id) == Standing::NotMine)
                .collect::<Vec<_>>()
        };
        let removed = |id, passkey| of(id, K::PasskeyRemoved, passkey, Some(ME));
        let added = |id, passkey| of(id, K::PasskeyAdded, passkey, Some(OTHER));
        // Two of one name, one of them removed, then both.
        let two = || vec![added(2, "bb"), added(1, "aa")];
        let after = |more: Vec<SignInChange>| [more, two()].concat();
        assert_eq!(marked(after(vec![removed(3, "aa")]), &["bb"]), [2]);
        assert_eq!(marked(after(vec![removed(3, "bb")]), &["aa"]), [1]);
        let both = vec![removed(4, "bb"), removed(3, "aa")];
        assert!(marked(after(both), &[]).is_empty());
        // Added, removed, added again.
        let again = vec![added(3, "bb"), removed(2, "aa"), added(1, "aa")];
        assert_eq!(marked(again, &["bb"]), [3]);
        // The addition of the removed one is older than the list goes back.
        let cut = vec![removed(3, "aa"), added(2, "bb")];
        assert_eq!(marked(cut, &["bb"]), [2]);
        // An authenticator can give two passkeys one start: while the account holds one with it, neither is gone.
        let twins = || vec![removed(3, "aa"), added(2, "aa"), added(1, "aa")];
        assert_eq!(marked(twins(), &["aa"]), [2, 1]);
        assert!(marked(twins(), &[]).is_empty());
        // Nobody knows which one it was.
        let list = vec![
            kind(2, K::PasskeyRemoved, Some(ME)),
            kind(1, K::PasskeyAdded, Some(OTHER)),
        ];
        assert_eq!(marked(list, &[]), [1]);
    }

    /// The account has one app at a time, so a removal ends whichever was added before it, and none that came after.
    #[test]
    fn a_removed_app_answers_for_none_added_later() {
        use SignInChangeKind as K;
        let mut s = at_ready(
            vec![
                kind(3, K::AppAdded, Some(OTHER)),
                kind(2, K::AppRemoved, Some(ME)),
                kind(1, K::AppAdded, Some(OTHER)),
            ],
            None,
        );
        s.say((1, 1000), false);
        s.say((3, 3000), false);
        assert_eq!(s.stands(1), Standing::Settled);
        assert_eq!(s.stands(3), Standing::NotMine);
    }

    /// Whoever talked the host into a reset chooses the password at a sign-in too, and that names no device. It must not take
    /// away the mark that the person made.
    #[test]
    fn a_password_chosen_at_a_sign_in_answers_for_no_reset() {
        use SignInChangeKind as K;
        let reset = || kind(1, K::HostPassword, None);
        let mut s = at_ready(vec![kind(2, K::Password, None), reset()], None);
        s.say((1, 1000), false);
        assert_eq!(s.stands(1), Standing::NotMine);
        assert_eq!(s.stands(2), Standing::New);
        // Changed on this device: done.
        let list = vec![
            kind(3, K::Password, Some(ME)),
            kind(2, K::Password, None),
            reset(),
        ];
        let mut s = at_ready(list, None);
        s.say((1, 1000), false);
        assert_eq!(s.stands(1), Standing::Settled);
    }

    #[test]
    fn a_reset_password_weighs_as_much_as_reset_factors() {
        use SignInChangeKind as K;
        let s = at_ready(
            vec![
                kind(3, K::PasskeyAdded, Some(OTHER)),
                kind(2, K::HostPassword, None),
                kind(1, K::HostReset, None),
            ],
            None,
        );
        assert_eq!(told(&s), Some((2, 2, false)));
    }

    /// The owner makes new codes after a thief added a passkey: "It was me" for the codes says nothing of the passkey.
    #[test]
    fn an_answer_is_for_the_change_it_names() {
        use SignInChangeKind as K;
        let mut s = at_ready(
            vec![
                kind(2, K::NewCodes, Some(OTHER)),
                kind(1, K::PasskeyAdded, Some(OTHER)),
            ],
            None,
        );
        s.say((2, 2000), true);
        assert_eq!(told(&s), Some((1, 0, false)));
        s.say((1, 1000), true);
        assert_eq!(told(&s), None);
    }

    #[test]
    fn not_me_ends_the_banner_and_stays_marked_until_something_is_done() {
        use SignInChangeKind as K;
        let of = |id, k, passkey: &str, by| SignInChange {
            passkey: Some(passkey.into()),
            ..kind(id, k, Some(by))
        };
        for (what, deeds, other) in [
            (
                K::PasskeyAdded,
                vec![of(9, K::PasskeyRemoved, "aa", ME)],
                of(9, K::PasskeyRemoved, "bb", ME),
            ),
            (
                K::AppAdded,
                vec![kind(9, K::AppRemoved, Some(ME))],
                kind(9, K::PasskeyRemoved, Some(ME)),
            ),
            (
                K::Password,
                vec![kind(9, K::Password, Some(ME))],
                kind(9, K::NewCodes, Some(ME)),
            ),
            (
                K::HostPassword,
                vec![kind(9, K::Password, Some(ME))],
                kind(9, K::AppAdded, Some(ME)),
            ),
            (
                K::NewCodes,
                vec![kind(9, K::NewCodes, Some(ME))],
                kind(9, K::Password, Some(ME)),
            ),
            (
                K::HostReset,
                vec![
                    kind(9, K::AppAdded, Some(ME)),
                    kind(9, K::PasskeyAdded, Some(ME)),
                ],
                kind(9, K::NewCodes, Some(ME)),
            ),
            (
                K::AppRemoved,
                vec![kind(9, K::AppAdded, Some(ME))],
                kind(9, K::AppRemoved, Some(ME)),
            ),
        ] {
            let of_it = |c| SignInChange {
                passkey: (what == K::PasskeyAdded).then(|| "aa".to_owned()),
                ..c
            };
            let said = || {
                let mut s = at_ready(vec![of_it(kind(5, what, Some(OTHER)))], None);
                s.say((5, 5000), false);
                s
            };
            assert_eq!(told(&said()), None, "{what:?}");
            assert_eq!(said().stands(5), Standing::NotMine);
            // Something else was done here, or the same by another device, or it was done before.
            let by_other = SignInChange {
                device: Some(OTHER),
                ..deeds[0].clone()
            };
            let before = SignInChange {
                id: 4,
                ..deeds[0].clone()
            };
            for no in [other, by_other, before] {
                let mut s = said();
                s.add(no.clone());
                assert_eq!(s.stands(5), Standing::NotMine, "{what:?}, {no:?}");
            }
            for deed in deeds {
                let mut s = said();
                s.add(deed);
                assert_eq!(s.stands(5), Standing::Settled, "{what:?}");
            }
            // Without "Not me" the deed says nothing.
            let mut s = at_ready(vec![kind(5, what, Some(OTHER))], None);
            s.add(kind(9, what, Some(ME)));
            assert_eq!(s.stands(5), Standing::New);
            // And the person may think again.
            let mut s = said();
            s.say((5, 5000), true);
            assert_eq!(s.stands(5), Standing::Settled);
        }
    }

    #[test]
    fn the_device_that_did_it_shows_it_at_its_next_connect_and_not_at_once() {
        let mut s = at_ready(vec![], None);
        s.add(change(1, 5000, Some(ME)));
        assert_eq!(told(&s), None, "not at once");
        s.connected = vec![(1, 5000)];
        assert_eq!(told(&s), Some((1, 0, true)));
        // Another one of its own does not ride along before its own connect, and is not put away with the first.
        s.add(change(2, 6000, Some(ME)));
        assert_eq!(told(&s), Some((1, 0, true)));
        s.say((1, 5000), true);
        assert_eq!(told(&s), None);
        s.connected = vec![(2, 6000), (1, 5000)];
        assert_eq!(told(&s), Some((2, 0, true)));
    }

    #[test]
    fn the_device_that_did_it_says_you_did_it() {
        assert_eq!(
            told(&at_ready(vec![change(1, 5000, Some(ME))], None)),
            Some((1, 0, true))
        );
        // With one of another device, or of the host, beside it: the alarm, which names that one.
        for by in [Some(OTHER), None] {
            let s = at_ready(vec![change(2, 6000, Some(ME)), change(1, 5000, by)], None);
            assert_eq!(told(&s), Some((1, 1, false)));
        }
        // A device that does not know its own id takes nothing for its own.
        let s = at_ready(vec![change(1, 5000, None)], None);
        assert!(!s.notice(None).unwrap().own);
    }

    #[test]
    fn a_new_device_shows_what_is_listed() {
        let list = (1..=3).rev().map(|i| change(i, i * 1000, Some(OTHER)));
        assert_eq!(told(&at_ready(list.collect(), None)), Some((3, 2, false)));
        assert_eq!(told(&at_ready(vec![], None)), None);
        assert_eq!(told(&FactorState::default()), None, "nothing read yet");
    }

    /// The numbers come again, and the clock may have been set back.
    #[test]
    fn a_restored_server_does_not_silence_the_notice() {
        let mut s = at_ready(vec![change(5, 5000, Some(OTHER))], None);
        s.say((5, 5000), true);
        assert_eq!(told(&s), None);
        for at in [4000, 6000] {
            let again = at_ready(vec![change(5, at, Some(OTHER))], s.answers.clone());
            assert_eq!(told(&again), Some((5, 0, false)));
        }
    }

    #[test]
    fn answers_survive_an_empty_list_and_do_not_grow_without_end() {
        let mut s = at_ready(vec![change(5, 5000, Some(OTHER))], None);
        s.say((5, 5000), true);
        let listed = s.factors.take();
        assert_eq!(told(&s), None);
        s.factors = listed;
        assert_eq!(told(&s), None, "read again, and still put away");
        for id in 100..100 + 5 * ANSWERS_MAX as u64 {
            s.say((id, 1), true);
        }
        assert_eq!(told(&s), None, "what is listed stays answered");
        assert!(s.answers.unwrap().mine.len() <= ANSWERS_MAX + 1);
    }

    #[test]
    fn only_the_end_of_a_sign_up_is_silent() {
        let sign_up = || {
            let mut s = at_ready(vec![change(1, 1000 + SIGN_UP_SECS, Some(ME))], None);
            s.registered = Some(1000);
            s
        };
        let only = |s: &mut FactorState, f: fn(&mut SignInChange)| {
            f(&mut s.factors.as_mut().unwrap().changes[0])
        };
        assert_eq!(told(&sign_up()), None);
        assert_eq!(sign_up().sign_up(Some(ME)), Some((1, 1000 + SIGN_UP_SECS)));
        let mut s = sign_up();
        only(&mut s, |c| c.kind = SignInChangeKind::AppAdded);
        assert_eq!(told(&s), None);
        // Not an added factor.
        for kind in [
            SignInChangeKind::AppRemoved,
            SignInChangeKind::PasskeyRemoved,
            SignInChangeKind::NewCodes,
            SignInChangeKind::Password,
            SignInChangeKind::HostReset,
            SignInChangeKind::HostPassword,
            SignInChangeKind::Other,
        ] {
            let mut s = sign_up();
            s.factors.as_mut().unwrap().changes[0].kind = kind;
            assert!(told(&s).is_some(), "{kind:?}");
        }
        // Not by this device.
        let mut s = sign_up();
        only(&mut s, |c| c.device = Some(OTHER));
        assert!(told(&s).is_some());
        // Not within ten minutes, or before the device was registered, or nobody knows when that was.
        for at in [1000 + SIGN_UP_SECS + 1, 999] {
            let mut s = sign_up();
            s.factors.as_mut().unwrap().changes[0].at = at;
            s.connected = vec![(1, at)];
            assert!(told(&s).is_some(), "{at}");
        }
        let mut s = sign_up();
        s.registered = None;
        assert!(told(&s).is_some());
        // Not alone.
        let mut s = sign_up();
        s.factors
            .as_mut()
            .unwrap()
            .changes
            .push(change(0, 900, None));
        s.connected.push((0, 900));
        assert_eq!(told(&s), Some((0, 1, false)));
    }
}
