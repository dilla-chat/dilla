//! Area **search** (Task 23): local search over the messages this device holds.
//!
//! Ports: packages/client-core/src/state/search.ts (the hit decoding and its bounds), the worker's `search` command
//! (packages/client-core/src/worker/controller.ts) and core `search.rs`.
//!
//! The query never leaves the device: the core searches its own store (`ClientCore::search`, scope `all`, over the
//! displayable folded text), the hits are resolved against the channels this client lists, and the answer is published
//! into [`SearchState`]. Nothing is sent to the instance, as in the web client. A request older than the newest one never
//! publishes ([`SearchState::request`], the web's `searchGate`), and asks the core nothing more ([`Newest`]).
//!
//! One core call reads a bounded part of the store and says where to go on. [`Walk`] calls again until the page is full or
//! the store is read; the core's lock is free between two calls, and the hits found so far are published meanwhile.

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

/// The number of a client's newest search: one waiting for the core's lock behind it is skipped, not run.
#[derive(Default)]
pub(crate) struct Newest {
    request: AtomicU64,
    /// How many searches the core ran.
    #[cfg(test)]
    calls: AtomicU64,
}

impl Newest {
    fn claim(&self, request: u64) {
        self.request.fetch_max(request, Ordering::SeqCst);
    }

    fn is(&self, request: u64) -> bool {
        self.request.load(Ordering::SeqCst) == request
    }
}

/// A message's place in the order of the core's search: `(recv_ts, group, seq)`.
type Place = (u64, [u8; 16], u64);

/// A hit as the core answers it, before it is resolved to a channel. Its Debug gives no id, and the snippet's length only
/// (R21).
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
            .field("seq", &self.seq)
            .field("snippet", &crate::state::Redacted(&self.snippet))
            .field("ts", &self.ts)
            .finish_non_exhaustive()
    }
}

/// A page of the core's search, `[next|null, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`: where the
/// search goes on (`[recv_ts, group, seq]`), null when nothing is left, and at most 50 hits, a snippet at most 160
/// characters.
pub fn decode_hits(raw: &[u8]) -> Result<(Option<Place>, Vec<RawHit>), DecodeError> {
    let page = Rows::of(raw)?;
    let [next, rows] = page.iter().as_slice() else {
        return Err(DecodeError("page length"));
    };
    let next = opt(next, |v| {
        let a = at_least(v, 3)?;
        Ok((uint(&a[0])?, bin16(&a[1])?, uint(&a[2])?))
    })?;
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
        .collect::<Result<_, _>>()
        .map(|hits| (next, hits))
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
        self.inner.searches().claim(request);
        let shown = query.clone();
        self.inner.publish(move |s| {
            s.search = SearchState {
                request,
                query: shown,
                scope,
                hits: Vec::new(),
                loading: true,
                going_on: false,
            };
        });
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let mut found = Vec::new();
            let mut outcome = Ok(());
            if searchable(&query) {
                let mut walk = Walk::of(&inner, request, scope, query).await;
                let mut first = true;
                while !walk.ended {
                    match walk.next().await {
                        Ok(hits) => {
                            // Published after the first call and with each new hit, not after every call.
                            let news = !hits.is_empty() || first;
                            first = false;
                            found.extend(hits);
                            if news && !walk.ended {
                                publish_found(&inner, request, found.clone(), true).await;
                            }
                        }
                        Err(e) => {
                            outcome = Err(e);
                            break;
                        }
                    }
                }
            }
            // A failed search still ends "searching": the palette shows what was found, and the caller gets the error.
            publish_found(&inner, request, found, false).await;
            outcome
        })
    }

    /// Forgets the newest search (the palette closed): its query and hits are dropped, and an answer still on its way is
    /// ignored.
    pub fn clear(&self) {
        let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
        self.inner.searches().claim(request);
        self.inner.publish(move |s| {
            s.search = SearchState {
                request,
                ..SearchState::default()
            };
        });
    }
}

/// Publishes what request `request` has found into `search`: only the newest request's hits land (the web's
/// `searchGate`). It is loading until its search has ended, however it ended; until then it is `going_on`.
fn settle(search: &mut SearchState, request: u64, hits: Vec<SearchHit>, going_on: bool) {
    if search.request == request {
        search.hits = hits;
        search.loading = going_on;
        search.going_on = going_on;
    }
}

/// Publishes the `hits` request `request` has found so far, of the groups that may be shown now ([`readable_hits`],
/// [`publish_hits`]). A superseded request's are dropped.
async fn publish_found(inner: &Inner, request: u64, hits: Vec<SearchHit>, going_on: bool) {
    if inner.searches().is(request) {
        let (hits, rows) = readable_hits(inner, hits).await;
        publish_hits(inner, request, hits, rows, going_on);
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
    going_on: bool,
) {
    inner.publish_checked(rows.clone(), move |s, readable| {
        let hits = hits
            .into_iter()
            .filter(|h| {
                crate::state::channels::channel_group(h.channel, &rows)
                    .is_some_and(|g| readable(&g.group_id))
            })
            .collect();
        settle(&mut s.search, request, hits, going_on);
    });
}

/// One request's search: the [`MAX_HITS`] newest hits, whatever their channel, call by call.
struct Walk {
    core: crate::sync::api::CoreHandle,
    newest: Arc<Newest>,
    request: u64,
    /// For the authors' names.
    state: Arc<AppState>,
    /// The groups searched, and where each one's hits go: a channel this client lists, or a direct message.
    places: HashMap<[u8; 16], (ChannelId, Option<CommunityId>)>,
    query: String,
    /// Where the next call goes on.
    before: Option<Place>,
    /// How many hits the page still takes.
    left: usize,
    /// The page is full, the store is read, or a newer request took over.
    ended: bool,
}

impl Walk {
    /// The search of `query` in the groups that may be shown now ([`Inner::stored_access`]: their stored messages
    /// readable, their channel listed here), so the matches of the others take no place on the page; with a `scope`, in
    /// that conversation's group only.
    async fn of(inner: &Inner, request: u64, scope: Option<ChannelId>, query: String) -> Self {
        let places = inner
            .engine()
            .groups()
            .await
            .into_iter()
            .filter(|g| g.kind == 0 && scope.is_none_or(|c| c.0 == g.target_id))
            .filter(|g| inner.stored_access(g) == StoredAccess::Read)
            .map(|g| {
                let place = (ChannelId(g.target_id), g.community_id.map(CommunityId));
                (g.group_id, place)
            })
            .collect();
        Self {
            core: inner.engine().core().clone(),
            newest: inner.searches().clone(),
            request,
            state: inner.snapshot(),
            places,
            query,
            before: None,
            left: MAX_HITS,
            ended: false,
        }
    }

    /// One core call, and the hits it found. Whether the request is still the newest is asked with the core's lock held:
    /// it may have waited there while another key was pressed.
    async fn next(&mut self) -> Result<Vec<SearchHit>, ClientError> {
        let (newest, request) = (self.newest.clone(), self.request);
        let groups: Vec<[u8; 16]> = self.places.keys().copied().collect();
        let (query, before, limit) = (self.query.clone(), self.before, self.left as u32);
        let answer = try_core(&self.core, move |c| {
            newest.is(request).then(|| {
                #[cfg(test)]
                newest.calls.fetch_add(1, Ordering::SeqCst);
                c.search(2, None, Some(&groups), &query, before, limit)
            })
        })
        .await
        .map_err(|e| ClientError::Sync(e.to_string()))?;
        let raw = match answer {
            Some(Ok(raw)) => raw,
            // A query the core refuses (more than 8 terms, no letters or digits) finds nothing, as the web page shows
            // "nothing matches".
            Some(Err(e)) if e.code != "E_CORE_INPUT" => {
                return Err(ClientError::Sync(e.code.to_owned()));
            }
            Some(Err(_)) | None => {
                self.ended = true;
                return Ok(Vec::new());
            }
        };
        let (next, hits) = decode_hits(&raw).map_err(|e| ClientError::Sync(e.to_string()))?;
        self.left = self.left.saturating_sub(hits.len());
        self.before = next;
        self.ended = next.is_none() || self.left == 0;
        Ok(hits
            .into_iter()
            .filter_map(|h| {
                let (channel, community) = *self.places.get(&h.group)?;
                Some(SearchHit {
                    channel,
                    community,
                    seq: h.seq,
                    snippet: h.snippet,
                    author: name_of(&self.state, UserId(h.author)),
                    ts: Some(h.ts),
                    thread_root: h.thread_root.map(MessageId),
                })
            })
            .collect())
    }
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

    /// Every hit of a whole search, as [`Search::query`] collects them.
    async fn find(
        inner: &Arc<Inner>,
        scope: Option<ChannelId>,
        query: &str,
    ) -> Result<Vec<SearchHit>, ClientError> {
        let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
        inner.searches().claim(request);
        let mut walk = Walk::of(inner, request, scope, query.to_owned()).await;
        let mut found = Vec::new();
        while !walk.ended {
            found.extend(walk.next().await?);
        }
        Ok(found)
    }

    /// A page of `n` hits, each with `snippet` and, last, `end`.
    fn page(next: Value, n: usize, snippet: &str, end: &[Value]) -> Vec<u8> {
        let mut row = vec![
            Value::Bytes(gid().to_vec()),
            Value::Uint(2),
            Value::Text(snippet.into()),
            Value::Uint(1_790_000_000),
        ];
        row.extend(end.iter().cloned());
        Value::Array(vec![next, Value::Array(vec![Value::Array(row); n])]).encode()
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
        let last = || Value::Null;
        let next = |n: u64| {
            Value::Array(vec![
                Value::Uint(n),
                Value::Bytes(gid().to_vec()),
                Value::Uint(4),
            ])
        };
        let decoded = |raw: Vec<u8>| decode_hits(&raw).unwrap();
        assert_eq!(
            decoded(page(last(), 1, "boat", &end)),
            (None, vec![hit(None)])
        );
        let (more, hits) = decoded(page(next(3), 50, "boat", &end));
        assert_eq!((more, hits.len()), (Some((3, gid(), 4)), 50));
        // A call that read its part of the store and found nothing in it.
        assert_eq!(
            decoded(page(next(3), 0, "", &[])),
            (Some((3, gid(), 4)), vec![])
        );
        assert_eq!(decoded(page(last(), 0, "", &[])), (None, vec![]));
        // web3.7 fix round 1 (M3): a hit in a thread names its root.
        let root = Value::Bytes(gid().to_vec());
        assert_eq!(
            decoded(page(last(), 1, "boat", &[root, author()])).1,
            [hit(Some(gid()))]
        );
        let long = [Value::Null, author(), Value::Null];
        for (why, raw) in [
            ("no author", page(last(), 1, "boat", &end[..1])),
            ("a seventh element", page(last(), 1, "boat", &long)),
            ("51 hits", page(last(), 51, "boat", &end)),
            ("161 characters", page(last(), 1, &"a".repeat(161), &end)),
            (
                "a place is not a number",
                page(Value::Uint(1), 1, "boat", &end),
            ),
            ("no page around the hits", Value::Array(vec![]).encode()),
        ] {
            assert!(decode_hits(&raw).is_err(), "{why}");
        }
        assert!(decode_hits(&page(last(), 1, &"a".repeat(160), &end)).is_ok());
        let shown = format!("{:?}", hit(Some(gid())));
        for hidden in ["7, 7", "8, 8", "boat"] {
            assert!(!shown.contains(hidden), "{shown}");
        }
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
            going_on: false,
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
        settle(&mut s, 5, Vec::new(), false);
        assert!(!s.loading && s.hits.is_empty());
    }

    /// The older query is issued first and answered last: its answer never publishes over the newer one's.
    #[test]
    fn a_stale_answer_never_publishes() {
        let mut s = running(2, "oars"); // the newer request replaced the older one's slice
        settle(&mut s, 2, vec![hit("two oars")], false);
        settle(&mut s, 1, vec![hit("one boat")], false); // the older answer arrives last
        assert_eq!(s.query, "oars");
        assert_eq!(s.hits, vec![hit("two oars")]);
        assert!(!s.loading);
        // And a stale failure leaves the newer search loading, not cleared.
        let mut s = running(4, "x");
        settle(&mut s, 3, Vec::new(), false);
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
        publish_hits(&inner, state.search.request, hits, rows, false);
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

    /// A store whose one server channel holds two messages with "needle", `common` newer ones with "lantern" and, older
    /// than those, one more with "lantern" in a direct message.
    fn deep_store(common: u64) -> Arc<std::sync::Mutex<rusqlite::Connection>> {
        use crate::client::tests::{SEED_GROUP, seed_signer, seeded_community_store, send_own};
        let (store, _) = seeded_community_store();
        let dm = [9u8; 16];
        let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
        for seq in 3..5 {
            send_own(&mut core, SEED_GROUP, seq, "a needle in the server", None);
        }
        core.group_create(&dm, None, &[0x44; 16], 1, &seed_signer())
            .unwrap();
        core.group_registered(&dm, 1).unwrap();
        send_own(&mut core, dm, 5, "a lantern in the dm", None);
        drop(core);
        // Written as rows: thousands of sends would take minutes.
        let db = store.lock().unwrap();
        db.execute_batch(&format!(
            "BEGIN;
             CREATE TEMP TABLE n AS WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i+1<{common})
               SELECT i FROM n;
             INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,type,body,franking_tag)
               SELECT m.group_id,1000+i,1,1800001000+i,0,m.sender_user,m.sender_device,0,'a lantern in the server',x'00'
               FROM n, app_messages AS m WHERE m.seq=3;
             INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
               SELECT group_id,seq,sender_user,sender_device,body,' '||body FROM app_messages WHERE seq>=1000;
             DROP TABLE n;
             COMMIT;"
        ))
        .unwrap();
        drop(db);
        store
    }

    /// Three keys pressed while something else holds the core: once it is free, only the last one's search runs.
    #[tokio::test]
    async fn queued_requests_make_one_core_call_for_the_newest() {
        use crate::client::tests::{offline_inner, seeded_community_store, seeded_state};
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let search = Search {
            inner: inner.clone(),
        };
        // A search reads the groups first, which takes the lock too: these three are past that.
        let mut walks = Vec::new();
        for query in ["roo", "root", "root m"] {
            let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
            walks.push(Walk::of(&inner, request, None, query.to_owned()).await);
        }
        let core = inner.engine().core().clone();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (holds, held) = oneshot::channel();
        let holder = std::thread::spawn(move || {
            let _guard = core.lock().unwrap();
            holds.send(()).unwrap();
            released.recv().unwrap();
        });
        held.await.unwrap();
        // Each is the newest when it comes to wait for the lock, and is overtaken while it waits.
        let mut running = Vec::new();
        for mut walk in walks {
            inner.searches().claim(walk.request);
            running.push(tokio::spawn(
                async move { walk.next().await.unwrap().len() },
            ));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        release.send(()).unwrap();
        holder.join().unwrap();
        let mut found = Vec::new();
        for r in running {
            found.push(r.await.unwrap());
        }
        assert_eq!(found, [0, 0, 1]);
        assert_eq!(inner.searches().calls.load(Ordering::SeqCst), 1);
        // And through the handle: the newest one's hits are what is published.
        let answers = ["roo", "root", "root m"].map(|q| search.query(q));
        for a in answers {
            a.await.unwrap().unwrap();
        }
        let mut state = seeded_state();
        published.apply(&mut state);
        assert_eq!(state.search.query, "root m");
        assert_eq!((state.search.hits.len(), state.search.loading), (1, false));
        assert!(!state.search.going_on);
    }

    /// A word most messages hold, searched in a conversation whose one hit is older than all of them: the search goes on
    /// call after call until it finds it, with the core free in between.
    #[tokio::test]
    async fn a_search_goes_on_past_one_call_until_the_store_is_read() {
        use crate::client::tests::{offline_inner, seeded_state};
        let (inner, mut published, _dir) = offline_inner(deep_store(6_000), seeded_state());
        let dm = ChannelId([0x44; 16]);
        let search = Search {
            inner: inner.clone(),
        };
        search.query_in(dm, "lantern").await.unwrap().unwrap();
        assert!(inner.searches().calls.load(Ordering::SeqCst) >= 3);
        let mut state = seeded_state();
        published.apply(&mut state);
        let hits = &state.search.hits;
        assert_eq!(hits.iter().map(|h| h.channel).collect::<Vec<_>>(), [dm]);
        assert!(!state.search.loading);
    }

    /// The hits found so far are published while the search goes on, still as "searching".
    #[tokio::test]
    async fn hits_are_published_as_they_are_found() {
        use crate::client::tests::{SEED_CHANNEL, offline_inner, seeded_state};
        let store = deep_store(6_000);
        // One page takes a few of the newest, then goes on: all but ten of the common messages say something else.
        store
            .lock()
            .unwrap()
            .execute_batch(
                "UPDATE app_search_rows SET terms=' a candle in the server' WHERE seq BETWEEN 1000 AND 6989",
            )
            .unwrap();
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let search = Search {
            inner: inner.clone(),
        };
        search.query("lantern").await.unwrap().unwrap();
        let mut seen = Vec::new();
        let mut state = seeded_state();
        published.apply_each(&mut state, |s| {
            seen.push((s.search.hits.len(), s.search.loading));
        });
        assert_eq!(seen, [(0, true), (10, true), (11, false)]);
        assert_eq!(state.search.hits[0].channel, ChannelId(SEED_CHANNEL));
    }

    /// A search that a newer one overtook between two of its calls asks the core nothing more and publishes nothing.
    #[tokio::test]
    async fn a_superseded_search_stops_going_on() {
        use crate::client::tests::{offline_inner, seeded_state};
        let (inner, mut published, _dir) = offline_inner(deep_store(6_000), seeded_state());
        let request = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
        inner.searches().claim(request);
        let dm = Some(ChannelId([0x44; 16]));
        let mut walk = Walk::of(&inner, request, dm, "lantern".into()).await;
        assert!(walk.next().await.unwrap().is_empty());
        assert!(!walk.ended, "there is more to read");
        inner
            .searches()
            .claim(NEXT_REQUEST.fetch_add(1, Ordering::SeqCst));
        assert!(walk.next().await.unwrap().is_empty());
        assert!(walk.ended);
        assert_eq!(inner.searches().calls.load(Ordering::SeqCst), 1);
        publish_found(&inner, request, Vec::new(), false).await;
        let mut state = seeded_state();
        published.apply_each(&mut state, |_| panic!("nothing is published"));
    }

    /// A store that fails is an error for the caller; a query the core refuses is only a search that finds nothing.
    #[tokio::test]
    async fn a_failing_store_is_an_error_and_a_refused_query_is_not() {
        use crate::client::tests::{offline_inner, seeded_community_store, seeded_state};
        let (store, _) = seeded_community_store();
        let (inner, _published, _dir) = offline_inner(store.clone(), seeded_state());
        let refused = find(&inner, None, "a b c d e f g h i").await;
        assert!(refused.unwrap().is_empty());
        let broken = "DROP TABLE app_search_rows";
        store.lock().unwrap().execute_batch(broken).unwrap();
        assert!(find(&inner, None, "root").await.is_err());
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
