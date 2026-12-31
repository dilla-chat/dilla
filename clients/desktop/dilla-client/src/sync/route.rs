//! Which gateway frames leave the sync engine, and for which area. The engine consumes the MLS and structure ops
//! ([`SYNC_CONSUMED`]: engine.ts `onFrame` and controller.ts `community.changed`); every other op the instance sends to an
//! app (`internal/gateway/frame.go`; the test below reads it) is handed to the one [`Area`] that owns it, through
//! [`crate::sync::SyncHooks::area_frame`] and [`dispatch`], to that area's [`AreaFrames`] implementation.
//!
//! The table is Task 1's: a Wave 1 task implements its area's [`AreaFrames::on_frame`] in its own feature module and does
//! not edit this file (clients/desktop/OWNERSHIP.md).

use std::sync::Arc;

use crate::client::Inner;
use crate::features::{self, Area};
use crate::gateway::frames::{Frame, Op};

/// The ops the sync engine consumes itself ([`crate::sync::Engine`]'s `on_frame`). `epoch.changed` is consumed by being
/// dropped, as engine.ts drops it.
pub(crate) const SYNC_CONSUMED: &[u8] = &[
    Op::HANDSHAKE,
    Op::COMMIT_NEEDED,
    Op::EPOCH_CHANGED,
    Op::MESSAGE_CT,
    Op::WELCOME,
    Op::MESSAGE_DELETED,
    Op::FILES_REMOVED,
    Op::COMMUNITY_CHANGED,
    // Part C wave 2: the account record's nudge, for the account's sync (`crate::account::sync`).
    Op::ACCOUNT_CHANGED,
    // Part C wave 4: a newcomer wants a channel's history, for the sharer (`crate::features::history`).
    Op::HISTORY_WANTED,
];

/// The area an op the sync engine does not consume goes to, or `None` (a transport op, or one this app has no use for).
/// `op` is a gateway op number ([`Op`] holds them as constants).
pub(crate) fn route(op: u8) -> Option<Area> {
    Some(match op {
        // controller.ts `incomingPresence`: the member list's presence (Task 14).
        Op::PRESENCE => Area::Members,
        // controller.ts `incomingTypingFrame`: the typing indicator (Task 9).
        Op::TYPING => Area::Messages,
        // controller.ts `ownVoiceState` and `calls.onFrame`: the voice roster and this device's call (Task 17).
        Op::VOICE_STATE => Area::Voice,
        // `calls.onFrame` for op 53, and `incomingAFKAway` (admin/afk.ts): rings and the AFK move (Task 18).
        Op::CALL_RING | Op::AFK_AWAY => Area::Ring,
        // `setConnection({ appBuild })`: the update-required surface (Task 24).
        Op::APP_BUILD => Area::Diagnostics,
        // The Bot's catalog, hints and replies (Task 20).
        Op::BOT_CATALOG | Op::BOT_STATE_CHANGED | Op::BOT_REPLY => Area::Bot,
        _ => return None,
    })
}

/// A feature that receives gateway frames. Runs on the gateway's event loop: it must return at once (spawn anything
/// slow on [`Inner::spawn`]) and publish what changed through [`Inner::publish`].
pub(crate) trait AreaFrames {
    fn on_frame(inner: &Arc<Inner>, f: &Frame);
}

/// Hands `f` to `area`'s feature.
pub(crate) fn dispatch(area: Area, inner: &Arc<Inner>, f: &Frame) {
    match area {
        Area::Messages => <features::messages::Messages as AreaFrames>::on_frame(inner, f),
        Area::Members => <features::members::Members as AreaFrames>::on_frame(inner, f),
        Area::Voice => <features::voice::Voice as AreaFrames>::on_frame(inner, f),
        Area::Ring => <features::ring::Ring as AreaFrames>::on_frame(inner, f),
        Area::Bot => <features::bot::Bot as AreaFrames>::on_frame(inner, f),
        Area::Diagnostics => <features::diagnostics::Diagnostics as AreaFrames>::on_frame(inner, f),
        // No op routes to these areas.
        Area::Shell
        | Area::Reactions
        | Area::Threads
        | Area::Attachments
        | Area::Dms
        | Area::ServerSettings
        | Area::UserSettings
        | Area::VoiceSettings
        | Area::BotAdmin
        | Area::Notify
        | Area::Search
        | Area::Onboarding
        | Area::Factors
        | Area::Instances
        | Area::Soundboard => {}
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The ops the instance sends to a client connection, read from its opcode table (`opSpecs` in
    /// `internal/gateway/frame.go`: every opcode without `fromClient: true`), as (name, number). The table is what the
    /// gateway encodes and decodes by, so an opcode missing from it cannot be sent. It does not say which kind of
    /// connection (a person's app or the Bot runtime) an op goes to: [`NOT_ROUTED`] does.
    fn server_to_client_ops(frame_go: &str) -> Vec<(String, u8)> {
        let code = || {
            frame_go
                .lines()
                .map(|l| l.split("//").next().unwrap_or_default().trim())
        };
        // `OpHello          Op = 0`
        let mut numbers = std::collections::BTreeMap::new();
        for line in code() {
            if let [name, "Op", "=", n] = line.split_whitespace().collect::<Vec<_>>()[..]
                && name.starts_with("Op")
            {
                numbers.insert(name.to_owned(), n.parse::<u8>().expect("an op is a byte"));
            }
        }
        // `OpHello:    {elements: 9},`
        let mut ops = Vec::new();
        let mut specs = 0;
        for line in code()
            .skip_while(|l| !l.starts_with("var opSpecs = "))
            .skip(1)
            .take_while(|l| *l != "}")
            .filter(|l| !l.is_empty())
        {
            let (name, spec) = line.split_once(':').expect("one opcode a line");
            let number = *numbers.get(name).expect("a declared opcode");
            assert!(spec.trim().starts_with('{'), "one opcode a line: {line}");
            specs += 1;
            if !spec.contains("fromClient: true") {
                ops.push((name.to_owned(), number));
            }
        }
        assert_eq!(specs, numbers.len(), "every opcode has one spec");
        ops
    }

    /// The ops the instance sends that neither the sync engine consumes nor an area receives, and why.
    const NOT_ROUTED: &[(&str, &str)] = &[
        ("OpHello", "transport: the gateway client's handshake"),
        ("OpReady", "transport: the gateway client's handshake"),
        (
            "OpResumed",
            "transport: this client never sends resume, it identifies again",
        ),
        (
            "OpInvalidSession",
            "transport: the gateway client reconnects",
        ),
        (
            "OpHeartbeatAck",
            "transport: the gateway client's heartbeat",
        ),
        ("OpReconnect", "transport: the gateway client reconnects"),
        (
            "OpError",
            "transport: the gateway client reads it during the handshake",
        ),
        ("OpResponse", "transport: the socket requests' answers"),
        (
            "OpMessagePlain",
            "a post in a server-readable channel, which does not open in this app",
        ),
        ("OpInteraction", "nothing in the instance sends it"),
        ("OpBotCommand", "to the Bot runtime's connection only"),
        ("OpBotEvent", "to the Bot runtime's connection only"),
        ("OpBotWebhook", "to the Bot runtime's connection only"),
    ];

    /// Every op the instance sends that has no owner here, and every stale row of [`NOT_ROUTED`].
    fn op_problems(frame_go: &str) -> Vec<String> {
        let ops = server_to_client_ops(frame_go);
        let mut problems = Vec::new();
        for (name, op) in &ops {
            let owned = SYNC_CONSUMED.contains(op) || route(*op).is_some();
            let listed = NOT_ROUTED.iter().any(|(n, _)| n == name);
            if owned == listed {
                problems.push(format!("{name} ({op}): owned {owned}, not routed {listed}"));
            }
        }
        for (name, _) in NOT_ROUTED {
            if !ops.iter().any(|(n, _)| n == name) {
                problems.push(format!(
                    "{name} is listed, but the instance does not send it"
                ));
            }
        }
        problems
    }

    /// The Go source at `path` with LF line ends: a Windows checkout has CRLF, and [`with_op`] matches whole lines.
    fn go_source(path: &Path) -> String {
        let text = std::fs::read_to_string(path).expect("the gateway's opcode table");
        text.replace("\r\n", "\n")
    }

    /// `frame_go` (from [`go_source`]) with one more opcode, `OpNew`, declared and given `spec`.
    fn with_op(frame_go: &str, spec: &str) -> String {
        let mut text = frame_go.to_owned();
        for (after, new) in [
            ("const (\n", "\tOpNew Op = 200\n".to_owned()),
            (
                "var opSpecs = map[Op]opSpec{\n",
                format!("\tOpNew: {spec},\n"),
            ),
        ] {
            assert!(text.contains(after), "nothing to insert after: {after:?}");
            text = text.replacen(after, &format!("{after}{new}"), 1);
        }
        text
    }

    /// A Windows checkout has CRLF line ends: the opcode table reads the same, and an op is inserted into it.
    #[test]
    fn the_opcode_table_reads_the_same_with_crlf() {
        let unix = "package gateway\n\nconst (\n\tOpHello    Op = 0 // first\n\tOpIdentify Op = 1\n)\n\n\
                    var opSpecs = map[Op]opSpec{\n\tOpHello:    {elements: 9},\n\t// a note\n\
                    \tOpIdentify: {elements: 5, fromClient: true},\n}\n";
        let windows = unix.replace('\n', "\r\n");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("frame.go");
        for text in [unix, &windows] {
            std::fs::write(&file, text).unwrap();
            let text = go_source(&file);
            assert_eq!(server_to_client_ops(&text), [("OpHello".to_owned(), 0)]);
            assert_eq!(
                server_to_client_ops(&with_op(&text, "{elements: 1}")),
                [("OpNew".to_owned(), 200), ("OpHello".to_owned(), 0)]
            );
        }
    }

    /// Every op the instance sends is consumed by the sync engine, routed to an area, or listed with the reason it is
    /// neither; and no op at all is both consumed and routed.
    #[test]
    fn route_table_covers_the_servers_ops() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../internal/gateway/frame.go");
        let frame_go = go_source(&path);
        let sent = server_to_client_ops(&frame_go).len();
        assert!(sent > 25, "only {sent} opcodes were read");
        assert_eq!(op_problems(&frame_go), Vec::<String>::new());
        for op in 0..=u8::MAX {
            assert!(
                !(SYNC_CONSUMED.contains(&op) && route(op).is_some()),
                "op {op} is both consumed by sync and routed to {:?}",
                route(op)
            );
        }

        // A new op the instance sends has no owner here; one a client sends needs none.
        assert_eq!(
            op_problems(&with_op(&frame_go, "{elements: 1}")),
            ["OpNew (200): owned false, not routed false"]
        );
        assert!(op_problems(&with_op(&frame_go, "{elements: 1, fromClient: true}")).is_empty());
    }

    /// The transport ops (hello .. response) never reach an area: the gateway and the socket requests own them.
    #[test]
    fn transport_ops_are_not_routed() {
        for op in [
            Op::HELLO,
            Op::IDENTIFY,
            Op::READY,
            Op::INVALID_SESSION,
            Op::HEARTBEAT,
            Op::HEARTBEAT_ACK,
            Op::RECONNECT,
            Op::ERROR,
            Op::COMMIT_ACK,
            Op::REQUEST,
            Op::RESPONSE,
        ] {
            assert_eq!(route(op), None, "op {op}");
        }
    }
}
