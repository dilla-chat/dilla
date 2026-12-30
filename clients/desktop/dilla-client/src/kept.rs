//! The lists of servers, channels and members as the last start read them, so that the next one shows names at once.
//!
//! **A kept list may name things; it never permits anything.** Until this start's own lists are in, nothing a person asks
//! for goes out (`SocketRequests::keep_to_names`), and stored messages wait for their feed as always
//! (`client::stored_access`). The state says so: `AppState::communities_loaded` is false.
//!
//! They lie in the instance's encrypted store, in a table of their own on a connection of their own: one row, replaced
//! whole. They hold names, roles and private marks, no message and no key.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use crate::gateway::frames::Value;
use crate::state::channels::ChannelGroupState;
use crate::state::{AppState, Channel, ChannelId, Community, CommunityId, GroupId, Member, UserId};
use crate::sync::value::{DecodeError, arr, bin16, decode, opt, text, u53, uint};

/// The form of the row. Another one is not read: that start shows names when it has read them.
const FORM: u64 = 1;

/// The three lists of [`AppState`].
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Lists {
    pub communities: Vec<Community>,
    pub channels: Vec<Channel>,
    pub members: HashMap<CommunityId, Vec<Member>>,
    /// The channels whose private mark was not known.
    pub private_unread: HashSet<ChannelId>,
}

/// The most bytes kept of one server's members; a larger list is not kept, and is read as at a first start.
const MEMBERS_MAX: usize = 256 * 1024;

/// The most bytes of the whole row, which a start reads before it shows anything. Members that would pass it are not
/// kept; servers and channels that alone pass it leave nothing kept.
const ROW_MAX: usize = 1024 * 1024;

fn id(id: &[u8; 16]) -> Value {
    Value::Bytes(id.to_vec())
}

fn or_null(of: Option<[u8; 16]>) -> Value {
    of.map_or(Value::Null, |of| id(&of))
}

fn small(v: &Value) -> Result<u8, DecodeError> {
    u8::try_from(u53(v)?).map_err(|_| DecodeError("a small integer is out of range"))
}

fn middle(v: &Value) -> Result<u32, DecodeError> {
    u32::try_from(u53(v)?).map_err(|_| DecodeError("an integer is out of range"))
}

fn list<T>(
    v: &Value,
    of: impl Fn(&Value) -> Result<T, DecodeError>,
) -> Result<Vec<T>, DecodeError> {
    let rows = v.as_array().ok_or(DecodeError("not an array"))?;
    rows.iter().map(of).collect()
}

/// What of `state` is kept: the names, and what tells them apart. Not what a member writes about themselves.
fn encode(state: &AppState) -> Vec<u8> {
    let communities = state.communities.iter().map(|c| {
        Value::Array(vec![
            id(&c.id.0),
            Value::Text(c.name.clone()),
            id(&c.owner.0),
            Value::Uint(c.policy_version),
        ])
    });
    let channels = state.channels.iter().map(|c| {
        Value::Array(vec![
            id(&c.id.0),
            id(&c.community_id.0),
            Value::Uint(c.kind.into()),
            Value::Uint(c.mode.into()),
            Value::Text(c.name.clone()),
            Value::Text(c.topic.clone()),
            or_null(c.parent_id.map(|p| p.0)),
            Value::Uint(c.position.into()),
            Value::Uint(c.slowmode.into()),
            or_null(c.text_group_id.map(|g| g.0)),
            if state.private_unread.contains(&c.id) {
                Value::Null
            } else {
                Value::Uint(c.private.into())
            },
        ])
    });
    let member = |m: &Member| {
        Value::Array(vec![
            id(&m.user_id.0),
            Value::Text(m.username.clone()),
            Value::Text(m.display.clone()),
            Value::Uint(m.kind.into()),
            Value::Array(m.role_ids.iter().map(id).collect()),
        ])
    };
    let mut lists = [
        Value::Array(communities.collect()),
        Value::Array(channels.collect()),
    ];
    let mut size: usize = lists.iter().map(|l| l.encode().len()).sum();
    if size > ROW_MAX {
        log::warn!("client: the lists are too large to keep");
        lists = [Value::Array(Vec::new()), Value::Array(Vec::new())];
    }
    let members = state.communities.iter().filter_map(|c| {
        let all = state.members.get(&c.id)?.iter().map(member).collect();
        let of = Value::Array(vec![id(&c.id.0), Value::Array(all)]);
        let more = of.encode().len();
        let fits = more <= MEMBERS_MAX && size + more <= ROW_MAX;
        size += if fits { more } else { 0 };
        fits.then_some(of)
    });
    let members = Value::Array(members.collect());
    let [communities, channels] = lists;
    Value::Array(vec![Value::Uint(FORM), communities, channels, members]).encode()
}

fn read(raw: &[u8]) -> Result<Lists, DecodeError> {
    let whole = decode(raw)?;
    let all = arr(&whole, 4)?;
    if uint(&all[0])? != FORM {
        return Err(DecodeError("kept in another form"));
    }
    let communities = list(&all[1], |row| {
        let a = arr(row, 4)?;
        Ok(Community {
            id: CommunityId(bin16(&a[0])?),
            name: text(&a[1])?,
            owner: UserId(bin16(&a[2])?),
            policy_version: uint(&a[3])?,
        })
    })?;
    let channels = list(&all[2], |row| {
        let a = arr(row, 11)?;
        let private = opt(&a[10], uint)?;
        let channel = Channel {
            id: ChannelId(bin16(&a[0])?),
            community_id: CommunityId(bin16(&a[1])?),
            kind: small(&a[2])?,
            mode: small(&a[3])?,
            name: text(&a[4])?,
            topic: text(&a[5])?,
            parent_id: opt(&a[6], bin16)?.map(ChannelId),
            position: middle(&a[7])?,
            slowmode: middle(&a[8])?,
            text_group_id: opt(&a[9], bin16)?.map(GroupId),
            group: ChannelGroupState::None,
            private: private.is_some_and(|p| p != 0),
        };
        Ok((channel, private.is_none()))
    })?;
    let member = |row: &Value| {
        let a = arr(row, 5)?;
        Ok(Member {
            user_id: UserId(bin16(&a[0])?),
            username: text(&a[1])?,
            display: text(&a[2])?,
            kind: small(&a[3])?,
            role_ids: list(&a[4], bin16)?,
            status_msg: String::new(),
            bio: String::new(),
        })
    };
    let members = list(&all[3], |row| {
        let a = arr(row, 2)?;
        Ok((CommunityId(bin16(&a[0])?), list(&a[1], member)?))
    })?;
    let unread = channels.iter().filter(|(_, unread)| *unread);
    Ok(Lists {
        communities,
        private_unread: unread.map(|(c, _)| c.id).collect(),
        channels: channels.into_iter().map(|(c, _)| c).collect(),
        members: members.into_iter().collect(),
    })
}

/// How long one try to write waits for the store, as the clips and the pictures do, and how often it is tried: a start
/// writes much of its own just when the lists are in.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
const TRIES: u32 = 10;
const TRY_AGAIN: Duration = Duration::from_millis(500);

/// The table, and the number of the newest [`Kept::put`] that was tried.
pub(crate) struct Kept(Mutex<(Connection, u64)>);

impl Kept {
    pub(crate) fn open(conn: Connection) -> Result<Self, rusqlite::Error> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS kept_lists (one INTEGER PRIMARY KEY CHECK (one = 1), lists BLOB NOT NULL)",
        )?;
        Ok(Self(Mutex::new((conn, 0))))
    }

    /// The lists as they were last kept. `None` when there are none to show: never kept, no server in them, or not
    /// readable. Such a start shows names once it has read them.
    pub(crate) fn lists(&self) -> Option<Lists> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let raw: Option<Vec<u8>> = held
            .0
            .query_row(
                "SELECT lists FROM kept_lists WHERE length(lists)<=?1",
                [(2 * ROW_MAX) as i64],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or_else(|_| {
                log::warn!("client: the kept lists could not be read");
                None
            });
        let lists = read(&raw?)
            .inspect_err(|_| log::warn!("client: the kept lists do not decode"))
            .ok()?;
        (!lists.communities.is_empty()).then_some(lists)
    }

    /// Takes the row [`Kept::row`] made, whole, in place of the last one: the `n`th. An older one that comes late is
    /// left out. One that cannot be written leaves a stale list, so what was there goes, if it can.
    pub(crate) fn put(&self, n: u64, row: &[u8]) {
        let held = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut held = held();
            if n <= held.1 {
                return;
            }
            held.1 = n;
        }
        let mut code = None;
        for _ in 0..TRIES {
            {
                let held = held();
                if n != held.1 {
                    return;
                }
                let sql = "INSERT INTO kept_lists(one,lists) VALUES(1,?1) ON CONFLICT(one) DO UPDATE SET lists=?1 \
                           WHERE lists<>?1";
                match held.0.execute(sql, params![row]) {
                    Ok(_) => return,
                    Err(e) => code = e.sqlite_error_code(),
                }
            }
            std::thread::sleep(TRY_AGAIN);
        }
        log::warn!("client: the lists were not kept: {code:?}");
        let held = held();
        if n == held.1 {
            let _ = held.0.execute("DELETE FROM kept_lists", []);
        }
    }

    /// What [`Kept::put`] keeps of `state`.
    pub(crate) fn row(state: &AppState) -> Vec<u8> {
        encode(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> AppState {
        let c = CommunityId([1; 16]);
        AppState {
            communities: vec![Community {
                id: c,
                name: "Allotment".into(),
                owner: UserId([2; 16]),
                policy_version: 3,
            }],
            channels: vec![Channel {
                id: ChannelId([4; 16]),
                community_id: c,
                kind: 0,
                mode: 0,
                name: "seeds".into(),
                topic: "what grows".into(),
                parent_id: Some(ChannelId([5; 16])),
                position: 6,
                slowmode: 7,
                text_group_id: Some(GroupId([8; 16])),
                group: ChannelGroupState::Active,
                private: true,
            }],
            members: HashMap::from([(
                c,
                vec![Member {
                    user_id: UserId([2; 16]),
                    username: "ada".into(),
                    display: "Ada".into(),
                    kind: 0,
                    role_ids: vec![[9; 16]],
                    status_msg: "away".into(),
                    bio: "gardener".into(),
                }],
            )]),
            ..AppState::default()
        }
    }

    #[test]
    fn what_is_kept_comes_back_with_its_roles_and_private_marks() {
        let kept = Kept::open(Connection::open_in_memory().unwrap()).unwrap();
        assert!(kept.lists().is_none(), "nothing kept yet");
        let state = state();
        kept.put(1, &Kept::row(&state));
        let lists = kept.lists().unwrap();
        assert_eq!(lists.communities, state.communities);
        let mut channel = state.channels[0].clone();
        channel.group = ChannelGroupState::None;
        assert_eq!(lists.channels, [channel], "the lock too");
        let ada = &lists.members[&state.communities[0].id][0];
        assert_eq!(ada.role_ids, [[9; 16]]);
        assert!(ada.status_msg.is_empty() && ada.bio.is_empty());
    }

    /// A mark that was not read comes back as not known, never as public.
    #[test]
    fn an_unread_private_mark_stays_unknown() {
        let mut state = state();
        state.channels[0].private = false;
        assert!(read(&encode(&state)).unwrap().private_unread.is_empty());
        state.private_unread.insert(state.channels[0].id);
        let lists = read(&encode(&state)).unwrap();
        assert_eq!(lists.private_unread, state.private_unread);
    }

    /// The row has a limit: a server's members are left out whole, first those of too large a server.
    #[test]
    fn a_list_that_is_too_large_is_not_kept() {
        let mut state = state();
        let small = state.communities[0].id;
        let ada = state.members[&small][0].clone();
        let large = CommunityId([0x10; 16]);
        for n in 0..8 {
            let c = CommunityId([0x10 + n; 16]);
            let one = state.communities[0].clone();
            state.communities.push(Community { id: c, ..one });
            let many = if c == large { 6_000 } else { 4_500 };
            state.members.insert(c, vec![ada.clone(); many]);
        }
        let row = encode(&state);
        assert!(row.len() > ROW_MAX / 2 && row.len() <= ROW_MAX + 64);
        let lists = read(&row).unwrap();
        assert_eq!(lists.communities.len(), 9, "all are named");
        assert!(lists.members.contains_key(&small) && !lists.members.contains_key(&large));
        assert!((3..9).contains(&lists.members.len()));
        state.channels[0].topic = "x".repeat(ROW_MAX);
        assert!(read(&encode(&state)).unwrap().communities.is_empty());
    }

    /// The rest of a start writes much to the same store just then: the row waits for its turn, and is not given up.
    #[test]
    fn a_busy_store_keeps_the_lists_a_little_later() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Connection::open(dir.path().join("store")).unwrap();
        let kept = Kept::open(open()).unwrap();
        let wait = std::time::Duration::from_millis(1);
        kept.0.lock().unwrap().0.busy_timeout(wait).unwrap();
        let other = open();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        std::thread::scope(|s| {
            let put = s.spawn(|| kept.put(1, &Kept::row(&state())));
            std::thread::sleep(std::time::Duration::from_millis(700));
            other.execute_batch("COMMIT").unwrap();
            put.join().unwrap();
        });
        assert!(kept.lists().is_some());
    }

    /// Two writes can end in the wrong order; the newer lists stay. An account in no server any more keeps no old one.
    #[test]
    fn the_newest_lists_stay_and_are_replaced_whole() {
        let kept = Kept::open(Connection::open_in_memory().unwrap()).unwrap();
        kept.put(2, &Kept::row(&AppState::default()));
        kept.put(1, &Kept::row(&state()));
        assert!(kept.lists().is_none());
        kept.put(3, &Kept::row(&state()));
        assert!(kept.lists().is_some());
        kept.0
            .lock()
            .unwrap()
            .0
            .execute("UPDATE kept_lists SET lists=x'8101'", [])
            .unwrap();
        assert!(kept.lists().is_none(), "one that does not decode is none");
    }
}
