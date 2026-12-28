#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;

fn hits(bytes: &[u8]) -> Vec<([u8; 16], u64, String)> {
    search_page(bytes)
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
            .search(2, None, None, "naive lan", None, 50)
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
                .search(2, None, None, "naive lan", None, 50)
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
            code(alice.core.search(kind, scope, None, query, None, limit)),
            "E_CORE_INPUT"
        );
    }
    assert_eq!(
        code(alice.core.search(2, None, None, &"q".repeat(129), None, 10)),
        "E_CORE_INPUT"
    );
    assert_eq!(
        code(
            alice
                .core
                .search(2, None, None, "a b c d e f g h i", None, 10)
        ),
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
            .search(2, None, None, "percent_%\\word", None, 50)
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
            let found = hits(
                &alice
                    .core
                    .search(2, None, None, query, None, 50)
                    .expect("search"),
            );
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
        let found = hits(
            &alice
                .core
                .search(2, None, None, "ecl", None, 50)
                .expect("search"),
        );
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
            let found = hits(&alice.core.search(2, None, None, query, None, 50).unwrap());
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
            let found = hits(&alice.core.search(2, None, None, query, None, 50).unwrap());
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
    let found = hits(&alice.core.search(2, None, None, "cafe", None, 50).unwrap());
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
            .search(2, None, None, "cap", None, 50)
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
                .search(2, None, None, "naive", None, 50)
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
    insert(&alice.probe.lock().expect("db"), group, seq, ts, body);
}

fn insert(db: &rusqlite::Connection, group: [u8; 16], seq: u64, ts: u64, body: &str) {
    db.execute(
        "INSERT INTO app_messages(group_id,seq,epoch,recv_ts,status,sender_user,sender_device,type,body,franking_tag) \
         VALUES(?1,?2,1,?3,0,?4,?5,0,?6,x'00')",
        rusqlite::params![group.as_slice(), seq as i64, ts as i64, AUTHOR.as_slice(), AUTHOR_DEVICE.as_slice(), body],
    )
    .expect("message");
    db.execute(
        "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms) VALUES(?1,?2,?3,?4,?5,?6)",
        rusqlite::params![group.as_slice(), seq as i64, AUTHOR.as_slice(), AUTHOR_DEVICE.as_slice(), body, format!(" {}", body.replace('é', "e").replace('ö', "o"))],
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

fn places(hits: &[Hit]) -> Vec<Place> {
    hits.iter().map(Hit::place).collect()
}

/// Every page of `limit` hits of `query`, each from where the core says the one before ended.
fn pages(alice: &Core, query: &str, limit: u32) -> Vec<Vec<Place>> {
    let mut out = Vec::new();
    let mut before = None;
    loop {
        let (next, found) = search_page(
            &alice
                .core
                .search(2, None, None, query, before, limit)
                .expect("search"),
        );
        let found = places(&found);
        before = next;
        out.push(found);
        if next.is_none() {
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
        let (next, first) = search_page(
            &alice
                .core
                .search(2, None, None, "com", None, 50)
                .expect("search"),
        );
        assert_eq!(places(&first), all[..50], "{path}: the 50 newest");
        assert_eq!(next, Some(all[49]), "{path}: 20 are left");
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

/// A search that read the whole store goes on exactly when a hit is left: an exactly full last page has no next one.
#[test]
fn a_page_has_a_next_one_exactly_when_a_hit_is_left() {
    let alice = three_channels();
    let more = |limit| {
        search_page(
            &alice
                .core
                .search(2, None, None, "comet", None, limit)
                .expect("search"),
        )
        .0
        .is_some()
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
        let (next, found) = search_page(
            &alice
                .core
                .search(2, None, None, "comet", None, 4)
                .expect("search"),
        );
        assert_eq!(
            found.iter().map(|h| h.seq).collect::<Vec<_>>(),
            [5, 4, 3, 2],
            "{path}"
        );
        assert!(next.is_some(), "{path}: seq 1 is left");
    });
}

/// A hit names its author and when it was received; an edit is found by its new text only, at the message's own time.
#[test]
fn a_hit_carries_its_author_and_time_and_an_edit_keeps_them() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let (first_id, first) = bob.send(&mut relay, &GROUP, "old lantern", NOW + 1);
    alice.sync(&relay);
    let row = alice.row_at(&GROUP, first);
    let found = search_page(
        &alice
            .core
            .search(2, None, None, "lantern", None, 50)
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
        let find = |query| {
            search_page(
                &alice
                    .core
                    .search(2, None, None, query, None, 50)
                    .expect("search"),
            )
            .1
        };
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
            search_page(
                &alice
                    .core
                    .search(2, None, Some(groups), "comet", None, 50)
                    .expect("search"),
            )
        };
        let (next, found) = within(&[QUIET, OTHER]);
        assert_eq!(places(&found), [(NOW, QUIET, 1)], "{path}");
        assert_eq!(next, None, "{path}");
        assert_eq!(within(&[]), (None, vec![]), "{path}");
    });
}

/// A word more messages hold than are sorted is found newest first all the same, in one channel too.
#[test]
fn a_common_word_is_found_newest_first() {
    let alice = three_channels();
    for i in 0..2_100_u64 {
        put(&alice, BUSY, i + 1, NOW + 2 * i, "comet");
    }
    put(&alice, QUIET, 1, NOW + 1, "comet");
    put(&alice, QUIET, 2, NOW + 4_151, "comet");
    on_both_paths(&alice, |path| {
        let first = search_page(
            &alice
                .core
                .search(2, None, None, "comet", None, 50)
                .expect("search"),
        )
        .1;
        assert!(first.is_sorted_by(|a, b| a.ts > b.ts), "{path}");
        assert_eq!(first[0].ts, NOW + 4_198, "{path}");
        assert!(first.iter().any(|h| h.group == QUIET), "{path}");
        assert_eq!(pages(&alice, "comet", 50).concat().len(), 2_102, "{path}");
        let (next, quiet) = search_page(
            &alice
                .core
                .search(0, Some(&QUIET), None, "comet", None, 50)
                .expect("search"),
        );
        assert_eq!(
            quiet.iter().map(|h| h.seq).collect::<Vec<_>>(),
            [2, 1],
            "{path}"
        );
        assert_eq!(next, None, "{path}");
    });
}

/// How many of the newest messages one call examines when it reads them newest first.
const CEILING: u64 = 2_500;

/// `count` messages of `group` received a second apart from `ts` on, every `every`th holding "comet": the places of
/// those, oldest first.
fn fill(alice: &Core, group: [u8; 16], ts: u64, count: u64, every: u64) -> Vec<Place> {
    let db = alice.probe.lock().expect("db");
    db.execute_batch("BEGIN").expect("begin");
    let mut held = Vec::new();
    for i in 0..count {
        let body = if i % every == 0 {
            held.push((ts + i, group, i + 1));
            "comet"
        } else {
            "lantern"
        };
        insert(&db, group, i + 1, ts + i, body);
    }
    db.execute_batch("COMMIT").expect("commit");
    held
}

/// One call reads a bounded part of the store, and the next one goes on after it: a common word whose one hit in the
/// channel is older than the newest 2 500 messages of the others is found by the second call.
#[test]
fn a_call_stops_at_its_ceiling_and_the_next_finds_the_hit_beyond_it() {
    let alice = three_channels();
    fill(&alice, BUSY, NOW + 10, CEILING, 1);
    put(&alice, QUIET, 1, NOW, "comet");
    on_both_paths(&alice, |path| {
        let search = |before| {
            let quiet = [QUIET];
            search_page(
                &alice
                    .core
                    .search(2, None, Some(&quiet), "comet", before, 50)
                    .expect("search"),
            )
        };
        let (next, found) = search(None);
        assert_eq!(found, vec![], "{path}: nothing among the newest 2 500");
        assert_eq!(
            next,
            Some((NOW + 10, BUSY, 1)),
            "{path}: it goes on after the last message it read"
        );
        let (next, found) = search(next);
        assert_eq!(places(&found), [(NOW, QUIET, 1)], "{path}");
        assert_eq!(next, None, "{path}: the store is exhausted");
    });
}

/// Final review (M3): the full-text index splits words at the vowel signs of Thai, Hindi and other scripts, so it holds
/// no word that starts as such a one does, and its count of 0 says nothing: the call is bounded all the same.
#[test]
fn a_call_stops_at_its_ceiling_in_a_script_whose_words_the_index_splits() {
    for (word, start) in [("กินดี", "กิน"), ("किताब", "कि"), ("עִברית", "עִ")]
    {
        let alice = three_channels();
        {
            let db = alice.probe.lock().expect("db");
            db.execute_batch("BEGIN").expect("begin");
            for seq in 1..=CEILING + 1 {
                insert(&db, BUSY, seq, NOW + 10 + seq, word);
            }
            insert(&db, QUIET, 1, NOW, word);
            db.execute_batch("COMMIT").expect("commit");
        }
        on_both_paths(&alice, |path| {
            for query in [word, start] {
                let search = |before| {
                    let quiet = [QUIET];
                    let page = alice
                        .core
                        .search(2, None, Some(&quiet), query, before, 50)
                        .expect("search");
                    search_page(&page)
                };
                let (next, found) = search(None);
                assert_eq!(found, vec![], "{path}, {query}");
                assert_eq!(next, Some((NOW + 12, BUSY, 2)), "{path}, {query}");
                let (next, found) = search(next);
                assert_eq!(places(&found), [(NOW, QUIET, 1)], "{path}, {query}");
                assert_eq!(next, None, "{path}, {query}");
            }
        });
    }
}

/// Pages that end at a call's ceiling, short, and pages that end full neither skip a hit nor repeat one.
#[test]
fn paging_across_a_ceiling_neither_skips_nor_repeats() {
    let alice = three_channels();
    // Hits are dense in the oldest messages and rarer than a page in the newest 2 500.
    let mut all = fill(&alice, OTHER, NOW, 1_100, 1);
    all.extend(fill(&alice, BUSY, NOW + 2_000, CEILING + 500, 700));
    all.reverse();
    assert!(all.len() > 250, "common enough to be walked");
    on_both_paths(&alice, |path| {
        let pages = pages(&alice, "comet", 50);
        assert!(
            pages[0].len() < 50 && pages[1].len() == 50,
            "{path}: the first page ended at the ceiling"
        );
        assert_eq!(pages.concat(), all, "{path}");
    });
}

/// Of several words the rarest one decides how the store is read; every word must be in the message all the same.
#[test]
fn a_rare_word_beside_a_common_one_is_found_in_one_call() {
    let alice = three_channels();
    fill(&alice, BUSY, NOW + 10, CEILING, 1);
    put(&alice, QUIET, 1, NOW, "comet xylophone");
    put(&alice, QUIET, 2, NOW + 1, "xylophone");
    for query in ["comet xylo", "xylo comet"] {
        let (next, found) = search_page(
            &alice
                .core
                .search(2, None, None, query, None, 50)
                .expect("search"),
        );
        assert_eq!(places(&found), [(NOW, QUIET, 1)], "{query}");
        assert_eq!(next, None, "{query}");
    }
}

/// The words of the full-text index's own query language are words here.
#[test]
fn a_query_in_the_full_text_syntax_is_only_words() {
    let alice = three_channels();
    put(&alice, BUSY, 1, NOW, "comet or lantern");
    put(&alice, BUSY, 2, NOW + 1, "comet");
    on_both_paths(&alice, |path| {
        let find = |query| {
            let answer = alice.core.search(2, None, None, query, None, 50);
            places(&search_page(&answer.expect(query)).1)
        };
        for query in ["comet OR lantern", "\"comet\" OR lant*", "(comet or"] {
            assert_eq!(find(query), [(NOW, BUSY, 1)], "{path}: {query}");
        }
        for query in ["comet NOT lantern", "NEAR(comet lantern)", "body:comet"] {
            assert!(find(query).is_empty(), "{path}: {query}");
        }
    });
}

/// A blocked person's messages are not found, as the mentions list leaves them out, in a channel or a direct message;
/// they are again once the block is lifted.
#[test]
fn a_blocked_persons_messages_are_not_found_until_unblocked() {
    let mut alice = three_channels();
    let dm = [0x77; 16];
    alice
        .probe
        .lock()
        .expect("db")
        .execute(
            "INSERT INTO app_groups(group_id,kind,community_id,target_id,state) VALUES(?1,0,NULL,?1,2)",
            [dm.as_slice()],
        )
        .expect("direct message");
    put(&alice, BUSY, 1, NOW, "comet");
    put(&alice, dm, 1, NOW + 1, "comet");
    let both = [(NOW + 1, dm, 1), (NOW, BUSY, 1)];
    let found = |alice: &Core| {
        let answer = alice.core.search(2, None, None, "comet", None, 50);
        places(&search_page(&answer.expect("search")).1)
    };
    on_both_paths(&alice, |path| assert_eq!(found(&alice), both, "{path}"));
    alice.core.block_user(&AUTHOR, NOW).expect("block");
    on_both_paths(&alice, |path| assert!(found(&alice).is_empty(), "{path}"));
    alice.core.unblock_user(&AUTHOR, NOW + 1).expect("unblock");
    on_both_paths(&alice, |path| assert_eq!(found(&alice), both, "{path}"));
}

/// Hits read a while ago are asked for again: one deleted, one edited to other words and one of a person blocked since
/// are left out, one edited that still matches comes with its new text, and the untouched one as it was.
#[test]
fn a_hit_is_found_again_only_as_its_message_is_now() {
    let (_, mut relay, mut alice, mut bob) = alice_and_bob_trusted();
    let mut said = Vec::new();
    for (i, body) in ["comet one", "comet two", "comet three", "comet four"]
        .iter()
        .enumerate()
    {
        said.push(bob.send(&mut relay, &GROUP, body, NOW + 1 + i as u64));
    }
    alice.sync(&relay);
    let (_, own) = alice.send(&mut relay, &GROUP, "comet of mine", NOW + 6);
    let mut asked: Vec<_> = said.iter().map(|(_, seq)| (GROUP, *seq)).collect();
    asked.push((GROUP, own));
    asked.push((GROUP, 9_999));
    let again = |alice: &Core| -> Vec<(u64, String)> {
        let answer = alice.core.search_again("comet", &asked).expect("again");
        let (next, found) = search_page(&answer);
        assert_eq!(next, None);
        found.into_iter().map(|h| (h.seq, h.snippet)).collect()
    };
    let hit = |i: usize, text: &str| (said[i].1, text.to_owned());
    let mine = (own, "comet of mine".to_owned());
    assert_eq!(
        again(&alice),
        [
            hit(0, "comet one"),
            hit(1, "comet two"),
            hit(2, "comet three"),
            hit(3, "comet four"),
            mine.clone()
        ]
    );
    alice
        .core
        .message_deleted(&GROUP, said[0].1)
        .expect("delete");
    for (i, body) in [(1, "lantern"), (2, "comet anew")] {
        let edit = request(1, Some(&said[i].0), body, &[]);
        bob.send_request(&mut relay, &GROUP, &edit, NOW + 10);
    }
    alice.sync(&relay);
    let left = [hit(2, "comet anew"), hit(3, "comet four"), mine.clone()];
    assert_eq!(again(&alice), left);
    alice.core.block_user(&bob.user, NOW + 11).expect("block");
    assert_eq!(again(&alice), [mine]);
    let many = vec![(GROUP, own); 51];
    assert_eq!(
        code(alice.core.search_again("comet", &many)),
        "E_CORE_INPUT"
    );
}

/// Words of ten letters, others for every `seed`.
fn words(seed: u64, count: usize) -> Vec<String> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut letter = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        char::from(b'a' + (state >> 33) as u8 % 26)
    };
    (0..count)
        .map(|_| (0..10).map(|_| letter()).collect())
        .collect()
}

/// `word` with another last letter, which sorts right beside it.
fn neighbour(word: &str) -> String {
    let last = if word.ends_with('z') { 'y' } else { 'z' };
    format!("{}{last}", &word[..word.len() - 1])
}

/// Alice's store in a plain file, as the app keeps it but for the key: with a write-ahead log.
struct Plain {
    path: std::path::PathBuf,
}

impl Plain {
    fn new(name: &str) -> (Self, dilla_core::mls::ConnHandle) {
        let name = format!("dilla-search-{name}-{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        let conn = rusqlite::Connection::open(&path).expect("sqlite file");
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .expect("a write-ahead log");
        (
            Self { path },
            std::sync::Arc::new(std::sync::Mutex::new(conn)),
        )
    }

    fn file(&self, suffix: &str) -> std::path::PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(suffix);
        name.into()
    }

    /// The bytes of the database and of the files beside it, as they are.
    fn bytes(&self) -> Vec<u8> {
        ["", "-wal", "-shm"]
            .into_iter()
            .flat_map(|suffix| std::fs::read(self.file(suffix)).expect(suffix))
            .collect()
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(self.file(suffix));
        }
    }
}

/// Messages of others, with a neighbour of every one of `beside`, in an index of small and so of many pages.
fn crowd(alice: &Core, beside: &[String]) {
    let mut said = words(1, 6_000);
    said.extend(beside.iter().map(|word| neighbour(word)));
    let mut db = alice.probe.lock().expect("db");
    db.execute_batch("INSERT INTO app_search(app_search,rank) VALUES('pgsz',128)")
        .expect("page size");
    let tx = db.transaction().expect("transaction");
    for (i, said) in said.chunks(10).enumerate() {
        insert(&tx, QUIET, i as u64 + 1, NOW, &said.join(" "));
    }
    tx.commit().expect("commit");
}

/// Merges the index into one part, as SQLite does in time.
fn merge(alice: &Core) {
    let db = alice.probe.lock().expect("db");
    db.execute_batch("INSERT INTO app_search(app_search) VALUES('optimize')")
        .expect("one part");
}

/// The keys of the index's pages that start no word of a message.
fn stray_keys(alice: &Core) -> Vec<String> {
    let db = alice.probe.lock().expect("db");
    db.execute_batch(
        "INSERT INTO app_search(app_search) VALUES('integrity-check');
         CREATE VIRTUAL TABLE IF NOT EXISTS temp.words USING fts5vocab('main','app_search','row');",
    )
    .expect("a sound index");
    let read = |sql: &str| -> Vec<Vec<u8>> {
        db.prepare(sql)
            .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
            .expect(sql)
    };
    let live = read("SELECT CAST(term AS BLOB) FROM temp.words ORDER BY 1");
    let keys = read("SELECT CAST(term AS BLOB) FROM app_search_idx WHERE length(term)>1");
    keys.into_iter()
        .map(|key| key[1..].to_vec())
        .filter(|key| {
            let at = live.partition_point(|word| word < key);
            !live.get(at).is_some_and(|word| word.starts_with(key))
        })
        .map(|key| String::from_utf8_lossy(&key).into_owned())
        .collect()
}

/// Which of `gone` are left in `bytes`: a whole word, or the end of one, since the index leaves out the letters that a
/// word begins with in common with the word before.
fn left(bytes: &[u8], gone: &[String]) -> Vec<String> {
    // The neighbours of the first half end otherwise.
    let ends = gone[gone.len() / 2..].iter().map(|word| &word[5..]);
    let looked: std::collections::HashSet<&[u8]> = gone
        .iter()
        .map(String::as_str)
        .chain(ends)
        .map(str::as_bytes)
        .collect();
    let found: std::collections::BTreeSet<&[u8]> = [5, 10]
        .into_iter()
        .flat_map(|size| bytes.windows(size))
        .filter(|part| looked.contains(part))
        .collect();
    let text = |part: &&[u8]| String::from_utf8_lossy(part).into_owned();
    found.iter().map(text).collect()
}

/// The bytes of the search index's own tables.
fn index_bytes(alice: &Core) -> Vec<u8> {
    let db = alice.probe.lock().expect("db");
    let mut bytes = Vec::new();
    for (table, column) in [
        ("app_search_data", "block"),
        ("app_search_idx", "term"),
        ("app_search_rows", "body"),
        ("app_search_rows", "terms"),
    ] {
        let sql = format!("SELECT CAST({column} AS BLOB) FROM {table}");
        let mut query = db.prepare(&sql).expect(&sql);
        let mut rows = query.query([]).expect(&sql);
        while let Some(row) = rows.next().expect(&sql) {
            bytes.extend(row.get::<_, Vec<u8>>(0).expect(&sql));
            bytes.push(0);
        }
    }
    bytes
}

/// The words of one message: 340, of which the first half have a neighbour in the [`crowd`].
fn long(seed: u64) -> (Vec<String>, String) {
    let said = words(seed, 340);
    let body = said.join(" ");
    (said, body)
}

/// However a message goes, after the refill no word that only it had is left in the index, nor here in the file. SQLite may
/// leave some in the unused space of its pages, though (`search_refill`). Under an edit the message keeps its first text
/// (`app_messages.body`), and the index loses its words.
#[test]
fn a_deleted_messages_words_are_in_no_page_of_the_store() {
    type Go = fn(&mut Core, &mut Core, &mut Relay, [u8; 16], u64);
    let ways: [(&str, bool, Go); 6] = [
        ("own-delete", true, |alice, _, relay, id, _| {
            alice.send_request(relay, &GROUP, &request(2, Some(&id), "", &[]), NOW + 9);
        }),
        ("own-edit", true, |alice, _, relay, id, _| {
            let edit = request(1, Some(&id), "other", &[]);
            alice.send_request(relay, &GROUP, &edit, NOW + 9);
        }),
        ("delete", false, |alice, bob, relay, id, _| {
            bob.send_request(relay, &GROUP, &request(2, Some(&id), "", &[]), NOW + 9);
            alice.sync(relay);
        }),
        ("edit", false, |alice, bob, relay, id, _| {
            let edit = request(1, Some(&id), "other", &[]);
            bob.send_request(relay, &GROUP, &edit, NOW + 9);
            alice.sync(relay);
        }),
        // How a message that expired goes too: the instance deletes it and says so.
        ("instance", false, |alice, _, _, _, seq| {
            alice.core.message_deleted(&GROUP, seq).expect("deleted");
        }),
        ("removal", false, |alice, bob, _, _, seq| {
            let entry = signed_removal(bob, &GROUP, 1, seq);
            alice
                .core
                .ingest_removals(&GROUP, &[entry])
                .expect("removal");
        }),
    ];
    for (way, own, go) in ways {
        let (store, conn) = Plain::new(way);
        let (_, mut relay, mut alice, mut bob) = alice_on_and_bob(conn);
        ingest_core_list(&mut alice, &relay, &bob);
        ingest_core_list(&mut bob, &relay, &alice);
        let (gone, body) = long(2);
        crowd(&alice, &gone[..170]);
        let from = if own { &mut alice } else { &mut bob };
        let (id, seq) = from.send(&mut relay, &GROUP, &body, NOW + 1);
        alice.sync(&relay);
        merge(&alice);
        let held = |word: &String| alice.places(word).contains(&"app_search_idx.term".into());
        assert!(gone.iter().any(held), "{way}: a word of it is a page's key");
        go(&mut alice, &mut bob, &mut relay, id, seq);
        refill(&mut alice);
        assert_eq!(left(&index_bytes(&alice), &gone), [""; 0], "{way}");
        if !way.ends_with("edit") {
            assert_eq!(left(&store.bytes(), &gone), [""; 0], "{way}");
        }
        assert_eq!(stray_keys(&alice), [""; 0], "{way}");
    }
}

/// The rows of a forgotten group go all at once, and their words with them.
#[test]
fn a_forgotten_groups_words_leave_the_index() {
    let mut alice = three_channels();
    let (gone, _) = long(5);
    crowd(&alice, &gone[..170]);
    for (i, said) in gone.chunks(10).enumerate() {
        put(&alice, OTHER, i as u64 + 1, NOW, &said.join(" "));
    }
    merge(&alice);
    alice
        .probe
        .lock()
        .expect("db")
        .execute(
            "UPDATE app_groups SET kind=3 WHERE group_id=?1",
            [OTHER.as_slice()],
        )
        .expect("a kind that is forgotten at open");
    assert!(!stray_or_left(&alice, &gone).is_empty());
    alice = alice.reopen();
    assert_eq!(alice.core.interaction_groups_removed_at_open(), 1);
    refill(&mut alice);
    assert_eq!(stray_or_left(&alice, &gone), [""; 0]);
}

fn stray_or_left(alice: &Core, gone: &[String]) -> Vec<String> {
    let mut found = stray_keys(alice);
    found.extend(left(&index_bytes(alice), gone));
    found
}

/// Deletes and edits as an older version did: the index only marks the words of a row that goes, and nothing says so.
fn as_older(alice: &Core) {
    alice
        .probe
        .lock()
        .expect("db")
        .execute_batch(
            "INSERT INTO app_search(app_search,rank) VALUES('secure-delete',0);
             DELETE FROM app_meta WHERE k IN ('search_words','search_owed');
             DROP TRIGGER IF EXISTS app_search_rows_owed_delete;
             DROP TRIGGER IF EXISTS app_search_rows_owed_update;",
        )
        .expect("an older store");
}

/// Every step of the refill that is owed. How many there were.
fn refill(alice: &mut Core) -> usize {
    let mut steps = 1;
    while alice.core.refill_search_step().expect("step") {
        steps += 1;
        assert!(steps < 1_000, "it ends");
    }
    steps
}

fn matches(alice: &Core, query: &str) -> i64 {
    let db = alice.probe.lock().expect("db");
    db.query_row(
        "SELECT count(*) FROM app_search WHERE app_search MATCH ?1",
        [query],
        |r| r.get(0),
    )
    .expect(query)
}

/// An older version edited a message: the words that both texts have are marked in the index, and a later deletion does not
/// take them out.
#[test]
fn the_words_of_a_message_that_an_older_version_edited_go() {
    let (store, conn) = Plain::new("older-edit");
    let (_, mut relay, mut alice, _) = alice_on_and_bob(conn);
    let gone = words(7, 340);
    crowd(&alice, &gone[..170]);
    as_older(&alice);
    let (id, seq) = alice.send(&mut relay, &GROUP, &gone.join(" "), NOW + 1);
    let edited = format!("other {}", gone[1..].join(" "));
    alice.send_request(
        &mut relay,
        &GROUP,
        &request(1, Some(&id), &edited, &[]),
        NOW + 2,
    );
    alice = alice.reopen();
    refill(&mut alice);
    alice.core.message_deleted(&GROUP, seq).expect("deleted");
    refill(&mut alice);
    assert_eq!(left(&index_bytes(&alice), &gone), [""; 0]);
    assert_eq!(left(&store.bytes(), &gone), [""; 0]);
    assert_eq!(stray_keys(&alice), [""; 0]);
}

/// Somebody else reads the store when the refill ends, so its log cannot be emptied: it stays owed, also after a restart,
/// no other refill begins meanwhile, and nothing waits for the reader.
#[test]
fn the_log_is_emptied_once_nobody_reads_the_store() {
    let (store, conn) = Plain::new("reader");
    conn.lock()
        .expect("db")
        .busy_timeout(std::time::Duration::from_secs(30))
        .expect("a wait");
    let (_, mut relay, mut alice, _) = alice_on_and_bob(conn);
    let (gone, body) = long(11);
    let (_, seq) = alice.send(&mut relay, &GROUP, &body, NOW + 1);
    let reader = rusqlite::Connection::open(&store.path).expect("a reader");
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM app_messages;")
        .expect("a snapshot");
    alice.core.message_deleted(&GROUP, seq).expect("deleted");
    let since = std::time::Instant::now();
    for _ in 0..3 {
        assert!(alice.core.refill_search_step().expect("step"), "it is owed");
    }
    alice = alice.reopen();
    let refills = |alice: &Core| {
        let db = alice.probe.lock().expect("db");
        db.query_row("SELECT v FROM app_meta WHERE k='search_owed'", [], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .expect("a mark")
    };
    put(&alice, GROUP, 900, NOW, "comet");
    alice
        .probe
        .lock()
        .expect("db")
        .execute("DELETE FROM app_search_rows WHERE seq=900", [])
        .expect("another one goes");
    assert!(alice.core.refill_search_step().expect("step"));
    assert_eq!(refills(&alice), [1], "the next refill waits for the log");
    assert!(since.elapsed() < std::time::Duration::from_secs(20));
    assert!(!left(&store.bytes(), &gone).is_empty(), "the log has them");
    reader.execute_batch("COMMIT").expect("the reader ends");
    assert!(!alice.core.refill_search_step().expect("step"));
    assert_eq!(refills(&alice), [0]);
    assert_eq!(left(&store.bytes(), &gone), [""; 0]);
    let wait: i64 = alice
        .probe
        .lock()
        .expect("db")
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .expect("the wait");
    assert_eq!(wait, 30_000, "the store's own setting");
}

/// What a deletion costs does not grow with the index: the work is left to the refill.
#[test]
#[allow(unsafe_code)] // SQLite counts its steps for a C function only.
fn a_deletion_does_as_much_in_a_large_store_as_in_a_small_one() {
    unsafe extern "C" fn count(steps: *mut std::ffi::c_void) -> std::ffi::c_int {
        unsafe { *steps.cast::<u64>() += 1 };
        0
    }
    let cost = |rows: u64| {
        let mut alice = three_channels();
        for seq in 1..=rows {
            put(&alice, QUIET, seq, NOW, &format!("comet lantern{seq:05}"));
        }
        merge(&alice);
        let mut steps = 0_u64;
        let watch = |alice: &Core, by, f, to: *mut u64| {
            let db = alice.probe.lock().expect("db");
            unsafe { rusqlite::ffi::sqlite3_progress_handler(db.handle(), by, f, to.cast()) };
            db.total_changes()
        };
        let before = watch(&alice, 1, Some(count as _), &mut steps);
        alice
            .core
            .message_deleted(&QUIET, rows / 2)
            .expect("deleted");
        let changes = watch(&alice, 0, None, std::ptr::null_mut()) - before;
        (steps, changes)
    };
    let (small, large) = (cost(300), cost(6_000));
    assert!(small.0 > 100, "{small:?}: it is counted");
    assert!(
        large.0 < small.0 * 2 && large.1 < small.1 * 2,
        "{small:?} {large:?}"
    );
}

/// With thousands of messages that have it, a word has an index of its own. SQLite 3.54 leaves a mark of it when the last
/// one goes, and then neither finds nor deletes all of the next word.
#[test]
fn a_very_common_word_that_goes_takes_no_other_with_it() {
    let mut alice = three_channels();
    let sql = |alice: &Core, sql: &str| {
        let db = alice.probe.lock().expect("db");
        db.execute_batch(sql).expect(sql);
    };
    {
        let mut db = alice.probe.lock().expect("db");
        let tx = db.transaction().expect("transaction");
        for seq in 1..=6_000 {
            let body = if seq % 100 == 0 {
                "comet yam"
            } else {
                "comet zebra"
            };
            insert(&tx, QUIET, seq, NOW, body);
        }
        tx.commit().expect("commit");
    }
    merge(&alice);
    sql(
        &alice,
        "DELETE FROM app_search_rows WHERE body='comet zebra'",
    );
    refill(&mut alice);
    assert_eq!(
        (matches(&alice, "comet yam"), matches(&alice, "zebra")),
        (60, 0)
    );
    sql(&alice, "DELETE FROM app_search_rows WHERE seq<=2000");
    refill(&mut alice);
    assert_eq!(matches(&alice, "comet yam"), 40);
    sql(&alice, "DELETE FROM app_search_rows");
    refill(&mut alice);
    let yam = |alice: &Core| index_bytes(alice).windows(3).any(|w| w == b"yam");
    assert!(!yam(&alice));
    assert_eq!(stray_keys(&alice), [""; 0]);
}

/// Stores that an older version and this one write to in turn, some of them emptied now and then. After each refill the
/// index is sound, finds every message by its words, and has no word of any other.
#[test]
fn no_deleted_word_outlives_a_refill() {
    for seed in 1..=24_u64 {
        let mut alice = three_channels();
        if seed % 2 == 0 {
            let db = alice.probe.lock().expect("db");
            db.execute_batch("INSERT INTO app_search(app_search,rank) VALUES('pgsz',64)")
                .expect("small pages");
        }
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut random = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) % n
        };
        let said = words(seed + 100, 4_000);
        let mut next = said.iter();
        let mut live: std::collections::BTreeMap<u64, Vec<String>> = Default::default();
        let mut gone = Vec::new();
        let mut seq = 0;
        for round in 0..6 {
            alice = alice.reopen();
            if random(2) == 0 {
                as_older(&alice);
            }
            for _ in 0..80 {
                let db = alice.probe.lock().expect("db");
                let some = live
                    .keys()
                    .nth(random(live.len().max(1) as u64) as usize)
                    .copied();
                match (random(10), some) {
                    (0..=5, _) | (_, None) => {
                        seq += 1;
                        let body: Vec<String> = next.by_ref().take(5).cloned().collect();
                        insert(&db, QUIET, seq, NOW, &body.join(" "));
                        live.insert(seq, body);
                    }
                    (6 | 7, Some(at)) => {
                        // An edit keeps most of its words.
                        let body = live.get_mut(&at).expect("a live one");
                        gone.push(std::mem::replace(
                            &mut body[0],
                            next.next().expect("a word").clone(),
                        ));
                        db.execute(
                            "UPDATE app_search_rows SET body=?2,terms=' '||?2 WHERE seq=?1",
                            rusqlite::params![at as i64, body.join(" ")],
                        )
                        .expect("edit");
                    }
                    (_, Some(at)) => {
                        gone.extend(live.remove(&at).expect("a live one"));
                        db.execute("DELETE FROM app_search_rows WHERE seq=?1", [at as i64])
                            .expect("delete");
                    }
                }
            }
            if round % 3 == 2 {
                gone.extend(std::mem::take(&mut live).into_values().flatten());
                let db = alice.probe.lock().expect("db");
                db.execute("DELETE FROM app_search_rows", [])
                    .expect("empty");
            }
            alice = alice.reopen();
            refill(&mut alice);
            assert_eq!(stray_keys(&alice), [""; 0], "seed {seed}, round {round}");
            // `left` looks for the ends of the second half. A live word can have the same five letters.
            let twice = [gone.clone(), gone.clone()].concat();
            let mut left = left(&index_bytes(&alice), &twice);
            left.retain(|part| !live.values().flatten().any(|word| word.contains(part)));
            assert_eq!(left, [""; 0], "seed {seed}, round {round}");
            for body in live.values() {
                assert_eq!(
                    matches(&alice, &body.join(" ")),
                    1,
                    "seed {seed}, round {round}"
                );
            }
        }
    }
}

/// A large store takes many steps. A search between any two finds what is there and nothing that was deleted, the app may
/// end after any of them, and what comes, changes or goes meanwhile is right in the new index.
#[test]
fn a_search_during_a_refill_shows_no_deleted_message() {
    let mut alice = three_channels();
    let rows = 6_000_u64;
    {
        let mut db = alice.probe.lock().expect("db");
        let tx = db.transaction().expect("transaction");
        for seq in 1..=rows {
            insert(
                &tx,
                QUIET,
                seq,
                NOW + seq,
                &format!("comet lantern{seq:05}"),
            );
        }
        tx.commit().expect("commit");
    }
    let hit = |alice: &Core, word: &str| {
        let page = alice
            .core
            .search(2, None, None, word, None, 50)
            .expect("search");
        search_page(&page).1.len()
    };
    alice.core.message_deleted(&QUIET, 1).expect("deleted");
    let mut steps = 0;
    while alice.core.refill_search_step().expect("step") {
        steps += 1;
        assert!(steps < 200, "it ends");
        for seq in [steps + 1, rows / 2 + steps, rows - steps] {
            assert_eq!(hit(&alice, &format!("lantern{seq:05} comet")), 1, "{seq}");
            alice.core.message_deleted(&QUIET, seq).expect("deleted");
            assert_eq!(hit(&alice, &format!("lantern{seq:05} comet")), 0, "{seq}");
        }
        put(&alice, BUSY, steps, NOW, &format!("comet meteor{steps}"));
        assert_eq!(hit(&alice, &format!("meteor{steps}")), 1);
        alice = alice.reopen();
    }
    assert!(steps > 3, "{steps} steps");
    let check = |alice: &Core| {
        assert_eq!(stray_keys(alice), [""; 0]);
        assert_eq!(matches(alice, "comet"), (rows - 1 - 2 * steps) as i64);
        assert_eq!(matches(alice, &format!("meteor{steps}")), 1);
        for seq in 1..=steps {
            assert_eq!(matches(alice, &format!("lantern{:05}", seq + 1)), 0);
        }
    };
    assert_eq!(matches(&alice, "comet"), (rows - 1 - 2 * steps) as i64);
    // Deletions while it ran owe the next one.
    assert!(refill(&mut alice) > 1);
    check(&alice);
    assert_eq!(hit(&alice, &format!("lantern{:05} comet", rows)), 1);
    assert_eq!(refill(&mut alice), 1, "nothing is owed");
}

/// Only a deletion or another text owes a refill, and a store that nobody looked at does.
#[test]
fn a_refill_is_owed_only_after_a_change() {
    let mut alice = three_channels();
    let changes = |alice: &Core| alice.probe.lock().expect("db").total_changes();
    let sql = |alice: &Core, sql: &str| {
        let db = alice.probe.lock().expect("db");
        db.execute_batch(sql).expect(sql);
    };
    let does_nothing = |alice: &mut Core| {
        let before = changes(alice);
        assert!(!alice.core.refill_search_step().expect("step"));
        changes(alice) == before
    };
    assert!(does_nothing(&mut alice), "a new store");
    put(&alice, QUIET, 1, NOW, "comet");
    put(&alice, QUIET, 2, NOW, "zebra");
    sql(&alice, "UPDATE app_search_rows SET body=body");
    assert!(does_nothing(&mut alice), "nothing went");
    for change in [
        "UPDATE app_search_rows SET body='meteor' WHERE seq=1",
        "DELETE FROM app_search_rows WHERE seq=1",
        "DELETE FROM app_meta WHERE k='search_owed'",
    ] {
        sql(&alice, change);
        alice = alice.reopen();
        assert!(!does_nothing(&mut alice), "{change}");
        assert!(does_nothing(&mut alice), "{change}: once");
    }
    // Without the full-text index nothing is owed.
    sql(
        &alice,
        "DELETE FROM app_search_rows; UPDATE app_meta SET v=x'00' WHERE k='search_fts5'",
    );
    assert!(does_nothing(&mut alice));
}
