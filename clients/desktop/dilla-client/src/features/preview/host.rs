//! Which links may be previewed at all, before any lookup (spec § Link previews, "Which links qualify"): an `https`
//! URL on its default port whose host is a DNS name of at least two labels under a public suffix the Public Suffix
//! List knows, not an IP literal, not a name that only means something on a local network, and not this instance's
//! own host. Every redirect hop and the preview's image are held to the same rule.

use url::{Host, Url};

/// Names under these never reach the open internet (RFC 6761, RFC 6762, RFC 7686, RFC 8375, and the common LAN
/// conventions).
const LOCAL_SUFFIXES: [&str; 9] = [
    "localhost",
    "local",
    "internal",
    "lan",
    "home.arpa",
    "onion",
    "test",
    "invalid",
    "example",
];

/// Whether `url` may be fetched for a preview by a client of the instance at `own_host`.
pub fn link_qualifies(url: &Url, own_host: &str) -> bool {
    if url.scheme() != "https" || url.port().is_some() {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(Host::Domain(host)) = url.host() else {
        return false;
    };
    // The url crate lower-cases and IDNA-maps a special scheme's host; a trailing dot would name the same host past
    // the checks below and past the connection's pinned address.
    if host.is_empty() || host.ends_with('.') || host.split('.').count() < 2 {
        return false;
    }
    if host.split('.').any(str::is_empty) {
        return false;
    }
    if LOCAL_SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
    {
        return false;
    }
    let own = own_host.trim_end_matches('.').to_ascii_lowercase();
    if !own.is_empty() && host == own {
        return false;
    }
    let known = psl::suffix(host.as_bytes()).is_some_and(|s| s.is_known());
    // `domain` is the registrable name: none when the host is itself a public suffix (`co.uk`).
    known && psl::domain(host.as_bytes()).is_some()
}
