//! Area **search** (Task 23): local search over the messages this device holds.
//!
//! Ports: packages/client-core/src/state/search.ts (the hit decoding and its bounds), the worker's `search` command
//! (packages/client-core/src/worker/controller.ts) and core `search.rs`.
//!
//! The query never leaves the device: the core searches its own store (`ClientCore::search`, scope `all`, over the
//! displayable folded text), the hits are resolved against the channels this client lists, and the answer is published
//! into [`SearchState`]. Nothing is sent to the instance, as in the web client. A request older than the newest one never
//! publishes ([`SearchState::request`], the web's `searchGate`).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner, StoredAccess};
use crate::state::search::{SearchHit, SearchState};
use crate::state::{AppState, ChannelId, CommunityId, MessageId, TimelineItemState, UserId};
use crate::sync::api::try_core;
use crate::sync::value::{DecodeError, Rows, at_least, bin16, opt, text, uint};

/// A page of hits: the core's limit and the one `decodeSearchHits` enforces.
pub const MAX_HITS: usize = 50;
/// A snippet's length in characters (`decodeSearchHits`).
pub const MAX_SNIPPET_CHARS: usize = 160;
/// The query's length in bytes once trimmed (`validateSearch`).
pub const MAX_QUERY_BYTES: usize = 128;

/// The newest request number, process-wide: a request is newer than every earlier one of any client.
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// The search area's handle for search: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Search {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Search`] handle.
    pub fn search(&self) -> Search {
        Search {
            inner: self.inner().clone(),
        }
    }
}

/// A hit as the core answers it, before it is resolved to a channel. Its Debug gives the snippet's length only (R21).
#[derive(Clone, PartialEq, Eq)]
pub struct RawHit {
    pub group: [u8; 16],
    pub seq: u64,
    pub snippet: String,
    pub ts: u64,
    pub thread_root: Option<[u8; 16]>,
    pub author: [u8; 16],
}

impl std::fmt::Debug for RawHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawHit")
            .field("group", &self.group)
            .field("seq", &self.seq)
            .field("snippet", &crate::state::Redacted(&self.snippet))
            .field("ts", &self.ts)
            .field("thread_root", &self.thread_root)
            .field("author", &self.author)
            .finish()
    }
}

/// A page of the core's search, `[more, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`: at most 50 rows, a
/// snippet at most 160 characters. The palette shows one page, so `more` (0 or 1) is checked and not kept.
pub fn decode_hits(raw: &[u8]) -> Result<Vec<RawHit>, DecodeError> {
    let page = Rows::of(raw)?;
    let [more, rows] = page.iter().as_slice() else {
        return Err(DecodeError("page length"));
    };
    if uint(more)? > 1 {
        return Err(DecodeError("more"));
    }
    let rows = rows.as_array().ok_or(DecodeError("hits"))?;
    if rows.len() > MAX_HITS {
        return Err(DecodeError("hit limit"));
    }
    rows.iter()
        .map(|row| {
            let a = at_least(row, 6)?;
            if a.len() > 6 {
                return Err(DecodeError("hit length"));
            }
            let snippet = text(&a[2])?;
            if snippet.chars().count() > MAX_SNIPPET_CHARS {
                return Err(DecodeError("snippet limit"));
            }
            Ok(RawHit {
                group: bin16(&a[0])?,
                seq: uint(&a[1])?,
                snippet,
                ts: uint(&a[3])?,
                thread_root: opt(&a[4], bin16)?,
                author: bin16(&a[5])?,
            })
        })
        .collect()
}

/// What the query must be to be searched at all (`validateSearch`): 1 to 128 UTF-8 bytes once trimmed.
pub fn searchable(query: &str) -> bool {
    let n = query.trim().len();
    (1..=MAX_QUERY_BYTES).contains(&n)
}

/// A user's name as the palette shows it (`nameOf`): the display name, else the username, from any community's member
/// list.
pub fn name_of(state: &AppState, user: UserId) -> Option<String> {
    state
        .members
        .values()
        .flatten()
        .find(|m| m.user_id == user)
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
}

impl Search {
    /// Searches the messages this device holds for `query` (scope everywhere; two or more characters is the palette's
    /// own gate) and publishes the hits. The answer arrives once the request is published or dropped as stale.
    pub fn query(&self, query: &str) -> oneshot::Receiver<Result<(), ClientError>> {
        self.request(None, query)
    }

    /// [`Self::query`] over the messages of `channel` alone. A channel whose messages may not be shown now has no hits.
    pub fn query_in(
        &self,
        channel: ChannelId,
        query: &str,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        self.request(Some(channel), query)
    }

    fn request(
        &self,
        scope: Option<ChannelId>,
        query: &str,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let query = query.trim().to_owned();
        let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
        let shown = query.clone();
        self.inner.publish(move |s| {
            s.search = SearchState {
                request,
                query: shown,
                scope,
                hits: Vec::new(),
                loading: true,
            };
        });
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let found = if searchable(&query) {
                find(&inner, scope, &query).await
            } else {
                Ok(Vec::new())
            };
            // A failed search still ends "searching": the palette shows nothing found, and the caller gets the error.
            let (hits, error): ((Vec<SearchHit>, Vec<crate::sync::GroupRow>), _) = match found {
                Ok(hits) => (readable_hits(&inner, hits).await, None),
                Err(e) => ((Vec::new(), Vec::new()), Some(e)),
            };
            let (hits, rows) = hits;
            publish_hits(&inner, request, hits, rows);
            error.map_or(Ok(()), Err)
        })
    }

    /// Forgets the newest search (the palette closed): its query and hits are dropped, and an answer still on its way is
    /// ignored.
    pub fn clear(&self) {
        let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
        self.inner.publish(move |s| {
            s.search = SearchState {
                request,
                ..SearchState::default()
            };
        });
    }
}

/// Publishes the answer of request `request` into `search`: only the newest request's answer lands (the web's
/// `searchGate`), and whatever the answer was, that request is no longer loading.
fn settle(search: &mut SearchState, request: u64, hits: Vec<SearchHit>) {
    if search.request == request {
        search.hits = hits;
        search.loading = false;
    }
}

/// `hits` without those whose channel's group may not be shown now, and the group rows read for it: checked again
/// after the core's search, as a group may be held after the search read it ([`Inner::stored_access`]); the publish
/// checks once more ([`Inner::publish_checked`]).
async fn readable_hits(
    inner: &Inner,
    hits: Vec<SearchHit>,
) -> (Vec<SearchHit>, Vec<crate::sync::GroupRow>) {
    let rows = inner.engine().groups().await;
    let hits = hits
        .into_iter()
        .filter(|h| {
            crate::state::channels::channel_group(h.channel, &rows)
                .is_some_and(|g| inner.stored_access(g) == StoredAccess::Read)
        })
        .collect();
    (hits, rows)
}

/// Publishes request `request`'s `hits` ([`settle`]), checked once more on the publisher's loop: a hold that landed
/// after [`readable_hits`] drops its hits ([`Inner::publish_checked`]).
fn publish_hits(
    inner: &Inner,
    request: u64,
    hits: Vec<SearchHit>,
    rows: Vec<crate::sync::GroupRow>,
) {
    inner.publish_checked(rows.clone(), move |s, readable| {
        let hits = hits
            .into_iter()
            .filter(|h| {
                crate::state::channels::channel_group(h.channel, &rows)
                    .is_some_and(|g| readable(&g.group_id))
            })
            .collect();
        settle(&mut s.search, request, hits);
    });
}

/// Runs the core's search and resolves its hits: the [`MAX_HITS`] newest, whatever their channel, in one core call. The
/// core is given the groups that may be shown now (their stored messages readable, their channel listed here), so the
/// matches of a held, waiting or unlisted group take no place in the answer; with a `scope`, only that conversation's.
async fn find(
    inner: &Arc<Inner>,
    scope: Option<ChannelId>,
    query: &str,
) -> Result<Vec<SearchHit>, ClientError> {
    let core = inner.engine().core().clone();
    let snapshot = inner.snapshot();
    // Where each group's hits go: a channel this client lists, or a direct message (a group with no community).
    let places: HashMap<[u8; 16], (ChannelId, Option<CommunityId>)> = inner
        .engine()
        .groups()
        .await
        .into_iter()
        .filter(|g| g.kind == 0 && scope.is_none_or(|c| c.0 == g.target_id))
        // No hit of a group whose stored messages may not be shown ([`Inner::stored_access`]).
        .filter(|g| inner.stored_access(g) == StoredAccess::Read)
        .filter_map(|g| {
            let channel = ChannelId(g.target_id);
            let community = g.community_id.map(CommunityId);
            let listed = community.is_none_or(|c| {
                snapshot
                    .channel(channel)
                    .is_some_and(|ch| ch.community_id == c)
            });
            listed.then_some((g.group_id, (channel, community)))
        })
        .collect();
    let groups: Vec<[u8; 16]> = places.keys().copied().collect();
    let query = query.to_owned();
    let raw = try_core(&core, move |c| {
        c.search_within(2, None, Some(&groups), &query, None, MAX_HITS as u32)
    })
    .await
    .map_err(|e| ClientError::Sync(e.to_string()))?;
    // A query the core refuses (more than 8 terms, no letters or digits) finds nothing, as the web page shows
    // "nothing matches".
    let Ok(raw) = raw else {
        return Ok(Vec::new());
    };
    let hits = decode_hits(&raw).map_err(|e| ClientError::Sync(e.to_string()))?;
    Ok(hits
        .into_iter()
        .filter_map(|h| {
            let (channel, community) = *places.get(&h.group)?;
            Some(SearchHit {
                channel,
                community,
                seq: h.seq,
                snippet: h.snippet,
                author: name_of(&snapshot, UserId(h.author)),
                ts: Some(h.ts),
                thread_root: h.thread_root.map(MessageId),
            })
        })
        .collect())
}

/// A character as the core's search folds it: lower case, accents removed (Latin text; the core's own table is longer,
/// and only the core searches a real store).
fn fold_char(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// The search terms of `input`: lower case, folded, split at everything that is not a letter or a digit (core `tokenize`).
pub fn terms(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut term = String::new();
    for c in input.chars().flat_map(char::to_lowercase) {
        let c = fold_char(c);
        if c.is_alphanumeric() {
            term.push(c);
        } else if !term.is_empty() {
            out.push(std::mem::take(&mut term));
        }
    }
    if !term.is_empty() {
        out.push(term);
    }
    out
}

/// The hits of `query` over the messages `state` holds, with the core's matching (every query term is the prefix of a term
/// of the message), for a state with no client behind it (a screen fixture). Newest first whatever the conversation, as the core
/// orders them; with a `scope`, that conversation's only. A live client never calls this: it asks the core ([`Search::query`]).
pub fn local_hits(state: &AppState, scope: Option<ChannelId>, query: &str) -> Vec<SearchHit> {
    if !searchable(query) {
        return Vec::new();
    }
    let wanted = terms(query);
    if wanted.is_empty() || wanted.len() > 8 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (channel, timeline) in &state.timelines {
        if scope.is_some_and(|c| c != *channel) {
            continue;
        }
        let community = state.channel(*channel).map(|c| c.community_id);
        for (index, item) in timeline.items.iter().enumerate().rev() {
            if item.state != TimelineItemState::Ok || item.body.is_empty() {
                continue;
            }
            let have = terms(&item.body);
            if !wanted.iter().all(|w| have.iter().any(|h| h.starts_with(w))) {
                continue;
            }
            hits.push(SearchHit {
                channel: *channel,
                community,
                seq: item.seq.unwrap_or(index as u64 + 1),
                snippet: item.body.chars().take(MAX_SNIPPET_CHARS).collect(),
                author: item.sender_user.and_then(|u| name_of(state, u)),
                ts: Some(item.ts),
                thread_root: None,
            });
        }
    }
    hits.sort_by_key(|h: &SearchHit| std::cmp::Reverse((h.ts, h.channel, h.seq)));
    hits.truncate(MAX_HITS);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    fn gid() -> [u8; 16] {
        [7; 16]
    }

    /// A page of `n` hits, each with `snippet` and, last, `end`.
    fn page(more: u64, n: usize, snippet: &str, end: &[Value]) -> Vec<u8> {
        let mut row = vec![
            Value::Bytes(gid().to_vec()),
            Value::Uint(2),
            Value::Text(snippet.into()),
            Value::Uint(1_790_000_000),
        ];
        row.extend(end.iter().cloned());
        Value::Array(vec![
            Value::Uint(more),
            Value::Array(vec![Value::Array(row); n]),
        ])
        .encode()
    }

    /// state/search.test.ts `rejects unbounded hits and snippets`.
    #[test]
    fn hits_decode_with_their_bounds() {
        let author = || Value::Bytes(vec![8; 16]);
        let end = [Value::Null, author()];
        let hit = |thread_root| RawHit {
            group: gid(),
            seq: 2,
            snippet: "boat".into(),
            ts: 1_790_000_000,
            thread_root,
            author: [8; 16],
        };
        assert_eq!(decode_hits(&page(0, 1, "boat", &end)).unwrap(), [hit(None)]);
        assert_eq!(decode_hits(&page(1, 50, "boat", &end)).unwrap().len(), 50);
        assert_eq!(decode_hits(&page(0, 0, "", &[])).unwrap(), []);
        // web3.7 fix round 1 (M3): a hit in a thread names its root.
        let root = Value::Bytes(gid().to_vec());
        assert_eq!(
            decode_hits(&page(0, 1, "boat", &[root, author()])).unwrap(),
            [hit(Some(gid()))]
        );
        let long = [Value::Null, author(), Value::Null];
        for (why, raw) in [
            ("no author", page(0, 1, "boat", &end[..1])),
            ("a seventh element", page(0, 1, "boat", &long)),
            ("51 hits", page(0, 51, "boat", &end)),
            ("161 characters", page(0, 1, &"a".repeat(161), &end)),
            ("more is 0 or 1", page(2, 1, "boat", &end)),
            ("no page around the hits", Value::Array(vec![]).encode()),
        ] {
            assert!(decode_hits(&raw).is_err(), "{why}");
        }
        assert!(decode_hits(&page(0, 1, &"a".repeat(160), &end)).is_ok());
    }

    /// state/search.test.ts `checks UTF-8 query bytes`.
    #[test]
    fn a_query_is_one_to_128_utf8_bytes_trimmed() {
        assert!(!searchable("   "));
        assert!(searchable("  boat "));
        assert!(searchable(&"å".repeat(64)));
        assert!(!searchable(&"å".repeat(65)));
    }

    fn running(request: u64, query: &str) -> SearchState {
        SearchState {
            request,
            query: query.into(),
            scope: None,
            hits: Vec::new(),
            loading: true,
        }
    }

    fn hit(snippet: &str) -> SearchHit {
        SearchHit {
            channel: ChannelId([1; 16]),
            community: None,
            seq: 1,
            snippet: snippet.into(),
            author: None,
            ts: None,
            thread_root: None,
        }
    }

    /// A search the core refuses or fails ends as nothing found, never as "searching" for ever.
    #[test]
    fn a_failed_search_stops_loading() {
        let mut s = running(5, "boat");
        settle(&mut s, 5, Vec::new());
        assert!(!s.loading && s.hits.is_empty());
    }

    /// The older query is issued first and answered last: its answer never publishes over the newer one's.
    #[test]
    fn a_stale_answer_never_publishes() {
        let mut s = running(2, "oars"); // the newer request replaced the older one's slice
        settle(&mut s, 2, vec![hit("two oars")]);
        settle(&mut s, 1, vec![hit("one boat")]); // the older answer arrives last
        assert_eq!(s.query, "oars");
        assert_eq!(s.hits, vec![hit("two oars")]);
        assert!(!s.loading);
        // And a stale failure leaves the newer search loading, not cleared.
        let mut s = running(4, "x");
        settle(&mut s, 3, Vec::new());
        assert!(s.loading);
    }

    #[test]
    fn terms_fold_case_and_accents_and_split_on_punctuation() {
        assert_eq!(terms("Café-lamp, ÅNGSTRÖM!"), ["cafe", "lamp", "angstrom"]);
        assert_eq!(terms("  ?! "), Vec::<String>::new());
    }

    /// Fix round 5 (the privacy rule app-wide): a search finds no message of a community group whose removal feed is
    /// held, at the core's search or just before the hits are published; once the feed is read, it does.
    #[tokio::test]
    async fn a_held_groups_messages_are_not_found_until_its_feed_is_read() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, clear_removals, hold_removals, offline_inner,
            seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, _published, _dir) = offline_inner(store, seeded_state());
        let found = find(&inner, None, "root message").await.unwrap();
        assert_eq!(found.len(), 1, "readable: found");
        hold_removals(&inner, SEED_GROUP);
        assert!(
            find(&inner, None, "root message").await.unwrap().is_empty(),
            "held: no hit"
        );
        // A hit read before the hold is dropped before it is published.
        assert!(readable_hits(&inner, found.clone()).await.0.is_empty());
        clear_removals(&inner, SEED_GROUP);
        let again = find(&inner, None, "root message").await.unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].channel, ChannelId(SEED_CHANNEL));
        assert_eq!(readable_hits(&inner, found).await.0.len(), 1);
    }

    /// Task 1c: a hold that lands between a search's last check and its publish drops the hit on the publisher's loop.
    #[tokio::test]
    async fn a_hold_between_the_check_and_the_publish_drops_the_hit() {
        use crate::client::tests::{
            SEED_GROUP, hold_removals, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let found = find(&inner, None, "root message").await.unwrap();
        let (hits, rows) = readable_hits(&inner, found).await;
        assert_eq!(hits.len(), 1, "passed the check");
        hold_removals(&inner, SEED_GROUP);
        let mut state = seeded_state();
        state.search.loading = true;
        publish_hits(&inner, state.search.request, hits, rows);
        published.apply(&mut state);
        assert!(!state.search.loading, "the request settled");
        assert!(
            state.search.hits.is_empty(),
            "with no hit of the held group"
        );
    }

    /// Copilot round (PR #294): a held group with more hits than one page does not starve a readable group: the core is
    /// not asked for its hits, and the readable group's older hit is found.
    #[tokio::test]
    async fn a_held_groups_hits_do_not_starve_a_readable_one() {
        use crate::client::tests::{
            SEED_GROUP, hold_removals, offline_inner, seed_signer, seeded_community_store,
            seeded_state, send_own,
        };
        let (store, _) = seeded_community_store();
        let dm = [9u8; 16];
        {
            let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
            for seq in 3..(3 + MAX_HITS as u64 + 5) {
                send_own(&mut core, SEED_GROUP, seq, "a needle in the server", None);
            }
            // A DM group whose one hit is older than all of the server's.
            core.group_create(&dm, None, &[0x44; 16], 1, &seed_signer())
                .unwrap();
            core.group_registered(&dm, 1).unwrap();
            send_own(&mut core, dm, 1, "a needle in the dm", None);
        }
        let (inner, _published, _dir) = offline_inner(store, seeded_state());
        let found = find(&inner, None, "needle").await.unwrap();
        assert_eq!(
            found.len(),
            MAX_HITS,
            "the server's own hits fill the page while it reads"
        );
        hold_removals(&inner, SEED_GROUP);
        let found = find(&inner, None, "needle").await.unwrap();
        assert_eq!(found.len(), 1, "only the DM's hit: {}", found.len());
        assert_eq!(found[0].channel, ChannelId([0x44; 16]));
    }

    /// A page is the newest hits whatever their conversation, each with the time the core gives it: a busy channel's 55
    /// do not hide a newer one elsewhere.
    #[tokio::test]
    async fn the_newest_hits_come_first_whatever_their_conversation() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, seed_signer, seeded_community_store,
            seeded_state, send_own,
        };
        let (store, _) = seeded_community_store();
        let dm = [1u8; 16];
        {
            let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
            for seq in 3..58 {
                send_own(&mut core, SEED_GROUP, seq, "a needle in the server", None);
            }
            core.group_create(&dm, None, &[0x44; 16], 1, &seed_signer())
                .unwrap();
            core.group_registered(&dm, 1).unwrap();
            send_own(&mut core, dm, 56, "a needle in the dm", None);
        }
        let (inner, _published, _dir) = offline_inner(store, seeded_state());
        let found = find(&inner, None, "needle").await.unwrap();
        assert_eq!(found.len(), MAX_HITS);
        let first: Vec<_> = found[..3].iter().map(|h| (h.channel, h.ts)).collect();
        let server = ChannelId(SEED_CHANNEL);
        assert_eq!(first[0], (server, Some(1_800_000_057)));
        assert!(
            first[1..].contains(&(ChannelId([0x44; 16]), Some(1_800_000_056))),
            "the DM's hit is among the newest"
        );
        assert!(first[1..].contains(&(server, Some(1_800_000_056))));
        // One conversation alone: the other's take no place.
        let dm = ChannelId([0x44; 16]);
        let found = find(&inner, Some(dm), "needle").await.unwrap();
        assert_eq!(found.iter().map(|h| h.channel).collect::<Vec<_>>(), [dm]);
        let unknown = Some(ChannelId([0x55; 16]));
        assert!(find(&inner, unknown, "needle").await.unwrap().is_empty());
    }

    /// A state with no client behind it lists its hits as the core does: newest first, whatever the conversation.
    #[test]
    fn local_hits_are_newest_first_whatever_the_conversation() {
        let mut state = AppState::default();
        let item = |ts| crate::state::TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("s{ts}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: None,
            sender_device: None,
            own: false,
            bot: false,
            ts,
            body: "comet".into(),
            msg_id: None,
            seq: Some(ts),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        };
        for (channel, items) in [(1, [10, 40]), (2, [20, 30])] {
            let channel_id = ChannelId([channel; 16]);
            let timeline = crate::state::Timeline {
                channel_id,
                group: crate::state::ChannelGroupState::Active,
                items: items.map(item).to_vec(),
                has_earlier: false,
            };
            state.timelines.insert(channel_id, timeline);
        }
        let times = |scope| -> Vec<_> {
            let hits = local_hits(&state, scope, "comet");
            hits.iter().map(|h| h.ts).collect()
        };
        assert_eq!(times(None), [Some(40), Some(30), Some(20), Some(10)]);
        assert_eq!(times(Some(ChannelId([2; 16]))), [Some(30), Some(20)]);
    }
}
