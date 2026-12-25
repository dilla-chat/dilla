//! Local search over displayable folded text.

use super::error::E_CORE_INPUT;
use super::{ClientCore, ClientError};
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
            c.execute("INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(group_id,seq) DO UPDATE SET user_id=excluded.user_id,device_id=excluded.device_id,body=excluded.body,terms=excluded.terms",params![group_id.as_slice(),seq as i64,user.as_slice(),device.as_slice(),body,terms])?;
            return Ok(());
        }
    }
    c.execute(
        "DELETE FROM app_search_rows WHERE group_id=?1 AND seq=?2",
        params![group_id.as_slice(), seq as i64],
    )?;
    Ok(())
}

/// Above this many full-text matches a search reads the messages newest first and stops at a full page; at or below it,
/// it reads the matches and sorts them. A rare word would walk the whole store for a few hits, and a common one would
/// read and sort half of it for a page.
const SORTED_MATCHES: i64 = 2_000;

/// How a search reaches its rows ([`search_sql`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reach {
    /// Every full-text match, then sorted: few matches.
    Matches,
    /// The messages newest first (`app_messages_by_recency`), each looked up among the full-text matches.
    Recency,
    /// The messages newest first, each row's terms compared: a SQLite without FTS5.
    Terms,
}

/// One page of matches, newest first. Every condition a hit must meet is here, before the limit, so a page is full
/// unless the matches are exhausted.
///
/// `?1` the full-text query, `?2` and `?3` the scope, `?4` to `?6` the cursor when there is one, `?7` the limit; then the
/// `groups` allowed, when they are named, and the `terms` of [`Reach::Terms`]. `CROSS JOIN` fixes the order the tables
/// are read in, and a unary `+` keeps a condition from choosing an index: the planner has no statistics to choose by.
fn search_sql(reach: Reach, cursor: bool, groups: Option<usize>, terms: usize) -> String {
    let mut sql = String::from("SELECT r.group_id,r.seq,r.body,m.recv_ts,m.sender_user FROM ");
    sql.push_str(match reach {
        Reach::Matches => {
            "app_search AS f CROSS JOIN app_search_rows AS r ON r.rowid=f.rowid \
             CROSS JOIN app_messages AS m ON m.group_id=r.group_id AND m.seq=r.seq "
        }
        Reach::Recency | Reach::Terms => {
            "app_messages AS m INDEXED BY app_messages_by_recency \
             CROSS JOIN app_search_rows AS r ON r.group_id=m.group_id AND r.seq=m.seq "
        }
    });
    sql.push_str(
        "CROSS JOIN app_groups AS g ON g.group_id=r.group_id \
         WHERE m.status=0 AND m.type=0 AND m.sender_user=r.user_id AND m.sender_device=r.device_id \
         AND g.state<>4 AND (?2=2 OR (?2=0 AND g.target_id=?3) OR (?2=1 AND g.community_id=?3)) ",
    );
    match reach {
        Reach::Matches => sql.push_str("AND app_search MATCH ?1 "),
        Reach::Recency => sql
            .push_str("AND +r.rowid IN (SELECT rowid FROM app_search WHERE app_search MATCH ?1) "),
        Reach::Terms => {}
    }
    if cursor {
        sql.push_str("AND (m.recv_ts,m.group_id,m.seq)<(?4,?5,?6) ");
    }
    let mut next = 8;
    let mut param = || {
        next += 1;
        format!("?{}", next - 1)
    };
    if let Some(n) = groups {
        let list: Vec<String> = (0..n).map(|_| param()).collect();
        sql.push_str(&format!("AND +m.group_id IN ({}) ", list.join(",")));
    }
    if reach == Reach::Terms {
        for _ in 0..terms {
            sql.push_str(&format!(
                "AND r.terms LIKE '% ' || {} || '%' ESCAPE '\\' ",
                param()
            ));
        }
    }
    sql.push_str("ORDER BY m.recv_ts DESC,m.group_id DESC,m.seq DESC LIMIT ?7");
    sql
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

impl ClientCore {
    /// The messages this device holds whose shown text has every term of `query` as a word's prefix, newest received
    /// first: `[more, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`.
    ///
    /// `scope_kind` 0 searches the channel `scope_id`, 1 the community `scope_id`, 2 everything. `before` continues after
    /// a hit, as its `(recv_ts, group, seq)`; messages of one second order by group, then seq. `more` is 1 exactly when
    /// a match is left after this page of `limit` (1 to 50), else 0.
    pub fn search(
        &self,
        scope_kind: u8,
        scope_id: Option<&[u8; 16]>,
        query: &str,
        before: Option<(u64, [u8; 16], u64)>,
        limit: u32,
    ) -> Result<Vec<u8>, ClientError> {
        self.search_within(scope_kind, scope_id, None, query, before, limit)
    }

    /// [`Self::search`] over the named groups of the scope only. A caller that may not show every group (one whose
    /// removals it has not read yet) names those it may, so the others' matches take no place on a page.
    pub fn search_within(
        &self,
        scope_kind: u8,
        scope_id: Option<&[u8; 16]>,
        groups: Option<&[[u8; 16]]>,
        query: &str,
        before: Option<(u64, [u8; 16], u64)>,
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
        let matching = terms
            .iter()
            .map(|t| format!("{t}*"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let mut found: Vec<Match> = self.read(|c| {
            // No group may be searched: nothing is found (and `IN ()` has no plan that reads by recency).
            if groups.is_some_and(<[_]>::is_empty) {
                return Ok(Vec::new());
            }
            let fts: Option<Vec<u8>> = c
                .query_row("SELECT v FROM app_meta WHERE k='search_fts5'", [], |r| {
                    r.get(0)
                })
                .optional()?;
            let reach = if fts.as_deref() == Some(&[1]) {
                let matches: i64 = c.query_row(
                    "SELECT count(*) FROM (SELECT 1 FROM app_search WHERE app_search MATCH ?1 LIMIT ?2)",
                    params![matching, SORTED_MATCHES + 1],
                    |r| r.get(0),
                )?;
                if matches > SORTED_MATCHES {
                    Reach::Recency
                } else {
                    Reach::Matches
                }
            } else {
                Reach::Terms
            };
            let mut args = vec![
                Value::Text(matching.clone()),
                Value::Integer(i64::from(scope_kind)),
                scope_id.map_or(Value::Null, |id| Value::Blob(id.to_vec())),
                before.map_or(Value::Null, |b| Value::Integer(b.0 as i64)),
                before.map_or(Value::Null, |b| Value::Blob(b.1.to_vec())),
                before.map_or(Value::Null, |b| Value::Integer(b.2 as i64)),
                // One more than the page, to know whether another page holds a hit.
                Value::Integer(i64::from(limit) + 1),
            ];
            args.extend(groups.into_iter().flatten().map(|g| Value::Blob(g.to_vec())));
            if reach == Reach::Terms {
                args.extend(terms.iter().map(|t| Value::Text(escape_like(t))));
            }
            let sql = search_sql(reach, before.is_some(), groups.map(<[_]>::len), terms.len());
            let mut stmt = c.prepare(&sql)?;
            let mut found = stmt
                .query_map(params_from_iter(args.iter()), |r| {
                    Ok(Match {
                        group: r.get(0)?,
                        seq: r.get::<_, i64>(1)? as u64,
                        body: r.get(2)?,
                        recv_ts: r.get::<_, i64>(3)? as u64,
                        author: r.get(4)?,
                        thread_root: None,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            // Each hit with its thread root when it shows in a thread (fix round 1, M3).
            for hit in found.iter_mut().take(limit as usize) {
                hit.thread_root = super::messages::shown_thread_root(c, &hit.group, hit.seq)?;
            }
            Ok(found)
        })?;
        let more = found.len() > limit as usize;
        found.truncate(limit as usize);
        let mut e = Encoder::new();
        e.array(2).uint(u64::from(more)).array(found.len());
        for hit in found {
            let snippet: String = hit.body.chars().take(160).collect();
            e.array(6)
                .bytes(&hit.group)
                .uint(hit.seq)
                .text(&snippet)
                .uint(hit.recv_ts)
                .opt_bytes(hit.thread_root.as_ref().map(|t| t.as_slice()))
                .bytes(&hit.author);
        }
        Ok(e.into_vec())
    }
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

    /// No search sorts or scans the search rows of the whole store: few matches are read by their index and only they
    /// are sorted; many matches, and a store without FTS5, read the messages newest first and stop at a full page.
    #[test]
    fn a_search_never_sorts_the_whole_store() {
        let db = rusqlite::Connection::open_in_memory().expect("db");
        super::super::schema::migrate_conn(&db).expect("schema");
        for cursor in [false, true] {
            for groups in [None, Some(1), Some(3)] {
                let few = plan(&db, &search_sql(Reach::Matches, cursor, groups, 2));
                assert!(few[0].contains("SCAN f VIRTUAL TABLE INDEX"), "{few:?}");
                assert!(
                    few[1].contains("SEARCH r USING INTEGER PRIMARY KEY"),
                    "{few:?}"
                );
                for reach in [Reach::Recency, Reach::Terms] {
                    let many = plan(&db, &search_sql(reach, cursor, groups, 2));
                    assert!(many[0].contains("app_messages_by_recency"), "{many:?}");
                    if cursor {
                        assert!(
                            many[0].starts_with("SEARCH m"),
                            "seeks the cursor: {many:?}"
                        );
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
