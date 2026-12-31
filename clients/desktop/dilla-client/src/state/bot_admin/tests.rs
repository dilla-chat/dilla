//! Ports of `bot/admin.test.ts`, `bot/provider-status.test.ts`, `bot/moderation-log.test.ts` and the decoding and
//! playhead cases of `voice/music.test.ts`: the same inputs, the same outputs.
use super::*;

/// R20: a moderation-log case prints neither its reason, its excerpt (sealed evidence) nor its actor.
#[test]
fn a_moderation_case_keeps_its_reason_excerpt_and_actor_out_of_debug() {
    let case = ModerationCase {
        key: "k1".into(),
        channel_id: "c".repeat(32),
        actor_id: "a".repeat(32),
        message_id: "m".repeat(32),
        revision: "1".into(),
        reason: "secret-reason".into(),
        action: "warn".into(),
        excerpt: "secret-excerpt".into(),
        received_at: "0".into(),
    };
    let page = ModerationPage {
        status: 1,
        cases: vec![case.clone()],
        voice: Vec::new(),
        next_cursor: None,
    };
    for shown in [format!("{case:?}"), format!("{page:#?}")] {
        assert!(!shown.contains("secret"), "reason or excerpt");
        assert!(!shown.contains(&"a".repeat(32)), "the actor");
        assert!(
            !shown.contains(&"m".repeat(32)) && !shown.contains(&"c".repeat(32)),
            "the message and channel the case is tied to"
        );
    }
}

fn b(n: u8) -> Value {
    Value::Bytes(vec![n; 16])
}
fn u(n: u64) -> Value {
    Value::Uint(n)
}
fn t(s: &str) -> Value {
    Value::Text(s.to_owned())
}
fn arr_of(items: Vec<Value>) -> Value {
    Value::Array(items)
}
fn community() -> CommunityId {
    CommunityId([0x11; 16])
}
fn hex_of(n: u8) -> String {
    hex(&[n; 16])
}

#[test]
fn sealed_operations_are_the_catalogs() {
    // Welcome settings are app operations 101 and 102; moderation evidence is 161; the status read is itself.
    assert_eq!([1, 2, 61].map(sealed_operation), [101, 102, 161]);
    assert_eq!(sealed_operation(BOT_STATUS_READ), 94);
    assert_eq!([71, 10, 84].map(sealed_operation), [91, 92, 93]);
    assert_eq!(sealed_operation(PROVIDER_STATUS), 124);
}

#[test]
fn the_status_read_round_trips() {
    let status = BotPageStatus {
        needs_re_add: vec![ChannelId([0x70; 16])],
        music_starts: vec![MusicStart {
            first_frame_ms: 640,
            cold: true,
        }],
    };
    assert_eq!(
        decode_bot_status(&encode_bot_status(&status)).unwrap(),
        status
    );
}

#[test]
fn the_status_is_decoded_strictly() {
    let enc = |v: Value| v.encode();
    assert!(decode_bot_status(&enc(arr_of(vec![u(2), arr_of(vec![]), arr_of(vec![])]))).is_err());
    assert!(
        decode_bot_status(&enc(arr_of(vec![
            u(1),
            arr_of(vec![Value::Bytes(vec![1])]),
            arr_of(vec![])
        ])))
        .is_err()
    );
    let twenty_one = (0..21).map(|_| arr_of(vec![u(1), u(0)])).collect();
    assert!(
        decode_bot_status(&enc(arr_of(vec![u(1), arr_of(vec![]), arr_of(twenty_one)]))).is_err()
    );
    assert!(
        decode_bot_status(&enc(arr_of(vec![
            u(1),
            arr_of(vec![]),
            arr_of(vec![arr_of(vec![u(1), u(2)])])
        ])))
        .is_err()
    );
}

#[test]
fn the_webhook_list_rows_decode() {
    let body = arr_of(vec![arr_of(vec![
        b(0x77),
        b(0x88),
        t("CI"),
        Value::Null,
        u(1),
        u(1_800_000_000),
        Value::Null,
    ])])
    .encode();
    assert_eq!(
        decode_bot_webhooks(&body).unwrap(),
        vec![BotWebhook {
            webhook_id: [0x77; 16],
            channel_id: ChannelId([0x88; 16]),
            name: "CI".to_owned(),
            avatar: None,
            allow_everyone: true,
            created_at: 1_800_000_000,
            rotated_at: None,
        }]
    );
}

#[test]
fn the_webhook_label_line_is_read_and_every_other_text_left_alone() {
    let id = "77".repeat(16);
    let avatar = "a7".repeat(32);
    let label = format!("[dilla-webhook:v1:{id}:Terraria%3A Hardcore:{avatar}]");
    assert_eq!(
        decode_webhook_label(&format!("boss down\n{label}")),
        Some(WebhookLabel {
            text: "boss down".to_owned(),
            webhook_id: id.clone(),
            name: "Terraria: Hardcore".to_owned(),
            avatar_id: Some(avatar),
        })
    );
    let plain = decode_webhook_label(&format!("hi\n[dilla-webhook:v1:{id}:CI]")).unwrap();
    assert_eq!(
        (plain.text.as_str(), plain.name.as_str(), plain.avatar_id),
        ("hi", "CI", None)
    );
    // A defanged marker, a label that is not the last line, and a malformed id are not labels.
    assert_eq!(
        decode_webhook_label(&format!("(dilla-webhook:v1:{id}:CI]")),
        None
    );
    assert_eq!(
        decode_webhook_label(&format!("[dilla-webhook:v1:{id}:CI]\nmore")),
        None
    );
    assert_eq!(decode_webhook_label("x\n[dilla-webhook:v1:zz:CI]"), None);
    // A name that is not a URI component is no label either.
    assert_eq!(
        decode_webhook_label(&format!("x\n[dilla-webhook:v1:{id}:%ZZ]")),
        None
    );
}

fn overview_v1() -> Vec<u8> {
    arr_of(vec![u(1), b(1), u(0), u(1), u(0)]).encode()
}
fn overview_v2(ops: Vec<u64>) -> Vec<u8> {
    arr_of(vec![
        u(2),
        b(1),
        u(0),
        u(1),
        u(0),
        arr_of(ops.into_iter().map(u).collect()),
    ])
    .encode()
}

#[test]
fn the_overview_capability_is_read_as_the_web_client_reads_it() {
    assert_eq!(decode_music_provider_capability(&overview_v1()), Ok(false));
    assert_eq!(
        decode_music_provider_capability(&overview_v2(vec![23, 24, 1])),
        Ok(true)
    );
    assert_eq!(
        decode_music_provider_capability(&overview_v2(vec![23, 1])),
        Ok(false)
    );
    let short = arr_of(vec![u(2), b(1), u(0), u(1), u(0)]).encode();
    assert!(decode_music_provider_capability(&short).is_err());
    let flag2 = arr_of(vec![u(1), b(1), u(0), u(2), u(0)]).encode();
    assert!(decode_music_provider_capability(&flag2).is_err());
    let zero_id = arr_of(vec![u(1), b(0), u(0), u(1), u(0)]).encode();
    assert!(decode_music_provider_capability(&zero_id).is_err());
    assert!(decode_music_provider_capability(&overview_v2(vec![24, 24])).is_err());
    assert!(decode_music_provider_capability(&overview_v2((0..33).collect())).is_err());
    assert!(decode_music_provider_capability(&overview_v2(vec![256])).is_err());
    assert!(decode_music_provider_capability(&[0u8; 129]).is_err());
}

#[test]
fn the_provider_status_decodes_with_its_reserved_slots() {
    let status = |setup: u64, reason: u64| {
        arr_of(vec![
            u(1),
            b(1),
            u(1_800_000_000),
            u(0),
            u(0),
            u(0),
            u(0),
            u(setup),
            u(reason),
        ])
        .encode()
    };
    let ok = decode_music_provider_status(&status(1, 0)).unwrap();
    assert_eq!(ok.youtube_playback, ProviderSetup::Configured);
    assert_eq!(ok.youtube_reason, ProviderReason::None);
    assert_eq!(
        decode_music_provider_status(&status(2, 8))
            .unwrap()
            .youtube_reason,
        ProviderReason::DependenciesMissing
    );
    // Reason ids 1 to 7 are retired and refused; so is any id past the last.
    assert!(decode_music_provider_status(&status(1, 3)).is_err());
    assert!(decode_music_provider_status(&status(1, 11)).is_err());
    assert!(decode_music_provider_status(&status(3, 0)).is_err());
    assert!(decode_music_provider_status(&[0u8; 513]).is_err());
}

fn case_row(community_hex: &str) -> Value {
    arr_of(vec![
        t(community_hex),
        t(&hex_of(2)),
        t(&hex_of(3)),
        t(&hex_of(4)),
        t(&hex_of(5)),
        u(2),
        t("spam"),
        t("remove"),
        t("buy now"),
        u(1_800_000_000),
    ])
}

#[test]
fn automatic_cases_are_a_page_of_rows() {
    let data = arr_of(vec![
        u(1),
        arr_of(vec![case_row(&hex_of(0x11))]),
        Value::Null,
    ])
    .encode();
    let (cases, cursor) = decode_moderation_page(MODERATION_CASES, &data, &community()).unwrap();
    assert_eq!(cursor, None);
    assert_eq!(
        cases,
        vec![ModerationCase {
            key: format!("{}:2", hex_of(5)),
            channel_id: hex_of(3),
            actor_id: hex_of(4),
            message_id: hex_of(5),
            revision: "2".to_owned(),
            reason: "spam".to_owned(),
            action: "remove".to_owned(),
            excerpt: "buy now".to_owned(),
            received_at: "1800000000".to_owned(),
        }]
    );
}

#[test]
fn manual_evidence_carries_its_cursor_as_hex() {
    let data = arr_of(vec![
        u(1),
        arr_of(vec![arr_of(vec![
            b(7),
            t("warn"),
            t("rude"),
            t(""),
            u(1_800_000_001),
        ])]),
        Value::Bytes(vec![0xab, 0xcd]),
    ])
    .encode();
    let (cases, cursor) = decode_moderation_page(MODERATION_EVIDENCE, &data, &community()).unwrap();
    assert_eq!(cursor.as_deref(), Some("abcd"));
    assert_eq!(cases[0].key, format!("manual:{}", "07".repeat(16)));
    assert_eq!(
        (cases[0].action.as_str(), cases[0].reason.as_str()),
        ("warn", "rude")
    );
}

fn page_of(rows: Vec<Value>, cursor: Value) -> Vec<u8> {
    arr_of(vec![u(1), arr_of(rows), cursor]).encode()
}

/// The Bot says `remove` for a file until every app has read this version. Any other word still refuses the page.
#[test]
fn a_page_with_remove_file_decodes() {
    let page = |action: &str| {
        let row = arr_of(vec![b(7), t(action), t("spam"), t(""), u(1_800_000_001)]);
        decode_moderation_page(
            MODERATION_EVIDENCE,
            &page_of(vec![row], Value::Null),
            &community(),
        )
    };
    let (cases, _) = page("remove_file").unwrap();
    assert_eq!(cases[0].action, "remove_file");
    assert!(page("remove_all").is_err());
}

fn manual_row(action: &str, group: Value, seq: Value) -> Vec<Value> {
    vec![
        b(7),
        t(action),
        t("spam"),
        u(1_800_000_001),
        b(9),
        group,
        seq,
    ]
}

fn manual_page(row: Vec<Value>) -> Result<(Vec<ManualCase>, Option<String>), DecodeError> {
    decode_manual_page(&page_of(vec![arr_of(row)], Value::Bytes(vec![0xab, 0xcd])))
}

#[test]
fn a_manual_case_says_where_and_by_whom() {
    assert_eq!(MODERATION_MANUAL, 66);
    assert_eq!(sealed_operation(MODERATION_MANUAL), 166);
    let place = Some((GroupId([8; 16]), 44));
    for (word, action) in [
        ("remove", ManualAction::RemoveMessage),
        ("remove_file", ManualAction::RemoveFile),
        ("a later word", ManualAction::Other),
    ] {
        let (cases, cursor) = manual_page(manual_row(word, b(8), u(44))).unwrap();
        assert_eq!(cursor.as_deref(), Some("abcd"));
        assert_eq!(
            cases,
            vec![ManualCase {
                key: format!("manual:{}", "07".repeat(16)),
                action,
                reason: "spam".to_owned(),
                at: 1_800_000_001,
                moderator: UserId([9; 16]),
                place,
            }]
        );
    }
    let (cases, _) = manual_page(manual_row("warn", Value::Null, Value::Null)).unwrap();
    assert_eq!(
        (cases[0].action, cases[0].place),
        (ManualAction::Warn, None)
    );
    let mut longer = manual_row("remove", b(8), u(44));
    longer.push(t("a later element"));
    assert_eq!(manual_page(longer).unwrap().0[0].place, place);
}

#[test]
fn a_malformed_manual_page_is_refused() {
    let good = || manual_row("remove", b(8), u(44));
    let with = |i: usize, v: Value| {
        let mut row = good();
        row[i] = v;
        row
    };
    for (what, row) in [
        ("a short row", good()[..6].to_vec()),
        (
            "an id of the wrong length",
            with(0, Value::Bytes(vec![7; 15])),
        ),
        ("an action that is no text", with(1, u(1))),
        ("an empty reason", with(2, t(""))),
        ("a reason that is too long", with(2, t(&"r".repeat(1025)))),
        ("a moderator that is no id", with(4, Value::Null)),
        ("a group with no message", with(6, Value::Null)),
        ("a message with no group", with(5, Value::Null)),
        (
            "a removal with no place",
            manual_row("remove", Value::Null, Value::Null),
        ),
        (
            "a file's with no place",
            manual_row("remove_file", Value::Null, Value::Null),
        ),
    ] {
        assert!(manual_page(row).is_err(), "{what}");
    }
    let nine = (0..9).map(|_| arr_of(good())).collect();
    assert!(decode_manual_page(&page_of(nine, Value::Null)).is_err());
    let no_version = arr_of(vec![u(2), arr_of(vec![]), Value::Null]).encode();
    assert!(decode_manual_page(&no_version).is_err());
}

#[test]
fn a_manual_case_keeps_its_reason_and_moderator_out_of_debug() {
    let (cases, _) = manual_page(manual_row("remove", b(8), u(44))).unwrap();
    let shown = format!("{:?}", cases[0]);
    assert!(
        !shown.contains("spam") && !shown.contains("[9, 9") && !shown.contains(&"09".repeat(16))
    );
}

#[test]
fn a_case_from_another_community_and_a_malformed_page_are_refused() {
    let other = arr_of(vec![
        u(1),
        arr_of(vec![case_row(&hex_of(0x22))]),
        Value::Null,
    ])
    .encode();
    assert!(decode_moderation_page(MODERATION_CASES, &other, &community()).is_err());
    let wrong_version = arr_of(vec![u(2), arr_of(vec![]), Value::Null]).encode();
    assert!(decode_moderation_page(MODERATION_EVIDENCE, &wrong_version, &community()).is_err());
    let nine: Vec<Value> = (0..9).map(|_| case_row(&hex_of(0x11))).collect();
    let too_many = arr_of(vec![u(1), arr_of(nine), Value::Null]).encode();
    assert!(decode_moderation_page(MODERATION_CASES, &too_many, &community()).is_err());
}

fn voice_row(event: u8, action: u64, to: Value) -> Value {
    arr_of(vec![
        b(event),
        b(0xa1),
        b(0xa2),
        u(action),
        b(0xc1),
        to,
        u(1_800_000_000 + u64::from(event)),
    ])
}

/// Batch 4: the voice page (operation 65) decodes every action, a move with its destination, the cursor as hex.
#[test]
fn voice_page_decodes_every_action() {
    assert_eq!(MODERATION_VOICE, 65);
    assert_eq!(sealed_operation(MODERATION_VOICE), 165);
    let rows: Vec<Value> = (1..=6u8)
        .map(|n| {
            let to = if n == 5 { b(0xc2) } else { Value::Null };
            voice_row(n, u64::from(n), to)
        })
        .collect();
    let data = arr_of(vec![u(1), arr_of(rows), Value::Bytes(vec![0x0f])]).encode();
    let (cases, cursor) = decode_voice_page(&data).unwrap();
    assert_eq!(cursor.as_deref(), Some("0f"));
    let actions: Vec<VoiceAction> = cases.iter().map(|c| c.action).collect();
    assert_eq!(
        actions,
        [
            VoiceAction::Mute,
            VoiceAction::Unmute,
            VoiceAction::Deafen,
            VoiceAction::Undeafen,
            VoiceAction::Move,
            VoiceAction::Disconnect,
        ]
    );
    let moved = &cases[4];
    assert_eq!(
        moved,
        &VoiceCase {
            key: format!("voice:{}", hex_of(5)),
            actor: UserId([0xa1; 16]),
            target: UserId([0xa2; 16]),
            action: VoiceAction::Move,
            channel: ChannelId([0xc1; 16]),
            to_channel: Some(ChannelId([0xc2; 16])),
            at: 1_800_000_005,
        }
    );
    assert!(cases.iter().filter(|c| c.to_channel.is_some()).count() == 1);
    let shown = format!("{moved:?}");
    assert!(
        !shown.contains(&"a1".repeat(16)) && !shown.contains(&"a2".repeat(16)),
        "a voice case's Debug names neither the actor nor the target"
    );
}

/// An unknown action, a move without its destination, a destination on anything else and a wrong row are refused: the
/// page is strict.
#[test]
fn an_unknown_voice_action_is_refused() {
    let page = |row: Value| arr_of(vec![u(1), arr_of(vec![row]), Value::Null]).encode();
    assert!(decode_voice_page(&page(voice_row(1, 1, Value::Null))).is_ok());
    assert!(decode_voice_page(&page(voice_row(1, 7, Value::Null))).is_err());
    assert!(decode_voice_page(&page(voice_row(1, 0, Value::Null))).is_err());
    assert!(decode_voice_page(&page(voice_row(1, 5, Value::Null))).is_err());
    assert!(decode_voice_page(&page(voice_row(1, 6, b(2)))).is_err());
    assert!(decode_voice_page(&page(arr_of(vec![b(1), b(2)]))).is_err());
    let nine: Vec<Value> = (0..9).map(|n| voice_row(n, 1, Value::Null)).collect();
    assert!(decode_voice_page(&arr_of(vec![u(1), arr_of(nine), Value::Null]).encode()).is_err());
    assert!(decode_voice_page(&arr_of(vec![u(2), arr_of(vec![]), Value::Null]).encode()).is_err());
}

fn track_row(item: &str, video: &str, requester: Value) -> Value {
    arr_of(vec![
        t(item),
        t("youtube"),
        t(video),
        t("Track"),
        t("Artist"),
        t(""),
        u(120_000),
        requester,
    ])
}

fn snapshot(revision: u64, paused: u64, can_control: u64, tail: Vec<Value>) -> Vec<u8> {
    let mut row = vec![
        u(1),
        u(revision),
        track_row(&hex_of(0xef), "abcdefghijk", b(1)),
        arr_of(vec![]),
        u(0),
        u(paused),
        u(75),
        u(0),
        u(0),
        u(can_control),
    ];
    row.extend(tail);
    arr_of(row).encode()
}

#[test]
fn a_snapshot_decodes_with_the_requester_the_bot_recorded() {
    let s = decode_music_snapshot(&snapshot(1, 0, 1, vec![]), 5).unwrap();
    assert_eq!(s.revision, 1);
    assert_eq!(s.track.as_ref().map(|t| t.title.as_str()), Some("Track"));
    // A byte string in slot 7 is no requester.
    assert_eq!(s.track.as_ref().unwrap().requester, None);
    assert_eq!(
        (s.volume, s.paused, s.shuffle, s.repeat, s.can_control),
        (75, false, false, Repeat::Off, true)
    );
    assert_eq!(s.clock, None);
    let queued = arr_of(vec![
        u(1),
        u(2),
        Value::Null,
        arr_of(vec![track_row(
            &hex_of(0x01),
            "ABCDEFGHIJK",
            t(&hex_of(0x44)),
        )]),
        u(0),
        u(0),
        u(50),
        u(1),
        u(2),
        u(0),
    ])
    .encode();
    let s = decode_music_snapshot(&queued, 5).unwrap();
    assert_eq!(s.queue[0].requester, Some(UserId([0x44; 16])));
    assert_eq!(
        (s.shuffle, s.repeat, s.can_control),
        (true, Repeat::All, false)
    );
}

#[test]
fn a_snapshot_tolerates_a_newer_bot_and_refuses_a_malformed_one() {
    // 12 slots: the stamp; 13: a bounded queue's total.
    let stamped = snapshot(3, 0, 1, vec![u(1_000), u(1_600)]);
    let s = decode_music_snapshot(&stamped, 9_000).unwrap();
    assert_eq!(
        s.clock,
        Some(PlayheadClock {
            elapsed_ms: 600,
            received_at_ms: 9_000
        })
    );
    let bounded = snapshot(3, 0, 1, vec![u(0), u(0), u(7)]);
    assert_eq!(
        decode_music_snapshot(&bounded, 0).unwrap().queue_total,
        Some(7)
    );
    let under = snapshot(3, 0, 1, vec![u(0), u(0), u(0)]);
    assert_eq!(decode_music_snapshot(&under, 0).unwrap().queue_total, None);
    assert!(decode_music_snapshot(&arr_of(vec![u(1)]).encode(), 0).is_err());
    assert!(decode_music_snapshot(&snapshot(1, 2, 1, vec![]), 0).is_err());
    let bad_provider = arr_of(vec![
        u(1),
        u(1),
        arr_of(vec![
            t(&hex_of(1)),
            t("spotify"),
            t("abcdefghijk"),
            t("T"),
            t("A"),
            t(""),
            u(1),
            u(0),
        ]),
        arr_of(vec![]),
        u(0),
        u(0),
        u(1),
        u(0),
        u(0),
        u(0),
    ])
    .encode();
    assert!(decode_music_snapshot(&bad_provider, 0).is_err());
}

#[test]
fn the_playhead_runs_on_only_from_the_bots_stamp() {
    let mut s =
        decode_music_snapshot(&snapshot(1, 0, 1, vec![u(1_000), u(1_600)]), 10_000).unwrap();
    s.position_ms = 5_000;
    // 5 s + the Bot's 600 ms + 2 s of local time since the snapshot arrived.
    assert_eq!(playhead_ms(&s, 12_000), 7_600);
    // Clamped to the track.
    assert_eq!(playhead_ms(&s, 10_000_000), 120_000);
    // Paused: the position as it is.
    s.paused = true;
    assert_eq!(playhead_ms(&s, 12_000), 5_000);
    // An older Bot (no stamp): static.
    s.paused = false;
    s.clock = None;
    assert_eq!(playhead_ms(&s, 12_000), 5_000);
}

#[test]
fn search_results_have_stable_ids_and_a_watch_address() {
    let row = |id: &str| {
        arr_of(vec![
            t(id),
            t("youtube"),
            t("abcdefghijk"),
            t("Song"),
            t("Band"),
            t(""),
            u(61_000),
            t(""),
        ])
    };
    let data = arr_of(vec![u(1), arr_of(vec![row("yt:abcdefghijk")])]).encode();
    let r = decode_music_search(&data).unwrap();
    assert_eq!(r[0].track.id, "yt:abcdefghijk");
    assert_eq!(r[0].input, "https://www.youtube.com/watch?v=abcdefghijk");
    // An id that does not name its video is refused.
    let forged = arr_of(vec![u(1), arr_of(vec![row("yt:zzzzzzzzzzz")])]).encode();
    assert!(decode_music_search(&forged).is_err());
}

fn snapshot_with(title: &str, queue: Vec<Value>) -> Vec<u8> {
    let track = arr_of(vec![
        t(&hex_of(1)),
        t("youtube"),
        t("abcdefghijk"),
        t(title),
        t("A"),
        t(""),
        u(1),
        u(0),
    ]);
    arr_of(vec![
        u(1),
        u(1),
        track,
        arr_of(queue),
        u(0),
        u(0),
        u(50),
        u(0),
        u(0),
        u(0),
    ])
    .encode()
}

#[test]
fn metadata_and_queue_are_capped_as_the_go_bot_caps_them() {
    // 512 bytes of metadata pass, 513 are refused (internal/bot/music/queue.go MaxMetadataBytes).
    assert!(decode_music_snapshot(&snapshot_with(&"x".repeat(512), vec![]), 0).is_ok());
    assert!(decode_music_snapshot(&snapshot_with(&"x".repeat(513), vec![]), 0).is_err());
    // 500 upcoming tracks pass, 501 are refused (QueueLimit).
    let queued = |n: usize| {
        (0..n)
            .map(|_| track_row(&hex_of(2), "abcdefghijk", Value::Null))
            .collect::<Vec<_>>()
    };
    assert!(decode_music_snapshot(&snapshot_with("T", queued(500)), 0).is_ok());
    assert!(decode_music_snapshot(&snapshot_with("T", queued(501)), 0).is_err());
    // A search result obeys the same metadata cap.
    let hit = |title: &str| {
        arr_of(vec![
            u(1),
            arr_of(vec![arr_of(vec![
                t("yt:abcdefghijk"),
                t("youtube"),
                t("abcdefghijk"),
                t(title),
                t("B"),
                t(""),
                u(1),
                t(""),
            ])]),
        ])
        .encode()
    };
    assert!(decode_music_search(&hit(&"x".repeat(512))).is_ok());
    assert!(decode_music_search(&hit(&"x".repeat(513))).is_err());
}

#[test]
fn the_player_time_is_m_ss() {
    assert_eq!(player_time(0.0), "0:00");
    assert_eq!(player_time(37.9), "0:37");
    assert_eq!(player_time(214.0), "3:34");
    assert_eq!(player_time(-5.0), "0:00");
}

#[test]
fn the_health_line_names_the_state_and_its_time() {
    let status = |state, since| BotCatalog {
        state,
        since,
        fingerprint: None,
        bot_channels: None,
    };
    assert_eq!(
        health_line(&status(CatalogState::Ready, Some(5))),
        Some(("bot.health.ok", None))
    );
    assert_eq!(
        health_line(&status(CatalogState::Degraded, None)),
        Some(("bot.health.failingNow", None))
    );
    assert_eq!(
        health_line(&status(CatalogState::Offline, Some(9))),
        Some(("bot.health.offline", Some(9)))
    );
    assert_eq!(health_line(&status(CatalogState::Other, None)), None);
}

#[test]
fn an_installation_row_is_scoped_to_its_community() {
    let row = |community: u8| {
        arr_of(vec![
            b(1),
            b(community),
            u(3),
            u(2),
            Value::Null,
            Value::Null,
            u(0b11),
            u(7),
            u(3),
            u(2),
            t("1.4.0"),
            u(75),
            u(30),
        ])
    };
    let ok = decode_installation(&row(0x11), &community()).unwrap();
    assert_eq!(
        (ok.state, ok.music_volume, ok.music_idle_minutes),
        (3, 75, 30)
    );
    assert_eq!((ok.restart_requested, ok.restart_handled), (3, 2));
    assert!(decode_installation(&row(0x22), &community()).is_err());
    let bad_volume = arr_of(vec![
        b(1),
        b(0x11),
        u(3),
        u(2),
        Value::Null,
        Value::Null,
        u(1),
        u(7),
        u(0),
        u(0),
        Value::Null,
        u(60),
        u(30),
    ]);
    assert!(decode_installation(&bad_volume, &community()).is_err());
}

/// W screens/voice/music.tsx `MARKER`: the marker is the body's final line, three 32-digit lower-case hex groups.
#[test]
fn the_music_marker_is_the_final_line_only() {
    let id = "ab".repeat(16);
    let body = format!("Now playing\n[dilla-music:v1:{id}:{id}:{id}]");
    let marker = music_marker(&body).unwrap();
    assert_eq!(marker.item, id);
    assert_eq!(marker.voice_channel, ChannelId([0xab; 16]));
    assert_eq!(marker.requester, UserId([0xab; 16]));
    let upper = "AB".repeat(16);
    assert!(music_marker(&format!("x\n[dilla-music:v1:{upper}:{upper}:{upper}]")).is_none());
    assert!(music_marker(&format!("{body}\nx")).is_none());
    let short = "ab".repeat(15) + "a";
    assert!(music_marker(&format!("[dilla-music:v1:{id}:{id}:{short}]")).is_none());
    assert!(music_marker(&format!("[dilla-music:v1:{id}:{id}:{id}]")).is_some());
    // MARKER has no start anchor, so text glued to the marker still matches.
    let glued = music_marker(&format!("junk[dilla-music:v1:{id}:{id}:{id}]")).unwrap();
    assert_eq!(glued.item, id);
}
