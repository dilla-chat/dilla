//! The composer's `:shortcode:` help (2026-12-16 spec, "Shortcodes"): a list that opens at `:` and two letters, offering this
//! server's custom emoji first and then the Unicode ones, the completion of a whole `:smile:` as the closing colon is typed,
//! and the rewrite of a custom emoji's `:name:` to its `<:name:id>` token as the draft is sent.
//!
//! A shortcode is never offered or completed inside a code span or a fence, and a custom emoji stays `:name:` in the field:
//! the composer remembers which emoji each insertion was ([`EmojiPicks`]), because two emoji can share a name.

use std::ops::Range;

use dilla_client::state::emoji::CustomEmoji;
use dilla_emoji::Tone;

use super::mentions::hex16;

/// The most lines the list offers.
pub const MAX_OPTIONS: usize = 8;
/// The shortest shortcode the list opens for (after the colon).
const MIN_QUERY: usize = 2;
/// The longest a shortcode's text may be (a custom name is at most 32 characters).
const MAX_QUERY: usize = 32;

/// One line of the list.
#[derive(Clone, PartialEq, Eq)]
pub enum ShortcodeOption {
    /// A Unicode emoji, with the person's default skin tone applied.
    Unicode(&'static str),
    /// A custom emoji of the server: its id and the name that is typed between colons.
    Custom { id: [u8; 16], name: String },
}

/// Never prints the emoji or the name.
impl std::fmt::Debug for ShortcodeOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unicode(_) => "ShortcodeOption::Unicode",
            Self::Custom { .. } => "ShortcodeOption::Custom",
        })
    }
}

fn code_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '+' | '-')
}

/// Whether the text after `prefix` is inside a code span or a fenced block: an odd number of backticks on its line, or an open
/// fence above it.
fn in_code(prefix: &str) -> bool {
    let mut fenced = false;
    let mut lines = prefix.split('\n').peekable();
    while let Some(line) = lines.next() {
        let last = lines.peek().is_none();
        if line.trim_start().starts_with("```") {
            if last {
                return true;
            }
            fenced = !fenced;
            continue;
        }
        if last {
            return fenced || line.matches('`').count() % 2 == 1;
        }
    }
    fenced
}

/// The `:` the caret follows, with the characters between it and the caret as the query: a colon at a word start and two or
/// more of `[a-z0-9_+-]` up to the caret, never inside a code span or a fence. Offsets are in characters; the answer is the
/// colon's offset and the query.
pub fn shortcode_query(value: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = value.chars().collect();
    if caret > chars.len() {
        return None;
    }
    let mut at = caret;
    while at > 0 && code_char(chars[at - 1]) {
        at -= 1;
    }
    let len = caret - at;
    if at == 0 || chars[at - 1] != ':' || !(MIN_QUERY..=MAX_QUERY).contains(&len) {
        return None;
    }
    let colon = at - 1;
    if colon > 0 && !chars[colon - 1].is_whitespace() {
        return None;
    }
    let before: String = chars[..colon].iter().collect();
    if in_code(&before) {
        return None;
    }
    Some((colon, chars[at..caret].iter().collect()))
}

/// The lines the list offers for `query` (lower case): this server's custom emoji whose name starts with it, then those that
/// hold it, then the Unicode emoji `dilla_emoji::search` ranks, eight at most.
pub fn options(query: &str, custom: &[CustomEmoji], tone: Option<Tone>) -> Vec<ShortcodeOption> {
    let q = query.trim().trim_matches(':').to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let lower = |e: &CustomEmoji| e.shown.to_lowercase();
    let usable = custom.iter().filter(|e| !e.bad);
    let starts = usable.clone().filter(|e| lower(e).starts_with(&q));
    let holds = usable.filter(|e| !lower(e).starts_with(&q) && lower(e).contains(&q));
    let mut out: Vec<ShortcodeOption> = starts
        .chain(holds)
        .take(MAX_OPTIONS)
        .map(|e| ShortcodeOption::Custom {
            id: e.id,
            name: e.name.clone(),
        })
        .collect();
    let room = MAX_OPTIONS - out.len();
    if room > 0 {
        out.extend(
            dilla_emoji::search(&q, room)
                .into_iter()
                .map(|e| ShortcodeOption::Unicode(dilla_emoji::with_tone(e, tone))),
        );
    }
    out
}

/// A whole `:code:` just closed by the colon the caret follows, when it names exactly one emoji (a custom emoji of this
/// server by name, else a Unicode one by shortcode): the characters it covers, colons included, and the emoji. Not in code.
pub fn complete_on_colon(
    value: &str,
    caret: usize,
    custom: &[CustomEmoji],
    tone: Option<Tone>,
) -> Option<(Range<usize>, ShortcodeOption)> {
    let chars: Vec<char> = value.chars().collect();
    if caret > chars.len() || caret < 2 || chars[caret - 1] != ':' {
        return None;
    }
    let (colon, code) = shortcode_query(&chars[..caret - 1].iter().collect::<String>(), caret - 1)?;
    let hit = custom
        .iter()
        .find(|e| !e.bad && e.shown.eq_ignore_ascii_case(&code) && e.name == e.shown)
        .map(|e| ShortcodeOption::Custom {
            id: e.id,
            name: e.name.clone(),
        })
        .or_else(|| {
            dilla_emoji::by_shortcode(&code)
                .map(|e| ShortcodeOption::Unicode(dilla_emoji::with_tone(e, tone)))
        })?;
    Some((colon..caret, hit))
}

/// The custom emoji one composer has inserted, in order: the `:name:` each stands for and the emoji's id.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EmojiPicks(Vec<(String, [u8; 16])>);

/// Never prints a name or an id.
impl std::fmt::Debug for EmojiPicks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EmojiPicks({})", self.0.len())
    }
}

impl EmojiPicks {
    pub fn new(picks: Vec<(String, [u8; 16])>) -> Self {
        Self(picks)
    }

    /// Notes that the composer inserted `:name:` for emoji `id`.
    pub fn push(&mut self, name: &str, id: [u8; 16]) {
        self.0.push((name.to_owned(), id));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The custom emoji the emoji picker typed into a window's composer that the composer has not yet taken (one per window).
#[derive(Default)]
struct PickerInserts(Vec<(String, [u8; 16])>);

/// The picker typed `:name:` for emoji `id` into `window`'s composer: the composer takes it with the text change.
pub fn note_picker_insert(window: gpui::WindowId, name: &str, id: [u8; 16], cx: &mut gpui::App) {
    crate::per_window::get_mut::<PickerInserts>(window, cx)
        .0
        .push((name.to_owned(), id));
}

/// What [`note_picker_insert`] left for `window`'s composer, oldest first.
pub fn take_picker_inserts(window: gpui::WindowId, cx: &mut gpui::App) -> Vec<(String, [u8; 16])> {
    if crate::per_window::get::<PickerInserts>(window, cx).is_none() {
        return Vec::new();
    }
    std::mem::take(&mut crate::per_window::get_mut::<PickerInserts>(window, cx).0)
}

/// Rewrites each `:name:` the composer inserted to `<:name:id>`, in the order they were inserted: the first `:name:` of the
/// text takes the first unused pick of that name, so two emoji of one name keep their own ids. A `:name:` with no pick left
/// stays text, and none inside a code span or a fence changes.
pub fn encode_emoji(raw: &str, picks: &EmojiPicks) -> String {
    if picks.0.is_empty() || !raw.contains(':') {
        return raw.to_owned();
    }
    let mut used = vec![false; picks.0.len()];
    let mut out = String::with_capacity(raw.len() + 40);
    let mut at = 0;
    'scan: while at < raw.len() {
        if raw.as_bytes()[at] == b':' && !in_code(&raw[..at]) {
            for (n, (name, id)) in picks.0.iter().enumerate() {
                let spelled_len = name.len() + 2;
                if used[n]
                    || raw.get(at + 1..at + 1 + name.len()) != Some(name.as_str())
                    || raw.as_bytes().get(at + 1 + name.len()) != Some(&b':')
                {
                    continue;
                }
                used[n] = true;
                out.push_str(&format!("<:{name}:{}>", hex16(id)));
                at += spelled_len;
                continue 'scan;
            }
        }
        let c = raw[at..].chars().next().unwrap_or(' ');
        out.push(c);
        at += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::UserId;

    fn custom(name: &str, id: u8) -> CustomEmoji {
        CustomEmoji {
            id: [id; 16],
            name: name.to_owned(),
            shown: name.to_owned(),
            animated: false,
            uploader: UserId([0; 16]),
            ready: None,
            bad: false,
        }
    }

    #[test]
    fn shortcode_query_needs_two_chars_and_a_word_start() {
        assert_eq!(shortcode_query(":s", 2), None);
        assert_eq!(shortcode_query("a:sm", 4), None);
        assert_eq!(shortcode_query("hi :sm", 6), Some((3, "sm".into())));
        assert_eq!(shortcode_query("`:sm", 4), None);
        // The caret decides: mid-text, the query ends there.
        assert_eq!(shortcode_query(":smile tail", 4), Some((0, "smi".into())));
        // A closed shortcode is no query, and a capital stops the query.
        assert_eq!(shortcode_query(":smile:", 7), None);
        assert_eq!(shortcode_query(":Sm", 3), None);
    }

    #[test]
    fn code_spans_and_fences_hold_no_shortcodes() {
        assert_eq!(shortcode_query("a `b :sm", 8), None);
        assert_eq!(shortcode_query("a `b` :sm", 9), Some((6, "sm".into())));
        assert_eq!(shortcode_query("```\nx :sm", 9), None);
        assert_eq!(
            shortcode_query("```\nx\n```\n:sm", 13),
            Some((10, "sm".into()))
        );
        assert_eq!(complete_on_colon("`:smile:", 8, &[], None), None);
    }

    #[test]
    fn complete_on_colon_replaces_one_match_only() {
        let (range, option) = complete_on_colon("hi :smile:", 10, &[], None).expect("smile");
        assert_eq!(range, 3..10);
        assert_eq!(option, ShortcodeOption::Unicode("😄"));
        let (_, toned) =
            complete_on_colon(":thumbsup:", 10, &[], Some(Tone::Dark)).expect("thumbsup");
        assert_eq!(toned, ShortcodeOption::Unicode("👍🏿"));
        assert_eq!(complete_on_colon(":nope:", 6, &[], None), None);
        // The colon has to be the one just typed.
        assert_eq!(complete_on_colon(":smile: x", 9, &[], None), None);
        // A custom emoji of the server is offered by its name before a Unicode one's shortcode.
        let party = [custom("smile", 7)];
        let (_, hit) = complete_on_colon(":smile:", 7, &party, None).expect("custom");
        assert_eq!(
            hit,
            ShortcodeOption::Custom {
                id: [7; 16],
                name: "smile".into()
            }
        );
    }

    #[test]
    fn custom_first_and_eight_at_most() {
        let catalog = [
            custom("smug_cat", 1),
            custom("not_this", 2),
            custom("sm", 3),
            custom("mismatch", 4),
        ];
        let got = options("sm", &catalog, None);
        assert_eq!(got.len(), MAX_OPTIONS);
        let ids: Vec<[u8; 16]> = got
            .iter()
            .filter_map(|o| match o {
                ShortcodeOption::Custom { id, .. } => Some(*id),
                ShortcodeOption::Unicode(_) => None,
            })
            .collect();
        // Names that start with the query first, then the ones that hold it; then the Unicode emoji.
        assert_eq!(ids, [[1; 16], [3; 16], [4; 16]]);
        assert!(
            got[..3]
                .iter()
                .all(|o| matches!(o, ShortcodeOption::Custom { .. }))
        );
        assert!(
            got[3..]
                .iter()
                .all(|o| matches!(o, ShortcodeOption::Unicode(_)))
        );
        assert!(options("zzzzqq", &catalog, None).is_empty());
        let mut bad = custom("smug", 9);
        bad.bad = true;
        assert!(
            options("smug", &[bad], None)
                .iter()
                .all(|o| matches!(o, ShortcodeOption::Unicode(_)))
        );
    }

    #[test]
    fn equal_names_keep_their_ids() {
        let (a, b) = ([0xaa; 16], [0xbb; 16]);
        let mut picks = EmojiPicks::default();
        picks.push("party", a);
        picks.push("party", b);
        let (ha, hb) = (hex16(&a), hex16(&b));
        assert_eq!(
            encode_emoji(":party: :party:", &picks),
            format!("<:party:{ha}> <:party:{hb}>")
        );
        // A third `:party:` has no pick left: it stays text. Code is left alone.
        assert_eq!(
            encode_emoji("`:party:` :party: :party: :party:", &picks),
            format!("`:party:` <:party:{ha}> <:party:{hb}> :party:")
        );
        assert_eq!(encode_emoji("no emoji", &picks), "no emoji");
        assert_eq!(encode_emoji(":party:", &EmojiPicks::default()), ":party:");
    }

    #[test]
    fn a_pick_is_found_among_other_text_and_unicode() {
        let mut picks = EmojiPicks::default();
        picks.push("blob", [1; 16]);
        picks.push("wave_hi", [2; 16]);
        let h = |n: u8| hex16(&[n; 16]);
        assert_eq!(
            encode_emoji("ä :wave_hi:x😄:blob:", &picks),
            format!("ä <:wave_hi:{}>x😄<:blob:{}>", h(2), h(1))
        );
    }
}
