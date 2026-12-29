//! The app's logger: every `log::warn!` / `log::error!` (and, for dilla's own crates, `log::info!`) goes to stderr and
//! to a file in the OS's log location, so a Dilla.app launched through `open` (stderr lost) still leaves a trace.
//!
//! - Filter: `RUST_LOG` when set (`level`, `target=level`, comma lists; a bare level sets the default, the longest
//!   matching target prefix wins), else [`DEFAULT_FILTER`]: warn for everything, info for crates named `dilla*`,
//!   errors only from libwebrtc's own log (target `libwebrtc`, libwebrtc's `ensure_log_sink`), and nothing from the
//!   `pulseaudio` crate.
//! - File: [`log_path`] per OS; rotated to `<name>.1` past [`ROTATE_BYTES`] (one old file kept). When the file can't be
//!   opened the logger keeps stderr alone.
//! - Stderr: best effort. On Windows the release binary is a GUI program (`main.rs`'s `windows_subsystem`): launched
//!   from the Start menu or at login it has no stderr, std's writes to the missing handle succeed as no-ops, and the
//!   file is the log. A failed stderr write (a closed pipe) is ignored, never a panic.
//! - Lines: `<RFC 3339 local time> <LEVEL> <target>: <message>`.
//!
//! PRIVACY: dilla is end-to-end encrypted. A log call never carries message text, keys, tokens, passwords or recovery
//! codes: log an id, a kind or a status instead.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use log::{LevelFilter, Log, Metadata, Record};

/// The filter when `RUST_LOG` is unset or empty. libwebrtc 0.4.1 forwards its own warnings at `warn` (they were all
/// `debug` before): its ICE and network warnings can carry candidate IP addresses, and the C++ frame glue warns once per
/// refused frame (`dilla: PassUnchanged refused`), so only its errors reach the user's log.
///
/// The `pulseaudio` client crate (Linux device lists) is off: it logs an ERROR each time one of its connections closes,
/// which is every closed Settings → Voice, call end and sound-server restart, and at debug it logs whole server
/// replies, device names included. A set `RUST_LOG` replaces this filter altogether, so `RUST_LOG=debug` turns that
/// crate on again, names and all: add `pulseaudio=off` to it unless the replies are what is being debugged.
pub const DEFAULT_FILTER: &str =
    "warn,dilla=info,libwebrtc=error,livekit=off,livekit_api=off,pulseaudio=off";
/// Crates capped at warn whatever the filter says: their info, debug and trace lines name the hosts and URLs they
/// connect to, and the link-preview fetcher (dilla-client `features::preview`) connects to links people write; rustls
/// names the server it handshakes with.
pub const HTTP_CRATES: [&str; 4] = ["reqwest", "hyper", "hyper_util", "rustls"];
/// The file's size at which it is moved to `<name>.1` and a new one started.
pub const ROTATE_BYTES: u64 = 5 * 1024 * 1024;
/// The log file's name in [`log_dir`].
pub const FILE_NAME: &str = "dilla-desktop.log";

/// A parsed filter: the default level and `(target prefix, level)` directives, longest prefix first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    default: LevelFilter,
    directives: Vec<(String, LevelFilter)>,
}

impl Filter {
    /// Parses `spec` (`RUST_LOG` syntax: comma-separated `level` or `target=level`; `target` alone means `trace` for
    /// it). Unknown levels and empty parts are skipped. With no bare level the default is `error`, as env_logger.
    pub fn parse(spec: &str) -> Filter {
        let mut default = LevelFilter::Error;
        let mut directives: Vec<(String, LevelFilter)> = Vec::new();
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('=') {
                Some((target, level)) => {
                    let target = target.trim();
                    if let (false, Ok(level)) = (target.is_empty(), level.trim().parse()) {
                        directives.retain(|(t, _)| t != target);
                        directives.push((target.to_owned(), level));
                    }
                }
                None => {
                    if let Ok(level) = part.parse::<LevelFilter>() {
                        default = level;
                    } else {
                        directives.retain(|(t, _)| t != part);
                        directives.push((part.to_owned(), LevelFilter::Trace));
                    }
                }
            }
        }
        directives.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
        Filter {
            default,
            directives,
        }
    }

    /// `RUST_LOG` when it is set and not blank, else [`DEFAULT_FILTER`].
    pub fn from_env_value(value: Option<&str>) -> Filter {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            Some(spec) => Filter::parse(spec),
            None => Filter::parse(DEFAULT_FILTER),
        }
    }

    /// The level that applies to `target`: the longest directive that is a prefix of it, else the default. The HTTP
    /// stack ([`HTTP_CRATES`]) never goes below warn.
    pub fn level_for(&self, target: &str) -> LevelFilter {
        let level = self
            .directives
            .iter()
            .find(|(prefix, _)| target.starts_with(prefix.as_str()))
            .map_or(self.default, |(_, level)| *level);
        let krate = target.split("::").next().unwrap_or(target);
        if HTTP_CRATES.contains(&krate) {
            level.min(LevelFilter::Warn)
        } else {
            level
        }
    }

    /// The most verbose level any target can reach (`log::set_max_level`).
    pub fn max_level(&self) -> LevelFilter {
        self.directives
            .iter()
            .map(|(_, l)| *l)
            .fold(self.default, Ord::max)
    }
}

/// The OS a log path is chosen for (a parameter so every branch is tested on any host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    Windows,
}

impl Os {
    /// The OS this build runs on (the BSDs count as Linux: they follow XDG).
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// The log directory, from the environment `var` (`HOME`, `XDG_STATE_HOME`, `LOCALAPPDATA`):
/// macOS `~/Library/Logs/Dilla`, Linux `$XDG_STATE_HOME/dilla` (else `~/.local/state/dilla`), Windows
/// `%LOCALAPPDATA%\Dilla\logs`, and a packaged Windows copy (`package_family`, the Store package's family name)
/// `%LOCALAPPDATA%\Packages\<family>\LocalState\logs`, the package's own folder (Windows Store plan Task 2). `None`
/// when the variable it needs is missing or not absolute.
pub fn log_dir(
    os: Os,
    var: impl Fn(&str) -> Option<String>,
    package_family: Option<&str>,
) -> Option<PathBuf> {
    // Absolute by the target OS's rules, checked on the text so every branch tests the same on any host.
    let absolute = |v: &str| match os {
        Os::Windows => {
            v.starts_with(['\\', '/']) || v.get(1..3).is_some_and(|s| s == ":\\" || s == ":/")
        }
        Os::Macos | Os::Linux => v.starts_with('/'),
    };
    let abs = |name: &str| var(name).filter(|v| absolute(v)).map(PathBuf::from);
    match os {
        Os::Macos => abs("HOME").map(|h| h.join("Library").join("Logs").join("Dilla")),
        Os::Linux => abs("XDG_STATE_HOME")
            .or_else(|| abs("HOME").map(|h| h.join(".local").join("state")))
            .map(|s| s.join("dilla")),
        Os::Windows => abs("LOCALAPPDATA").map(|l| match package_family {
            Some(family) => crate::native::packaging::packaged_data_dir(&l, family).join("logs"),
            None => l.join("Dilla").join("logs"),
        }),
    }
}

/// [`log_dir`] joined with [`FILE_NAME`].
pub fn log_path(
    os: Os,
    var: impl Fn(&str) -> Option<String>,
    package_family: Option<&str>,
) -> Option<PathBuf> {
    log_dir(os, var, package_family).map(|d| d.join(FILE_NAME))
}

/// The log file of this process, for the docs and a "where are my logs" answer.
pub fn current_log_path() -> Option<PathBuf> {
    use crate::native::packaging;
    let family = packaging::packaged().then(|| packaging::identity().family_name.as_str());
    log_path(Os::current(), |name| std::env::var(name).ok(), family)
}

/// A log line's time: `2026-11-17T10:05:00.123+01:00`, local time with milliseconds (cut, not rounded) and the offset.
pub fn timestamp(now: &jiff::ZonedDateTime) -> String {
    now.strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string()
}

/// One log line (without the newline). The message goes through [`redact`], so no line of any crate holds a URL, a
/// path or an id.
pub fn format_line(time: &str, record: &Record<'_>) -> String {
    format!(
        "{time} {:<5} {}: {}",
        record.level(),
        record.target(),
        redact(&record.args().to_string())
    )
}

/// The message with every URL (`<url>`), file path (`<path>`), network address (`<addr>`) and id (`<id>`: 32 or more hex
/// digits in a row, or a hyphenated UUID) replaced; whitespace and everything else stay as written. Closing punctuation
/// (`.,:;)"'`}]>`) stays outside the replaced token. A path goes on to a word within the next three that holds a `/`
/// or `\` (`C:\Program Files (x86)\x` is one path), then to a file name within the next three words
/// (`/home/u/My Big File.txt`), and a quoted path to its closing quote. Text without any of these is returned
/// borrowed. Names (a device, a person) are not recognisable by shape: log a kind or a code for those.
pub fn redact(message: &str) -> std::borrow::Cow<'_, str> {
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    // The sentinel closes the last token; whitespace between tokens is never touched.
    for (i, c) in message
        .char_indices()
        .chain(std::iter::once((message.len(), ' ')))
    {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                tokens.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    let mut out: Option<String> = None;
    let mut copied = 0;
    // For each word and quote kind, the first word from there on that a quote of that kind closes: one pass per line.
    let mut closes = vec![[usize::MAX; QUOTES.len()]; tokens.len()];
    if message.contains(QUOTES) {
        for j in (0..tokens.len()).rev() {
            let next = closes
                .get(j + 1)
                .copied()
                .unwrap_or([usize::MAX; QUOTES.len()]);
            let word = &message[tokens[j].0..tokens[j].1];
            closes[j] = std::array::from_fn(|q| {
                if closing_quote(word, QUOTES[q]).is_some() {
                    j
                } else {
                    next[q]
                }
            });
        }
    }
    // For each word and quote kind, the last word up to there that holds a quote of that kind.
    let mut holds = vec![[usize::MAX; QUOTES.len()]; tokens.len()];
    if message.contains(QUOTES) {
        for j in 0..tokens.len() {
            let prev = j
                .checked_sub(1)
                .map_or([usize::MAX; QUOTES.len()], |p| holds[p]);
            let word = &message[tokens[j].0..tokens[j].1];
            holds[j] = std::array::from_fn(|q| if word.contains(QUOTES[q]) { j } else { prev[q] });
        }
    }
    let quotes = QuoteIndex { closes, holds };
    let mut k = 0;
    while k < tokens.len() {
        if let Some((text, last)) = redact_at(message, &tokens, &quotes, k) {
            let o = out.get_or_insert_with(String::new);
            o.push_str(&message[copied..tokens[k].0]);
            o.push_str(&text);
            copied = tokens[last].1;
            k = last;
        }
        k += 1;
    }
    match out {
        Some(mut o) => {
            o.push_str(&message[copied..]);
            std::borrow::Cow::Owned(o)
        }
        None => std::borrow::Cow::Borrowed(message),
    }
}

const TRAILING: [char; 11] = ['.', ',', ':', ';', ')', '"', '\'', '`', '}', ']', '>'];
const LEADING: [char; 6] = ['(', '"', '\'', '<', '`', '['];
/// What may open an address: `[` is not one, it is part of a bracketed IPv6 address.
const ADDR_LEADING: [char; 5] = ['(', '"', '\'', '<', '`'];
const QUOTES: [char; 3] = ['"', '\'', '`'];
/// How many words after an opening quote may hold its closing quote.
const QUOTE_WINDOW: usize = 32;

/// Where the quotes of a line are, per word and quote kind (`usize::MAX`: none), built in linear time.
struct QuoteIndex {
    /// The first word from this one on with a closing quote: one with only closing punctuation after it.
    closes: Vec<[usize; QUOTES.len()]>,
    /// The last word up to this one that holds a quote.
    holds: Vec<[usize; QUOTES.len()]>,
}

/// The replacement for tokens `k..=last` (their gaps included), when something in them is to be hidden.
fn redact_at(
    message: &str,
    tokens: &[(usize, usize)],
    quotes: &QuoteIndex,
    k: usize,
) -> Option<(String, usize)> {
    let text = |i: usize| &message[tokens[i].0..tokens[i].1];
    let token = text(k);
    if token.contains("://") {
        let mut last = k;
        // `file:///home/x/My Docs/f`: the path goes on over the words that hold a separator.
        if token.to_ascii_lowercase().contains("file://") {
            while last + 1 < tokens.len() && has_separator(text(last + 1)) {
                last += 1;
            }
        }
        return Some((redact_urls(token).into_owned(), last));
    }
    let core = token.trim_end_matches(TRAILING);
    let lead = core.len() - core.trim_start_matches(LEADING).len();
    // `key=/home/x`: the value is the path.
    let key = core[lead..]
        .find('=')
        .filter(|i| is_path_like(&core[lead + i + 1..]))
        .map_or(0, |i| i + 1);
    let mut from = lead + key;
    // A path that starts inside the word (`Some("/home/u/x")`, `{"path":"/x/y"}`, `path="/x/y"`, `Some(/x/y)`): its
    // quote, if any, opens it.
    if !is_path_like(&core[from..])
        && let Some(p) = path_start(core, from)
    {
        from = p;
    }
    let body = &core[from..];
    if is_path_like(body) {
        let quote = token[..from].chars().last().filter(|c| QUOTES.contains(c));
        if let Some(q) = quote {
            // A quoted path ends at its closing quote: the first quote with only closing punctuation after it
            // (`'/home/Jane O'Neil/x'`), wherever it is; else the last quote of its kind in the next `QUOTE_WINDOW`
            // words (`'/home/u/Jane's docs'? no`); else the line's end. The lookups keep a line of quotes linear.
            let end = tokens.len().min(k + 1 + QUOTE_WINDOW);
            let word = |j: usize| if j == k { &token[from..] } else { text(j) };
            let qi = QUOTES.iter().position(|&c| c == q).unwrap_or(0);
            let strict = closing_quote(word(k), q).map(|i| (k, i)).or_else(|| {
                let j = quotes.closes.get(k + 1).map_or(usize::MAX, |c| c[qi]);
                (j < tokens.len()).then(|| (j, closing_quote(text(j), q).unwrap_or(0)))
            });
            let loose = || {
                let j = quotes.holds[end - 1][qi];
                (k..end)
                    .contains(&j)
                    .then(|| word(j).rfind(q).map(|i| (j, i)))
                    .flatten()
            };
            let prefix = &token[..from];
            let Some((j, i)) = strict.or_else(loose) else {
                let last = tokens.len() - 1;
                let t = text(last);
                let tail = &t[t.trim_end_matches(TRAILING).len()..];
                let tail = if last == k {
                    &token[core.len()..]
                } else {
                    tail
                };
                return Some((format!("{prefix}<path>{tail}"), last));
            };
            let w = word(j);
            let rest = &w[i..];
            // A letter after the quote (`docs"s`, `"/a "/b`) is hidden with the path.
            let rest = if rest.chars().any(char::is_alphanumeric) {
                &w[w.trim_end_matches(TRAILING).len()..]
            } else {
                rest
            };
            return Some((format!("{prefix}<path>{rest}"), j));
        }
        let mut last = k;
        let mut tail = &token[core.len()..];
        let tail_of = |t: &str| t.len() - t.trim_end_matches(TRAILING).len();
        let mut capitalised = 0;
        // A word with a separator in the next three goes on the path, with the words before it
        // (`C:\Program Files (x86)\x`, `/home/u/My Documents/x`), also after closing punctuation
        // (`C:\Users\Smith, John\x`, `C:\Users\J. Doe\x`) unless that word starts a path of its own (`/a, /b`).
        while let Some(j) = (last + 1..tokens.len().min(last + 4)).find(|&j| has_separator(text(j)))
        {
            if !tail.is_empty() && is_path(text(j).trim_start_matches(LEADING)) {
                break;
            }
            last = j;
            let t = text(j);
            tail = &t[t.len() - tail_of(t)..];
        }
        // Then a file name within the next three words ends it (`/home/u/My Big File.txt`).
        if tail.is_empty()
            && let Some(j) = (last + 1..tokens.len().min(last + 4))
                .rev()
                .find(|&j| is_file_name(text(j)))
        {
            last = j;
            let t = text(j);
            tail = &t[t.len() - tail_of(t)..];
        }
        // Then up to three capitalised words, for a last part without an extension (`C:\Users\Jane Doe`).
        while tail.is_empty()
            && last + 1 < tokens.len()
            && text(last + 1).starts_with(|c: char| c.is_uppercase())
            && capitalised < 3
        {
            capitalised += 1;
            last += 1;
            let t = text(last);
            tail = &t[t.len() - tail_of(t)..];
        }
        return Some((format!("{}<path>{tail}", &token[..from]), last));
    }
    // `fe80::` ends in colons that the closing punctuation would take off.
    let core = match token.trim_end_matches(|c| c != ':' && TRAILING.contains(&c)) {
        t if t.ends_with("::") => t,
        _ => core,
    };
    let addr_lead = core.len() - core.trim_start_matches(ADDR_LEADING).len();
    let addr_key = core[addr_lead..].find('=').map_or(0, |i| i + 1);
    let addr_from = addr_lead + addr_key;
    if is_address(&core[addr_from..]) {
        return Some((
            format!("{}<addr>{}", &token[..addr_from], &token[core.len()..]),
            k,
        ));
    }
    match redact_ids(token) {
        std::borrow::Cow::Owned(r) => Some((r, k)),
        std::borrow::Cow::Borrowed(_) => None,
    }
}

/// The first position after `from` that follows a quote, `(` or `=` and where [`is_path_like`] holds, in linear time:
/// the separators' last positions are found once, so each candidate is checked in constant time.
fn path_start(core: &str, from: usize) -> Option<usize> {
    let b = core.as_bytes();
    let last = |c: u8| b.iter().rposition(|&x| x == c);
    let (slash, backslash) = (last(b'/'), last(b'\\'));
    (from..b.len())
        .filter(|&p| matches!(b[p], b'"' | b'\'' | b'`' | b'(' | b'='))
        .map(|p| p + 1)
        .find(|&s| {
            let t = &b[s..];
            // `is_path(t) || t.contains('\\')`, with "a `/` after the first byte" read off `slash`. A `\` at `t[2]`
            // (`C:\`) is caught by the backslash clause, so the drive clause only checks `/`.
            backslash.is_some_and(|i| i >= s)
                || (t.first() == Some(&b'/') && slash.is_some_and(|i| i > s))
                || t.starts_with(b"~/")
                || (t.len() >= 3 && t[0].is_ascii_alphabetic() && t[1] == b':' && t[2] == b'/')
        })
}

fn has_separator(word: &str) -> bool {
    word.contains(['/', '\\'])
}

/// Where the closing quote `q` is in `word`: the first `q` with only closing punctuation after it, which is the
/// first `q` in the closing punctuation at the end (quotes are closing punctuation).
fn closing_quote(word: &str, q: char) -> Option<usize> {
    let core = word.trim_end_matches(TRAILING).len();
    word[core..].find(q).map(|i| core + i)
}

/// A path, or any word with a `\` in it (`Doe\x`): a backslash outside a path is rare in a log line.
fn is_path_like(t: &str) -> bool {
    is_path(t) || t.contains('\\')
}

/// A word shaped like a file name (`File.txt`, `notes.tar.gz`), without its closing punctuation: no separator, and
/// an extension after the last dot that holds a letter, so a version (`1.2`) or a source location (`main.rs:12`) is not.
fn is_file_name(word: &str) -> bool {
    let w = word.trim_end_matches(TRAILING);
    !has_separator(w)
        && !w.contains(char::is_whitespace)
        && w.rsplit_once('.').is_some_and(|(name, ext)| {
            !name.is_empty()
                && !ext.is_empty()
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                && ext.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

fn is_path(t: &str) -> bool {
    let b = t.as_bytes();
    (t.starts_with('/') && t[1..].contains('/'))
        || t.starts_with("~/")
        || t.starts_with('\\')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/'))
}

/// A dotted IPv4 address, a bracketed IPv6 address, or `host.name:port`, each with an optional port. Module paths
/// (`dilla_client::calls`), times (`10:05:00`), ratios (`1:2`) and source locations (`main.rs:12`) are not addresses.
fn is_address(t: &str) -> bool {
    let port = |p: &str| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = t.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(ip, after)| {
            // A scope id (`[fe80::1%2]:443`, a Rust `SocketAddrV6`) may follow the address.
            let ip = match ip.split_once('%') {
                Some((a, zone))
                    if !zone.is_empty()
                        && zone.bytes().all(|b| {
                            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
                        }) =>
                {
                    a
                }
                Some(_) => return false,
                None => ip,
            };
            ip.contains(':')
                && ip
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
                && (after.is_empty() || after.strip_prefix(':').is_some_and(port))
        });
    }
    if is_bare_ipv6(t) {
        return true;
    }
    let (host, p) = match t.rsplit_once(':') {
        Some((h, p)) if port(p) => (h, true),
        _ => (t, false),
    };
    let octets: Vec<&str> = host.split('.').collect();
    if octets.len() == 4
        && octets
            .iter()
            .all(|o| (1..=3).contains(&o.len()) && o.parse::<u8>().is_ok())
    {
        return true;
    }
    const FILE_EXTENSIONS: [&str; 8] = ["rs", "js", "ts", "toml", "md", "log", "json", "txt"];
    p && octets.len() >= 2
        && octets
            .iter()
            .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        && octets.last().is_some_and(|l| {
            l.len() >= 2
                && l.bytes().all(|b| b.is_ascii_alphabetic())
                && !FILE_EXTENSIONS.contains(&l.to_ascii_lowercase().as_str())
        })
}

/// An unbracketed IPv6 address, with an optional `/prefix`, a port after a compressed form (`2001:db8::1:50000`), or a
/// `%zone`. With exactly one `::`, each other group is 1 to 4 hex digits, so hex-only module paths (`db::add`,
/// `e2e::a`) are hidden too; without one, it holds a decimal digit and has 8 groups. So times (`10:05:00`), module
/// paths with other letters (`std::io::Error`), MAC addresses and hex words (`dead:beef`) are not addresses.
fn is_bare_ipv6(t: &str) -> bool {
    let t = match t.rsplit_once('/') {
        Some((a, n)) if (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) => a,
        _ => t,
    };
    is_ipv6(t)
        || t.rsplit_once(':').is_some_and(|(a, p)| {
            !a.ends_with(':')
                && (1..=5).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && a.contains("::")
                && is_ipv6(a)
        })
}

fn is_ipv6(t: &str) -> bool {
    let t = match t.split_once('%') {
        Some((a, zone))
            if !zone.is_empty()
                && zone
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')) =>
        {
            a
        }
        Some(_) => return false,
        None => t,
    };
    let compressed = t.contains("::");
    if !compressed && !t.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    // A trailing dotted IPv4 address counts as two groups.
    let (t, v4) = match t.rsplit_once(':') {
        Some((a, last)) if last.contains('.') => {
            let octets: Vec<&str> = last.split('.').collect();
            let ok = octets.len() == 4
                && octets
                    .iter()
                    .all(|o| (1..=3).contains(&o.len()) && o.parse::<u8>().is_ok());
            if !ok {
                return false;
            }
            // Keep a `::` that ends right before the IPv4 part.
            (
                if a.ends_with(':') {
                    &t[..a.len() + 1]
                } else {
                    a
                },
                2,
            )
        }
        _ => (t, 0),
    };
    let group = |g: &str| (1..=4).contains(&g.len()) && g.bytes().all(|b| b.is_ascii_hexdigit());
    let side = |s: &str| -> Option<usize> {
        if s.is_empty() {
            return Some(0);
        }
        let gs: Vec<&str> = s.split(':').collect();
        gs.iter().all(|g| group(g)).then_some(gs.len())
    };
    if compressed {
        // With one `::`, hex groups are enough (`fe80::`, `cafe::babe`, `e2e::1`): a Rust path with a non-hex letter
        // or a long segment (`std::io`, `tests::bridge`) is kept, a hex-only one is hidden. `:::`, a second `::` or
        // more than 8 groups is not an address.
        return !t.contains(":::")
            && t.split_once("::").is_some_and(|(l, r)| {
                !r.contains("::")
                    && matches!((side(l), side(r)), (Some(a), Some(b)) if a + b + v4 <= 8)
            });
    }
    side(t).is_some_and(|n| n + v4 == 8)
}

/// Each `scheme://...` up to whitespace or one of `"'<>()` becomes `<url>`; the rest of the token still loses its ids.
fn redact_urls(token: &str) -> std::borrow::Cow<'_, str> {
    let scheme_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-');
    let mut out = String::new();
    let mut rest = token;
    let mut changed = false;
    while let Some(at) = rest.find("://") {
        let head = &rest[..at];
        let run = head.len() - head.trim_end_matches(scheme_char).len();
        let run_from = head.len() - run;
        // A scheme starts with a letter: skip what the run swallowed before its first one.
        let from = head[run_from..]
            .find(|c: char| c.is_ascii_alphabetic())
            .map_or(at, |k| run_from + k);
        if from >= at {
            out.push_str(&redact_ids(&rest[..at + 3]));
            rest = &rest[at + 3..];
            continue;
        }
        let end = rest[at + 3..]
            .find(['"', '\'', '<', '>', '(', ')'])
            .map_or(rest.len(), |e| at + 3 + e);
        let url = rest[from..end].trim_end_matches(TRAILING);
        out.push_str(&redact_ids(&rest[..from]));
        out.push_str("<url>");
        rest = &rest[from + url.len()..];
        changed = true;
    }
    if !changed {
        return redact_ids(token);
    }
    out.push_str(&redact_ids(rest));
    std::borrow::Cow::Owned(out)
}

/// A hyphenated UUID, or a run of 32 or more hex digits, becomes `<id>`.
fn redact_ids(text: &str) -> std::borrow::Cow<'_, str> {
    match redact_uuids(text) {
        std::borrow::Cow::Borrowed(t) => redact_hex_runs(t),
        std::borrow::Cow::Owned(o) => std::borrow::Cow::Owned(redact_hex_runs(&o).into_owned()),
    }
}

fn redact_uuids(text: &str) -> std::borrow::Cow<'_, str> {
    let b = text.as_bytes();
    let is_uuid = |w: &[u8]| {
        w.len() == 36
            && w.iter().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => *c == b'-',
                _ => c.is_ascii_hexdigit(),
            })
    };
    let mut out = String::new();
    let (mut copied, mut i) = (0, 0);
    while i + 36 <= b.len() {
        let bounded = (i == 0 || !b[i - 1].is_ascii_hexdigit())
            && (i + 36 == b.len() || !b[i + 36].is_ascii_hexdigit());
        if bounded && is_uuid(&b[i..i + 36]) {
            out.push_str(&text[copied..i]);
            out.push_str("<id>");
            i += 36;
            copied = i;
        } else {
            i += 1;
        }
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    std::borrow::Cow::Owned(out)
}

fn redact_hex_runs(text: &str) -> std::borrow::Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut run_start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (c.is_ascii_hexdigit(), run_start) {
            (true, None) => run_start = Some(i),
            (false, Some(s)) => {
                if i - s >= 32 {
                    out.push_str(&text[copied..s]);
                    out.push_str("<id>");
                    copied = i;
                }
                run_start = None;
            }
            _ => {}
        }
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    std::borrow::Cow::Owned(out)
}

/// A panic's log line: a fixed marker and the location, never the payload.
fn panic_line(location: Option<&std::panic::Location<'_>>) -> String {
    match location {
        Some(l) => format!("panicked at {}:{}:{}", l.file(), l.line(), l.column()),
        None => "panicked at an unknown location".to_owned(),
    }
}

/// The first line of a run, which names no file (the user docs say where it is).
pub fn started_line(version: &str, file_in_use: bool) -> String {
    let file = if file_in_use {
        "log file on"
    } else {
        "no log file"
    };
    format!("Dilla {version} started; {file}")
}

/// Stderr's line when the log file would not open: the error's kind, never its path.
fn unopened_line(e: &std::io::Error) -> String {
    format!(
        "dilla-desktop: the log file did not open ({:?}); logging to stderr only",
        e.kind()
    )
}

struct FileSink {
    path: PathBuf,
    writer: BufWriter<File>,
    written: u64,
}

impl FileSink {
    fn open(path: &Path) -> std::io::Result<FileSink> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let written = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(FileSink {
            path: path.to_owned(),
            writer: BufWriter::new(file),
            written,
        })
    }

    fn write_line(&mut self, line: &str) {
        if self.written >= ROTATE_BYTES {
            self.rotate();
        }
        if self.writer.write_all(line.as_bytes()).is_ok() && self.writer.write_all(b"\n").is_ok() {
            self.written += line.len() as u64 + 1;
        }
    }

    /// Moves the file to `<name>.1` (replacing the old one) and starts a new one; on failure keeps appending.
    fn rotate(&mut self) {
        let _ = self.writer.flush();
        let mut old = self.path.clone().into_os_string();
        old.push(".1");
        let _ = std::fs::remove_file(&old);
        if std::fs::rename(&self.path, &old).is_err() {
            return;
        }
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            self.writer = BufWriter::new(file);
            self.written = 0;
        }
    }
}

/// Whether this is libwebrtc's line for two opus codecs of one payload type with different parameters in a BUNDLE
/// group. It comes twice, at error level, with every answer of the SFU once a microphone is published: the SFU says
/// `usedtx=1` in the published section only, and libwebrtc accepts the answer. [`Logger`] drops it.
///
/// Both texts are matched whole. A shorter match would also drop the collision of two header extensions, and that of
/// two video codecs, which is the sign that the vendored SDK's start-bitrate patch was lost (core/vendor/README.md,
/// "livekit 0.11.0").
///
/// Neither text names the parameter that differs, so any collision of two opus codecs on payload type 111 is dropped, not
/// only the one of `usedtx`.
///
/// If a later libwebrtc refuses such answers (its field trial `WebRTC-SdpBundlePayloadTypeCollisionCheck`), this drop
/// hides the reason: check it when the prebuilt libwebrtc changes.
fn is_opus_collision(record: &Record<'_>) -> bool {
    const FIRST: &str = "A BUNDLE group contains a codec collision between {payload_type: 111, codec: {mime_type: audio/opus, ";
    const SECOND: &str = "} and {payload_type: 111, codec: {mime_type: audio/opus, ";
    // The level first: the message of a record that cannot be the line is not worth formatting.
    if record.level() != log::Level::Error || record.target() != "libwebrtc" {
        return false;
    }
    let message = record.args().to_string();
    message.contains(FIRST) && message.contains(SECOND)
}

/// The installed logger: the filter, stderr, and the file behind one mutex.
pub struct Logger {
    filter: Filter,
    file: Option<Mutex<FileSink>>,
}

impl Logger {
    /// A logger with `filter` writing to stderr and, when it opens, the file at `path`.
    pub fn new(filter: Filter, path: Option<&Path>) -> Logger {
        let file = path.and_then(|p| match FileSink::open(p) {
            Ok(sink) => Some(Mutex::new(sink)),
            Err(e) => {
                // Not `eprintln!`, which panics when the write fails (a closed pipe). A Windows GUI launch has no
                // stderr at all; std reports those writes as done.
                let _ = writeln!(std::io::stderr().lock(), "{}", unopened_line(&e));
                None
            }
        });
        Logger { filter, file }
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.filter.level_for(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) || is_opus_collision(record) {
            return;
        }
        let line = format_line(&timestamp(&jiff::ZonedDateTime::now()), record);
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        if let Some(file) = &self.file {
            let mut sink = file.lock().unwrap_or_else(|p| p.into_inner());
            sink.write_line(&line);
            // A warning or an error reaches the disk at once: the app may be about to fail.
            if record.level() <= log::Level::Warn {
                let _ = sink.writer.flush();
            }
        }
    }

    fn flush(&self) {
        if let Some(file) = &self.file {
            let mut sink = file.lock().unwrap_or_else(|p| p.into_inner());
            let _ = sink.writer.flush();
        }
    }
}

/// Installs the logger (once; a second call is a no-op) with `RUST_LOG` or [`DEFAULT_FILTER`], and logs whether the
/// file is in use (never its path). Returns the file's path when it is in use.
pub fn install() -> Option<PathBuf> {
    let filter = Filter::from_env_value(std::env::var("RUST_LOG").ok().as_deref());
    let max = filter.max_level();
    let path = current_log_path();
    let logger = Logger::new(filter, path.as_deref());
    let used = logger.file.is_some().then_some(path).flatten();
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(max);
        log::info!(
            "{}",
            started_line(env!("CARGO_PKG_VERSION"), used.is_some())
        );
        // A panic logs where it happened, never its message: that can carry a name or text no shape tells.
        std::panic::set_hook(Box::new(|info| {
            log::error!("{}", panic_line(info.location()));
        }));
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The log time's exact form, for fixed instants in fixed zones: a winter and a summer offset, a half-hour zone, UTC (which
    /// reads `+00:00`, not `Z`), milliseconds cut rather than rounded, and the two sides of midnight.
    #[test]
    fn timestamps_are_local_iso_with_milliseconds_and_offset() {
        let at = |s: &str, zone: &str| s.parse::<jiff::Timestamp>().unwrap().in_tz(zone).unwrap();
        assert_eq!(
            timestamp(&at("2026-11-17T09:05:00.123456Z", "Europe/Stockholm")),
            "2026-11-17T10:05:00.123+01:00"
        );
        assert_eq!(
            timestamp(&at("2026-07-01T22:59:59.9999Z", "Europe/Stockholm")),
            "2026-07-02T00:59:59.999+02:00"
        );
        assert_eq!(
            timestamp(&at("2026-07-01T21:59:59.9999Z", "Europe/Stockholm")),
            "2026-07-01T23:59:59.999+02:00"
        );
        assert_eq!(
            timestamp(&at("2026-11-17T00:00:00Z", "Asia/Kolkata")),
            "2026-11-17T05:30:00.000+05:30"
        );
        assert_eq!(
            timestamp(&at("2026-11-17T00:00:00.005Z", "UTC")),
            "2026-11-17T00:00:00.005+00:00"
        );
    }

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn default_filter_is_warn_and_info_for_dilla_crates() {
        let f = Filter::from_env_value(None);
        assert_eq!(f, Filter::from_env_value(Some("  ")));
        assert_eq!(
            f.level_for("dilla_desktop::screens::voice"),
            LevelFilter::Info
        );
        assert_eq!(f.level_for("dilla_client::calls::join"), LevelFilter::Info);
        assert_eq!(f.level_for("dilla_media"), LevelFilter::Info);
        assert_eq!(f.level_for("livekit::room"), LevelFilter::Off);
        assert_eq!(f.level_for("gpui"), LevelFilter::Warn);
        assert_eq!(f.max_level(), LevelFilter::Info);
    }

    /// Task 8 fix round 1: the HTTP stack's own lines can name the hosts and URLs a link preview fetched, so `reqwest`,
    /// `hyper` and `hyper_util` never log below warn, whatever the filter says.
    #[test]
    fn the_http_stack_is_capped_at_warn() {
        for spec in [
            None,
            Some("trace"),
            Some("debug,reqwest=trace,hyper=trace,hyper_util=trace,rustls=trace"),
        ] {
            let f = Filter::from_env_value(spec);
            for target in [
                "reqwest",
                "reqwest::connect",
                "hyper",
                "hyper::proto::h1",
                "hyper_util::client::legacy",
                "rustls",
                "rustls::client::hs",
            ] {
                assert!(
                    f.level_for(target) <= LevelFilter::Warn,
                    "{target} under {spec:?}"
                );
            }
        }
        let f = Filter::from_env_value(Some("trace"));
        assert_eq!(
            f.level_for("hyperion"),
            LevelFilter::Trace,
            "only those crates"
        );
        assert_eq!(f.level_for("reqwest_middleware"), LevelFilter::Trace);
        assert_eq!(
            Filter::from_env_value(Some("error")).level_for("hyper"),
            LevelFilter::Error
        );
    }

    /// The opus collision line of every SFU answer, in both forms libwebrtc writes it, is not written. Every line near it
    /// is: a video codec's collision, a header extension's, two codecs that are not both opus, and the same text from
    /// another target.
    #[test]
    fn only_libwebrtc_s_opus_collision_line_is_dropped() {
        const OPUS: &str = "A BUNDLE group contains a codec collision between {payload_type: 111, codec: {mime_type: \
            audio/opus, clock_rate: 48000, num_channels: 2, parameters: {minptime: 10, usedtx: 1, useinbandfec: 1}}} \
            and {payload_type: 111, codec: {mime_type: audio/opus, clock_rate: 48000, num_channels: 2, parameters: \
            {minptime: 10, useinbandfec: 1}}}. All codecs must share the same type, encoding name, clock rate and \
            parameters.";
        let returned = format!("(sdp_offer_answer.cc:575): {OPUS} (INVALID_PARAMETER)");
        let bundled = format!("(sdp_offer_answer.cc:4170): Bundled payload type collision: {OPUS}");
        let video = "(sdp_offer_answer.cc:4170): Bundled payload type collision: A BUNDLE group contains a codec \
            collision between {payload_type: 96, codec: {mime_type: video/VP8, clock_rate: 90000, parameters: \
            {x-google-start-bitrate: 1000}}} and {payload_type: 96, codec: {mime_type: video/VP8, clock_rate: \
            90000}}. All codecs must share the same type, encoding name, clock rate and parameters.";
        let extension = "(sdp_offer_answer.cc:600): A BUNDLE group contains a codec collision for header extension \
            id=3. The id must be the same across all bundled media descriptions";
        let mixed = OPUS.replacen(
            "and {payload_type: 111, codec: {mime_type: audio/opus",
            "and {payload_type: 111, codec: {mime_type: audio/red",
            1,
        );
        assert_ne!(mixed, OPUS);

        let dir = std::env::temp_dir().join(format!("dilla-log-opus-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let logger = Logger::new(Filter::parse(DEFAULT_FILTER), Some(&path));
        let written = |target: &str, message: &str| {
            let before = std::fs::read_to_string(&path).unwrap().lines().count();
            logger.log(
                &Record::builder()
                    .level(log::Level::Error)
                    .target(target)
                    .args(format_args!("{message}"))
                    .build(),
            );
            logger.flush();
            std::fs::read_to_string(&path).unwrap().lines().count() - before
        };
        assert_eq!(written("libwebrtc", &returned), 0);
        assert_eq!(written("libwebrtc", &bundled), 0);
        assert_eq!(written("libwebrtc", video), 1);
        assert_eq!(written("libwebrtc", extension), 1);
        assert_eq!(written("libwebrtc", &mixed), 1);
        assert_eq!(written("dilla_desktop", &bundled), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// libwebrtc's log bridge (target `libwebrtc`) reaches the default log with its errors only: its warnings (ICE
    /// candidates with IP addresses, the per-frame PassUnchanged refusal) stay out.
    #[test]
    fn default_filter_keeps_libwebrtc_to_errors() {
        let f = Filter::from_env_value(None);
        assert_eq!(f.level_for("libwebrtc"), LevelFilter::Error);
        assert_eq!(f.level_for("libwebrtc::native"), LevelFilter::Error);
        assert_eq!(f.level_for("dilla_media"), LevelFilter::Info);
    }

    /// The `livekit` crates log track names, SIDs and participant identities at warn; the sink's redactor does not
    /// recognise them. dilla-media logs its own code for each failure, so the default log takes none of theirs.
    #[test]
    fn default_filter_silences_livekit() {
        assert!(DEFAULT_FILTER.contains("livekit=off"));
        assert!(DEFAULT_FILTER.contains("livekit_api=off"));
        let f = Filter::from_env_value(None);
        assert_eq!(f.level_for("livekit"), LevelFilter::Off);
        assert_eq!(f.level_for("livekit::room"), LevelFilter::Off);
        assert_eq!(f.level_for("livekit_api::signal_client"), LevelFilter::Off);
        assert_eq!(f.level_for("dilla_media"), LevelFilter::Info);
    }

    /// Linux audio devices, final review M1: the `pulseaudio` client crate logs an ERROR each time a connection closes
    /// (every closed Settings → Voice, call end and sound-server restart), and at debug whole replies, device names
    /// included. The default log takes none of it; a set `RUST_LOG` replaces the default and can turn it back on.
    #[test]
    fn default_filter_silences_the_pulseaudio_crate() {
        let f = Filter::from_env_value(None);
        assert_eq!(f.level_for("pulseaudio"), LevelFilter::Off);
        assert_eq!(f.level_for("pulseaudio::client::reactor"), LevelFilter::Off);
        assert_eq!(f.level_for("dilla_media::devices"), LevelFilter::Info);
        let set = Filter::from_env_value(Some("debug"));
        assert_eq!(
            set.level_for("pulseaudio::client::reactor"),
            LevelFilter::Debug
        );
    }

    #[test]
    fn rust_log_bare_level_sets_the_default() {
        let f = Filter::from_env_value(Some("debug"));
        assert_eq!(f.level_for("anything"), LevelFilter::Debug);
        assert_eq!(f.level_for("dilla_client"), LevelFilter::Debug);
        assert_eq!(Filter::parse("OFF").level_for("x"), LevelFilter::Off);
    }

    #[test]
    fn rust_log_target_lists_pick_the_longest_prefix() {
        let f = Filter::parse("info, livekit=debug ,dilla_client::calls=trace,dilla=warn");
        assert_eq!(f.level_for("gpui"), LevelFilter::Info);
        assert_eq!(f.level_for("livekit::rtc_engine"), LevelFilter::Debug);
        assert_eq!(f.level_for("dilla_client::calls::join"), LevelFilter::Trace);
        assert_eq!(f.level_for("dilla_client::sync"), LevelFilter::Warn);
        assert_eq!(f.max_level(), LevelFilter::Trace);
    }

    #[test]
    fn rust_log_without_a_bare_level_defaults_to_error_and_skips_junk() {
        let f = Filter::parse("livekit=debug,,=info,x=loud,dilla_media");
        assert_eq!(f.level_for("gpui"), LevelFilter::Error);
        assert_eq!(f.level_for("livekit"), LevelFilter::Debug);
        assert_eq!(f.level_for("x"), LevelFilter::Error);
        assert_eq!(f.level_for("dilla_media::audio"), LevelFilter::Trace);
        // A later directive for the same target replaces the earlier one.
        assert_eq!(
            Filter::parse("a=info,a=debug").level_for("a"),
            LevelFilter::Debug
        );
    }

    #[test]
    fn packaged_logs_live_in_local_state() {
        let local = r"C:\Users\jo\AppData\Local";
        let fam = "JonasThim.Dilla_xzwwtnqghrg0p";
        let var = env(&[("LOCALAPPDATA", r"C:\Users\jo\AppData\Local")]);
        assert_eq!(
            log_dir(Os::Windows, &var, Some(fam)),
            Some(
                PathBuf::from(local)
                    .join("Packages")
                    .join(fam)
                    .join("LocalState")
                    .join("logs")
            )
        );
        assert_eq!(
            log_dir(Os::Windows, &var, None),
            Some(PathBuf::from(local).join("Dilla").join("logs"))
        );
        // The family is Windows-only: the other systems keep their paths.
        let home = env(&[("HOME", "/home/jo")]);
        assert_eq!(
            log_dir(Os::Linux, &home, Some(fam)),
            log_dir(Os::Linux, &home, None)
        );
        assert_eq!(log_dir(Os::Windows, env(&[]), Some(fam)), None);
    }

    #[test]
    fn log_path_per_os() {
        let home = env(&[("HOME", "/Users/jo")]);
        assert_eq!(
            log_path(Os::Macos, &home, None),
            Some(PathBuf::from(
                "/Users/jo/Library/Logs/Dilla/dilla-desktop.log"
            ))
        );
        assert_eq!(
            log_path(Os::Linux, env(&[("HOME", "/home/jo")]), None),
            Some(PathBuf::from(
                "/home/jo/.local/state/dilla/dilla-desktop.log"
            ))
        );
        assert_eq!(
            log_path(
                Os::Linux,
                env(&[("HOME", "/home/jo"), ("XDG_STATE_HOME", "/st")]),
                None
            ),
            Some(PathBuf::from("/st/dilla/dilla-desktop.log"))
        );
        // A relative XDG_STATE_HOME is invalid by the spec: fall back to HOME.
        assert_eq!(
            log_path(
                Os::Linux,
                env(&[("HOME", "/home/jo"), ("XDG_STATE_HOME", "rel")]),
                None
            ),
            Some(PathBuf::from(
                "/home/jo/.local/state/dilla/dilla-desktop.log"
            ))
        );
        let local = r"C:\Users\jo\AppData\Local";
        assert_eq!(
            log_dir(Os::Windows, env(&[("LOCALAPPDATA", local)]), None),
            Some(PathBuf::from(local).join("Dilla").join("logs"))
        );
        assert_eq!(
            log_dir(Os::Windows, env(&[("LOCALAPPDATA", "AppData")]), None),
            None
        );
        assert_eq!(log_path(Os::Macos, env(&[]), None), None);
        assert_eq!(log_path(Os::Linux, env(&[("HOME", "")]), None), None);
        assert_eq!(log_path(Os::Windows, env(&[("HOME", "/h")]), None), None);
    }

    #[test]
    fn lines_carry_time_level_and_target() {
        let args = format_args!("joined");
        let record = Record::builder()
            .args(args)
            .level(log::Level::Warn)
            .target("dilla_client::calls")
            .build();
        assert_eq!(
            format_line("2026-11-16T10:00:00.000+01:00", &record),
            "2026-11-16T10:00:00.000+01:00 WARN  dilla_client::calls: joined"
        );
    }

    #[test]
    fn the_file_rotates_and_keeps_one_old_copy() {
        let dir = std::env::temp_dir().join(format!("dilla-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub").join(FILE_NAME);
        let mut sink = FileSink::open(&path).unwrap();
        sink.write_line("first");
        sink.written = ROTATE_BYTES;
        sink.write_line("second");
        sink.writer.flush().unwrap();
        let mut old = path.clone().into_os_string();
        old.push(".1");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "first\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unopenable_file_leaves_stderr_only() {
        let blocker = std::env::temp_dir().join(format!("dilla-log-block-{}", std::process::id()));
        std::fs::write(&blocker, b"").unwrap();
        let logger = Logger::new(Filter::parse("info"), Some(&blocker.join(FILE_NAME)));
        assert!(logger.file.is_none());
        let _ = std::fs::remove_file(&blocker);
    }

    #[test]
    fn redact_hides_urls_paths_and_ids() {
        for (input, want) in [
            (
                "connect to wss://sfu.example.invalid:7880/rtc?access_token=abc failed",
                "connect to <url> failed",
            ),
            (
                "open /home/someone/.local/state/dilla/dilla-desktop.log: denied",
                "open <path>: denied",
            ),
            (
                r"open C:\Users\someone\AppData\Local\Dilla\logs\x.log",
                "open <path>",
            ),
            ("read ~/notes/x failed", "read <path> failed"),
            (
                "group 0123456789abcdef0123456789abcdef left",
                "group <id> left",
            ),
            ("status 404 code E_NOT_FOUND", "status 404 code E_NOT_FOUND"),
            (
                "Dilla 0.2.0-alpha.24 started; log file on",
                "Dilla 0.2.0-alpha.24 started; log file on",
            ),
            ("10/20 frames, a/b", "10/20 frames, a/b"),
            (
                "took 250ms, 3 of 5, retry_after_ms Some(30)",
                "took 250ms, 3 of 5, retry_after_ms Some(30)",
            ),
            ("failed (see https://x.invalid/a).", "failed (see <url>)."),
            ("file /a/b, then /c/d.", "file <path>, then <path>."),
            ("short deadbeef id", "short deadbeef id"),
            (
                r"open C:\Users\Jonas Thim\AppData\Local\Dilla\x.log failed",
                "open <path> failed",
            ),
            (
                "/Users/x/Library/Application Support/Dilla/db: locked",
                "<path>: locked",
            ),
            ("/home/x/My Documents/f failed", "<path> failed"),
            (
                r#"Os { path: "/home/x/My Docs/f", kind: NotFound }"#,
                r#"Os { path: "<path>", kind: NotFound }"#,
            ),
            ("path=/home/x/y denied", "path=<path> denied"),
            ("`/home/x/y` denied", "`<path>` denied"),
            ("{path: /home/x/y}", "{path: <path>}"),
            (r"\\server\share\dir\f", "<path>"),
            ("file:///home/x/My Docs/f gone", "<url> gone"),
            (
                "https://h.invalid/a?g=0123456789abcdef0123456789abcdef",
                "<url>",
            ),
            ("/home/a/b, /home/c/d.", "<path>, <path>."),
            (
                "connect sfu.example.com:7880 refused",
                "connect <addr> refused",
            ),
            ("peer 192.168.1.5:7880.", "peer <addr>."),
            ("peer [::1]:8443 gone", "peer <addr> gone"),
            ("addr=10.0.0.1:80", "addr=<addr>"),
            (
                "at 10:05:00, ratio 1:2, main.rs:147",
                "at 10:05:00, ratio 1:2, main.rs:147",
            ),
            (
                "dilla_client::calls::join failed, I/O error",
                "dilla_client::calls::join failed, I/O error",
            ),
            (
                "call 550e8400-e29b-41d4-a716-446655440000 ended",
                "call <id> ended",
            ),
            (
                "ids 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "ids <id>",
            ),
        ] {
            assert_eq!(redact(input), want, "{input}");
        }
        assert!(matches!(
            redact("nothing to hide"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn a_log_line_never_holds_a_path_or_url() {
        let record = Record::builder()
            .level(log::Level::Warn)
            .target("dilla_client::calls")
            .args(format_args!(
                "the call's media did not start: E_ROOM: wss://sfu.example.invalid/rtc /home/someone/x"
            ))
            .build();
        let line = format_line("2026-11-16T10:00:00.000+01:00", &record);
        assert!(line.ends_with("E_ROOM: <url> <path>"), "{line}");
    }

    #[test]
    fn a_panic_line_holds_the_location_and_no_payload() {
        // The hook formats from the location alone: a payload such as "secret name" is not an input.
        let here = std::panic::Location::caller();
        let line = panic_line(Some(here));
        assert_eq!(
            line,
            format!(
                "panicked at {}:{}:{}",
                here.file(),
                here.line(),
                here.column()
            )
        );
        assert!(!line.contains("secret name"));
        assert_eq!(panic_line(None), "panicked at an unknown location");
    }

    #[test]
    fn bracketed_paths_are_hidden_and_bracketed_addresses_kept_apart() {
        for (input, want) in [
            (r#"["/home/x/y"]"#, r#"["<path>"]"#),
            (r"[C:\Users\x]", "[<path>]"),
            ("[/home/x/y]", "[<path>]"),
            ("[::1]:443", "<addr>"),
        ] {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    /// An unbracketed IPv6 address (an ICE candidate, a socket error) is an address, with or without a port, zone or
    /// prefix length. Times, ratios, module paths with a non-hex letter, MAC addresses and hex words in prose are not.
    #[test]
    fn bare_ipv6_addresses_are_hidden_and_look_alikes_kept() {
        for (input, want) in [
            ("peer fe80::1 gone", "peer <addr> gone"),
            ("peer 2001:db8::1, again", "peer <addr>, again"),
            ("from 2001:db8:85a3:0:0:8a2e:370:7334.", "from <addr>."),
            (
                "candidate 1 udp 2122260223 2001:db8::1:50000 typ host",
                "candidate 1 udp 2122260223 <addr> typ host",
            ),
            ("bind fe80::1%eth0 failed", "bind <addr> failed"),
            (
                "loopback ::1 and ::ffff:192.0.2.1",
                "loopback <addr> and <addr>",
            ),
            ("addr=2001:db8::5", "addr=<addr>"),
            ("(fe80::1c2b:3a4f)", "(<addr>)"),
            ("route 2001:db8::/32 added", "route <addr> added"),
            // V6: with a `::`, all-hex groups are an address, even where they spell a module path or a word.
            ("db::add and std::io::Error", "<addr> and std::io::Error"),
            ("a::b, then cafe::babe", "<addr>, then <addr>"),
            (
                "e2e::a and dilla_e2e::mls, then e2e::ab12 or b2b::c",
                "<addr> and dilla_e2e::mls, then <addr> or <addr>",
            ),
            ("the :: operator", "the <addr> operator"),
            ("peer [fe80::1%2]:443 up", "peer <addr> up"),
        ] {
            assert_eq!(redact(input), want, "{input}");
        }
        for kept in [
            "at 10:05:00, ratio 1:2, main.rs:147:9",
            "dilla_client::calls::join failed",
            "short dead:beef, dead:beef:cafe",
            "mac aa:bb:cc:dd:ee:ff",
            "2026-11-16T10:00:00.000+01:00",
            "1:2:3:4:5:6:7 is seven groups",
            "mac 00:1a:2b:3c:4d:5e",
            "12345::1 has a five-digit group",
            "fe80:::1 has three colons",
            "1::2::3 has two gaps",
        ] {
            assert_eq!(redact(kept), kept, "{kept}");
        }
    }

    #[test]
    fn multi_word_paths_are_hidden_whole() {
        for line in [
            r"opened C:\Program Files (x86)\dilla\dilla.exe ok",
            "opened /home/u/My Documents/notes.txt ok",
            "opened /home/u/My Big File.txt ok",
        ] {
            let out = redact(line);
            for leak in [
                "Program",
                "Files",
                "(x86)",
                "Documents",
                "Big",
                "File.txt",
                "notes.txt",
            ] {
                assert!(!out.contains(leak), "{leak} leaked from {line:?}: {out}");
            }
            assert!(out.starts_with("opened ") && out.ends_with(" ok"), "{out}");
        }
    }

    /// Known limit: a lowercase multi-word last part without an extension (`/home/u/my docs`) still shows its last
    /// words, as nothing tells them from the prose after the path.
    #[test]
    fn path_ends_with_spaces_punctuation_and_quotes_are_hidden() {
        for (input, want) in [
            (r"opened C:\Users\Jane Doe ok", "opened <path> ok"),
            ("/home/u/My Documents", "<path>"),
            (r"\\server\share\My Folder", "<path>"),
            (r"C:\x\My File", "<path>"),
            ("opened /home/u/My Big File.txt.", "opened <path>."),
            ("opened /home/u/My Big File.txt).", "opened <path>)."),
            (
                r#"opened "/home/u/My Big File.txt","#,
                r#"opened "<path>","#,
            ),
            ("opened /home/u/My Big File.txt\",", "opened <path>\","),
            (r"C:\Users\Smith, John\Documents\x", "<path>"),
            (r"C:\Users\J. Doe\x", "<path>"),
            ("'/home/Jane O'Neil/x'", "'<path>'"),
            (r#""/home/a "/home/b/secret""#, r#""<path>""#),
        ] {
            assert_eq!(redact(input), want, "{input}");
        }
        // A quote that closes before other punctuation or a letter still ends the path.
        for line in [
            r#"did you mean "/home/u/my secret docs"? no"#,
            "failed to open '/home/u/jane doe'! retry",
            r#"opened "/home/u/my docs"s copy"#,
        ] {
            let out = redact(line);
            for leak in ["home", "my", "secret", "docs", "jane", "doe"] {
                assert!(
                    !out.split_whitespace().any(|w| w.contains(leak)),
                    "{leak} leaked from {line:?}: {out}"
                );
            }
            assert!(
                out.ends_with(" no") || out.ends_with(" retry") || out.ends_with(" copy"),
                "{out}"
            );
        }
    }

    /// A quoted path hides on to its closing quote however far it is, to the last quote of its kind when none closes
    /// cleanly, and to the line's end when there is no quote at all.
    #[test]
    fn long_and_loosely_closed_quoted_paths_are_hidden() {
        let words = |n: usize| {
            (1..=n)
                .map(|i| format!("w{i}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (input, want) in [
            (
                format!("\"/home/u/x {} secret pw\" done", words(32)),
                "\"<path>\" done",
            ),
            (
                format!("\"/home/u/x {} secret pw\" done", words(40)),
                "\"<path>\" done",
            ),
            (
                format!("'/home/u/x {} secret/x pw' done", words(33)),
                "'<path>' done",
            ),
            (
                "open '/home/u/Jane's secret docs'? no".to_owned(),
                "open '<path>'? no",
            ),
            ("\"/home/u/a\"b secret c\"? no".to_owned(), "\"<path>\"? no"),
            (format!("\"/home/u/x {}", words(40)), "\"<path>"),
        ] {
            let out = redact(&input);
            for leak in ["pw", "secret", "w34", "Jane", "docs", "home"] {
                assert!(!out.contains(leak), "{leak} leaked from {input:?}: {out}");
            }
            assert_eq!(out, want, "{input}");
        }
    }

    /// An opening quote that never closes looks at a bounded number of words, so a long line stays linear. A quadratic
    /// scan took about 45 times as long as plain words of the same length; the bound is 200 ms or 5 times that.
    #[test]
    fn unclosed_quotes_stay_linear() {
        // The best of three runs, so one slow run on a busy machine does not fail the test.
        let time = |line: &str| {
            let mut best = std::time::Duration::MAX;
            let mut out = String::new();
            for _ in 0..3 {
                let started = std::time::Instant::now();
                out = redact(line).into_owned();
                best = best.min(started.elapsed());
            }
            (out, best)
        };
        let (_, plain) = time(&"a b c d ".repeat(16_000));
        let bound = std::time::Duration::from_millis(200).max(plain * 5);
        for unit in ["'/x/y a b c ", "\"/x/y\"z a b c "] {
            let (out, took) = time(&unit.repeat(16_000));
            assert!(!out.contains("/x/y"), "{unit}");
            assert!(took < bound, "{unit}: {took:?}, plain words {plain:?}");
        }
    }

    #[test]
    fn paths_quoted_inside_a_word_are_hidden() {
        for (line, prefix) in [
            (r#"open Some("/home/u/x") failed"#, r#"open Some(""#),
            ("call fn('/a/b') now", "call fn('"),
            (r#"saved {"path":"/home/u/x"} ok"#, r#"saved {"path":""#),
            (r#"saved path="/home/u/x" ok"#, r#"saved path=""#),
            ("open Some(/home/u/x) failed", "open Some("),
        ] {
            let out = redact(line);
            for leak in ["home", "u/x", "a/b"] {
                assert!(!out.contains(leak), "{line} -> {out}");
            }
            assert!(out.starts_with(prefix), "{line} -> {out}");
            assert!(out.contains("<path>"), "{line} -> {out}");
        }
        let err = r#"Err(Os { code: 2, kind: NotFound, message: "No such file" })"#;
        assert_eq!(redact(err), err);
        assert_eq!(redact("it's /x/y"), "it's <path>");
    }

    #[test]
    fn short_ipv6_forms_are_hidden_and_rust_paths_kept() {
        for addr in ["fe80::abcd", "fe80::", "fe80::/10", "e2e::1"] {
            assert!(!redact(&format!("peer {addr} up")).contains(addr), "{addr}");
        }
        for keep in [
            "dilla_core::client::sync",
            "tests::bridge",
            "std::io::Error",
        ] {
            assert!(
                redact(&format!("at {keep} failed")).contains(keep),
                "{keep}"
            );
        }
        assert_eq!(redact("version 1.2 and more"), "version 1.2 and more");
    }

    #[test]
    fn the_start_line_names_no_file() {
        assert_eq!(
            started_line("0.2.0-alpha.24", true),
            "Dilla 0.2.0-alpha.24 started; log file on"
        );
        assert_eq!(
            started_line("0.2.0-alpha.24", false),
            "Dilla 0.2.0-alpha.24 started; no log file"
        );
        assert!(
            !unopened_line(&std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                .contains('/')
        );
    }
}
