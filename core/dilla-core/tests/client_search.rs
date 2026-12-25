#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;
use dilla_core::cbor::decode_strict;

/// One decoded hit.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    group: [u8; 16],
    seq: u64,
    snippet: String,
    ts: u64,
    thread_root: Option<[u8; 16]>,
    author: [u8; 16],
}

/// A search answer: `[more, [[group, seq, snippet, recv_ts, thread_root|null, author]]]`.
fn page(bytes: &[u8]) -> (bool, Vec<Hit>) {
    decode_strict(bytes, |d| {
        d.array(2)?;
        let more = d.uint()? == 1;
        let n = d.array_len()?;
        let mut out = Vec::new();
        for _ in 0..n {
            d.array(6)?;
            out.push(Hit {
                group: d.bytes_exact::<16>()?,
                seq: d.uint()?,
                snippet: d.text()?.to_owned(),
                ts: d.uint()?,
                thread_root: d.opt_bytes_exact::<16>()?,
                author: d.bytes_exact::<16>()?,
            });
        }
        Ok((more, out))
    })
    .expect("search CBOR")
}

fn hits(bytes: &[u8]) -> Vec<([u8; 16], u64, String)> {
    page(bytes)
        .1
        .into_iter()
        .map(|h| (h.group, h.seq, h.snippet))
        .collect()
}

#[test]
fn folded_search_is_prefix_unicode_bounded_and_removes_deleted_text() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "naïve lantern", NOW + 1);
    let found = hits(
        &alice
            .core
            .search(2, None, "naive lan", None, 50)
            .expect("search"),
    );
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0, found[0].1), (GROUP, seq));
    assert!(found[0].2.contains("naïve lantern"));
    alice.core.message_deleted(&GROUP, seq).expect("delete");
    assert!(
        hits(
            &alice
                .core
                .search(2, None, "naive lan", None, 50)
                .expect("search")
        )
        .is_empty()
    );
}

#[test]
fn search_rejects_unbounded_inputs() {
    let (_, _, alice, _) = alice_and_bob();
    let cases = [
        (2, None, "", 10),
        (2, None, "x", 0),
        (2, None, "x", 51),
        (0, None, "x", 10),
        (2, Some(&GROUP), "x", 10),
    ];
    for (kind, scope, query, limit) in cases {
        assert_eq!(
            code(alice.core.search(kind, scope, query, None, limit)),
            "E_CORE_INPUT"
        );
    }
    assert_eq!(
        code(alice.core.search(2, None, &"q".repeat(129), None, 10)),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(alice.core.search(2, None, "a b c d e f g h i", None, 10)),
        "E_CORE_INPUT"
    );
}

#[test]
fn punctuation_is_tokenized_without_matching_an_unrelated_word() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    alice.send(&mut relay, &GROUP, "literal percent_%\\word", NOW + 1);
    alice.send(&mut relay, &GROUP, "different percentABCword", NOW + 2);
    let result = hits(
        &alice
            .core
            .search(2, None, "percent_%\\word", None, 50)
            .expect("search"),
    );
    assert_eq!(result.len(), 1);
    assert!(result[0].2.contains("percent_%\\word"));
}

#[test]
fn fts_and_like_agree_on_non_decomposing_letters_and_combining_marks() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "smørrebrød straße cafe\u{301}", NOW + 1);
    let queries = ["smør", "straße", "café", "cafe\u{301}", "smor", "stras"];
    let mut outcomes = Vec::new();
    for enabled in [1_u8, 0] {
        alice
            .probe
            .lock()
            .expect("db")
            .execute(
                "UPDATE app_meta SET v=?1 WHERE k='search_fts5'",
                rusqlite::params![vec![enabled]],
            )
            .expect("select search path");
        let results = queries.map(|query| {
            let found = hits(&alice.core.search(2, None, query, None, 50).expect("search"));
            found.iter().map(|hit| hit.1).collect::<Vec<_>>()
        });
        outcomes.push(results);
    }
    assert_eq!(
        outcomes[0], outcomes[1],
        "FTS and LIKE must return the same rows"
    );
    assert_eq!(
        outcomes[0],
        [vec![seq], vec![seq], vec![seq], vec![seq], vec![], vec![]]
    );
}

#[test]
fn fts_and_like_match_dotted_e_with_plain_prefix() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "ėclair lantern", NOW + 1);
    for enabled in [1_u8, 0] {
        alice
            .probe
            .lock()
            .expect("db")
            .execute(
                "UPDATE app_meta SET v=?1 WHERE k='search_fts5'",
                rusqlite::params![vec![enabled]],
            )
            .expect("select search path");
        let found = hits(&alice.core.search(2, None, "ecl", None, 50).expect("search"));
        assert_eq!(
            found.iter().map(|hit| hit.1).collect::<Vec<_>>(),
            vec![seq],
            "capability {enabled}"
        );
    }
}

#[test]
fn fts_contract_and_fallback_match_unicode_prefixes() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "zebra ḑelta", NOW + 1);
    let sql: String = alice
        .probe
        .lock()
        .unwrap()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='app_search'",
            [],
            |r| r.get(0),
        )
        .expect("specified contentless FTS table");
    assert!(sql.contains("content=''"));
    assert!(sql.contains("unicode61 remove_diacritics 2"));
    for enabled in [1_u8, 0] {
        alice
            .probe
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_meta SET v=?1 WHERE k='search_fts5'",
                rusqlite::params![vec![enabled]],
            )
            .unwrap();
        for query in ["zeb", "del"] {
            let found = hits(&alice.core.search(2, None, query, None, 50).unwrap());
            assert_eq!(
                found.iter().map(|row| row.1).collect::<Vec<_>>(),
                vec![seq],
                "capability {enabled}, query {query}"
            );
        }
    }
}

#[test]
fn fallback_covers_extended_latin_diacritics_like_unicode61() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "ṿiolet ǖnity ắlpha", NOW + 1);
    for enabled in [1_u8, 0] {
        alice
            .probe
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_meta SET v=?1 WHERE k='search_fts5'",
                rusqlite::params![vec![enabled]],
            )
            .unwrap();
        for query in ["vio", "uni", "alp"] {
            let found = hits(&alice.core.search(2, None, query, None, 50).unwrap());
            assert_eq!(
                found.iter().map(|row| row.1).collect::<Vec<_>>(),
                vec![seq],
                "capability {enabled}, query {query}"
            );
        }
    }
}

#[test]
fn fallback_ignores_combining_marks_inside_a_token() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "ca\u{301}fe", NOW + 1);
    alice
        .probe
        .lock()
        .unwrap()
        .execute("UPDATE app_meta SET v=x'00' WHERE k='search_fts5'", [])
        .unwrap();
    let found = hits(&alice.core.search(2, None, "cafe", None, 50).unwrap());
    assert_eq!(found.iter().map(|row| row.1).collect::<Vec<_>>(), vec![seq]);
}

#[test]
fn query_plan_uses_the_auxiliary_index_and_result_count_is_capped() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    for i in 0..51 {
        alice.send(&mut relay, &GROUP, &format!("capacity {i}"), NOW + 1 + i);
    }
    let found = hits(
        &alice
            .core
            .search(2, None, "cap", None, 50)
            .expect("bounded search"),
    );
    assert_eq!(found.len(), 50);
    let db = alice.probe.lock().expect("db");
    let cap: Vec<u8> = db
        .query_row("SELECT v FROM app_meta WHERE k='search_fts5'", [], |r| {
            r.get(0)
        })
        .expect("capability");
    let sql = if cap == [1] {
        "EXPLAIN QUERY PLAN SELECT r.group_id,r.seq FROM app_search AS f JOIN app_search_rows AS r ON r.rowid=f.rowid WHERE app_search MATCH 'cap*' LIMIT 50"
    } else {
        "EXPLAIN QUERY PLAN SELECT r.group_id,r.seq FROM app_search_rows AS r WHERE r.terms LIKE '% cap%' ESCAPE '\\' LIMIT 50"
    };
    let mut stmt = db.prepare(sql).expect("query plan");
    let details: Vec<String> = stmt
        .query_map([], |r| r.get(3))
        .expect("plan rows")
        .collect::<Result<_, _>>()
        .expect("plan text");
    assert!(
        details.iter().any(|d| if cap == [1] {
            d.contains("VIRTUAL TABLE INDEX")
        } else {
            d.contains("SCAN r")
        }),
        "plan: {details:?}"
    );
}

#[test]
fn postfilter_rejects_a_stale_auxiliary_row_for_a_deleted_message() {
    let (_, mut relay, mut alice, _) = alice_and_bob();
    let (_, seq) = alice.send(&mut relay, &GROUP, "naïve lantern", NOW + 1);
    alice.core.message_deleted(&GROUP, seq).expect("delete");
    alice.probe.lock().expect("db").execute(
        "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,'naïve lantern',' naive lantern')",
        rusqlite::params![GROUP.as_slice(), seq as i64, alice.user.as_slice(), alice.device.as_slice()],
    ).expect("simulate stale auxiliary row");
    assert!(
        hits(
            &alice
                .core
                .search(2, None, "naive", None, 50)
                .expect("search")
        )
        .is_empty()
    );
}

const BUSY: [u8; 16] = [0xf0; 16];
const QUIET: [u8; 16] = [0x05; 16];
const OTHER: [u8; 16] = [0x80; 16];
const AUTHOR: [u8; 16] = [0xb2; 16];
const AUTHOR_DEVICE: [u8; 16] = [0xb3; 16];

/// A core whose store holds the three groups (each the only one of its channel, whose id is the group's) and no message.
fn three_channels() -> Core {
    let alice = ready_core(0xa1, "alice");
    {
        let db = alice.probe.lock().expect("db");
        for group in [BUSY, QUIET, OTHER] {
            db.execute(
                "INSERT INTO app_groups(group_id,kind,community_id,target_id,state) VALUES(?1,0,?2,?1,2)",
                rusqlite::params![group.as_slice(), COMMUNITY.as_slice()],
            )
            .expect("group");
        }
    }
    alice
}

/// A stored message and its search row, received at `ts`.
fn put(alice: &Core, group: [u8; 16], seq: u64, ts: u64, body: &str) {
    let db = alice.probe.lock().expect("db");
    db.execute(
        "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,type,body,franking_tag) \
         VALUES(?1,?2,1,?3,0,?4,?5,0,?6,x'00')",
        rusqlite::params![group.as_slice(), seq as i64, ts as i64, AUTHOR.as_slice(), AUTHOR_DEVICE.as_slice(), body],
    )
    .expect("message");
    db.execute(
        "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6)",
        rusqlite::params![group.as_slice(), seq as i64, AUTHOR.as_slice(), AUTHOR_DEVICE.as_slice(), body, format!(" {body}")],
    )
    .expect("search row");
}

/// Runs `check` with the full-text index and again without it (the LIKE fallback).
fn on_both_paths(alice: &Core, check: impl Fn(&str)) {
    for (enabled, name) in [(1_u8, "FTS"), (0, "LIKE")] {
        alice
            .probe
            .lock()
            .expect("db")
            .execute(
                "UPDATE app_meta SET v=?1 WHERE k='search_fts5'",
                rusqlite::params![vec![enabled]],
            )
            .expect("select search path");
        check(name);
    }
}

fn places(hits: &[Hit]) -> Vec<(u64, [u8; 16], u64)> {
    hits.iter().map(|h| (h.ts, h.group, h.seq)).collect()
}

/// Every page of `limit` hits of `query`, each after the last hit of the one before, while the core says there is more.
fn pages(alice: &Core, query: &str, limit: u32) -> Vec<Vec<(u64, [u8; 16], u64)>> {
    let mut out = Vec::new();
    let mut before = None;
    loop {
        let (more, found) = page(
            &alice
                .core
                .search(2, None, query, before, limit)
                .expect("search"),
        );
        let found = places(&found);
        before = found.last().copied();
        out.push(found);
        if !more {
            return out;
        }
        assert!(out.len() < 200, "the pages end");
    }
}

/// 60 matches in one channel and 5 in each of two others, interleaved in time: a page is the newest matches whatever
/// their channel, and the next one continues where it ended.
#[test]
fn matches_of_all_channels_come_newest_first_and_page_without_a_skip() {
    let alice = three_channels();
    let mut all = Vec::new();
    let (mut quiet, mut other) = (0, 0);
    for i in 0..70_u64 {
        let (group, seq) = if i % 14 == 3 {
            quiet += 1;
            (QUIET, quiet)
        } else if i % 14 == 9 {
            other += 1;
            (OTHER, other)
        } else {
            (BUSY, i + 1)
        };
        put(&alice, group, seq, NOW + i, "comet");
        all.push((NOW + i, group, seq));
    }
    all.reverse();
    on_both_paths(&alice, |path| {
        let (more, first) = page(&alice.core.search(2, None, "com", None, 50).expect("search"));
        assert_eq!(places(&first), all[..50], "{path}: the 50 newest");
        assert!(more, "{path}: 20 are left");
        for group in [BUSY, QUIET, OTHER] {
            assert!(first.iter().any(|h| h.group == group), "{path}");
        }
        assert_eq!(pages(&alice, "com", 50), [&all[..50], &all[50..]], "{path}");
    });
}

/// Messages received in the same second order by group, then by seq, and page in that order.
#[test]
fn equal_receive_times_page_stably() {
    let alice = three_channels();
    let mut all = Vec::new();
    for group in [QUIET, BUSY, OTHER] {
        for seq in 1..=4 {
            put(&alice, group, seq, NOW, "comet");
            all.push((NOW, group, seq));
        }
    }
    all.sort_unstable();
    all.reverse();
    on_both_paths(&alice, |path| {
        for limit in [1, 3, 5, 50] {
            assert_eq!(
                pages(&alice, "comet", limit).concat(),
                all,
                "{path}, {limit} a page"
            );
        }
    });
}

/// `more` lies in neither direction: an exactly full last page has none, one more match has.
#[test]
fn more_is_true_exactly_when_another_page_holds_a_hit() {
    let alice = three_channels();
    let more = |limit| {
        page(
            &alice
                .core
                .search(2, None, "comet", None, limit)
                .expect("search"),
        )
        .0
    };
    assert!(!more(5), "nothing matches");
    for seq in 1..=5 {
        put(&alice, BUSY, seq, NOW + seq, "comet");
    }
    on_both_paths(&alice, |path| {
        assert!(!more(5), "{path}: exactly full");
        assert!(more(4), "{path}: one left");
        assert!(!more(6), "{path}: short");
    });
}

/// Rows that may not be shown never take a place on a page: the newest five are stale, and the page is still full.
#[test]
fn a_page_is_full_though_newer_index_rows_are_stale() {
    let alice = three_channels();
    for seq in 1..=10 {
        put(&alice, BUSY, seq, NOW + seq, "comet");
    }
    alice
        .probe
        .lock()
        .expect("db")
        .execute("UPDATE app_messages SET status=2 WHERE seq>5", [])
        .expect("stale rows");
    on_both_paths(&alice, |path| {
        let (more, found) = page(
            &alice
                .core
                .search(2, None, "comet", None, 4)
                .expect("search"),
        );
        assert_eq!(
            found.iter().map(|h| h.seq).collect::<Vec<_>>(),
            [5, 4, 3, 2],
            "{path}"
        );
        assert!(more, "{path}: seq 1 is left");
    });
}

/// A hit names its author and when it was received; an edit is found by its new text only, at the message's own time.
#[test]
fn a_hit_carries_its_author_and_time_and_an_edit_keeps_them() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (first_id, first) = bob.send(&mut relay, &GROUP, "old lantern", NOW + 1);
    alice.sync(&relay);
    let row = alice.row_at(&GROUP, first);
    let found = page(
        &alice
            .core
            .search(2, None, "lantern", None, 50)
            .expect("search"),
    )
    .1;
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].author, found[0].ts), (bob.user, row.recv_ts));
    let (_, second) = bob.send(&mut relay, &GROUP, "comet lantern", NOW + 2);
    bob.send_request(
        &mut relay,
        &GROUP,
        &request(1, Some(&first_id), "new comet", &[]),
        NOW + 3,
    );
    alice.sync(&relay);
    on_both_paths(&alice, |path| {
        let find = |query| page(&alice.core.search(2, None, query, None, 50).expect("search")).1;
        assert!(find("old").is_empty(), "{path}: the replaced text is gone");
        let found = find("comet");
        assert_eq!(
            found.iter().map(|h| h.seq).collect::<Vec<_>>(),
            [second, first],
            "{path}: an edit does not make a message newer"
        );
        assert_eq!(
            (found[1].ts, found[1].author),
            (row.recv_ts, bob.user),
            "{path}"
        );
    });
}

/// A search within named groups gives the others no place on its page, and one within none finds nothing.
#[test]
fn a_search_within_groups_skips_the_others_before_the_limit() {
    let alice = three_channels();
    for seq in 1..=60 {
        put(&alice, BUSY, seq, NOW + seq, "comet");
    }
    put(&alice, QUIET, 1, NOW, "comet");
    on_both_paths(&alice, |path| {
        let within = |groups: &[[u8; 16]]| {
            page(
                &alice
                    .core
                    .search_within(2, None, Some(groups), "comet", None, 50)
                    .expect("search"),
            )
        };
        let (more, found) = within(&[QUIET, OTHER]);
        assert_eq!(places(&found), [(NOW, QUIET, 1)], "{path}");
        assert!(!more, "{path}");
        assert_eq!(within(&[]), (false, vec![]), "{path}");
    });
}

/// A word more messages hold than are sorted (2 000) is found newest first all the same, in one channel too.
#[test]
fn a_common_word_is_found_newest_first() {
    let alice = three_channels();
    for i in 0..2_100_u64 {
        put(&alice, BUSY, i + 1, NOW + 2 * i, "comet");
    }
    put(&alice, QUIET, 1, NOW + 1, "comet");
    put(&alice, QUIET, 2, NOW + 4_151, "comet");
    on_both_paths(&alice, |path| {
        let first = page(
            &alice
                .core
                .search(2, None, "comet", None, 50)
                .expect("search"),
        )
        .1;
        assert!(first.is_sorted_by(|a, b| a.ts > b.ts), "{path}");
        assert_eq!(first[0].ts, NOW + 4_198, "{path}");
        assert!(first.iter().any(|h| h.group == QUIET), "{path}");
        assert_eq!(pages(&alice, "comet", 50).concat().len(), 2_102, "{path}");
        let (more, quiet) = page(
            &alice
                .core
                .search(0, Some(&QUIET), "comet", None, 50)
                .expect("search"),
        );
        assert_eq!(
            quiet.iter().map(|h| h.seq).collect::<Vec<_>>(),
            [2, 1],
            "{path}"
        );
        assert!(!more, "{path}");
    });
}
