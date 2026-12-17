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
    /// A custom emoji of the server: its id, the name its token carries, and the name that is shown and typed between
    /// colons (`name`, or `name~N` for a later emoji whose name an earlier one has).
    Custom {
        id: [u8; 16],
        name: String,
        shown: String,
    },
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

/// A char of a shortcode: a custom emoji's name may hold capitals (`:PartyCat:`), so they count too.
fn code_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')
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
/// more of `[A-Za-z0-9_+-]` up to the caret, never inside a code span or a fence. Offsets are in characters; the answer is the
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
            shown: e.shown.clone(),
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
            shown: e.shown.clone(),
        })
        .or_else(|| {
            dilla_emoji::by_shortcode(&code)
                .map(|e| ShortcodeOption::Unicode(dilla_emoji::with_tone(e, tone)))
        })?;
    Some((colon..caret, hit))
}

/// One custom emoji a composer inserted, bound to the characters of its `:name:` in the draft.
#[derive(Clone, PartialEq, Eq)]
struct Pick {
    /// The name the token carries.
    name: String,
    /// What stands between the colons in the draft: the name as typed, or the `shown` name of a duplicate.
    typed: String,
    id: [u8; 16],
    /// The `:name:`'s first and one-past-last character in the draft.
    start: usize,
    end: usize,
}

/// The custom emoji one composer has inserted, each bound to its range of the draft: only text a pick inserted ever becomes a
/// token. An edit that touches a pick's range drops it (the text stays as typed), an edit before it moves it, and a send
/// or a new draft clears them all, so a pasted, typed or retyped `:name:` is never taken for a pick.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EmojiPicks {
    /// The draft the ranges are of.
    text: Vec<char>,
    picks: Vec<Pick>,
}

/// Never prints a name or an id.
impl std::fmt::Debug for EmojiPicks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EmojiPicks({})", self.picks.len())
    }
}

impl EmojiPicks {
    /// The draft is now `new` with no pick: a send, a restored draft, another conversation.
    pub fn sync(&mut self, new: &str) {
        self.picks.clear();
        self.text = new.chars().collect();
    }

    /// Moves or drops the picks for an edit that replaced `old_start..old_end` of the draft by text that now ends at `new_end`.
    fn shift(&mut self, start: usize, old_end: usize, new_end: usize) {
        self.picks.retain_mut(|k| {
            if k.start < old_end && k.end > start {
                return false;
            }
            if k.start >= old_end {
                // (`new_end` may be less than `old_end`: a deletion moves what follows left.)
                k.start = k.start + new_end - old_end;
                k.end = k.end + new_end - old_end;
            }
            true
        });
    }

    /// The draft changed to `new` (typed, pasted, deleted): moves the picks the edit passed and drops those it touched. Answers
    /// the edited region of `new`, in characters.
    pub fn changed(&mut self, new: &str) -> (usize, usize) {
        let new: Vec<char> = new.chars().collect();
        let old = &self.text;
        let mut start = 0;
        while start < old.len() && start < new.len() && old[start] == new[start] {
            start += 1;
        }
        let mut tail = 0;
        while tail < old.len() - start
            && tail < new.len() - start
            && old[old.len() - 1 - tail] == new[new.len() - 1 - tail]
        {
            tail += 1;
        }
        let (mut start, mut old_end, mut new_end) = (start, old.len() - tail, new.len() - tail);
        // The common prefix is taken greedily, so an edit next to a repeated char (a `:` typed just before a pick's
        // `:name:`) is seen one place late, inside the pick. While it would touch a pick and the same edit one place
        // earlier gives the same text, it is taken there.
        // (The test [`Self::shift`] drops a pick by.)
        let touches = |picks: &[Pick], start: usize, old_end: usize| {
            picks.iter().any(|k| k.start < old_end && k.end > start)
        };
        while start > 0
            && touches(&self.picks, start, old_end)
            && old[start - 1] == old[old_end - 1]
            && new[start - 1] == new[new_end - 1]
        {
            start -= 1;
            old_end -= 1;
            new_end -= 1;
        }
        self.shift(start, old_end, new_end);
        self.text = new;
        (start, new_end)
    }

    /// Binds `:typed:` for emoji `id`, whose token carries `name`, to `region` of the draft when the draft holds that there
    /// (in any case: a name typed by hand may differ in case from the catalog's); otherwise the pick is dropped. For an
    /// insertion that arrived as a text change ([`Self::changed`]'s region), which can be off by a few places when the
    /// text beside it repeats the insertion's ends (a pick typed in just before a `:`): the `:typed:` that overlaps or
    /// touches the region, no pick's already, is taken, the one nearest its start first.
    pub fn bind(&mut self, typed: &str, name: &str, id: [u8; 16], region: (usize, usize)) {
        let spelled: Vec<char> = format!(":{typed}:").chars().collect();
        let len = spelled.len();
        let holds = |at: usize| {
            self.text.get(at..at + len).is_some_and(|got| {
                got.iter()
                    .zip(&spelled)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
            }) && !self.picks.iter().any(|k| k.start < at + len && k.end > at)
        };
        let (lo, hi) = (region.0.saturating_sub(len), region.1);
        let Some(at) = (lo..=hi)
            .filter(|&at| holds(at))
            .min_by_key(|&at| at.abs_diff(region.0))
        else {
            return;
        };
        self.picks.push(Pick {
            name: name.to_owned(),
            typed: self.text[at + 1..at + len - 1].iter().collect(),
            id,
            start: at,
            end: at + len,
        });
    }

    /// The composer replaced characters `from..to` of the draft by `with` itself (no change event follows).
    pub fn replaced(&mut self, from: usize, to: usize, with: &str) {
        let inserted: Vec<char> = with.chars().collect();
        let mut next = self.text.clone();
        next.splice(from..to.min(next.len()), inserted.iter().copied());
        self.shift(from, to, from + inserted.len());
        self.text = next;
    }

    pub fn is_empty(&self) -> bool {
        self.picks.is_empty()
    }
}

/// The custom emoji the emoji picker typed into composers that they have not yet taken, with the focus handle of the field
/// each went to (a window holds a channel composer and a thread's).
#[derive(Default)]
struct PickerInserts(Vec<(gpui::FocusHandle, String, [u8; 16])>);

/// The picker typed `:name:` for emoji `id` into the field `into`: that field's composer takes it with the text change.
pub fn note_picker_insert(
    window: gpui::WindowId,
    into: &gpui::FocusHandle,
    name: &str,
    id: [u8; 16],
    cx: &mut gpui::App,
) {
    crate::per_window::get_mut::<PickerInserts>(window, cx)
        .0
        .push((into.clone(), name.to_owned(), id));
}

/// What [`note_picker_insert`] left for the field `from`, oldest first. What was left for another field is dropped: a pick
/// made for the thread never reaches the channel's composer.
pub fn take_picker_inserts(
    window: gpui::WindowId,
    from: &gpui::FocusHandle,
    cx: &mut gpui::App,
) -> Vec<(String, [u8; 16])> {
    if crate::per_window::get::<PickerInserts>(window, cx).is_none() {
        return Vec::new();
    }
    std::mem::take(&mut crate::per_window::get_mut::<PickerInserts>(window, cx).0)
        .into_iter()
        .filter(|(into, _, _)| into == from)
        .map(|(_, name, id)| (name, id))
        .collect()
}

/// Rewrites each `:name:` the composer inserted to `<:name:id>`. When `raw` is the draft the picks are bound to, each pick
/// is rewritten where it sits; a `:name:` anywhere else stays text, as does any inside a code span or a fence. When `raw` is
/// not that draft (a command rewrote it), the picks are matched in order by name, and only for a name whose every
/// `:name:` outside code is a pick: with one typed by hand among them, which is which is not known, so all stay text.
pub fn encode_emoji(raw: &str, picks: &EmojiPicks) -> String {
    if picks.picks.is_empty() || !raw.contains(':') {
        return raw.to_owned();
    }
    let chars: Vec<char> = raw.chars().collect();
    if chars == picks.text {
        let mut ordered: Vec<&Pick> = picks.picks.iter().collect();
        ordered.sort_by_key(|k| k.start);
        let mut out = String::with_capacity(raw.len() + 40);
        let mut at = 0;
        for k in ordered {
            let before: String = chars[..k.start].iter().collect();
            if k.start < at || in_code(&before) {
                continue;
            }
            out.extend(&chars[at..k.start]);
            out.push_str(&format!("<:{}:{}>", k.name, hex16(&k.id)));
            at = k.end;
        }
        out.extend(&chars[at..]);
        return out;
    }
    // Whether `:typed:` stands at byte `at` of `raw` (in any case: the picks keep what was typed).
    let spelled_at = |at: usize, typed: &str| {
        raw.as_bytes()[at] == b':'
            && raw
                .get(at + 1..at + 1 + typed.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(typed))
            && raw.as_bytes().get(at + 1 + typed.len()) == Some(&b':')
    };
    // A name is tokenised only when the `:name:`s outside code are as many as its picks.
    let outside_code = |typed: &str| {
        (0..raw.len())
            .filter(|&at| raw.is_char_boundary(at) && spelled_at(at, typed) && !in_code(&raw[..at]))
            .count()
    };
    let mut used: Vec<bool> = picks
        .picks
        .iter()
        .map(|k| {
            let same = picks
                .picks
                .iter()
                .filter(|o| o.typed.eq_ignore_ascii_case(&k.typed))
                .count();
            outside_code(&k.typed) != same
        })
        .collect();
    let mut out = String::with_capacity(raw.len() + 40);
    let mut at = 0;
    'scan: while at < raw.len() {
        if raw.as_bytes()[at] == b':' && !in_code(&raw[..at]) {
            for (n, k) in picks.picks.iter().enumerate() {
                if used[n] || !spelled_at(at, &k.typed) {
                    continue;
                }
                used[n] = true;
                out.push_str(&format!("<:{}:{}>", k.name, hex16(&k.id)));
                at += k.typed.len() + 2;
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
                name: "smile".into(),
                shown: "smile".into(),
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

    /// A draft of `text` whose picks sit where `:name:` first stands, in the order given.
    fn drafted(text: &str, picks: &[(&str, u8)]) -> EmojiPicks {
        let mut p = EmojiPicks::default();
        p.changed(text);
        let mut from = 0;
        for (name, id) in picks {
            let spelled = format!(":{name}:");
            let at = text[from..].find(&spelled).expect("in the text") + from;
            let c = text[..at].chars().count();
            p.bind(name, name, [*id; 16], (c, c + spelled.chars().count()));
            from = at + spelled.len();
        }
        p
    }

    #[test]
    fn equal_names_keep_their_ids() {
        let (a, b) = ([0xaa; 16], [0xbb; 16]);
        let picks = drafted(":party: :party:", &[("party", 0xaa), ("party", 0xbb)]);
        let (ha, hb) = (hex16(&a), hex16(&b));
        assert_eq!(
            encode_emoji(":party: :party:", &picks),
            format!("<:party:{ha}> <:party:{hb}>")
        );
        // A `:party:` with no pick stays text. Code is left alone.
        let two = drafted("`:party:` :party: :party: :party:", &[]);
        assert_eq!(
            encode_emoji("`:party:` :party: :party: :party:", &two),
            "`:party:` :party: :party: :party:"
        );
        assert_eq!(encode_emoji("no emoji", &picks), "no emoji");
        assert_eq!(encode_emoji(":party:", &EmojiPicks::default()), ":party:");
    }

    #[test]
    fn a_pick_is_found_among_other_text_and_unicode() {
        let text = "ä :wave_hi:x😄:blob:";
        let picks = drafted(text, &[("wave_hi", 2), ("blob", 1)]);
        let h = |n: u8| hex16(&[n; 16]);
        assert_eq!(
            encode_emoji(text, &picks),
            format!("ä <:wave_hi:{}>x😄<:blob:{}>", h(2), h(1))
        );
    }

    /// Fix round 1, I1: a send clears the picks, so the next message's pick is the one it sends.
    #[test]
    fn a_send_then_a_new_pick_sends_the_new_id() {
        let mut picks = drafted(":blob:", &[("blob", 1)]);
        picks.sync("");
        assert!(picks.is_empty());
        picks.replaced(0, 0, ":blob:");
        picks.bind("blob", "blob", [2; 16], (0, 6));
        assert_eq!(
            encode_emoji(":blob:", &picks),
            format!("<:blob:{}>", hex16(&[2; 16]))
        );
    }

    /// A `:blob:` pasted or typed after a pick stays text, whether it lands before or after it.
    #[test]
    fn a_pasted_name_after_a_pick_stays_text() {
        let mut picks = drafted(":blob:", &[("blob", 1)]);
        picks.changed(":blob: :blob:");
        let tok = format!("<:blob:{}>", hex16(&[1; 16]));
        assert_eq!(
            encode_emoji(":blob: :blob:", &picks),
            format!("{tok} :blob:")
        );
        picks.changed(":blob: :blob: :blob:");
        assert_eq!(
            encode_emoji(":blob: :blob: :blob:", &picks),
            format!("{tok} :blob: :blob:")
        );
        // Pasted in front: the pick moves, the paste stays text.
        let mut front = drafted(":blob:", &[("blob", 1)]);
        front.changed("y :blob:z :blob:");
        assert_eq!(
            encode_emoji("y :blob:z :blob:", &front),
            format!("y :blob:z {tok}")
        );
    }

    /// Deleting an inserted `:name:` and typing it again does not bring the pick back; an edit inside it drops it too.
    #[test]
    fn a_deleted_then_retyped_name_stays_text() {
        let mut picks = drafted("hi :blob:", &[("blob", 1)]);
        picks.changed("hi ");
        picks.changed("hi :blob:");
        assert_eq!(encode_emoji("hi :blob:", &picks), "hi :blob:");
        let mut edited = drafted("hi :blob:", &[("blob", 1)]);
        edited.changed("hi :bloob:");
        edited.changed("hi :blob:");
        assert_eq!(encode_emoji("hi :blob:", &edited), "hi :blob:");
    }

    /// Final fixes D2: a custom emoji whose name has capitals completes and is sent as its token whatever the case typed.
    #[test]
    fn a_capitalised_custom_name_completes_in_any_case() {
        let catalog = [custom("PartyCat", 5)];
        let tok = format!("<:PartyCat:{}>", hex16(&[5; 16]));
        assert_eq!(shortcode_query("hi :Pa", 6), Some((3, "Pa".into())));
        for typed in [":PartyCat:", ":partycat:"] {
            let n = typed.chars().count();
            let (range, hit) = complete_on_colon(typed, n, &catalog, None).expect("completes");
            assert_eq!(range, 0..n);
            let ShortcodeOption::Custom { id, name, .. } = hit else {
                panic!("a custom emoji");
            };
            assert_eq!(name, "PartyCat");
            let mut picks = EmojiPicks::default();
            picks.changed(typed);
            picks.bind(typed.trim_matches(':'), &name, id, (range.start, range.end));
            assert_eq!(
                encode_emoji(typed, &picks),
                tok,
                "{typed} is sent as the token"
            );
        }
    }

    /// Final fixes D3: a pick typed in right after a colon (`re:`), or just before one, is bound where it landed.
    #[test]
    fn a_pick_next_to_a_colon_is_bound_where_it_landed() {
        let tok = format!("<:blob:{}>", hex16(&[1; 16]));
        // Right after "re:".
        let mut picks = EmojiPicks::default();
        picks.changed("re:");
        let region = picks.changed("re::blob:");
        picks.bind("blob", "blob", [1; 16], region);
        assert_eq!(encode_emoji("re::blob:", &picks), format!("re:{tok}"));
        // Between "re" and its colon: the diff sees the insertion one place late.
        let mut picks = EmojiPicks::default();
        picks.changed("re:");
        let region = picks.changed("re:blob::");
        picks.bind("blob", "blob", [1; 16], region);
        assert_eq!(encode_emoji("re:blob::", &picks), format!("re{tok}:"));
        // A colon typed just before a pick leaves the pick alone.
        let mut picks = drafted(":blob:", &[("blob", 1)]);
        picks.changed("::blob:");
        assert_eq!(encode_emoji("::blob:", &picks), format!(":{tok}"));
    }

    /// Final fixes D4: when a command rewrote the draft, a name is tokenised only when every `:name:` outside code is a
    /// pick; an earlier unpicked one with the same name keeps them all text.
    #[test]
    fn a_rewritten_draft_tokenises_a_name_only_when_each_is_a_pick() {
        let picks = drafted("x :blob:", &[("blob", 1)]);
        assert_eq!(
            encode_emoji("/me :blob: x :blob:", &picks),
            "/me :blob: x :blob:"
        );
        let tok = format!("<:blob:{}>", hex16(&[1; 16]));
        assert_eq!(encode_emoji("/me x :blob:", &picks), format!("/me x {tok}"));
        // One in code does not count.
        assert_eq!(
            encode_emoji("/me `:blob:` :blob:", &picks),
            format!("/me `:blob:` {tok}")
        );
    }

    /// Final fixes D16: a later emoji whose name an earlier one has is offered and typed by its `shown` name (`party~2`),
    /// and is sent under its own name.
    #[test]
    fn a_duplicate_name_is_offered_by_its_shown_name() {
        let mut second = custom("party", 2);
        second.shown = "party~2".into();
        let got = options("par", &[custom("party", 1), second], None);
        assert!(got.contains(&ShortcodeOption::Custom {
            id: [2; 16],
            name: "party".into(),
            shown: "party~2".into(),
        }));
        let mut picks = EmojiPicks::default();
        let region = picks.changed(":party~2:");
        picks.bind("party~2", "party", [2; 16], region);
        assert_eq!(
            encode_emoji(":party~2:", &picks),
            format!("<:party:{}>", hex16(&[2; 16]))
        );
    }

    /// A pick made for the thread's field is taken by that field alone, and goes out as its token.
    #[gpui::test]
    fn a_thread_pick_never_reaches_the_channel_composer(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let (channel, thread) = (cx.focus_handle(), cx.focus_handle());
            let wid = window.window_handle().window_id();
            note_picker_insert(wid, &thread, "blob", [3; 16], cx);
            assert!(take_picker_inserts(wid, &channel, cx).is_empty());
            // What was for the thread is gone with that look: it is not carried to a later change.
            assert!(take_picker_inserts(wid, &thread, cx).is_empty());
            note_picker_insert(wid, &thread, "blob", [3; 16], cx);
            let got = take_picker_inserts(wid, &thread, cx);
            assert_eq!(got, vec![("blob".to_owned(), [3; 16])]);
            let mut picks = EmojiPicks::default();
            let region = picks.changed(":blob:");
            for (name, id) in got {
                picks.bind(&name, &name, id, region);
            }
            assert_eq!(
                encode_emoji(":blob:", &picks),
                format!("<:blob:{}>", hex16(&[3; 16]))
            );
        });
    }
}
