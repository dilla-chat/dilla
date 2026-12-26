//! The HTTP client against the server's route manifest, a mock server, and a real dillad.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::Duration;

use dilla_client::http::routes::{
    self, GetAccountMe, GetBackup, ListCommunities, NegotiateSession, NegotiatedAnswer, NoBody,
    PasswordLogin, PasswordLoginAnswer, Reply, Transport,
};
use dilla_client::http::{AuthToken, ReqwestHttp, fill_path};
use dilla_client::seams::{Http, HttpError, Route};
use url::Url;

// ---- route_table_matches_the_server_manifest ----

/// Where the instance serves each route: `protocol/socket-routes.json`, which `npm run check:socket-routes` and
/// `internal/dillad` `TestSocketRouteManifestMatchesTheMux` hold to dillad's own registrations.
fn server_manifest() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../protocol/socket-routes.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the route manifest"))
        .expect("the route manifest is JSON")
}

/// The routes this app sends as a request frame built by hand, not through [`routes::TABLE`]: (route, where). Nothing here
/// checks those callers' paths; the list says only that the route is known, and that it is a socket route.
const SENT_WITHOUT_THE_TABLE: &[(&str, &str)] = &[
    (
        "GET /v1/channels/{id}/history-policy",
        "features/server_admin.rs, features/history/share.rs",
    ),
    (
        "PUT /v1/channels/{id}/history-policy",
        "features/server_admin.rs",
    ),
    (
        "GET /v1/channels/{id}/permissions",
        "features/history/share.rs",
    ),
    (
        "GET /v1/communities/{community}/bot/catalog",
        "features/bot/io.rs",
    ),
    (
        "GET /v1/communities/{community}/bot/channels",
        "features/bot/io.rs",
    ),
    (
        "POST /v1/communities/{community}/bot/commands",
        "features/bot/io.rs",
    ),
    ("GET /v1/history/requests", "features/history/share.rs"),
    (
        "GET /v1/history/requests/{id}",
        "features/history/receive.rs",
    ),
    (
        "POST /v1/history/requests/{id}/claim",
        "features/history/share.rs",
    ),
    (
        "POST /v1/history/requests/{id}/done",
        "features/history/share.rs",
    ),
    (
        "GET /v1/history/requests/{id}/fingerprints",
        "features/history/receive.rs",
    ),
];

/// The routes that are in the table and that this app also sends as a request frame built by hand: (route, where). The
/// table's row does not check those callers' paths.
const SENT_BY_HAND_TOO: &[(&str, &str)] = &[
    (
        "GET /v1/communities/{community}/bot/command-status",
        "features/bot/io.rs",
    ),
    ("GET /v1/dms", "features/dms.rs"),
    ("POST /v1/dms", "features/dms.rs"),
];

/// The routes the instance serves and this app does not call: (route, why). A new route of the instance is in neither
/// this list nor the table, so it fails the test until someone decides which.
const NOT_CALLED: &[(&str, &str)] = &[
    (
        "DELETE /v1/accounts/me",
        "the app has no way to delete an account",
    ),
    ("GET /v1/admin/audit", "instance administration: no screen"),
    (
        "DELETE /v1/admin/blobs/{blob_id}",
        "instance administration: no screen",
    ),
    (
        "GET /v1/admin/diagnostics",
        "instance administration: no screen",
    ),
    (
        "POST /v1/admin/users/{id}/disable",
        "instance administration: no screen",
    ),
    (
        "GET /v1/auth/oidc/callback",
        "the system browser runs the OIDC sign-in",
    ),
    (
        "GET /v1/auth/oidc/start",
        "the system browser runs the OIDC sign-in",
    ),
    ("GET /v1/bot-runtime/installations", "the Bot runtime's own"),
    (
        "POST /v1/bot-runtime/installations/{installation}/claim",
        "the Bot runtime's own",
    ),
    (
        "PUT /v1/bot-runtime/installations/{installation}/credential",
        "the Bot runtime's own",
    ),
    (
        "POST /v1/bot-runtime/installations/{installation}/enroll",
        "the Bot runtime's own",
    ),
    (
        "PUT /v1/bot-runtime/installations/{installation}/status",
        "the Bot runtime's own",
    ),
    (
        "PUT /v1/bot-runtime/communities/{community}/catalog",
        "the Bot runtime's own",
    ),
    (
        "PUT /v1/bot-runtime/communities/{community}/command-key",
        "the Bot runtime's own",
    ),
    (
        "POST /v1/bot-runtime/communities/{community}/release-posts",
        "the Bot runtime's own",
    ),
    (
        "POST /v1/bot-runtime/installations/{installation}/groups",
        "the Bot runtime's own",
    ),
    (
        "GET /v1/bot-runtime/installations/{installation}/groups/{operation}",
        "the Bot runtime's own",
    ),
    (
        "GET /v1/bot-runtime/installations/{installation}/keypackages",
        "the Bot runtime's own",
    ),
    (
        "POST /v1/bot-runtime/installations/{installation}/keypackages",
        "the Bot runtime's own",
    ),
    (
        "GET /v1/bot-runtime/installations/{installation}/keypackages/{operation}",
        "the Bot runtime's own",
    ),
    (
        "GET /v1/bot-runtime/installations/{installation}/moderation/removals/{request}",
        "the Bot runtime's own",
    ),
    (
        "GET /v1/bot-runtime/installations/{installation}/moderation/warnings/{request}",
        "the Bot runtime's own",
    ),
    (
        "POST /v1/bot-runtime/installations/{installation}/ready",
        "the Bot runtime's own",
    ),
    ("POST /v1/bot-runtime/replies", "the Bot runtime's own"),
    ("POST /v1/bot-runtime/state-hints", "the Bot runtime's own"),
    ("PUT /v1/bot-runtime/health", "the Bot runtime's own"),
    (
        "GET /v1/bot/revisions",
        "the app does not compare Bot revisions at connect",
    ),
    (
        "GET /v1/channels/{id}/members",
        "no screen edits a channel's member list (only the tests' host helper calls it)",
    ),
    (
        "DELETE /v1/channels/{id}/members/{user_id}",
        "no screen edits a channel's member list",
    ),
    (
        "PUT /v1/channels/{id}/members/{user_id}",
        "no screen edits a channel's member list (only the tests' host helper calls it)",
    ),
    (
        "GET /v1/channels/{id}/messages",
        "a server-readable channel does not open in the app",
    ),
    (
        "POST /v1/channels/{id}/messages",
        "a server-readable channel does not open in the app",
    ),
    (
        "DELETE /v1/channels/{id}/messages/{seq}",
        "a server-readable channel does not open in the app",
    ),
    (
        "PATCH /v1/channels/{id}/messages/{seq}",
        "a server-readable channel does not open in the app",
    ),
    (
        "PUT /v1/channels/{id}/read-state",
        "a server-readable channel does not open in the app",
    ),
    (
        "GET /v1/channels/{id}/search",
        "a server-readable channel does not open in the app",
    ),
    (
        "DELETE /v1/communities/{community}/bot",
        "the Bot page disables the Bot, it does not uninstall it",
    ),
    (
        "GET /v1/communities/{community}/bot/actors/{actor}/authority",
        "the Bot's own",
    ),
    (
        "GET /v1/communities/{community}/bot/actors/{actor}/channels/{channel}/authority",
        "the Bot's own",
    ),
    (
        "POST /v1/communities/{community}/bot/join-role-grants",
        "the Bot's own",
    ),
    (
        "GET /v1/communities/{community}/bot/members/{member}/episode",
        "the Bot's own",
    ),
    (
        "GET /v1/communities/{community}/bot/receipts/{operation}",
        "the Bot's own",
    ),
    (
        "POST /v1/communities/{community}/bot/receipts/{operation}/resolve",
        "the Bot's own",
    ),
    (
        "GET /v1/communities/{id}",
        "the app reads the list, GET /v1/communities",
    ),
    (
        "GET /v1/communities/{id}/members/{user_id}",
        "the app reads the member pages",
    ),
    (
        "POST /v1/devices",
        "the app registers its device with the account or with the session, over HTTP",
    ),
    (
        "GET /v1/devices/{device_id}/keypackage",
        "the app claims no KeyPackage by device; the Bot does",
    ),
    ("POST /v1/groups/{group}/bot/messages", "the Bot's own"),
    (
        "POST /v1/groups/{id}/fork-report",
        "the app sends no fork report",
    ),
    (
        "GET /v1/groups/{id}/heal",
        "the app reads GET /v1/groups/{id}/heal-state",
    ),
    ("GET /v1/reports", "the app has no message reports"),
    ("POST /v1/reports", "the app has no message reports"),
    ("PATCH /v1/reports/{id}", "the app has no message reports"),
    (
        "POST /hooks/{webhook_id}/{secret}",
        "incoming webhooks: called by other services",
    ),
];

/// The one table route outside `/v1`, which the manifest does not list: the invite landing, public and on HTTP.
const OUTSIDE_THE_MANIFEST: &[&str] = &["GET /i/{code}"];

/// Whether the server's `pattern` serves the table's `path` (its query left out), and if so how many literal segments
/// they share. A parameter's name does not matter; its place and its `{name...}` form do. A number in the path may fill a
/// parameter (`/v1/backups/2/{seq}`); any other literal must be the pattern's own.
fn shared_literals(pattern: &str, path: &str) -> Option<usize> {
    let kind = |s: &str| match s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        Some(name) if name.ends_with("...") => 2,
        Some(_) => 1,
        None => 0,
    };
    let path = path.split('?').next().unwrap_or_default();
    let (p, q): (Vec<_>, Vec<_>) = (pattern.split('/').collect(), path.split('/').collect());
    if p.len() != q.len() {
        return None;
    }
    let mut literals = 0;
    for (a, b) in p.iter().zip(&q) {
        match (kind(a), kind(b)) {
            (0, 0) if a == b => literals += 1,
            (1, 0) if !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) => {}
            (x, y) if x == y && x != 0 => {}
            _ => return None,
        }
    }
    Some(literals)
}

/// Everything `table` (method, path, transport) and `manifest` disagree on.
fn manifest_problems(
    table: &[(&str, &str, Transport)],
    manifest: &serde_json::Value,
) -> Vec<String> {
    let mut problems = Vec::new();
    // "METHOD /pattern" -> served as; and whether a table route uses it.
    let mut served: BTreeMap<String, (Transport, bool)> = BTreeMap::new();
    for (list, transport) in [("socket", Transport::Socket), ("httpOnly", Transport::Http)] {
        for r in manifest[list].as_array().expect("a list of routes") {
            let key = format!(
                "{} {}",
                r["method"].as_str().expect("method"),
                r["pattern"].as_str().expect("pattern")
            );
            if served.insert(key.clone(), (transport, false)).is_some() {
                problems.push(format!("{key} is in the manifest twice"));
            }
        }
    }
    for &(method, path, transport) in table {
        let name = format!("{method} {path}");
        // As ServeMux does, the pattern with the most literal segments wins (`…/self-roles/policy` over
        // `…/self-roles/{role_id}`).
        let mut hits: Vec<(usize, String)> = served
            .keys()
            .filter_map(|key| {
                let (m, pattern) = key.split_once(' ')?;
                let literals = shared_literals(pattern, path).filter(|_| m == method)?;
                Some((literals, key.clone()))
            })
            .collect();
        hits.sort();
        let best = hits.last().map_or(0, |h| h.0);
        hits.retain(|h| h.0 == best);
        match hits.as_slice() {
            [] if OUTSIDE_THE_MANIFEST.contains(&name.as_str()) => {
                if transport != Transport::Http {
                    problems.push(format!("{name} is outside the manifest and not on HTTP"));
                }
            }
            [] => problems.push(format!("{name}: the instance does not serve it")),
            [(_, key)] => {
                let row = served.get_mut(key).expect("a served route");
                row.1 = true;
                if row.0 != transport {
                    problems.push(format!(
                        "{name}: the instance serves it on {:?}, the table says {transport:?}",
                        row.0
                    ));
                }
            }
            _ => problems.push(format!("{name} matches {hits:?}")),
        }
    }
    let listed = |list: &[(&str, &str)], key: &str| list.iter().any(|(r, _)| *r == key);
    for (key, &(transport, in_table)) in &served {
        let (by_hand, not_called) = (listed(SENT_WITHOUT_THE_TABLE, key), listed(NOT_CALLED, key));
        if usize::from(in_table) + usize::from(by_hand) + usize::from(not_called) != 1 {
            problems.push(format!(
                "{key}: in the table {in_table}, sent without it {by_hand}, not called {not_called}; exactly one must hold"
            ));
        }
        let by_hand_too = listed(SENT_BY_HAND_TOO, key);
        if by_hand_too && !in_table {
            problems.push(format!(
                "{key} is sent by hand only, and listed as in the table too"
            ));
        }
        if (by_hand || by_hand_too) && transport != Transport::Socket {
            problems.push(format!(
                "{key} is sent as a request frame, but it is not a socket route"
            ));
        }
    }
    for (key, _) in SENT_WITHOUT_THE_TABLE
        .iter()
        .chain(SENT_BY_HAND_TOO)
        .chain(NOT_CALLED)
    {
        if !served.contains_key(*key) {
            problems.push(format!(
                "{key} is listed here, but the instance does not serve it"
            ));
        }
    }
    problems
}

fn table_routes() -> Vec<(&'static str, &'static str, Transport)> {
    routes::TABLE
        .iter()
        .map(|e| (e.method.as_str(), e.path, e.transport))
        .collect()
}

/// Every route of the table is one the instance serves, over the transport the table says, and every route the instance
/// serves is in the table or in one of the two lists above.
#[test]
fn route_table_matches_the_server_manifest() {
    let table = table_routes();
    let mut keys: Vec<_> = table.iter().map(|(m, p, _)| (*m, *p)).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(
        keys.len(),
        table.len(),
        "two routes share a method and path"
    );
    let problems = manifest_problems(&table, &server_manifest());
    assert!(problems.is_empty(), "{problems:#?}");
}

/// The check above fails for each way the two can drift apart.
#[test]
fn a_route_the_table_and_the_server_disagree_on_is_reported() {
    let table = table_routes();
    let manifest = server_manifest();
    let entry =
        |method: &str, pattern: &str| serde_json::json!({ "method": method, "pattern": pattern });
    let without = |list: &str, method: &str, pattern: &str| {
        let mut m = manifest.clone();
        let rows = m[list].as_array_mut().expect("list");
        let before = rows.len();
        rows.retain(|r| *r != entry(method, pattern));
        assert_eq!(rows.len() + 1, before, "{method} {pattern} is in {list}");
        m
    };
    let with = |mut m: serde_json::Value, list: &str, method: &str, pattern: &str| {
        m[list]
            .as_array_mut()
            .expect("list")
            .push(entry(method, pattern));
        m
    };
    let one = |table: &[_], m: &serde_json::Value, want: &str| {
        let found = manifest_problems(table, m);
        assert!(found.len() == 1 && found[0].contains(want), "{found:#?}");
    };

    // A table route the instance no longer serves.
    let gone = without("socket", "GET", "/v1/devices");
    one(
        &table,
        &gone,
        "GET /v1/devices: the instance does not serve it",
    );
    // A table route on the other transport, both ways.
    let moved = with(gone, "httpOnly", "GET", "/v1/devices");
    one(&table, &moved, "serves it on Http, the table says Socket");
    let moved = with(
        without("httpOnly", "GET", "/v1/backups"),
        "socket",
        "GET",
        "/v1/backups",
    );
    one(&table, &moved, "serves it on Socket, the table says Http");
    // A new route of the instance.
    let new = with(manifest.clone(), "socket", "GET", "/v1/polls/{id}");
    one(&table, &new, "GET /v1/polls/{id}: in the table false");
    // A route taken out of the table.
    let mut fewer = table.clone();
    fewer.retain(|(m, p, _)| (*m, *p) != ("GET", "/v1/devices"));
    one(&fewer, &manifest, "GET /v1/devices: in the table false");

    // A parameter's name does not matter; its place, its form and every literal do.
    assert_eq!(shared_literals("/v1/a/{id}", "/v1/a/{a_id}?x={x}"), Some(3));
    assert_eq!(
        shared_literals("/v1/b/{kind}/{n}", "/v1/b/2/{seq}"),
        Some(3)
    );
    for (pattern, path) in [
        ("/v1/a/{id}", "/v1/{a_id}/a"),
        ("/v1/a/{id}", "/v1/a/{rest...}"),
        ("/v1/a/{rest...}", "/v1/a/{id}"),
        ("/v1/a/{id}", "/v1/a/list"),
        ("/v1/a/list", "/v1/a/{id}"),
        ("/v1/a/{id}", "/v1/a/{id}/b"),
    ] {
        assert_eq!(shared_literals(pattern, path), None, "{pattern} {path}");
    }
}

/// Every path slot of the table is checked before it goes into a path (`protocol/09-http-api.md` § Identifiers: an id is
/// 32 lowercase hex digits, a `blob_id` 64). A slot whose name no check knows is `free`, any one segment, which only the
/// invite code may be: a new slot name fails here until it gets a check.
#[test]
fn every_path_slot_is_checked() {
    let mut slots = BTreeMap::new();
    for e in routes::TABLE {
        let path = e.path.split('?').next().unwrap_or_default();
        for name in path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
        {
            slots.insert(name, dilla_client::http::slot_check(name));
        }
    }
    let free: Vec<_> = slots
        .iter()
        .filter(|(_, check)| **check == "free")
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(free, ["code"]);
    for (name, check) in slots {
        match name {
            "blob_id" | "avatar_id" => assert_eq!(check, "digest", "{name}"),
            // Numbers and Giphy's ids, not dilla's.
            "welcome_id" | "seq" | "message_seq" => assert_eq!(check, "count", "{name}"),
            // Backup kinds 4 to 7, which `slot_check` calls a count.
            "section" => assert_eq!(check, "count", "{name}"),
            "kind" => assert_eq!(check, "kind", "{name}"),
            "gif_id" => assert_eq!(check, "gif", "{name}"),
            n if n.ends_with("_id") => assert_eq!(check, "id", "{name}"),
            "code" => {}
            other => panic!("the slot {other} is not named here: say what it holds"),
        }
    }
}

// ---- a mock server ----

/// Serves one connection: reads the request, answers with `response`, and returns the request it read.
fn mock(response: &'static [u8]) -> (Url, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let request = read_request(&mut stream);
        stream.write_all(response).expect("write");
        request
    });
    (url, handle)
}

/// Bytes as one char each, so a binary body survives in the request text.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn read_request(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let mut data = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).expect("read");
        data.extend_from_slice(&buf[..n]);
        let text = latin1(&data);
        if let Some(head_end) = text.find("\r\n\r\n") {
            let length = text[..head_end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().expect("length"))
                })
                .unwrap_or(0);
            if data.len() >= head_end + 4 + length || n == 0 {
                return text;
            }
        } else if n == 0 {
            return text;
        }
    }
}

fn http_at(url: &Url, token: &str) -> ReqwestHttp {
    let auth = if token.is_empty() {
        AuthToken::anonymous()
    } else {
        AuthToken::new(token)
    };
    ReqwestHttp::new(url.clone(), auth).expect("client")
}

#[tokio::test]
async fn error_status_maps() {
    // A 403 is HttpError::Status { status: 403, .. }.
    let (url, served) =
        mock(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    let err = http_at(&url, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("403 is an error");
    assert!(
        matches!(err, HttpError::Status { status: 403, .. }),
        "{err:?}"
    );
    served.join().expect("mock");

    // A dropped connection is HttpError::Transport.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let dropper = std::thread::spawn(move || drop(listener.accept().expect("accept")));
    let err = http_at(&url, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("a dropped connection is an error");
    assert!(matches!(err, HttpError::Transport(_)), "{err:?}");
    dropper.join().expect("dropper");

    // Nothing listening at all is Transport too.
    let gone = {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        Url::parse(&format!("http://{}", l.local_addr().expect("addr"))).expect("url")
    };
    let err = http_at(&gone, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("refused");
    assert!(matches!(err, HttpError::Transport(_)), "{err:?}");
}

fn cbor_error(code: &str, detail: &str, delay: Option<u64>) -> Vec<u8> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(3).text(code).text(detail);
    match delay {
        Some(d) => e.uint(d),
        None => e.null(),
    };
    e.into_vec()
}

#[tokio::test]
async fn http_error_carries_e_code() {
    // A refused route answers its E_ code: Status { 403, Some("E_PERM") }.
    let body = cbor_error("E_PERM", "not allowed", None);
    let mut response = format!(
        "HTTP/1.1 403 Forbidden\r\ncontent-type: application/cbor\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(&body);
    let (url, served) = mock(Box::leak(response.into_boxed_slice()));
    let err = http_at(&url, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("403 is an error");
    match &err {
        HttpError::Status { status, code, .. } => {
            assert_eq!((*status, code.as_deref()), (403, Some("E_PERM")));
        }
        other => panic!("{other:?}"),
    }
    assert!(err.is(403, "E_PERM"));
    assert!(!err.is(409, "E_PERM"));
    assert_eq!(err.status(), Some(403));
    assert!(err.to_string().contains("E_PERM"), "{err}");
    served.join().expect("mock");

    // A body that is not a dilla error has no code (errors.ts: E_HTTP).
    let (url, served) = mock(
        b"HTTP/1.1 404 Not Found\r\ncontent-length: 19\r\nconnection: close\r\n\r\n404 page not found\n",
    );
    let err = http_at(&url, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("404");
    assert!(
        matches!(
            err,
            HttpError::Status {
                status: 404,
                code: None,
                ..
            }
        ),
        "{err:?}"
    );
    served.join().expect("mock");

    // A refusal body over client.ts's ERROR_BODY_CAP is not read for a code; one of exactly the cap is.
    assert_eq!(dilla_client::http::ERROR_BODY_CAP, 64 * 1024);
    for (total, expect) in [(64 * 1024 + 1, None), (64 * 1024, Some("E_PERM"))] {
        // [code, detail, null]: 1 + 7 + (3 + len) + 1 bytes.
        let body = cbor_error("E_PERM", &"x".repeat(total - 12), None);
        assert_eq!(body.len(), total);
        let mut response = format!(
            "HTTP/1.1 403 Forbidden\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);
        let (url, served) = mock(Box::leak(response.into_boxed_slice()));
        let err = http_at(&url, "tok")
            .call::<GetAccountMe>(&[], NoBody)
            .await
            .expect_err("403");
        match err {
            HttpError::Status {
                status: 403, code, ..
            } => {
                assert_eq!(code.as_deref(), expect, "a {total}-byte refusal");
            }
            other => panic!("{other:?}"),
        }
        let _ = served.join();
    }
}

/// Task 28 item 22: a refusal's delay (`[code, detail, delay]`, errors.ts `retryAfterMs`) comes through `HttpError`, so
/// the sign-in's "too many attempts" can say how long to wait.
#[tokio::test]
async fn http_error_carries_the_retry_after() {
    for (delay, want) in [(Some(4500), Some(4500)), (None, None)] {
        let body = cbor_error("E_RATE_LIMITED", "slow down", delay);
        let mut response = format!(
            "HTTP/1.1 429 Too Many Requests\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);
        let (url, served) = mock(Box::leak(response.into_boxed_slice()));
        let err = http_at(&url, "tok")
            .call::<GetAccountMe>(&[], NoBody)
            .await
            .expect_err("429");
        match &err {
            HttpError::Status {
                status: 429,
                code,
                retry_after_ms,
                ..
            } => {
                assert_eq!(code.as_deref(), Some("E_RATE_LIMITED"));
                assert_eq!(*retry_after_ms, want);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(err.retry_after_ms(), want);
        let _ = served.join();
    }
}

/// http/errors.test.ts `decodeErrorBody`, for the code the client keeps.
#[test]
fn error_bodies_decode_as_errors_ts() {
    use dilla_client::http::error_code;
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(4)
        .text("E_COMMIT_REQUIRED")
        .text("outstanding proposals must be committed first")
        .uint(1500)
        .array(1)
        .bytes(&[0x11; 32]);
    assert_eq!(
        error_code(&e.into_vec()).as_deref(),
        Some("E_COMMIT_REQUIRED")
    );
    // Several extras, a null delay.
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(5)
        .text("E_COMMIT_CONFLICT")
        .text("another commit won this epoch")
        .null()
        .bytes(&[0x12; 48])
        .array(1)
        .bytes(&[0x11; 32]);
    assert_eq!(
        error_code(&e.into_vec()).as_deref(),
        Some("E_COMMIT_CONFLICT")
    );
    assert_eq!(
        error_code(&cbor_error("E_RATE_LIMITED", "rate limited", Some(1200))).as_deref(),
        Some("E_RATE_LIMITED")
    );
    // A delay beyond the safe integer range is still a delay.
    assert_eq!(
        error_code(&cbor_error("E_UNAVAILABLE", "", Some(1 << 63))).as_deref(),
        Some("E_UNAVAILABLE")
    );
    // Any body that is not a dilla error array is E_HTTP (no code).
    let enc = |f: &dyn Fn(&mut dilla_core::cbor::Encoder)| {
        let mut e = dilla_core::cbor::Encoder::new();
        f(&mut e);
        e.into_vec()
    };
    let not_arrays: Vec<Vec<u8>> = vec![
        b"404 page not found\n".to_vec(),
        Vec::new(),
        enc(&|e| {
            e.array(3).uint(1).uint(2).uint(3);
        }),
        enc(&|e| {
            e.array(2).text("E_SHORT").text("two only");
        }),
        enc(&|e| {
            e.array(3).text("not a code").text("").null();
        }),
        enc(&|e| {
            e.array(3).text("E_BAD_RETRY").text("detail").text("soon");
        }),
        enc(&|e| {
            e.array(3).text("E_BAD_DETAIL").uint(7).null();
        }),
        vec![0xa0],
        // `^E_[A-Z0-9_]{1,64}$`: nothing after E_, lowercase, and 65 characters are not codes.
        cbor_error("E_", "", None),
        cbor_error("E_lower", "", None),
        cbor_error(&format!("E_{}", "A".repeat(65)), "", None),
    ];
    for (i, raw) in not_arrays.iter().enumerate() {
        assert_eq!(error_code(raw), None, "case {i}");
    }
    assert_eq!(
        error_code(&cbor_error(&format!("E_{}", "A".repeat(64)), "", None)).map(|c| c.len()),
        Some(66)
    );
}

#[test]
fn credential_bodies_are_zeroizing_and_never_printed() {
    let body = routes::password_login_body("alice", "correct horse");
    // The body is [username, password] in one buffer of its final size.
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(2).text("alice").text("correct horse");
    assert_eq!(&body.0[..], &e.into_vec()[..]);
    let shown = format!("{body:?}");
    assert!(!shown.contains("horse"), "{shown}");
    let _: &zeroize::Zeroizing<Vec<u8>> = &body.0;
    let code = routes::totp_verify_body("assertion", "123456");
    assert!(!format!("{code:?}").contains("assertion"));
    // Every route that carries a password or an assertion takes a Secret.
    fn takes_secret<R: Route<Request = routes::Secret>>() {}
    takes_secret::<PasswordLogin>();
    takes_secret::<routes::TotpVerify>();
    takes_secret::<routes::RecoveryVerify>();
    takes_secret::<routes::PasskeyLoginFinish>();
    takes_secret::<routes::ChangePassword>();
}

#[tokio::test]
async fn a_status_the_route_does_not_accept_is_an_error_even_when_another_route_accepts_it() {
    // 404 is a success for GetBackup (ok [200, 404]) and read back as the status; for GetAccountMe it is not.
    let (url, served) =
        mock(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    let reply = http_at(&url, "tok")
        .call::<GetBackup>(&["0"], NoBody)
        .await
        .expect("404 is accepted");
    assert_eq!(
        reply,
        Reply {
            status: 404,
            body: vec![]
        }
    );
    served.join().expect("mock");

    let (url, served) =
        mock(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    let err = http_at(&url, "tok")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("404");
    assert!(
        matches!(err, HttpError::Status { status: 404, .. }),
        "{err:?}"
    );
    served.join().expect("mock");
}

#[tokio::test]
async fn the_request_is_what_the_typescript_client_sends() {
    // A route with auth: false sends no bearer even when the transport holds one; the body is application/cbor.
    let (url, served) =
        mock(b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\nconnection: close\r\n\r\n\x82\x61a");
    let body = routes::password_login_body("alice", "pw");
    let err = http_at(&url, "secret-token")
        .call::<PasswordLogin>(&[], body.clone())
        .await
        .expect_err("a short answer does not decode");
    assert!(matches!(err, HttpError::Decode(_)), "{err:?}");
    let request = served.join().expect("mock").to_ascii_lowercase();
    assert!(
        request.starts_with("post /v1/auth/password/login http/1.1"),
        "{request}"
    );
    assert!(
        request.contains("content-type: application/cbor"),
        "{request}"
    );
    assert!(!request.contains("authorization"), "{request}");

    // An authenticated route sends the bearer, with its query group when its argument is given and without it when not.
    let (url, served) =
        mock(b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\nconnection: close\r\n\r\n\x80");
    http_at(&url, "secret-token")
        .call::<routes::GetDeviceListHistory>(&["0123456789abcdef0123456789abcdef", "ab"], NoBody)
        .await
        .expect("answered");
    let request = served.join().expect("mock");
    assert!(
        request.starts_with(
            "GET /v1/users/0123456789abcdef0123456789abcdef/device-list?after=ab HTTP/1.1"
        ),
        "{request}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer secret-token"),
        "{request}"
    );
    let (url, served) =
        mock(b"HTTP/1.1 200 OK\r\ncontent-length: 1\r\nconnection: close\r\n\r\n\x80");
    http_at(&url, "t")
        .call::<routes::GetDeviceListHistory>(&["0123456789abcdef0123456789abcdef"], NoBody)
        .await
        .expect("answered");
    assert!(
        served
            .join()
            .expect("mock")
            .starts_with("GET /v1/users/0123456789abcdef0123456789abcdef/device-list HTTP/1.1")
    );
}

#[tokio::test]
async fn negotiate_offers_the_versions_of_the_typescript_client() {
    let (url, served) =
        mock(b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\n\x83\x0a\x01\x01");
    let answer = http_at(&url, "t")
        .call::<NegotiateSession>(&[], routes::negotiate_body())
        .await
        .expect("negotiated");
    assert_eq!(
        answer,
        NegotiatedAnswer {
            wire: 10,
            e2ee: 1,
            media: 1
        }
    );
    let request = served.join().expect("mock");
    // [[10], [1], [1]], as negotiate-session.ts encodes it.
    assert!(
        request.ends_with("\u{83}\u{81}\u{a}\u{81}\u{1}\u{81}\u{1}"),
        "{request:?}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("content-type: application/cbor"),
        "{request}"
    );
}

#[tokio::test]
async fn a_gateway_route_is_not_sent_over_http() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let err = http_at(&url, "t")
        .call::<ListCommunities>(&[], NoBody)
        .await
        .expect_err("socket route");
    assert!(
        matches!(err, HttpError::Transport(ref m) if m.contains("gateway")),
        "{err:?}"
    );
    assert!(listener.accept().is_err(), "nothing was sent to the server");
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let (url, served) = mock(b"HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    let err = http_at(&url, "t")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("redirect");
    assert!(
        matches!(err, HttpError::Status { status: 302, .. }),
        "{err:?}"
    );
    served.join().expect("mock");
}

#[test]
fn path_arguments_fill_the_template() {
    assert_eq!(
        fill_path(
            "/v1/devices/{device_id}/sessions",
            &["0123456789abcdef0123456789abcdef"]
        )
        .unwrap(),
        "/v1/devices/0123456789abcdef0123456789abcdef/sessions"
    );
    assert_eq!(fill_path("/i/{code}", &["a b/c"]).unwrap(), "/i/a%20b%2Fc");
    assert_eq!(
        fill_path(
            "/v1/groups/{group_id}/messages?from={from}&limit={limit}",
            &["0123456789abcdef0123456789abcdef", "0", "50"]
        )
        .unwrap(),
        "/v1/groups/0123456789abcdef0123456789abcdef/messages?from=0&limit=50"
    );
    assert_eq!(
        fill_path(
            "/v1/communities/{community_id}/members?after={after}",
            &["0123456789abcdef0123456789abcdef"]
        )
        .unwrap(),
        "/v1/communities/0123456789abcdef0123456789abcdef/members"
    );
    assert!(fill_path("/v1/devices/{device_id}", &[]).is_err());
    assert!(fill_path("/v1/devices/{device_id}", &["a", "b"]).is_err());
    assert!(fill_path("/v1/communities", &["a"]).is_err());
}

#[test]
fn a_path_argument_cannot_leave_its_segment() {
    // Empty, `.` and `..` are dot segments to the url crate (`%2e` too): they would address another route.
    for bad in ["", ".", ".."] {
        for template in [
            "/v1/devices/{device_id}/sessions",
            "/i/{code}",
            "/v1/welcomes/{welcome_id}",
        ] {
            assert!(
                fill_path(template, &[bad]).is_err(),
                "{template} accepted {bad:?}"
            );
        }
    }
    let channel = "0123456789abcdef0123456789abcdef";
    assert!(
        fill_path(
            "/v1/channels/{channel_id}/blobs/{blob_id}",
            &[channel, ".."]
        )
        .is_err()
    );
    // An id is 16 bytes of lowercase hex, a digest 32, a count digits, a kind 0 or 1.
    assert!(fill_path("/v1/channels/{channel_id}", &["abc"]).is_err());
    assert!(
        fill_path(
            "/v1/channels/{channel_id}",
            &["0123456789ABCDEF0123456789ABCDEF"]
        )
        .is_err()
    );
    assert!(
        fill_path(
            "/v1/channels/{channel_id}",
            &["../0123456789abcdef0123456789abc"]
        )
        .is_err()
    );
    assert!(
        fill_path(
            "/v1/channels/{channel_id}/blobs/{blob_id}",
            &[channel, channel]
        )
        .is_err()
    );
    assert!(
        fill_path(
            "/v1/channels/{channel_id}/blobs/{blob_id}",
            &[channel, &"ab".repeat(32)]
        )
        .is_ok()
    );
    assert!(fill_path("/v1/welcomes/{welcome_id}", &["12x"]).is_err());
    // A count is positive, in its one spelling: no 0 and no leading zero.
    assert!(fill_path("/v1/welcomes/{welcome_id}", &["0"]).is_err());
    assert!(fill_path("/v1/welcomes/{welcome_id}", &["007"]).is_err());
    assert!(fill_path("/v1/welcomes/{welcome_id}", &["7"]).is_ok());
    assert!(fill_path("/v1/groups/{group_id}/messages/{seq}", &[channel, "0"]).is_err());
    assert!(
        fill_path(
            "/v1/groups/{group_id}/messages/{seq}",
            &[channel, "18446744073709551615"]
        )
        .is_ok()
    );
    assert!(fill_path("/v1/backups/{kind}/0", &["2"]).is_err());
    assert!(
        fill_path(
            "/v1/communities/{community_id}/gifs/media/{gif_id}?r={variant}",
            &[channel, "a/b", "x"]
        )
        .is_err()
    );
    // A query value is data, not a segment: encoded, and `..` in it is harmless.
    assert_eq!(
        fill_path(
            "/v1/communities/{community_id}/members?after={after}",
            &[channel, ".."]
        )
        .unwrap(),
        format!("/v1/communities/{channel}/members?after=..")
    );
}

#[test]
fn typed_answers_decode_strictly() {
    use dilla_core::cbor::Encoder;
    let mut e = Encoder::new();
    e.array(3).text("assertion").uint(1).uint(1).text("extra");
    // A longer array than needed is read as `atLeast` reads it; here the array length 3 is a lie, so it is truncated.
    assert!(
        ciborium::value::Value::Bytes(e.into_vec())
            .deserialized::<PasswordLoginAnswer>()
            .is_err()
    );
    let mut e = Encoder::new();
    e.array(4).text("assertion").uint(1).uint(1).text("extra");
    let a = ciborium::value::Value::Bytes(e.into_vec())
        .deserialized::<PasswordLoginAnswer>()
        .expect("decodes");
    assert_eq!(
        a,
        PasswordLoginAnswer {
            assertion: zeroize::Zeroizing::new("assertion".into()),
            needs: 1,
            passkey: true
        }
    );
    let mut e = Encoder::new();
    e.array(2).text("a").uint(3);
    assert!(
        ciborium::value::Value::Bytes(e.into_vec())
            .deserialized::<PasswordLoginAnswer>()
            .is_err(),
        "needs 3 is out of range"
    );
    // The assertion is a credential: it is not printed.
    assert!(!format!("{a:?}").contains("assertion\""), "{a:?}");
    // The negotiate answer is exactly what was offered.
    let ok = routes::negotiate_body();
    assert!(!ok.0.is_empty());
    let mut e = Encoder::new();
    e.array(3).uint(10).uint(1).uint(1);
    assert!(
        ciborium::value::Value::Bytes(e.into_vec())
            .deserialized::<NegotiatedAnswer>()
            .is_ok()
    );
    let mut e = Encoder::new();
    e.array(3).uint(7).uint(1).uint(1);
    assert!(
        ciborium::value::Value::Bytes(e.into_vec())
            .deserialized::<NegotiatedAnswer>()
            .is_err()
    );
}

#[tokio::test]
async fn a_token_that_is_not_a_header_value_is_an_error_not_an_anonymous_request() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let err = http_at(&url, "bad\ntoken")
        .call::<GetAccountMe>(&[], NoBody)
        .await
        .expect_err("an invalid token");
    assert!(
        matches!(err, HttpError::Transport(ref m) if m.contains("token")),
        "{err:?}"
    );
    assert!(listener.accept().is_err(), "nothing was sent");
}

/// Serves one 200 answer that declares `declared` bytes and sends `sent` of them, then holds the connection open.
fn mock_big(declared: usize, sent: usize) -> (Url, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        read_request(&mut stream);
        let head =
            format!("HTTP/1.1 200 OK\r\ncontent-length: {declared}\r\nconnection: close\r\n\r\n");
        let _ = stream.write_all(head.as_bytes());
        let chunk = vec![0x80u8; 64 * 1024];
        let mut left = sent;
        while left > 0 {
            let n = left.min(chunk.len());
            if stream.write_all(&chunk[..n]).is_err() {
                return; // the client stopped reading
            }
            left -= n;
        }
        // Hold the connection until the client hangs up or gives up.
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let _ = stream.read(&mut [0u8; 1]);
    });
    (url, handle)
}

#[tokio::test]
async fn a_body_over_the_route_cap_is_refused_without_reading_it() {
    // GetLimits-style cap: maxBodyBytes 65536 for list_bot_webhooks is not an HTTP route;
    let entry =
        routes::lookup(&http::Method::GET, <routes::GetDeviceList as Route>::PATH).expect("route");
    assert_eq!(entry.max_body, Some(1_048_576));
    let channel = "0123456789abcdef0123456789abcdef";

    // A declared length over the cap is refused before a byte is read: the server sends no body at all.
    let (url, served) = mock_big(1_048_577, 0);
    let err = http_at(&url, "t")
        .call::<routes::GetDeviceList>(&[channel], NoBody)
        .await
        .expect_err("over the cap");
    assert!(
        matches!(err, HttpError::Decode(ref m) if m.contains("larger than")),
        "{err:?}"
    );
    served.join().expect("mock");

    // A body at the cap is read.
    let (url, served) = mock_big(1_048_576, 1_048_576);
    let Reply { body, .. } = http_at(&url, "t")
        .call::<routes::GetDeviceList>(&[channel], NoBody)
        .await
        .expect("at the cap");
    assert_eq!(body.len(), 1_048_576);
    served.join().expect("mock");
}

#[tokio::test]
async fn a_body_that_outgrows_the_cap_while_streaming_stops_being_read() {
    // The server promises 1 MiB (within the cap) via chunked encoding it never ends: it streams 3 MiB, the cap is 1 MiB.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = Url::parse(&format!("http://{}", listener.local_addr().expect("addr"))).expect("url");
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        read_request(&mut stream);
        // Once the client stops reading, a write blocks as soon as the socket buffers fill. Linux's buffers hold
        // the whole stream; Windows's don't, and an unbounded write would hang this thread (and the join) forever.
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("write timeout");
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n",
        );
        let chunk = vec![0x80u8; 64 * 1024];
        let mut sent = 0usize;
        for _ in 0..32 {
            let head = format!("{:x}\r\n", chunk.len());
            if stream.write_all(head.as_bytes()).is_err()
                || stream.write_all(&chunk).is_err()
                || stream.write_all(b"\r\n").is_err()
            {
                break;
            }
            sent += chunk.len();
        }
        // Never ends the body: a client that reads to the end waits here.
        std::thread::sleep(Duration::from_secs(4));
        sent
    });
    let started = std::time::Instant::now();
    let channel = "0123456789abcdef0123456789abcdef";
    let err = http_at(&url, "t")
        .call::<routes::GetDeviceList>(&[channel], NoBody)
        .await
        .expect_err("over the cap");
    assert!(
        matches!(err, HttpError::Decode(ref m) if m.contains("larger than")),
        "{err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the client waited for the end of the body"
    );
    handle.join().expect("mock");
}

#[tokio::test]
async fn a_route_with_no_cap_still_has_the_transport_ceiling() {
    let channel = "0123456789abcdef0123456789abcdef";
    let blob = "ab".repeat(32);
    let (url, served) = mock_big(33 * 1024 * 1024, 0);
    let err = http_at(&url, "t")
        .call::<routes::GetBlob>(&[channel, &blob], NoBody)
        .await
        .expect_err("over the ceiling");
    assert!(
        matches!(err, HttpError::Decode(ref m) if m.contains("larger than")),
        "{err:?}"
    );
    served.join().expect("mock");
}
