//! Literal mention tokens and the composer's mention matching (ports of `packages/client-core/src/state/mentions.ts` and
//! the mention helpers of `packages/web/src/screens/shell-model.ts`).

use dilla_client::state::Member;

use crate::strings::t;

/// A body cut at its mention tokens (`splitMentions`). Its Debug gives a text's length only (R21: a decrypted body); a
/// mention's target (`everyone`, `here` or an id) shows.
#[derive(Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// `everyone`, `here` or 32 lower-case hex digits.
    Mention(String),
    /// 32 lower-case hex digits of a channel id (`<#id>`).
    Channel(String),
    /// A custom emoji token (`<:name:id>`, the core's grammar): its name and the 32 lower-case hex digits of its id.
    Emoji {
        name: String,
        id: String,
    },
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(t) => write!(f, "Text({:?})", dilla_client::state::Redacted(t)),
            Self::Mention(m) => f.debug_tuple("Mention").field(m).finish(),
            Self::Channel(_) => f.write_str("Channel"),
            // The name is the sender's own word and the id names a picture: neither shows.
            Self::Emoji { .. } => f.write_str("Emoji"),
        }
    }
}

/// `<@everyone>`, `<@here>` and `<@` + 32 hex digits + `>` (the web's `TOKEN`), `<#` + 32 hex digits + `>`, and a custom
/// emoji's `<:name:id>` as the core's `parse_token` reads it: any other spelling stays text.
pub fn split_mentions(body: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut start = 0;
    let mut at = 0;
    while at + 3 <= bytes.len() {
        if &bytes[at..at + 2] == b"<@" {
            let rest = &body[at + 2..];
            let target = ["everyone", "here"]
                .iter()
                .find(|w| rest.starts_with(**w) && rest[w.len()..].starts_with('>'))
                .map(|w| (*w).to_owned())
                .or_else(|| {
                    let id = rest.get(..32)?;
                    (id.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        && rest[32..].starts_with('>'))
                    .then(|| id.to_owned())
                });
            if let Some(target) = target {
                if at > start {
                    out.push(Part::Text(body[start..at].to_owned()));
                }
                let len = 2 + target.len() + 1;
                out.push(Part::Mention(target));
                at += len;
                start = at;
                continue;
            }
        }
        if &bytes[at..at + 2] == b"<#"
            && let Some(id) = body.get(at + 2..at + 34)
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && body[at + 34..].starts_with('>')
        {
            if at > start {
                out.push(Part::Text(body[start..at].to_owned()));
            }
            out.push(Part::Channel(id.to_owned()));
            at += 35;
            start = at;
            continue;
        }
        if &bytes[at..at + 2] == b"<:"
            && let Some(end) = bytes[at..bytes.len().min(at + MAX_EMOJI_TOKEN)]
                .iter()
                .position(|b| *b == b'>')
            && let Some(token) = dilla_client::features::emoji::parse_token(&body[at..=at + end])
        {
            if at > start {
                out.push(Part::Text(body[start..at].to_owned()));
            }
            out.push(Part::Emoji {
                name: token.name.to_owned(),
                id: hex16(&token.id),
            });
            at += end + 1;
            start = at;
            continue;
        }
        at += 1;
    }
    if start < body.len() {
        out.push(Part::Text(body[start..].to_owned()));
    }
    out
}

/// A custom emoji token is at most 68 bytes: `<:`, a 32-byte name, `:`, 32 hex digits and `>`.
const MAX_EMOJI_TOKEN: usize = 68;

/// The 32 lower-case hex digits of an id.
pub(crate) fn hex16(id: &[u8; 16]) -> String {
    use std::fmt::Write as _;
    id.iter().fold(String::with_capacity(32), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The id of 32 lower-case hex digits, `None` for any other spelling.
pub(crate) fn unhex16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut id = [0u8; 16];
    for (n, pair) in hex.as_bytes().chunks(2).enumerate() {
        id[n] = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(id)
}

/// A member a mention can name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionMember {
    pub user_id: String,
    pub username: String,
}

/// A role a mention can name: its handle is the role's name as `roleHandle` makes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionRole {
    pub role_id: String,
    pub handle: String,
}

/// A role as the composer's popup sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleInfo {
    pub id: String,
    pub name: String,
    pub position: u32,
    pub mentionable: bool,
}

/// The text after `@` that names a role: NFC, lower case, whitespace runs as one dash. (No NFC table in std: the names
/// the instance accepts are already NFC, so only the case and the runs are folded here.)
pub fn role_handle(name: &str) -> String {
    name.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

fn boundary(chars: &[char], at: usize) -> bool {
    at == 0 || chars[at - 1].is_whitespace() || "([{\"'".contains(chars[at - 1])
}

fn name_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_' || c == '-' || is_mark(c)
}

/// `\p{M}`, for the ranges that matter in names (the combining blocks).
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x900..=0x903
        | 0x93a..=0x94f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0x3099..=0x309a | 0xfe20..=0xfe2f)
}

fn word_char(c: char) -> bool {
    name_char(c) || c == '.'
}

/// CJK has no spaces, so a mention ends where such text starts.
fn cjk(c: char) -> bool {
    matches!(c as u32, 0x4e00..=0x9fff | 0x3400..=0x4dbf | 0x20000..=0x2a6df | 0xf900..=0xfaff | 0x3040..=0x309f
        | 0x30a0..=0x30ff | 0xac00..=0xd7af | 0x1100..=0x11ff | 0x3130..=0x318f)
}

/// A candidate ends a mention at the end of the text, before CJK text, at a dot run that no name continues past, or at
/// any other non-name character, so `@ada@bob` still reads `@ada`.
fn ends_mention(chars: &[char], at: usize) -> bool {
    let Some(&ch) = chars.get(at) else {
        return true;
    };
    if cjk(ch) {
        return true;
    }
    if ch == '.' {
        let mut dots = at;
        while dots < chars.len() && chars[dots] == '.' {
            dots += 1;
        }
        return chars.get(dots).is_none_or(|c| !name_char(*c) || cjk(*c));
    }
    !name_char(ch)
}

/// Longest match wins; on equal length broadcast beats member, member beats role (first listed wins ties).
pub fn encode_mentions(
    text: &str,
    members: &[MentionMember],
    broadcast: bool,
    roles: &[MentionRole],
) -> String {
    if !text.contains('@') {
        return text.to_owned();
    }
    let mut candidates: Vec<(Vec<char>, String)> = Vec::new();
    if broadcast {
        candidates.push((chars_of("everyone"), "everyone".into()));
        candidates.push((chars_of("here"), "here".into()));
    }
    for m in members {
        candidates.push((chars_of(&m.username.to_lowercase()), m.user_id.clone()));
    }
    for r in roles {
        candidates.push((chars_of(&r.handle.to_lowercase()), r.role_id.clone()));
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    // Lower-casing may change the length of a character (rare); fall back to per-char folding then.
    let aligned = lower.len() == chars.len();
    let fold = |at: usize, len: usize| -> Vec<char> {
        if aligned {
            lower[at..(at + len).min(lower.len())].to_vec()
        } else {
            chars[at..(at + len).min(chars.len())]
                .iter()
                .flat_map(|c| c.to_lowercase())
                .collect()
        }
    };
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '@' || !boundary(&chars, i) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut best: Option<&(Vec<char>, String)> = None;
        for c in &candidates {
            if c.0.is_empty() || best.is_some_and(|b| c.0.len() <= b.0.len()) {
                continue;
            }
            if i + 1 + c.0.len() <= chars.len()
                && fold(i + 1, c.0.len()) == c.0
                && ends_mention(&chars, i + 1 + c.0.len())
            {
                best = Some(c);
            }
        }
        if let Some((handle, target)) = best {
            out.push_str(&format!("<@{target}>"));
            i += 1 + handle.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn chars_of(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// What the caret is on: the `@` it follows and the text between (`mentionQuery`). Offsets are in characters.
pub fn mention_query(text: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    if caret > chars.len() {
        return None;
    }
    let mut at = caret;
    while at > 0 && word_char(chars[at - 1]) {
        at -= 1;
    }
    if at == 0 || chars[at - 1] != '@' || !boundary(&chars, at - 1) || caret - at > 32 {
        return None;
    }
    Some((at - 1, chars[at..caret].iter().collect()))
}

/// What the caret is on: the `#` it follows and the text between, as [`mention_query`] does for `@`. A channel's name
/// may hold `-`, which [`word_char`] allows. Offsets are in characters.
pub fn channel_query(text: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    if caret > chars.len() {
        return None;
    }
    let mut at = caret;
    while at > 0 && word_char(chars[at - 1]) {
        at -= 1;
    }
    if at == 0 || chars[at - 1] != '#' || !boundary(&chars, at - 1) || caret - at > 32 {
        return None;
    }
    Some((at - 1, chars[at..caret].iter().collect()))
}

/// One line of the channel popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelOption {
    pub id: dilla_client::state::ChannelId,
    /// `#name`.
    pub label: String,
    /// `#name ` (what the picker inserts).
    pub insert: String,
}

/// The channels `#name` may link from a composer in `community`, in the channel list's order: text and voice only
/// (never a category), and only those the reader may see (`visible_channel_name`). Empty without a community.
pub fn channel_links(
    state: &dilla_client::state::AppState,
    community: Option<dilla_client::state::CommunityId>,
) -> Vec<(String, dilla_client::state::ChannelId)> {
    let Some(community) = community else {
        return Vec::new();
    };
    crate::screens::channel_list::ordered(state, community)
        .into_iter()
        .filter_map(|c| {
            dilla_client::features::notify::visible_channel_name(
                state,
                Some(community),
                &c.id.hex(),
            )
            .map(|name| (name, c.id))
        })
        .collect()
}

/// The channels the popup offers for `query`: names starting with it (case and accents folded as the member list does),
/// in list order, at most eight.
pub fn channel_options(
    state: &dilla_client::state::AppState,
    community: dilla_client::state::CommunityId,
    query: &str,
) -> Vec<ChannelOption> {
    let n = query.chars().count();
    channel_links(state, Some(community))
        .into_iter()
        .filter(|(name, _)| {
            let head: String = name.chars().take(n).collect();
            head.chars().count() == n && dilla_client::features::collate::base(&head, query).is_eq()
        })
        .take(8)
        .map(|(name, id)| ChannelOption {
            id,
            label: format!("#{name}"),
            insert: format!("#{name} "),
        })
        .collect()
}

/// For each char of `chars`, whether it sits in an inline code span or a fenced block (a `#` there stays text).
fn code_mask(chars: &[char]) -> Vec<bool> {
    let n = chars.len();
    let mut mask = vec![false; n];
    let mut i = 0;
    let line_start = |i: usize| i == 0 || chars[i - 1] == '\n';
    while i < n {
        if chars[i] != '`' {
            i += 1;
            continue;
        }
        let mut run = i;
        while run < n && chars[run] == '`' {
            run += 1;
        }
        let len = run - i;
        if len >= 3 && line_start(i) {
            // A fence runs to a later line that starts with a run of at least as many backticks, else to the end.
            let mut end = n;
            let mut j = run;
            while j < n {
                if chars[j] == '\n' {
                    let mut k = j + 1;
                    while k < n && chars[k] == '`' {
                        k += 1;
                    }
                    if k - (j + 1) >= len {
                        end = k;
                        break;
                    }
                }
                j += 1;
            }
            mask[i..end].fill(true);
            i = end;
            continue;
        }
        // An inline span closes at the next run of exactly the same length; unclosed backticks are text.
        let mut j = run;
        let mut close = None;
        while j < n {
            if chars[j] == '`' {
                let mut k = j;
                while k < n && chars[k] == '`' {
                    k += 1;
                }
                if k - j == len {
                    close = Some(k);
                    break;
                }
                j = k;
            } else {
                j += 1;
            }
        }
        match close {
            Some(end) => {
                mask[i..end].fill(true);
                i = end;
            }
            None => i = run,
        }
    }
    mask
}

/// `#name` as `<#id>` for the channels in `channels` (name, id), longest name first, the first listed on equal names,
/// ending as a mention does ([`ends_mention`]). Inline code and fenced blocks stay as typed.
pub fn encode_channels(
    text: &str,
    channels: &[(String, dilla_client::state::ChannelId)],
) -> String {
    if !text.contains('#') || channels.is_empty() {
        return text.to_owned();
    }
    let candidates: Vec<(Vec<char>, &dilla_client::state::ChannelId)> = channels
        .iter()
        .map(|(name, id)| (chars_of(&name.to_lowercase()), id))
        .collect();
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    let aligned = lower.len() == chars.len();
    let fold = |at: usize, len: usize| -> Vec<char> {
        if aligned {
            lower[at..(at + len).min(lower.len())].to_vec()
        } else {
            chars[at..(at + len).min(chars.len())]
                .iter()
                .flat_map(|c| c.to_lowercase())
                .collect()
        }
    };
    let code = code_mask(&chars);
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '#' || code[i] || !boundary(&chars, i) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut best: Option<&(Vec<char>, &dilla_client::state::ChannelId)> = None;
        for c in &candidates {
            if c.0.is_empty() || best.is_some_and(|b| c.0.len() <= b.0.len()) {
                continue;
            }
            if i + 1 + c.0.len() <= chars.len()
                && !code[i..i + 1 + c.0.len()].contains(&true)
                && fold(i + 1, c.0.len()) == c.0
                && ends_mention(&chars, i + 1 + c.0.len())
            {
                best = Some(c);
            }
        }
        if let Some((name, id)) = best {
            out.push_str(&format!("<#{}>", id.hex()));
            i += 1 + name.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// The user or one of their roles named, or @everyone, or @here (`mentionsMe`).
pub fn mentions_me(body: &str, user_hex: &str, role_hexes: &[String]) -> bool {
    body.contains(&format!("<@{user_hex}>"))
        || body.contains("<@everyone>")
        || body.contains("<@here>")
        || role_hexes.iter().any(|r| body.contains(&format!("<@{r}>")))
}

/// Roles offered in the popup: above the base position, and mentionable or broadcast-allowed.
pub fn offered_roles(roles: &[RoleInfo], broadcast: bool) -> Vec<RoleInfo> {
    roles
        .iter()
        .filter(|r| r.position > 0 && (broadcast || r.mentionable))
        .cloned()
        .collect()
}

/// For an edit: the offered roles plus every role the message already mentions, so no token is lost by saving.
pub fn edit_roles(roles: &[RoleInfo], broadcast: bool, body: &str) -> Vec<RoleInfo> {
    roles
        .iter()
        .filter(|r| {
            r.position > 0 && (broadcast || r.mentionable || body.contains(&format!("<@{}>", r.id)))
        })
        .cloned()
        .collect()
}

/// Roles in the order they are offered (position, highest first, then name), without any whose handle is taken by
/// @everyone, @here, a member or a role before it.
fn reachable<'a>(roles: &'a [RoleInfo], usernames: &[&str]) -> Vec<(&'a RoleInfo, String)> {
    let mut taken: Vec<String> = vec!["everyone".into(), "here".into()];
    taken.extend(usernames.iter().map(|u| u.to_lowercase()));
    let mut sorted: Vec<&RoleInfo> = roles.iter().collect();
    sorted.sort_by(|a, b| {
        b.position
            .cmp(&a.position)
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut out = Vec::new();
    for role in sorted {
        let handle = role_handle(&role.name);
        if handle.is_empty() || taken.contains(&handle) {
            continue;
        }
        taken.push(handle.clone());
        out.push((role, handle));
    }
    out
}

/// The roles a body's text can name.
pub fn mention_roles(roles: &[RoleInfo], usernames: &[&str]) -> Vec<MentionRole> {
    reachable(roles, usernames)
        .into_iter()
        .map(|(r, handle)| MentionRole {
            role_id: r.id.clone(),
            handle,
        })
        .collect()
}

/// One line of the mention popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionOption {
    /// `m-<user>`, `r-<role>` or `b-everyone`.
    pub id: String,
    pub primary: String,
    pub secondary: String,
    pub insert: String,
}

/// The people (and roles, and @everyone) the popup offers for `query`: at most eight members by username prefix, then by
/// display-name prefix, then the roles that fit, then @everyone.
pub fn mention_options(
    query: &str,
    candidates: &[Member],
    broadcast: bool,
    roles: &[RoleInfo],
) -> Vec<MentionOption> {
    let q = query.to_lowercase();
    // shell-model.ts `mentionOptions`: `localeCompare(.., { sensitivity: 'base' })` in the viewer's locale.
    let by_name =
        |a: &&Member, b: &&Member| dilla_client::features::collate::base(&a.username, &b.username);
    let by_display =
        |a: &&Member, b: &&Member| dilla_client::features::collate::base(&a.display, &b.display);
    let mut username: Vec<&Member> = candidates
        .iter()
        .filter(|m| m.username.to_lowercase().starts_with(&q))
        .collect();
    username.sort_by(by_name);
    let mut display: Vec<&Member> = candidates
        .iter()
        .filter(|m| {
            !m.username.to_lowercase().starts_with(&q) && m.display.to_lowercase().starts_with(&q)
        })
        .collect();
    display.sort_by(by_display);
    let mut result: Vec<MentionOption> = username
        .into_iter()
        .chain(display)
        .take(8)
        .map(|m| MentionOption {
            id: format!("m-{}", m.user_id.hex()),
            primary: if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            },
            secondary: format!("@{}", m.username),
            insert: format!("@{} ", m.username),
        })
        .collect();
    let names: Vec<&str> = candidates.iter().map(|m| m.username.as_str()).collect();
    let room = 8usize.saturating_sub(result.len());
    for (r, handle) in reachable(roles, &names)
        .into_iter()
        .filter(|(_, h)| h.starts_with(&q))
        .take(room)
    {
        result.push(MentionOption {
            id: format!("r-{}", r.id),
            primary: crate::strings::tf("mention.role", &[("name", &r.name)]),
            secondary: t("mention.role.secondary").to_owned(),
            insert: format!("@{handle} "),
        });
    }
    if broadcast && "everyone".starts_with(&q) {
        result.push(MentionOption {
            id: "b-everyone".into(),
            primary: "@everyone".into(),
            secondary: t("shell.composer.mentionEveryone").to_owned(),
            insert: "@everyone ".into(),
        });
    }
    result
}

/// A body as the edit field shows it: each token as the `@name` (or `#name`) that encodes back to it (`editableText`).
#[cfg(test)]
pub fn editable_text(
    body: &str,
    members: &[Member],
    self_user: Option<(&str, &str)>,
    roles: &[RoleInfo],
    channel: &dyn Fn(&str) -> Option<String>,
) -> String {
    editable_text_with_emoji(body, members, self_user, roles, channel).0
}

/// A custom emoji the edit field shows as `:name:`: where its `:` stands (in characters), its name and its id.
pub type EditEmoji = (usize, String, [u8; 16]);

/// [`editable_text`], with each custom emoji token shown as `:name:` (as the composer shows one) and where those stand, so
/// the editor binds them and a save sends each back as its token.
pub fn editable_text_with_emoji(
    body: &str,
    members: &[Member],
    self_user: Option<(&str, &str)>,
    roles: &[RoleInfo],
    channel: &dyn Fn(&str) -> Option<String>,
) -> (String, Vec<EditEmoji>) {
    let mut out = String::with_capacity(body.len());
    let mut chars = 0;
    let mut emoji = Vec::new();
    for part in split_mentions(body) {
        let piece = match part {
            Part::Emoji { name, id } => match unhex16(&id) {
                Some(raw) => {
                    emoji.push((chars, name.clone(), raw));
                    format!(":{name}:")
                }
                // Not an id: the token stays, so a save drops nothing.
                None => format!("<:{name}:{id}>"),
            },
            other => editable_part(other, members, self_user, roles, channel),
        };
        chars += piece.chars().count();
        out.push_str(&piece);
    }
    (out, emoji)
}

/// One part of a body as the edit field shows it (but a custom emoji, which [`editable_text_with_emoji`] shows).
fn editable_part(
    part: Part,
    members: &[Member],
    self_user: Option<(&str, &str)>,
    roles: &[RoleInfo],
    channel: &dyn Fn(&str) -> Option<String>,
) -> String {
    match part {
        Part::Text(text) => text,
        // A channel the editor may see is its name; any other keeps its token, so a save drops nothing.
        Part::Channel(id) => channel(&id).map_or_else(|| format!("<#{id}>"), |n| format!("#{n}")),
        Part::Emoji { name, id } => format!("<:{name}:{id}>"),
        Part::Mention(target) if target == "everyone" || target == "here" => {
            format!("@{target}")
        }
        Part::Mention(target) => {
            if let Some(m) = members
                .iter()
                .find(|m| m.user_id.hex() == target && !m.username.is_empty())
            {
                return format!("@{}", m.username);
            }
            if let Some((id, name)) = self_user
                && id == target
            {
                return format!("@{name}");
            }
            if let Some(r) = roles.iter().find(|r| r.id == target) {
                return format!("@{}", role_handle(&r.name));
            }
            format!("<@{target}>")
        }
    }
}

/// The one place a message's text becomes a preview line: the inbox row, the reply quote, a search hit, the reminder
/// bell. Each `<@id>` is the name the log shows ("@Ada"; the reader's own username; a role as "@name"), an id nobody
/// here knows is "@unknown user", never the id, and bidi and control characters are gone, as in the body. `channel` and
/// `community` say whose members and roles name the tokens (a DM has neither: every known member does). Never logged.
pub fn preview_text(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
) -> String {
    named(state, channel, community, body)
}

/// [`preview_text`] of a text a core excerpt cut to `max` characters (a search snippet, a pin's, a reply's excerpt): when it
/// has `max` of them it may have been cut, and a spoiler the cut left open is closed first, so none of its text shows. A
/// shorter text was not cut and keeps its literal `||`.
pub fn cut_preview_text(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
    max: usize,
) -> String {
    use dilla_client::features::notify::{seal_cut_spoiler, was_cut};
    named(
        state,
        channel,
        community,
        &seal_cut_spoiler(body, was_cut(body, max)),
    )
}

/// `body` with each spoiler read as the one word the previews show, for a text with no state to name its tokens from.
/// `cut`: the text was cut (the caller says: it has the cap's length), so a spoiler it left open counts too.
pub fn hide_spoilers_plain(body: &str, cut: bool) -> String {
    let text: dilla_client::features::notify::Text = std::sync::Arc::new(crate::strings::tf);
    dilla_client::features::notify::hide_spoilers_in_cut(body, &text, cut)
}

/// [`preview_text`]'s names in a body that is shown as a body (the thread pane's rows): the tokens read as the same names,
/// and the rest of the text stays as written, as the log's body keeps it (a joined emoji's ZWJ included).
pub fn body_text(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
) -> String {
    body_text_links(state, channel, community, body).0
}

/// What a pill in a pane's text opens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PillTarget {
    /// A `#channel` the reader may see: the channel.
    Channel(dilla_client::state::ChannelId),
    /// An `@person` who is a member: their profile card.
    Person(dilla_client::state::UserId),
}

/// `Debug` says which kind, never which channel or person.
impl std::fmt::Debug for PillTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Channel(_) => "Channel",
            Self::Person(_) => "Person",
        })
    }
}

/// A `#channel` or `@person` in a body's text that opens something: where it sits (in chars, as the text map counts),
/// what it opens and its name. `Debug` prints the place only: the name is the community's.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelLink {
    pub chars: std::ops::Range<usize>,
    pub target: PillTarget,
    /// The label without its `#` or `@`, as drawn: `visible_channel_name`'s name after `push_name`. It is what a screen
    /// reader says after "channel", or before "open profile".
    pub name: String,
}

impl std::fmt::Debug for ChannelLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChannelLink({}..{})", self.chars.start, self.chars.end)
    }
}

/// The community whose members, roles and channels name a body's tokens: `community`, else `channel`'s.
fn community_of(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
) -> Option<dilla_client::state::CommunityId> {
    community.or_else(|| {
        channel
            .and_then(|c| state.channel(c))
            .map(|c| c.community_id)
    })
}

/// [`body_text`] and the channels the reader may see in it, each as a [`ChannelLink`]. A hidden channel reads `#unknown`
/// and has no link; a link's name comes only from `notify::visible_channel_name`.
pub fn body_text_links(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
) -> (String, Vec<ChannelLink>) {
    let (text, links, _) = body_text_spoilers(
        state,
        channel,
        community,
        body,
        &SpoilerMode::Reveal(&std::collections::HashSet::new()),
    );
    (text, links)
}

/// How [`body_text_spoilers`] reads a body's `||spoilers||`.
pub enum SpoilerMode<'a> {
    /// The text a pane draws: a spoiler whose place (its order among the body's spoilers) is in the set shows its text
    /// without the `||`; every other one is the one word `emoji.spoiler` says, and gets a [`SpoilerPill`].
    Reveal(&'a std::collections::HashSet<u16>),
    /// The text a copy takes (Jonas, 2026-12-17: hidden until revealed): every spoiler with its `||` markers, a revealed
    /// one (its place in the set) with its text and every other one with the word `emoji.spoiler` says.
    Copy(&'a std::collections::HashSet<u16>),
}

/// Where the word of a hidden spoiler sits in the text a pane draws: which spoiler it is (its order among the body's) and
/// its chars. `Debug` prints the place only.
#[derive(Clone, PartialEq, Eq)]
pub struct SpoilerPill {
    pub index: u16,
    pub chars: std::ops::Range<usize>,
}

impl std::fmt::Debug for SpoilerPill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SpoilerPill({}, {:?})", self.index, self.chars)
    }
}

/// Private-use stand-ins the spoilers take through the naming: a hidden one, and the two ends of a kept one.
const HIDDEN: char = '\u{E000}';
const OPEN: char = '\u{E001}';
const CLOSE: char = '\u{E002}';

/// [`body_text_links`] with the body's spoilers read as `mode` says, and the places of the words the hidden ones read as. A
/// hidden spoiler's text never goes through the naming or the text: it is replaced before them.
pub fn body_text_spoilers(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
    mode: &SpoilerMode,
) -> (String, Vec<ChannelLink>, Vec<SpoilerPill>) {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if matches!(c, HIDDEN | OPEN | CLOSE) {
                    '\u{FFFD}'
                } else {
                    c
                }
            })
            .collect()
    };
    let found = dilla_client::features::notify::spoiler_spans(body);
    let mut pre = String::with_capacity(body.len());
    // The place of each hidden spoiler, in the order they come; `None` past the 16-bit limit (it has no pill).
    let mut hidden: Vec<Option<u16>> = Vec::new();
    let mut at = 0;
    for (n, r) in found.iter().enumerate() {
        pre.push_str(&clean(&body[at..r.start]));
        let inner = clean(&body[r.start + 2..r.end - 2]);
        let index = u16::try_from(n).ok();
        match mode {
            SpoilerMode::Copy(set) if index.is_some_and(|i| set.contains(&i)) => {
                pre.push(OPEN);
                pre.push_str(&inner);
                pre.push(CLOSE);
            }
            // Hidden until revealed: the word between the markers, and no pill (a copy draws nothing).
            SpoilerMode::Copy(_) => {
                pre.push(OPEN);
                pre.push(HIDDEN);
                hidden.push(None);
                pre.push(CLOSE);
            }
            SpoilerMode::Reveal(set) if index.is_some_and(|i| set.contains(&i)) => {
                pre.push_str(&inner);
            }
            SpoilerMode::Reveal(_) => {
                pre.push(HIDDEN);
                hidden.push(index);
            }
        }
        at = r.end;
    }
    pre.push_str(&clean(&body[at..]));
    let body = pre.as_str();
    let community = community_of(state, channel, community);
    let (_, roles) = crate::screens::composer::mention_rights(state, channel);
    let text: dilla_client::features::notify::Text = std::sync::Arc::new(crate::strings::tf);
    let role_name = |id: &str| roles.iter().find(|r| r.id == id).map(|r| r.name.clone());
    // A `<#id>` token names a channel only when the reader may see it, in this community (a DM has none).
    let visible =
        |id: &str| dilla_client::features::notify::visible_channel_name(state, community, id);
    let emoji = |name: &str, id: &str| {
        dilla_client::features::notify::emoji_text(state, community, name, id)
    };
    let (named, spans) = dilla_client::features::notify::named_body_spans(
        body, state, community, &text, &role_name, &visible, &emoji,
    );
    // The stand-ins become what they stand for; a place counted in chars of `named` is moved by the words that came before.
    let word = crate::strings::t("emoji.spoiler");
    let word_len = word.chars().count();
    let mut out = String::with_capacity(named.len() + 8);
    let mut shift = Vec::with_capacity(named.chars().count() + 1);
    let mut pills = Vec::new();
    let mut hidden = hidden.into_iter();
    let mut at = 0usize;
    for c in named.chars() {
        shift.push(at);
        match c {
            HIDDEN => {
                if let Some(Some(index)) = hidden.next() {
                    pills.push(SpoilerPill {
                        index,
                        chars: at..at + word_len,
                    });
                }
                out.push_str(word);
                at += word_len;
            }
            OPEN | CLOSE => {
                out.push_str("||");
                at += 2;
            }
            c => {
                out.push(c);
                at += 1;
            }
        }
    }
    shift.push(at);
    let place = |bytes: &std::ops::Range<usize>| {
        let (from, to) = (
            named[..bytes.start].chars().count(),
            named[..bytes.end].chars().count(),
        );
        shift[from]..shift[to]
    };
    let channels = spans.channels.iter().filter_map(|(bytes, hex)| {
        let target = state
            .channels
            .iter()
            .find(|c| Some(c.community_id) == community && c.id.hex() == *hex)?;
        let label = &named[bytes.clone()];
        Some(ChannelLink {
            chars: place(bytes),
            target: PillTarget::Channel(target.id),
            name: label.strip_prefix('#').unwrap_or(label).to_owned(),
        })
    });
    let people = spans.people.iter().filter_map(|(bytes, hex)| {
        let user = dilla_client::state::UserId(unhex16(hex)?);
        let label = &named[bytes.clone()];
        (!bytes.is_empty()).then(|| ChannelLink {
            chars: place(bytes),
            target: PillTarget::Person(user),
            name: label.strip_prefix('@').unwrap_or(label).to_owned(),
        })
    });
    let mut links: Vec<ChannelLink> = channels.chain(people).collect();
    // In reading order: a pane's tab stops follow the text.
    links.sort_by_key(|l| l.chars.start);
    (out, links, pills)
}

/// `body` with its tokens named from `channel`'s (or `community`'s) members and roles, as a preview line: it also loses
/// its bidi and control characters ([`preview_text`]).
fn named(
    state: &dilla_client::state::AppState,
    channel: Option<dilla_client::state::ChannelId>,
    community: Option<dilla_client::state::CommunityId>,
    body: &str,
) -> String {
    let community = community_of(state, channel, community);
    let (_, roles) = crate::screens::composer::mention_rights(state, channel);
    let text: dilla_client::features::notify::Text = std::sync::Arc::new(crate::strings::tf);
    let role_name = |id: &str| roles.iter().find(|r| r.id == id).map(|r| r.name.clone());
    let visible =
        |id: &str| dilla_client::features::notify::visible_channel_name(state, community, id);
    let emoji = |name: &str, id: &str| {
        dilla_client::features::notify::emoji_text(state, community, name, id)
    };
    dilla_client::features::notify::plain_body_with(
        body, state, community, &text, &role_name, &visible, &emoji,
    )
}

/// The first `max` characters of `value`, line breaks as spaces (`excerpt`).
pub fn excerpt(value: &str, max: usize) -> String {
    value
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::UserId;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn member(user: u8, username: &str, display: &str) -> Member {
        Member {
            user_id: UserId([user; 16]),
            username: username.into(),
            display: display.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    fn mm(id: &str, username: &str) -> MentionMember {
        MentionMember {
            user_id: id.into(),
            username: username.into(),
        }
    }

    /// shell-model.ts `mentionOptions`: the usernames are ordered by `localeCompare` at base sensitivity, so "Šimon" comes
    /// before "Tom" (the process locale is en-US under test).
    #[test]
    fn candidates_are_ordered_by_collation_not_by_code_point() {
        let all = [member(1, "tom", "Tom"), member(2, "Šimon", "Simon")];
        let options = mention_options("", &all, false, &[]);
        let names: Vec<&str> = options.iter().map(|o| o.secondary.as_str()).collect();
        assert_eq!(names, ["@Šimon", "@tom"]);
    }

    /// A channel world: the viewer owns community 7, which lists text channel [6; 16] "general".
    fn visible_world() -> (
        dilla_client::state::AppState,
        dilla_client::state::CommunityId,
    ) {
        use dilla_client::state::{AppState, Channel, ChannelId, Community, CommunityId};
        let community = CommunityId([7; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([9; 16]));
        s.communities.push(Community {
            id: community,
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: ChannelId([6; 16]),
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        (s, community)
    }

    /// `TextMap` counts chars, so a link after an emoji starts at char 2, not at byte 5.
    #[test]
    fn body_text_links_counts_chars_not_bytes() {
        let (s, community) = visible_world();
        let id = dilla_client::state::ChannelId([6; 16]);
        let (text, links) =
            body_text_links(&s, None, Some(community), &format!("🎉 <#{}>", id.hex()));
        assert_eq!(text, "🎉 #general");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].chars, 2..10);
        assert_eq!(links[0].target, PillTarget::Channel(id));
        assert_eq!(links[0].name, "general");
        assert_eq!(format!("{:?}", links[0]), "ChannelLink(2..10)");
    }

    #[test]
    fn tokens_split_a_body() {
        assert_eq!(
            split_mentions(&format!("hi <@{ID}> and <@everyone>!")),
            vec![
                Part::Text("hi ".into()),
                Part::Mention(ID.into()),
                Part::Text(" and ".into()),
                Part::Mention("everyone".into()),
                Part::Text("!".into()),
            ]
        );
        // Upper-case hex, a short id and an unclosed token stay text.
        for body in [
            "<@ABCDEF>",
            "<@everyone",
            "<@here ",
            &format!("<@{}>", ID.to_uppercase()),
        ] {
            assert_eq!(
                split_mentions(body),
                vec![Part::Text(body.to_owned())],
                "{body}"
            );
        }
    }

    #[test]
    fn the_longest_name_wins_and_the_name_must_end() {
        let members = [mm("a", "ada"), mm("b", "adam")];
        assert_eq!(
            encode_mentions("hi @adam!", &members, false, &[]),
            "hi <@b>!"
        );
        // The second @ follows a name character, not a boundary: it stays text, as on the web.
        assert_eq!(
            encode_mentions("hi @ada@adam", &members, false, &[]),
            "hi <@a>@adam"
        );
        // The name runs on: not a mention.
        assert_eq!(
            encode_mentions("hi @adas", &members, false, &[]),
            "hi @adas"
        );
        // A trailing dot ends it; a dot inside a name does not.
        assert_eq!(encode_mentions("@ada.", &members, false, &[]), "<@a>.");
        assert_eq!(encode_mentions("@ada.b", &members, false, &[]), "@ada.b");
        // Only at a boundary.
        assert_eq!(
            encode_mentions("mail@ada", &members, false, &[]),
            "mail@ada"
        );
        assert_eq!(encode_mentions("(@ada)", &members, false, &[]), "(<@a>)");
        // Case-insensitive.
        assert_eq!(encode_mentions("@ADA", &members, false, &[]), "<@a>");
    }

    #[test]
    fn broadcast_beats_member_and_needs_the_right() {
        let members = [mm("x", "everyone")];
        assert_eq!(
            encode_mentions("@everyone", &members, true, &[]),
            "<@everyone>"
        );
        assert_eq!(encode_mentions("@everyone", &members, false, &[]), "<@x>");
        assert_eq!(encode_mentions("@here", &[], true, &[]), "<@here>");
        assert_eq!(encode_mentions("@here", &[], false, &[]), "@here");
        let roles = [MentionRole {
            role_id: "r".into(),
            handle: "mods".into(),
        }];
        assert_eq!(encode_mentions("@mods", &[], false, &roles), "<@r>");
    }

    #[test]
    fn a_mention_ends_before_cjk_text() {
        let members = [mm("a", "ada")];
        assert_eq!(
            encode_mentions("@ada你好", &members, false, &[]),
            "<@a>你好"
        );
    }

    #[test]
    fn the_query_is_what_the_caret_follows() {
        assert_eq!(mention_query("hi @ad", 6), Some((3, "ad".into())));
        assert_eq!(mention_query("hi @", 4), Some((3, String::new())));
        assert_eq!(mention_query("hi @ad", 3), None);
        assert_eq!(mention_query("mail@ad", 7), None, "not at a boundary");
        assert_eq!(mention_query("@a b", 4), None, "a space ends it");
        assert_eq!(mention_query("x", 9), None, "a caret past the text");
        assert_eq!(
            mention_query(&format!("@{}", "a".repeat(33)), 34),
            None,
            "at most 32 characters"
        );
    }

    #[test]
    fn mentions_me_names_the_user_a_role_or_everyone() {
        assert!(mentions_me(&format!("hey <@{ID}>"), ID, &[]));
        assert!(mentions_me("<@everyone>", ID, &[]));
        assert!(mentions_me("<@here>", ID, &[]));
        assert!(mentions_me("<@rr>", ID, &["rr".into()]));
        assert!(!mentions_me("nothing", ID, &["rr".into()]));
    }

    #[test]
    fn options_list_username_prefixes_then_display_prefixes() {
        let people = [
            member(1, "bob", "Alice B"),
            member(2, "ana", "Zed"),
            member(3, "alan", "Q"),
        ];
        let o = mention_options("al", &people, false, &[]);
        let ids: Vec<&str> = o.iter().map(|o| o.id.as_str()).collect();
        // alan (username prefix) first, then bob (display "Alice B").
        assert_eq!(
            ids,
            [
                format!("m-{}", UserId([3; 16]).hex()),
                format!("m-{}", UserId([1; 16]).hex())
            ]
        );
        assert_eq!(o[0].insert, "@alan ");
        assert_eq!(o[1].primary, "Alice B");
        assert_eq!(o[1].secondary, "@bob");
    }

    #[test]
    fn options_end_with_roles_then_everyone() {
        let roles = [RoleInfo {
            id: "r1".into(),
            name: "Raid Team".into(),
            position: 3,
            mentionable: true,
        }];
        let o = mention_options("", &[member(1, "ada", "")], true, &roles);
        let ids: Vec<&str> = o.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(o[1].id, "r-r1");
        assert_eq!(o[1].insert, "@raid-team ");
        assert_eq!(o[2].id, "b-everyone");
        // Without the right, a role that is not mentionable and @everyone are not offered.
        let hidden = [RoleInfo {
            mentionable: false,
            ..roles[0].clone()
        }];
        assert_eq!(
            mention_options("", &[], false, &offered_roles(&hidden, false)).len(),
            0
        );
    }

    #[test]
    fn at_most_eight_options() {
        let people: Vec<Member> = (0..12)
            .map(|n| member(n, &format!("u{n:02}"), ""))
            .collect();
        assert_eq!(
            mention_options("", &people, true, &[]).len(),
            9,
            "eight people and @everyone"
        );
    }

    #[test]
    fn editing_shows_names_and_keeps_unknown_tokens() {
        let people = [member(7, "ada", "")];
        let body = format!("<@{}> <@everyone> <@{ID}> <@here>", UserId([7; 16]).hex());
        assert_eq!(
            editable_text(&body, &people, None, &[], &|_| None),
            format!("@ada @everyone <@{ID}> @here")
        );
        assert_eq!(
            editable_text(&format!("<@{ID}>"), &[], Some((ID, "me")), &[], &|_| None),
            "@me"
        );
        // The round trip: the edit text encodes back to the body.
        let text = editable_text(&body, &people, None, &[], &|_| None);
        let back = encode_mentions(&text, &[mm(&UserId([7; 16]).hex(), "ada")], true, &[]);
        assert_eq!(back, body);
    }

    /// The shared preview: a member's name, the reader's own, a role's, and for nobody "@unknown user", never an id.
    #[test]
    fn an_unknown_mention_never_shows_its_id() {
        let mut s = dilla_client::state::AppState::default();
        s.account.user_id = Some(UserId([0x25; 16]));
        s.account.username = "thim".into();
        let shown = preview_text(
            &s,
            None,
            None,
            &format!("hi <@{ID}> and <@{}>", UserId([0x25; 16]).hex()),
        );
        assert_eq!(shown, "hi @unknown user and @thim");
        assert!(!shown.contains("0123"), "no part of the id");
        assert_eq!(preview_text(&s, None, None, "a\u{202e}b"), "ab");
    }

    fn world() -> dilla_client::state::AppState {
        use dilla_client::state::{Channel, ChannelId, CommunityId};
        let c = CommunityId([1; 16]);
        let mut s = dilla_client::state::AppState::default();
        s.channels.push(Channel {
            id: ChannelId([2; 16]),
            community_id: c,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        let mut ada = member(7, "ada", "Ada\u{202e}L");
        ada.role_ids = vec![[0xbb; 16]];
        s.members.insert(c, vec![ada]);
        s.roles.roles.insert(
            c,
            vec![dilla_client::state::roles::RoleSummary {
                id: [0xaa; 16],
                name: "Moderators".into(),
                color: 0,
                position: 1,
                hoist: false,
                mentionable: true,
                allow: 0,
                deny: 0,
                members: 0,
            }],
        );
        s
    }

    /// The community comes from the channel; a known role reads as its name, a role only a member holds as "@role",
    /// @here as itself; a bidi control in a name or the body never shows.
    #[test]
    fn a_preview_resolves_by_channel_roles_here_and_strips_bidi() {
        let s = world();
        let ch = Some(dilla_client::state::ChannelId([2; 16]));
        let body = format!(
            "<@{}> <@{}> <@{}> <@here> x\u{202e}y",
            UserId([7; 16]).hex(),
            "aa".repeat(16),
            "bb".repeat(16)
        );
        assert_eq!(
            preview_text(&s, ch, None, &body),
            "@AdaL @Moderators @role @here xy"
        );
    }

    /// Names first, then the cut: a token never splits.
    #[test]
    fn the_cut_never_splits_a_mention() {
        let s = world();
        let ch = Some(dilla_client::state::ChannelId([2; 16]));
        let body = format!("{}<@{}>", "x".repeat(118), UserId([7; 16]).hex());
        let shown = crate::screens::threads::excerpt(&preview_text(&s, ch, None, &body));
        assert_eq!(shown.chars().count(), 120);
        assert!(shown.ends_with("@A"), "{shown}");
        assert!(!shown.contains("<@"));
    }

    /// A `<#id>` token reads as `#name` for a reader who may see the channel, in the message's community.
    #[test]
    fn a_channel_token_shows_as_its_name() {
        let mut s = world();
        let ch = dilla_client::state::ChannelId([2; 16]);
        s.account.user_id = Some(UserId([9; 16]));
        s.communities.push(dilla_client::state::Community {
            id: dilla_client::state::CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        let body = format!("go to <#{}>!", ch.hex());
        assert_eq!(preview_text(&s, Some(ch), None, &body), "go to #general!");
        assert_eq!(body_text(&s, Some(ch), None, &body), "go to #general!");
        // A DM has no community: nothing resolves.
        assert_eq!(preview_text(&s, None, None, &body), "go to #unknown!");
    }

    /// A channel the reader cannot see (no right, or rights not known yet) is "#unknown", with no part of its id.
    #[test]
    fn a_channel_the_reader_cannot_see_is_unknown() {
        let mut s = world();
        let ch = dilla_client::state::ChannelId([2; 16]);
        let body = format!("go to <#{}>!", ch.hex());
        let unknown_bits = preview_text(&s, Some(ch), None, &body);
        assert_eq!(unknown_bits, "go to #unknown!");
        assert!(!unknown_bits.contains("0202") && !unknown_bits.contains("general"));
        s.account.user_id = Some(UserId([9; 16]));
        s.communities.push(dilla_client::state::Community {
            id: dilla_client::state::CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([8; 16]),
            policy_version: 0,
        });
        let still = preview_text(&s, Some(ch), None, &body);
        assert_eq!(still, "go to #unknown!");
        assert!(!still.contains("0202"));
        // A channel nobody lists is unknown too.
        let ghost = format!("<#{}>", "ab".repeat(16));
        assert_eq!(preview_text(&s, Some(ch), None, &ghost), "#unknown");
    }

    /// An excerpt cut inside a channel token drops the stub, as it does for a mention.
    #[test]
    fn a_cut_channel_token_is_dropped() {
        let s = world();
        let ch = Some(dilla_client::state::ChannelId([2; 16]));
        let id = "ab".repeat(16);
        assert_eq!(
            preview_text(&s, ch, None, &format!("hi <#{}", &id[..12])),
            "hi "
        );
    }

    fn channel_in(
        s: &mut dilla_client::state::AppState,
        n: u8,
        kind: u8,
        name: &str,
        position: u32,
    ) -> dilla_client::state::ChannelId {
        use dilla_client::state::{Channel, ChannelId, CommunityId};
        let id = ChannelId([n; 16]);
        s.channels.push(Channel {
            id,
            community_id: CommunityId([1; 16]),
            kind,
            mode: 0,
            name: name.into(),
            topic: String::new(),
            parent_id: None,
            position,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        id
    }

    /// A reader who owns the community sees every channel.
    fn owned(s: &mut dilla_client::state::AppState, owner: u8) {
        s.account.user_id = Some(UserId([9; 16]));
        s.communities.clear();
        s.communities.push(dilla_client::state::Community {
            id: dilla_client::state::CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([owner; 16]),
            policy_version: 0,
        });
    }

    #[test]
    fn channel_tokens_split_a_body() {
        let hex = "ab".repeat(16);
        assert_eq!(
            split_mentions(&format!("go <#{hex}>, <@{ID}>")),
            vec![
                Part::Text("go ".into()),
                Part::Channel(hex.clone()),
                Part::Text(", ".into()),
                Part::Mention(ID.into()),
            ]
        );
        for body in [
            format!("<#{}>", hex.to_uppercase()),
            format!("<#{}", hex),
            "<#abc>".to_owned(),
            format!("<#{}>", "ab".repeat(15)),
        ] {
            assert_eq!(split_mentions(&body), vec![Part::Text(body.clone())]);
        }
        // Debug never shows a body.
        assert!(!format!("{:?}", Part::Text("secret".into())).contains("secret"));
        assert!(!format!("{:?}", Part::Channel(hex.clone())).contains("abab"));
    }

    #[test]
    fn the_channel_query_is_what_the_caret_follows() {
        assert_eq!(channel_query("see #gen", 8), Some((4, "gen".into())));
        assert_eq!(channel_query("#", 1), Some((0, String::new())));
        assert_eq!(channel_query("(#dev-ops", 9), Some((1, "dev-ops".into())));
        assert_eq!(channel_query("a#b", 3), None);
        assert_eq!(channel_query("see #gen ", 9), None);
        assert_eq!(channel_query("see #gen", 99), None);
        assert_eq!(channel_query("@ada", 4), None);
        let long = format!("#{}", "a".repeat(33));
        assert_eq!(channel_query(&long, 34), None);
    }

    #[test]
    fn channel_options_list_visible_text_and_voice_prefixes_only() {
        let mut s = world();
        owned(&mut s, 9);
        let voice = channel_in(&mut s, 3, 1, "Gaming", 1);
        channel_in(&mut s, 4, 2, "general-cat", 2);
        channel_in(&mut s, 5, 0, "random", 3);
        let c = dilla_client::state::CommunityId([1; 16]);
        let labels = |s: &dilla_client::state::AppState, q: &str| -> Vec<String> {
            channel_options(s, c, q)
                .into_iter()
                .map(|o| o.label)
                .collect()
        };
        assert_eq!(labels(&s, "gen"), ["#general"]);
        assert_eq!(labels(&s, "GA"), ["#Gaming"]);
        assert_eq!(labels(&s, ""), ["#general", "#Gaming", "#random"]);
        let o = &channel_options(&s, c, "ga")[0];
        assert_eq!((o.id, o.insert.as_str()), (voice, "#Gaming "));
        // A reader who does not own the community and has no resolved bits sees none.
        owned(&mut s, 8);
        assert!(labels(&s, "").is_empty());
        // At most eight.
        owned(&mut s, 9);
        for n in 10..20 {
            channel_in(&mut s, n, 0, &format!("many{n}"), 10);
        }
        assert_eq!(labels(&s, "many").len(), 8);
    }

    #[test]
    fn a_typed_channel_name_is_encoded_longest_first() {
        let a = dilla_client::state::ChannelId([0xa; 16]);
        let b = dilla_client::state::ChannelId([0xb; 16]);
        let c = dilla_client::state::ChannelId([0xc; 16]);
        let list = [
            ("dev".to_owned(), a),
            ("dev-ops".to_owned(), b),
            ("dev".to_owned(), c),
        ];
        let got = encode_channels("see #dev-ops, #DEV. #devx and a#dev", &list);
        assert_eq!(
            got,
            format!("see <#{}>, <#{}>. #devx and a#dev", b.hex(), a.hex())
        );
        assert_eq!(encode_channels("no hash", &list), "no hash");
        // A name with a space matches whole.
        let sp = [("war room".to_owned(), b)];
        assert_eq!(
            encode_channels("in #war room now", &sp),
            format!("in <#{}> now", b.hex())
        );
    }

    #[test]
    fn a_channel_name_in_code_is_not_encoded() {
        let a = dilla_client::state::ChannelId([0xa; 16]);
        let list = [("include".to_owned(), a)];
        let tok = format!("<#{}>", a.hex());
        assert_eq!(
            encode_channels("`#include` and #include", &list),
            format!("`#include` and {tok}")
        );
        assert_eq!(
            encode_channels("```\n#include\n```\n#include", &list),
            format!("```\n#include\n```\n{tok}")
        );
        assert_eq!(
            encode_channels("``a `#include` b`` #include", &list),
            format!("``a `#include` b`` {tok}")
        );
        // An unclosed backtick is plain text, and a backtick is no boundary, so `#` after it is not a link either; a
        // space before it is.
        assert_eq!(encode_channels("`#include", &list), "`#include");
        assert_eq!(encode_channels("` #include", &list), format!("` {tok}"));
    }

    #[test]
    fn editing_names_visible_channels_and_keeps_hidden_tokens() {
        let mut s = world();
        owned(&mut s, 9);
        let c = Some(dilla_client::state::CommunityId([1; 16]));
        let visible = dilla_client::state::ChannelId([2; 16]);
        let hidden = "ab".repeat(16);
        let body = format!("<#{}> and <#{hidden}>", visible.hex());
        let name = |id: &str| dilla_client::features::notify::visible_channel_name(&s, c, id);
        let text = editable_text(&body, &[], None, &[], &name);
        assert_eq!(text, format!("#general and <#{hidden}>"));
        assert!(!text.contains("0202"));
        let back = encode_channels(&text, &[("general".to_owned(), visible)]);
        assert_eq!(back, body);
    }

    #[test]
    fn excerpts_flatten_lines() {
        assert_eq!(excerpt("a\nb\r\nc", 4), "a b ");
    }
}

/// Custom emoji tokens in a body (Task 5).
#[cfg(test)]
mod emoji_tests {
    use super::*;

    const ID: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    #[test]
    fn a_pane_reads_spoilers_as_a_word_a_reveal_or_raw() {
        let state = dilla_client::state::AppState::default();
        let body = "a ||one|| b ||two|| c";
        let read = |mode: &SpoilerMode| body_text_spoilers(&state, None, None, body, mode);
        let none = std::collections::HashSet::new();
        let (text, _, pills) = read(&SpoilerMode::Reveal(&none));
        assert_eq!(text, "a spoiler b spoiler c");
        assert_eq!(
            pills,
            vec![
                SpoilerPill {
                    index: 0,
                    chars: 2..9
                },
                SpoilerPill {
                    index: 1,
                    chars: 12..19
                }
            ]
        );
        assert!(!format!("{pills:?}").contains("one"));
        let second = std::collections::HashSet::from([1u16]);
        let (text, _, pills) = read(&SpoilerMode::Reveal(&second));
        assert_eq!(text, "a spoiler b two c");
        assert_eq!(pills.len(), 1);
        assert_eq!(pills[0].index, 0);
        // Final fixes D7 (Jonas, 2026-12-17): a copy keeps every spoiler's markers; a hidden one copies as the word.
        let (text, _, pills) = read(&SpoilerMode::Copy(&none));
        assert_eq!(text, "a ||spoiler|| b ||spoiler|| c");
        assert!(pills.is_empty());
        let (text, _, pills) = read(&SpoilerMode::Copy(&second));
        assert_eq!(text, "a ||spoiler|| b ||two|| c");
        assert!(pills.is_empty());
    }

    #[test]
    fn a_token_is_cut_out_of_the_text_by_the_cores_grammar() {
        assert_eq!(
            split_mentions(&format!("a <:party:{ID}> b")),
            vec![
                Part::Text("a ".into()),
                Part::Emoji {
                    name: "party".into(),
                    id: ID.into()
                },
                Part::Text(" b".into())
            ]
        );
        for text in [
            format!("<:party:{}>", ID.to_uppercase()),
            format!("<:p:{ID}>"),
            format!("<: party:{ID}>"),
            format!("<:party:{}>", &ID[..30]),
            format!("<:party:{ID}"),
            "<:".to_owned(),
        ] {
            assert_eq!(split_mentions(&text), vec![Part::Text(text.clone())]);
        }
        assert!(!format!("{:?}", split_mentions(&format!("<:party:{ID}>"))).contains("party"));
        assert_eq!(unhex16(ID).map(|id| hex16(&id)).as_deref(), Some(ID));
    }
}
