//! Local search over displayable folded text.

use super::error::E_CORE_INPUT;
use super::search_refill::has_index;
use super::{ClientCore, ClientError, SNIPPET_CHARS, excerpt};
use crate::cbor::Encoder;
use crate::mls::StorageError;
use rusqlite::{OptionalExtension, params, params_from_iter, types::Value};

fn normal_char(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ǟ' | 'ǻ' | 'ȁ' | 'ȃ' | 'ȧ'
        | 'ḁ' | 'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => {
            'a'
        }
        'ḃ' | 'ḅ' | 'ḇ' => 'b',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'ḉ' => 'c',
        'ď' | 'ḋ' | 'ḍ' | 'ḏ' | 'ḑ' | 'ḓ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ȩ' | 'ḕ' | 'ḗ' | 'ḙ'
        | 'ḛ' | 'ḝ' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => 'e',
        'ḟ' => 'f',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' | 'ǧ' | 'ǵ' | 'ḡ' => 'g',
        'ĥ' | 'ȟ' | 'ḣ' | 'ḥ' | 'ḧ' | 'ḩ' | 'ḫ' | 'ẖ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ǐ' | 'ȉ' | 'ȋ' | 'ḭ' | 'ḯ' | 'ỉ' | 'ị' => {
            'i'
        }
        'ĵ' | 'ǰ' => 'j',
        'ķ' | 'ǩ' | 'ḱ' | 'ḳ' | 'ḵ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ḷ' | 'ḹ' | 'ḻ' | 'ḽ' => 'l',
        'ḿ' | 'ṁ' | 'ṃ' => 'm',
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ǹ' | 'ṅ' | 'ṇ' | 'ṉ' | 'ṋ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ǫ' | 'ǭ' | 'ȍ' | 'ȏ' | 'ȫ'
        | 'ȭ' | 'ȯ' | 'ȱ' | 'ṍ' | 'ṏ' | 'ṑ' | 'ṓ' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ'
        | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => 'o',
        'ṕ' | 'ṗ' => 'p',
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' | 'ṙ' | 'ṛ' | 'ṝ' | 'ṟ' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ſ' | 'ș' | 'ṡ' | 'ṣ' | 'ṥ' | 'ṧ' | 'ṩ' | 'ẛ' => {
            's'
        }
        'ţ' | 'ť' | 'ț' | 'ṫ' | 'ṭ' | 'ṯ' | 'ṱ' | 'ẗ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ǖ' | 'ǘ' | 'ǚ'
        | 'ǜ' | 'ȕ' | 'ȗ' | 'ṳ' | 'ṵ' | 'ṷ' | 'ṹ' | 'ṻ' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ'
        | 'ự' => 'u',
        'ṽ' | 'ṿ' => 'v',
        'ŵ' | 'ẁ' | 'ẃ' | 'ẅ' | 'ẇ' | 'ẉ' | 'ẘ' => 'w',
        'ẋ' | 'ẍ' => 'x',
        'ý' | 'ÿ' | 'ŷ' | 'ȳ' | 'ẏ' | 'ẙ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
        'ź' | 'ż' | 'ž' | 'ẑ' | 'ẓ' | 'ẕ' => 'z',
        other => other,
    }
}

fn tokenize(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut term = String::new();
    for ch in input.chars().flat_map(char::to_lowercase) {
        if matches!(ch, '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
        {
            continue;
        }
        let ch = normal_char(ch);
        if ch.is_alphanumeric() {
            term.push(ch);
        } else if !term.is_empty() {
            out.push(core::mem::take(&mut term));
        }
    }
    if !term.is_empty() {
        out.push(term);
    }
    out
}

/// Quotes SQL LIKE wildcards in a normalized token.
pub(super) fn escape_like(term: &str) -> String {
    let mut out = String::new();
    for ch in term.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn parse_query(query: &str) -> Result<Vec<String>, ClientError> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(ClientError::new(
            E_CORE_INPUT,
            "query must be 1..=128 bytes",
        ));
    }
    let terms = tokenize(trimmed);
    if terms.is_empty() || terms.len() > 8 {
        return Err(ClientError::new(
            E_CORE_INPUT,
            "query must have 1..=8 terms",
        ));
    }
    Ok(terms)
}

/// Refresh the auxiliary row from the current folded target inside its write unit.
pub(super) fn index_fold(
    c: &rusqlite::Connection,
    group_id: &[u8; 16],
    seq: u64,
) -> Result<(), StorageError> {
    type IndexedMessage = (i64, Option<i64>, String, Option<[u8; 16]>, Option<[u8; 16]>);
    let row:Option<IndexedMessage>=c.query_row(
        "SELECT status,type,COALESCE(edit_body,body),sender_user,sender_device FROM app_messages WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(),seq as i64],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
    if let Some((0, Some(0), body, Some(user), Some(device))) = row
        && !body.is_empty()
    {
        let terms = tokenize(&body);
        if !terms.is_empty() {
            let terms = format!(" {}", terms.join(" "));
            // A row that says the same already is left alone: a reaction folds the message again, and changes no word.
            c.execute("INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(group_id,seq) DO UPDATE SET user_id=excluded.user_id,device_id=excluded.device_id,body=excluded.body,terms=excluded.terms \
                WHERE body<>excluded.body OR user_id<>excluded.user_id OR device_id<>excluded.device_id",params![group_id.as_slice(),seq as i64,user.as_slice(),device.as_slice(),body,terms])?;
            return Ok(());
        }
    }
    c.execute(
        "DELETE FROM app_search_rows WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    Ok(())
}

/// Empties the full-text index of a store that has no search row left. The index only marks what is deleted from it: the
/// words stay in its pages until it happens to merge them.
pub(super) fn drop_words(c: &rusqlite::Connection) -> Result<(), StorageError> {
    if holds_words(c)? {
        c.execute(
            "INSERT INTO app_search(app_search) VALUES('delete-all')",
            [],
        )?;
    }
    Ok(())
}

pub(super) fn holds_words(c: &rusqlite::Connection) -> Result<bool, StorageError> {
    let indexed: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='app_search_data')",
        [],
        |r| r.get(0),
    )?;
    // Ids up to 10 are the index's own two records (its averages and its structure); every page of words is above them.
    Ok(indexed
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM app_search_data WHERE id>10)",
            [],
            |r| r.get(0),
        )?)
}

/// Up to this many occurrences of its rarest word, a search reads that word's matches and sorts them; above it, it reads
/// the messages newest first. A rare word would walk the whole store for a few hits. A commoner one's matches lie all
/// over the store, each a read of its own: 1 000 of them held the lock 0.3 s in a store not yet in memory.
const SORTED_MATCHES: i64 = 250;

/// How many messages one call reads newest first before it answers with what it has and where to go on: the store's lock
/// is held for the whole call, and every other reader and writer waits for it. In an encrypted store of 1 000 000
/// messages a call takes 2 to 3 ms, and up to 25 ms when the store is not in memory yet; a larger number makes a whole
/// search no faster.
const WALKED_ROWS: i64 = 2_500;

/// The full-text index's occurrences, one row each and by word. Counting them stops at a limit; the index's own `MATCH`
/// of a word's prefix collects every match before it answers the first (0.9 s for one letter in 1 000 000 messages).
/// It lives in this connection's `temp` schema and stores nothing.
const OCCURRENCES: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS temp.app_search_occurrences \
    USING fts5vocab('main','app_search','instance')";

/// How a search reaches its rows ([`search_sql`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reach {
    /// The rarest word's full-text matches, then sorted.
    Matches,
    /// The messages newest first (`app_messages_by_recency`), to the end of the store or, when `bounded`, to a last one.
    Recency { bounded: bool },
    /// The one message named, to see whether it is still a hit.
    Named,
}

/// One page of matches, newest first. Every condition a hit must meet is here, before the limit, so stale rows and other
/// groups' matches take no place on a page.
///
/// `?1` the rarest word for `MATCH`, `?2` and `?3` the scope, `?4` to `?6` the cursor when there is one, `?7` the limit,
/// `?8` to `?10` the last message to read when bounded, or the message named; then the `terms`, and the `groups` allowed when they are named.
/// `CROSS JOIN` fixes the order the tables are read in, and a unary `+` keeps a condition from choosing an index: the
/// planner has no statistics to choose by.
fn search_sql(reach: Reach, cursor: bool, groups: Option<usize>, terms: usize) -> String {
    // The walk reads `w` from its index alone, and the message itself only once the words match.
    let (from, at) = match reach {
        Reach::Matches => (
            "app_search AS f CROSS JOIN app_search_rows AS r ON r.rowid=f.rowid ",
            "m",
        ),
        Reach::Recency { .. } => (
            "app_messages AS w INDEXED BY app_messages_by_recency \
             CROSS JOIN app_search_rows AS r ON r.group_id=w.group_id AND r.seq=w.seq ",
            "w",
        ),
        Reach::Named => ("app_search_rows AS r ", "m"),
    };
    let mut sql = format!(
        "SELECT r.group_id,r.seq,r.body,m.recv_ts,m.sender_user FROM {from}\
         CROSS JOIN app_messages AS m ON m.group_id=r.group_id AND m.seq=r.seq \
         CROSS JOIN app_groups AS g ON g.group_id=r.group_id \
         WHERE m.status=0 AND m.type=0 AND m.sender_user=r.user_id AND m.sender_device=r.device_id \
         AND m.sender_user NOT IN (SELECT user_id FROM app_blocked_effective) \
         AND g.state<>4 AND (?2=2 OR (?2=0 AND g.target_id=?3) OR (?2=1 AND g.community_id=?3)) "
    );
    match reach {
        Reach::Matches => sql.push_str("AND app_search MATCH ?1 "),
        Reach::Recency { bounded } => {
            sql.push_str("AND w.type=0 AND w.status=0 ");
            if bounded {
                sql.push_str("AND (w.recv_ts,w.group_id,w.seq)>=(?8,?9,?10) ");
            }
        }
        Reach::Named => sql.push_str("AND r.group_id=?9 AND r.seq=?10 "),
    }
    if cursor {
        sql.push_str(&format!(
            "AND ({at}.recv_ts,{at}.group_id,{at}.seq)<(?4,?5,?6) "
        ));
    }
    for i in 0..terms {
        let term = 11 + i;
        sql.push_str(&format!(
            "AND r.terms LIKE '% ' || ?{term} || '%' ESCAPE '\\' "
        ));
    }
    if let Some(n) = groups {
        let first = 11 + terms;
        let list: Vec<String> = (first..first + n).map(|p| format!("?{p}")).collect();
        sql.push_str(&format!("AND +{at}.group_id IN ({}) ", list.join(",")));
    }
    sql.push_str(&format!(
        "ORDER BY {at}.recv_ts DESC,{at}.group_id DESC,{at}.seq DESC LIMIT ?7"
    ));
    sql
}

/// The word of `terms` to read by its matches: the one with the fewest occurrences, when they are few enough to sort
/// ([`SORTED_MATCHES`]). `None`: every word is common or its number is not known, or this SQLite has no FTS5.
///
/// The index splits some words that are one here: at the vowel signs of Thai, Hindi and other scripts. None of its words
/// starts as such a one does, so 0 is counted, and yet `MATCH`, which splits the word the same way, reads every message
/// with its parts. A word not in ASCII is known to be rare only when it is counted at least once.
fn rare_term<'t>(
    c: &rusqlite::Connection,
    terms: &'t [String],
) -> Result<Option<&'t String>, StorageError> {
    if !has_index(c)? {
        return Ok(None);
    }
    c.execute_batch(OCCURRENCES)?;
    // Every word that starts with ?1 sorts before ?1 and the last character there is.
    let mut count = c.prepare_cached(
        "SELECT count(*) FROM (SELECT 1 FROM temp.app_search_occurrences \
         WHERE term>=?1 AND term<?1||char(0x10ffff) LIMIT ?2)",
    )?;
    let mut rarest = None;
    let mut fewest = SORTED_MATCHES + 1;
    for term in terms {
        let n: i64 = count.query_row(params![term, fewest], |r| r.get(0))?;
        if n == 0 && !term.is_ascii() {
            continue;
        }
        if n < fewest {
            (rarest, fewest) = (Some(term), n);
        }
    }
    Ok(rarest)
}

/// The last message a walk of [`WALKED_ROWS`] from `before` on reads; `None` when the store ends first.
fn walk_end(
    c: &rusqlite::Connection,
    before: Option<Place>,
) -> Result<Option<Place>, StorageError> {
    let cursor = if before.is_some() {
        "AND (recv_ts,group_id,seq)<(?2,?3,?4) "
    } else {
        ""
    };
    let sql = format!(
        "SELECT recv_ts,group_id,seq FROM app_messages INDEXED BY app_messages_by_recency \
         WHERE type=0 AND status=0 {cursor}ORDER BY recv_ts DESC,group_id DESC,seq DESC LIMIT 1 OFFSET ?1"
    );
    let mut args = vec![Value::Integer(WALKED_ROWS - 1)];
    if before.is_some() {
        args.extend(place_args(before));
    }
    Ok(c.query_row(&sql, params_from_iter(args), |r| {
        Ok((
            r.get::<_, i64>(0)? as u64,
            r.get(1)?,
            r.get::<_, i64>(2)? as u64,
        ))
    })
    .optional()?)
}

/// A place as three parameters, NULL without one.
fn place_args(place: Option<Place>) -> [Value; 3] {
    place.map_or(
        [Value::Null, Value::Null, Value::Null],
        |(ts, group, seq)| {
            [
                Value::Integer(ts as i64),
                Value::Blob(group.to_vec()),
                Value::Integer(seq as i64),
            ]
        },
    )
}

/// A match, as the statement answers it, and the thread root it shows under.
struct Match {
    group: [u8; 16],
    seq: u64,
    body: String,
    recv_ts: u64,
    author: [u8; 16],
    thread_root: Option<[u8; 16]>,
}

impl Match {
    /// A row of [`search_sql`]; its thread root is read apart.
    fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            group: r.get(0)?,
            seq: r.get::<_, i64>(1)? as u64,
            body: r.get(2)?,
            recv_ts: r.get::<_, i64>(3)? as u64,
            author: r.get(4)?,
            thread_root: None,
        })
    }
}

/// A message's place in the order of a search: `(recv_ts, group, seq)`.
type Place = (u64, [u8; 16], u64);

impl ClientCore {
    /// A page of the messages this device holds whose shown text has every term of `query` as a word's prefix, newest
    /// received first: `[next|null, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`.
    ///
    /// `scope_kind` 0 searches the channel `scope_id`, 1 the community `scope_id`, 2 everything; with `groups`, only
    /// those of them. A caller that may not show every group (one whose removals it has not read yet) names those it
    /// may, so the others' matches take no place on a page. The text of a blocked person is not found.
    ///
    /// One call reads a bounded part of the store ([`WALKED_ROWS`]), so a page may hold fewer than `limit` (1 to 50)
    /// hits, or none, though more follow. `next` is where the search goes on, null once nothing is left: passed as
    /// `before`, the next page starts after it. It is a message's `(recv_ts, group, seq)`; messages of one second order
    /// by group, then seq.
    pub fn search(
        &self,
        scope_kind: u8,
        scope_id: Option<&[u8; 16]>,
        groups: Option<&[[u8; 16]]>,
        query: &str,
        before: Option<Place>,
        limit: u32,
    ) -> Result<Vec<u8>, ClientError> {
        if !matches!(
            (scope_kind, scope_id),
            (0, Some(_)) | (1, Some(_)) | (2, None)
        ) || !(1..=50).contains(&limit)
        {
            return Err(ClientError::new(
                E_CORE_INPUT,
                "invalid search scope or limit",
            ));
        }
        let terms = parse_query(query)?;
        let (mut found, end): (Vec<Match>, Option<Place>) = self.read(|c| {
            // No group may be searched: nothing is found.
            if groups.is_some_and(<[_]>::is_empty) {
                return Ok((Vec::new(), None));
            }
            let rare = rare_term(c, &terms)?;
            let (reach, end) = if rare.is_some() {
                (Reach::Matches, None)
            } else {
                let end = walk_end(c, before)?;
                let bounded = end.is_some();
                (Reach::Recency { bounded }, end)
            };
            let mut args = vec![
                rare.map_or(Value::Null, |t| Value::Text(format!("{t}*"))),
                Value::Integer(i64::from(scope_kind)),
                scope_id.map_or(Value::Null, |id| Value::Blob(id.to_vec())),
            ];
            args.extend(place_args(before));
            // One more than the page, to know whether another page holds a hit.
            args.push(Value::Integer(i64::from(limit) + 1));
            args.extend(place_args(end));
            args.extend(terms.iter().map(|t| Value::Text(escape_like(t))));
            args.extend(
                groups
                    .into_iter()
                    .flatten()
                    .map(|g| Value::Blob(g.to_vec())),
            );
            let sql = search_sql(reach, before.is_some(), groups.map(<[_]>::len), terms.len());
            let mut stmt = c.prepare(&sql)?;
            let mut found = stmt
                .query_map(params_from_iter(args.iter()), Match::read)?
                .collect::<Result<Vec<_>, _>>()?;
            // Each hit with its thread root when it shows in a thread (fix round 1, M3).
            for hit in found.iter_mut().take(limit as usize) {
                hit.thread_root = super::messages::shown_thread_root(c, &hit.group, hit.seq)?;
            }
            Ok((found, end))
        })?;
        // A full page goes on after its last hit; a short one where the walk ended, when it did not reach the store's end.
        let next = if found.len() > limit as usize {
            found.truncate(limit as usize);
            found.last().map(|h| (h.recv_ts, h.group, h.seq))
        } else {
            end
        };
        Ok(encode_page(next, &found))
    }

    /// Those of `messages`, by `(group, seq)`, that [`Self::search`] would still find for `query`, as they are now: the
    /// same page, in the order given, its `next` null. One that was removed, deleted or purged, whose text was edited to
    /// one without the words, or whose author was blocked since is left out. At most 50 messages, each read by its key.
    pub fn search_again(
        &self,
        query: &str,
        messages: &[([u8; 16], u64)],
    ) -> Result<Vec<u8>, ClientError> {
        if messages.len() > 50 {
            return Err(ClientError::new(E_CORE_INPUT, "at most 50 messages"));
        }
        let terms = parse_query(query)?;
        let found: Vec<Match> = self.read(|c| {
            let mut stmt = c.prepare(&search_sql(Reach::Named, false, None, terms.len()))?;
            let mut found = Vec::with_capacity(messages.len());
            for (group, seq) in messages {
                let mut args = vec![Value::Null, Value::Integer(2), Value::Null];
                args.extend(place_args(None));
                args.push(Value::Integer(1));
                args.extend(place_args(Some((0, *group, *seq))));
                args.extend(terms.iter().map(|t| Value::Text(escape_like(t))));
                let hit = stmt
                    .query_row(params_from_iter(args), Match::read)
                    .optional()?;
                if let Some(mut hit) = hit {
                    hit.thread_root = super::messages::shown_thread_root(c, group, *seq)?;
                    found.push(hit);
                }
            }
            Ok(found)
        })?;
        Ok(encode_page(None, &found))
    }
}

/// `[next|null, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`.
fn encode_page(next: Option<Place>, found: &[Match]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(2);
    match next {
        Some((ts, group, seq)) => e.array(3).uint(ts).bytes(&group).uint(seq),
        None => e.null(),
    };
    e.array(found.len());
    for hit in found {
        let snippet = excerpt(&hit.body, SNIPPET_CHARS);
        e.array(6)
            .bytes(&hit.group)
            .uint(hit.seq)
            .text(&snippet)
            .uint(hit.recv_ts)
            .opt_bytes(hit.thread_root.as_ref().map(|t| t.as_slice()))
            .bytes(&hit.author);
    }
    e.into_vec()
}

#[cfg(test)]
mod tests {
    use super::{Reach, escape_like, search_sql};

    #[test]
    fn like_wildcards_and_escape_character_are_quoted() {
        assert_eq!(escape_like("plain"), "plain");
        assert_eq!(escape_like("a%b_c\\d"), "a\\%b\\_c\\\\d");
    }

    /// The plan's lines; the statement's parameters stay unbound (NULL).
    fn plan(db: &rusqlite::Connection, sql: &str) -> Vec<String> {
        let mut stmt = db
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("prepares");
        let mut rows = stmt.raw_query();
        let mut out = Vec::new();
        while let Some(row) = rows.next().expect("plan row") {
            out.push(row.get(3).expect("plan text"));
        }
        out
    }

    /// No search sorts or scans the search rows of the whole store: a rare word's matches are read by their index and only
    /// they are sorted; with common words only, and in a store without FTS5, the messages are read newest first, from
    /// the cursor on, and never sorted.
    #[test]
    fn a_search_never_sorts_the_whole_store() {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        super::super::schema::migrate_conn(&db).expect("schema");
        let named = plan(&db, &search_sql(Reach::Named, false, None, 2));
        assert!(named[0].starts_with("SEARCH r "), "{named:?}");
        for cursor in [false, true] {
            for groups in [None, Some(1), Some(3)] {
                let few = plan(&db, &search_sql(Reach::Matches, cursor, groups, 2));
                assert!(few[0].contains("SCAN f VIRTUAL TABLE INDEX"), "{few:?}");
                assert!(
                    few[1].contains("SEARCH r USING INTEGER PRIMARY KEY"),
                    "{few:?}"
                );
                for bounded in [false, true] {
                    let reach = Reach::Recency { bounded };
                    let many = plan(&db, &search_sql(reach, cursor, groups, 2));
                    assert!(
                        many[0].contains("USING COVERING INDEX app_messages_by_recency"),
                        "{many:?}"
                    );
                    if cursor || bounded {
                        assert!(many[0].starts_with("SEARCH w"), "seeks: {many:?}");
                    }
                    assert!(many[1].starts_with("SEARCH r "), "{many:?}");
                    assert!(
                        !many.iter().any(|l| l.contains("ORDER BY")),
                        "no sort: {many:?}"
                    );
                }
            }
        }
    }
}
