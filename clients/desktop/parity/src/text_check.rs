//! The text sidecar of a native golden (`<golden>-2x.txt`): the strings the app drew, one line per box in reading order,
//! and the check that a frame draws the same strings as its golden.

use crate::driver::TextLine;

/// How strictly a frame's strings must equal the golden's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRule {
    /// Every sidecar line byte for byte (Linux, where the goldens are made).
    Exact,
    /// Wrap points and cuts may differ (another OS's fonts): see [`compare_text`].
    WholeLines,
}

/// Rows are tops within this many logical px of the row's first box.
const ROW_TOLERANCE: f32 = 2.0;

/// [`TextRule::WholeLines`] also reads boxes as one row when their tops are within this many logical px: another OS's
/// fonts set text of two sizes centred on one row (a "LIVE" pill beside a small mono caption) further apart than Linux's
/// 2 px. It is a second reading, not a replacement: boxes of two columns 2 to 4 px apart keep the golden's 2 px order.
const OTHER_OS_ROW_TOLERANCE: f32 = 4.0;

/// A tab, backslash or line break in a string would break the sidecar's one-line, tab-joined shape.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// One drawn segment of a box: its top, left, width and string.
struct Segment {
    y: f32,
    x: f32,
    w: f32,
    text: String,
}

/// One box of the sidecar: its top left corner and its segments.
struct Boxed {
    x: f32,
    y: f32,
    segments: Vec<Segment>,
}

impl Boxed {
    /// The box's sidecar line: its rows (segments whose tops are within the row tolerance) joined with a tab. The
    /// segments of a row (the spans of a styled line) are laid end to end, with a space between two that have a gap
    /// and no space of their own; the spaces a row hangs at its end are not drawn.
    fn rendered(&self) -> String {
        let mut rows: Vec<Vec<&Segment>> = Vec::new();
        let mut row_top = f32::NEG_INFINITY;
        for seg in &self.segments {
            if rows.is_empty() || seg.y - row_top > ROW_TOLERANCE {
                rows.push(Vec::new());
                row_top = seg.y;
            }
            rows.last_mut().expect("a row was just made").push(seg);
        }
        let rendered: Vec<String> = rows
            .iter_mut()
            .filter_map(|row| {
                row.sort_by(|p, q| p.x.total_cmp(&q.x));
                let mut text = String::new();
                let mut right = f32::NEG_INFINITY;
                for seg in row.iter() {
                    let gap = seg.x - right;
                    if !text.is_empty()
                        && gap > 1.0
                        && !text.ends_with(char::is_whitespace)
                        && !seg.text.starts_with(char::is_whitespace)
                    {
                        text.push(' ');
                    }
                    text.push_str(&seg.text);
                    right = seg.x + seg.w;
                }
                let trimmed = text.trim_end();
                (!trimmed.is_empty()).then(|| escape(trimmed))
            })
            .collect();
        rendered.join("\t")
    }
}

/// The sidecar of `lines`: one line per box (the lines that share a group), boxes in reading order. A box sits where its
/// top left corner is. Rows are tops within 2 logical px of each other, ordered top to bottom, then left to right. A
/// box's wrapped rows are joined with a tab (the spans of one row are laid end to end), and a tab, backslash or line
/// break in a string is escaped. A line with no glyphs (blank or only spaces) is no box, and the spaces a row hangs at
/// its end are not drawn.
pub fn sidecar_of(lines: &[TextLine]) -> String {
    sidecar_rows(lines, ROW_TOLERANCE)
}

/// [`sidecar_of`] with boxes grouped into rows by `row_tolerance` (a box's own wrapped rows keep [`ROW_TOLERANCE`]).
fn sidecar_rows(lines: &[TextLine], row_tolerance: f32) -> String {
    let mut groups: Vec<u64> = Vec::new();
    let mut boxes: Vec<Boxed> = Vec::new();
    for line in lines {
        if line.text.trim().is_empty() {
            continue;
        }
        let segment = Segment {
            y: line.bounds.y,
            x: line.bounds.x,
            w: line.bounds.width,
            text: line.text.clone(),
        };
        match groups.iter().position(|g| *g == line.group) {
            Some(i) => boxes[i].segments.push(segment),
            None => {
                groups.push(line.group);
                boxes.push(Boxed {
                    x: 0.0,
                    y: 0.0,
                    segments: vec![segment],
                });
            }
        }
    }
    for b in &mut boxes {
        b.segments
            .sort_by(|p, q| p.y.total_cmp(&q.y).then(p.x.total_cmp(&q.x)));
        b.y = b.segments.iter().map(|l| l.y).fold(f32::INFINITY, f32::min);
        b.x = b.segments.iter().map(|l| l.x).fold(f32::INFINITY, f32::min);
    }
    boxes.sort_by(|p, q| p.y.total_cmp(&q.y).then(p.x.total_cmp(&q.x)));
    // A box starts a new row when its top is more than the tolerance below the row's first box's top.
    let mut rows: Vec<Vec<&Boxed>> = Vec::new();
    let mut row_top = f32::NEG_INFINITY;
    for b in &boxes {
        if rows.is_empty() || b.y - row_top > row_tolerance {
            rows.push(Vec::new());
            row_top = b.y;
        }
        rows.last_mut().expect("a row was just made").push(b);
    }
    let mut out = String::new();
    for row in &mut rows {
        row.sort_by(|p, q| p.x.total_cmp(&q.x));
        for b in row.iter() {
            out.push_str(&b.rendered());
            out.push('\n');
        }
    }
    out
}

/// A box's text with its spaces and tabs removed, so wrap points do not count.
fn squeezed(line: &str) -> String {
    line.chars().filter(|c| *c != ' ' && *c != '\t').collect()
}

/// The cut rule (ruling R15, on every OS): where a line is cut with "…" depends on the fonts of the machine that drew it, so a
/// line either side drew cut is compared by prefix. `None`: neither side is cut (the caller compares them its own way).
///
/// - Both cut: the shorter text before the "…" is a prefix of the longer.
/// - One cut: its text before the "…" is a prefix of the other, whole line (a shorter whole line is a changed text, not a cut).
/// - The prefix is never empty: a bare "…" says nothing.
fn cut_matches(expected: &str, drawn: &str) -> Option<bool> {
    let (e_cut, d_cut) = (expected.ends_with('…'), drawn.ends_with('…'));
    if !e_cut && !d_cut {
        return None;
    }
    let (e, d) = (
        expected.strip_suffix('…').unwrap_or(expected),
        drawn.strip_suffix('…').unwrap_or(drawn),
    );
    Some(match (e_cut, d_cut) {
        (true, true) => {
            let (short, long) = if e.len() <= d.len() { (e, d) } else { (d, e) };
            !short.is_empty() && long.starts_with(short)
        }
        (true, false) => !e.is_empty() && d.starts_with(e),
        (false, true) => !d.is_empty() && e.starts_with(d),
        (false, false) => unreachable!("one side is cut"),
    })
}

/// `Exact` on one box: the same bytes, or a cut ([`cut_matches`]).
fn exact_line_matches(expected: &str, drawn: &str) -> bool {
    expected == drawn || cut_matches(expected, drawn).unwrap_or(false)
}

/// `WholeLines` on one box: exact once spaces and tabs are gone, or a cut ([`cut_matches`]).
fn whole_line_matches(expected: &str, drawn: &str) -> bool {
    let (e, d) = (squeezed(expected), squeezed(drawn));
    e == d || cut_matches(&e, &d).unwrap_or(false)
}

/// The golden's platform labels as this platform's app prints them: each `(linux form, this platform's form)` pair, which the
/// app derives from its own key-label formatter (`platform-labels` of the automation interface: no table lives here), is
/// put through `expected`, longest first, wherever the linux form stands as a whole token ("Ctrl" in "Ctrl K" and "Ctrl⇧M",
/// not in "Control" or "Ctrlx"). A line that ends partway into a one-word label is cut where it starts ([`cut_label_of`]).
/// On Linux the pairs are empty.
pub fn map_platform_labels(expected: &str, pairs: &[(String, String)]) -> String {
    let mut ordered: Vec<&(String, String)> = pairs
        .iter()
        .filter(|(l, p)| l != p && !l.is_empty())
        .collect();
    ordered.sort_by_key(|(l, _)| std::cmp::Reverse(l.chars().count()));
    let mut out = expected.to_owned();
    for (linux, here) in &ordered {
        let mut mapped = String::with_capacity(out.len());
        let mut rest = out.as_str();
        let mut before: Option<char> = None;
        while let Some(at) = rest.find(linux.as_str()) {
            let (head, tail) = rest.split_at(at);
            let after = tail[linux.len()..].chars().next();
            let prev = head.chars().last().or(before);
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            // A sequence of lines (a chord's keycaps, one a line) stands only as whole lines.
            let lines = |c: Option<char>| c.is_some_and(|c| c != '\n');
            let misplaced = if linux.contains('\n') {
                lines(prev) || lines(after)
            } else {
                word(prev) || word(after)
            };
            mapped.push_str(head);
            if misplaced {
                mapped.push_str(linux);
            } else {
                mapped.push_str(here);
            }
            before = linux.chars().last();
            rest = &tail[linux.len()..];
        }
        mapped.push_str(rest);
        out = mapped;
    }
    out.split_inclusive('\n')
        .map(|line| cut_label_of(line, &ordered))
        .collect()
}

/// A line that ends partway into a one-word platform label ("Chrome on L", "Dilla on Li…": the row cut by a dialog over it or
/// by its own "…") has no whole token to map, and this platform cuts its own form ("Chrome on m") elsewhere: the line is
/// cut where the label starts ("Chrome on …"), so [`cut_matches`] compares what comes before it. Other lines are kept.
fn cut_label_of(line: &str, pairs: &[&(String, String)]) -> String {
    let (body, newline) = line.strip_suffix('\n').map_or((line, ""), |b| (b, "\n"));
    let body = body.strip_suffix('…').unwrap_or(body);
    let word = body
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric())
        .last()
        .map_or(body.len(), |(at, _)| at);
    let (head, partial) = body.split_at(word);
    let cut = !head.trim().is_empty()
        && !partial.is_empty()
        && pairs.iter().any(|(linux, _)| {
            linux.chars().all(char::is_alphanumeric)
                && linux.len() > partial.len()
                && linux.starts_with(partial)
        });
    if cut {
        format!("{head}…{newline}")
    } else {
        line.to_owned()
    }
}

/// Compares the golden's sidecar `expected` with the strings `drawn`. The `Err` holds a unified line diff of the
/// golden against the drawn sidecar. [`TextRule::WholeLines`] passes when either row reading matches: Linux's 2 px or
/// [`OTHER_OS_ROW_TOLERANCE`].
pub fn compare_text(expected: &str, drawn: &[TextLine], rule: TextRule) -> Result<(), String> {
    let want: Vec<&str> = expected.lines().collect();
    let matches = |actual: &str| {
        let got: Vec<&str> = actual.lines().collect();
        want.len() == got.len()
            && want.iter().zip(&got).all(|(e, d)| match rule {
                TextRule::Exact => exact_line_matches(e, d),
                TextRule::WholeLines => whole_line_matches(e, d),
            })
    };
    let actual = sidecar_of(drawn);
    if matches(&actual)
        || (rule == TextRule::WholeLines && matches(&sidecar_rows(drawn, OTHER_OS_ROW_TOLERANCE)))
    {
        return Ok(());
    }
    let diff = similar::TextDiff::from_lines(expected, actual.as_str());
    Err(diff
        .unified_diff()
        .context_radius(2)
        .header("golden", "drawn")
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ElementInfo;

    fn at(x: f32, y: f32, group: u64, text: &str) -> TextLine {
        TextLine {
            bounds: ElementInfo {
                id: "text".into(),
                x,
                y,
                width: 40.0,
                height: 16.0,
            },
            group,
            text: text.into(),
        }
    }

    fn lines(texts: &[&str]) -> Vec<TextLine> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| at(0.0, i as f32 * 20.0, i as u64 + 1, t))
            .collect()
    }

    #[test]
    fn another_os_reads_a_row_of_two_sizes_as_one_row() {
        // Linux's golden: a "LIVE" pill and a smaller caption on one row. Another OS draws the caption 3 px higher.
        let drawn = [at(0.0, 103.0, 1, "LIVE"), at(50.0, 100.0, 2, "opus 48k")];
        compare_text("LIVE\nopus 48k\n", &drawn, TextRule::WholeLines)
            .expect("3 px apart is one row on another OS");
        compare_text("LIVE\nopus 48k\n", &drawn, TextRule::Exact)
            .expect_err("Linux keeps its 2 px rows");
        // Two real rows (a line height apart) keep their order on every OS.
        let rows = [at(50.0, 100.0, 1, "above"), at(0.0, 116.0, 2, "below")];
        compare_text("below\nabove\n", &rows, TextRule::WholeLines)
            .expect_err("rows a line apart are two rows");
        // Two columns 3 px apart whose golden (Linux, 2 px) lists the higher one first keep passing (the Privacy
        // section's intro beside the "Profile" nav item, with DejaVu Sans the only font).
        let columns = [
            at(0.0, 103.0, 1, "Profile"),
            at(250.0, 100.0, 2, "People you share"),
        ];
        compare_text(
            "People you share\nProfile\n",
            &columns,
            TextRule::WholeLines,
        )
        .expect("the 2 px reading matches");
    }

    #[test]
    fn linux_compares_every_line_exactly() {
        let drawn = lines(&["Servers", "Direct messages"]);
        compare_text("Servers\nDirect messages\n", &drawn, TextRule::Exact).expect("equal");
        let diff = compare_text("Servers\nDirect massages\n", &drawn, TextRule::Exact)
            .expect_err("one changed character fails");
        assert!(diff.contains("-Direct massages"), "{diff}");
        assert!(diff.contains("+Direct messages"), "{diff}");
    }

    #[test]
    fn a_missing_or_extra_box_fails() {
        let drawn = lines(&["a", "b"]);
        assert!(
            compare_text("a\n", &drawn, TextRule::Exact).is_err(),
            "extra"
        );
        assert!(
            compare_text("a\nb\nc\n", &drawn, TextRule::Exact).is_err(),
            "missing"
        );
        assert!(
            compare_text("a\n", &drawn, TextRule::WholeLines).is_err(),
            "extra (mac)"
        );
        assert!(
            compare_text("a\nb\nc\n", &drawn, TextRule::WholeLines).is_err(),
            "missing (mac)"
        );
    }

    #[test]
    fn reading_order_is_rows_then_columns() {
        let drawn = [
            at(50.0, 10.0, 1, "b"),
            at(10.0, 11.0, 2, "a"),
            at(0.0, 30.0, 3, "c"),
        ];
        assert_eq!(sidecar_of(&drawn), "a\nb\nc\n");
    }

    #[test]
    fn a_boxs_wrapped_lines_share_one_sidecar_line() {
        let drawn = [
            at(0.0, 0.0, 7, "hello"),
            at(0.0, 16.0, 7, "world"),
            at(0.0, 40.0, 8, "x"),
        ];
        assert_eq!(sidecar_of(&drawn), "hello\tworld\nx\n");
    }

    #[test]
    fn mac_joins_wrapped_lines() {
        let drawn = lines(&["hello world"]);
        compare_text("hello\tworld\n", &drawn, TextRule::WholeLines).expect("wrap points are free");
        assert!(compare_text("hello\tworld\n", &drawn, TextRule::Exact).is_err());
    }

    #[test]
    fn mac_accepts_a_cut_prefix_only() {
        let expected = "Pick a conversation or start one\n";
        compare_text(expected, &lines(&["Pick a conv…"]), TextRule::WholeLines).expect("a cut");
        assert!(compare_text(expected, &lines(&["Pick a cam…"]), TextRule::WholeLines).is_err());
        // R15: a cut is compared by prefix on every OS, so Linux accepts it too.
        compare_text(expected, &lines(&["Pick a conv…"]), TextRule::Exact).expect("a cut, Linux");
        assert!(compare_text(expected, &lines(&["Pick a cam…"]), TextRule::Exact).is_err());
    }

    /// R15: where a line is cut moved with the runner's fonts ("mess…" on one machine, "messa…" on another): either cut is a
    /// prefix of the other, on Linux as on macOS, and an uncut line stays exact on Linux.
    #[test]
    fn a_cut_that_moved_still_matches_on_linux() {
        let golden = "Appends ¯\\\\_(ツ)_/¯ to your mess…\n";
        let longer = lines(&["Appends ¯\\_(ツ)_/¯ to your messa…"]);
        compare_text(golden, &longer, TextRule::Exact).expect("a longer cut");
        let shorter = lines(&["Appends ¯\\_(ツ)_/¯ to your me…"]);
        compare_text(golden, &shorter, TextRule::Exact).expect("a shorter cut");
        let whole = lines(&["Appends ¯\\_(ツ)_/¯ to your message"]);
        compare_text(golden, &whole, TextRule::Exact).expect("drawn whole, golden cut");
        // A different text is not a cut of it.
        let other = lines(&["Appends ¯\\_(ツ)_/¯ to our messa…"]);
        assert!(compare_text(golden, &other, TextRule::Exact).is_err());
        // The uncut side must reach the cut side's prefix: a shorter whole line is a changed text.
        let shorter_whole = lines(&["Appends ¯\\_(ツ)_/¯ to your m"]);
        assert!(compare_text(golden, &shorter_whole, TextRule::Exact).is_err());
    }

    #[test]
    fn uncut_lines_stay_exact_on_linux() {
        assert!(
            compare_text(
                "Pick a conversation\n",
                &lines(&["Pick a conversatio"]),
                TextRule::Exact
            )
            .is_err()
        );
        assert!(
            compare_text(
                "Pick a conversation\n",
                &lines(&["Pick a conversationn"]),
                TextRule::Exact
            )
            .is_err()
        );
    }

    /// The app's own platform labels ("Ctrl K" on Linux, "⌘ K" on macOS): the golden's labels are put through the pairs the
    /// app derives from its own formatter, longest first, whole tokens only.
    #[test]
    fn platform_labels_map_through_the_apps_pairs() {
        let pairs = vec![
            ("Ctrl".to_owned(), "⌘".to_owned()),
            ("Ctrl K".to_owned(), "⌘ K".to_owned()),
            ("Ctrl⇧M".to_owned(), "⌘⇧M".to_owned()),
            ("Linux".to_owned(), "macOS".to_owned()),
        ];
        let golden = "Ctrl K\nCtrl\nCtrl⇧M\nDilla on Linux\nControl panel\nCtrlx\n";
        assert_eq!(
            map_platform_labels(golden, &pairs),
            "⌘ K\n⌘\n⌘⇧M\nDilla on macOS\nControl panel\nCtrlx\n"
        );
        assert_eq!(map_platform_labels(golden, &[]), golden);
    }

    /// The devices-sign-out goldens (Linux): the own device's row behind the dialog shows "Chrome on L" / "Dilla on Li",
    /// cut inside "Linux", so no whole token maps. A Mac draws its own label, "Chrome on macOS", cut by the same dialog: the
    /// golden line is cut where the label starts, and the Mac's cut passes while another text does not.
    #[test]
    fn a_platform_label_cut_partway_compares_in_its_own_form() {
        let pairs = vec![
            ("LINUX".to_owned(), "MACOS".to_owned()),
            ("Linux".to_owned(), "macOS".to_owned()),
            ("Ctrl K".to_owned(), "⌘ K".to_owned()),
        ];
        let golden =
            "Every device th\nChrome on L\nDilla on Li…\nDESKTOP · LI\nDilla on Linux\nL\nOnly C\n";
        let mapped = map_platform_labels(golden, &pairs);
        assert_eq!(
            mapped,
            "Every device th\nChrome on …\nDilla on …\nDESKTOP · …\nDilla on macOS\nL\nOnly C\n"
        );
        assert_eq!(map_platform_labels(golden, &[]), golden);
        let mac = |row1: &str, row2: &str| {
            let mut drawn = vec!["Every device th", row1, row2, "DESKTOP · MA"];
            drawn.extend(["Dilla on macOS", "L", "Only C"]);
            compare_text(&mapped, &lines(&drawn), TextRule::WholeLines)
        };
        mac("Chrome on m", "Dilla on ma").expect("the Mac's own label, cut by the dialog");
        mac("Chrome on m…", "Dilla on ma…").expect("cut with an ellipsis");
        mac("Chrome on", "Dilla on").expect("cut before its first letter");
        assert!(
            mac("Chromium on m", "Dilla on ma").is_err(),
            "another browser"
        );
        assert!(mac("Chrome on m", "Dilla in ma").is_err(), "another text");
        // Unmapped, the Linux golden's cut never matches the Mac's.
        let drawn = lines(&["Chrome on m"]);
        assert!(compare_text("Chrome on L\n", &drawn, TextRule::WholeLines).is_err());
        compare_text(
            &map_platform_labels("Chrome on L\n", &pairs),
            &drawn,
            TextRule::WholeLines,
        )
        .expect("mapped");
    }

    /// A chord's keycaps are separate lines: the pair for them maps the whole sequence and nothing else, so a Ctrl that is
    /// Control on macOS too (Ctrl, End) keeps its label while a ⌘ chord's does not.
    #[test]
    fn a_keycap_sequence_maps_whole_lines_only() {
        let pairs = vec![("Ctrl\nK".to_owned(), "⌘\nK".to_owned())];
        let golden = "Search\nCtrl\nK\nJump\nCtrl\nEnd\nOpen\nCtrl\nKeyboard\nxCtrl\nK\n";
        assert_eq!(
            map_platform_labels(golden, &pairs),
            "Search\n⌘\nK\nJump\nCtrl\nEnd\nOpen\nCtrl\nKeyboard\nxCtrl\nK\n"
        );
    }

    #[test]
    fn a_bare_ellipsis_still_matches_itself_only() {
        compare_text("…\n", &lines(&["…"]), TextRule::Exact).expect("equal bytes");
        assert!(compare_text("…\n", &lines(&["x"]), TextRule::Exact).is_err());
    }

    #[test]
    fn mac_accepts_a_linux_cut_it_draws_whole() {
        let drawn = lines(&["Pick a conversation or start one"]);
        compare_text("Pick a conv…\n", &drawn, TextRule::WholeLines).expect("drawn whole");
        assert!(compare_text("Pick a cam…\n", &drawn, TextRule::WholeLines).is_err());
    }

    #[test]
    fn sidecar_escapes_tabs() {
        let drawn = [at(0.0, 0.0, 1, "a\tb\\c")];
        assert_eq!(sidecar_of(&drawn), "a\\tb\\\\c\n");
    }

    #[test]
    fn a_bare_ellipsis_matches_nothing() {
        let expected = "Pick a conversation or start one\n";
        assert!(compare_text(expected, &lines(&["…"]), TextRule::WholeLines).is_err());
        assert!(
            compare_text(
                "…\n",
                &lines(&["Pick a conversation"]),
                TextRule::WholeLines
            )
            .is_err()
        );
        compare_text("…\n", &lines(&["…"]), TextRule::Exact).expect("exact still compares bytes");
    }

    #[test]
    fn the_spans_of_one_row_are_laid_end_to_end() {
        // "see " + "code" + " now": the first two touch (the space is in the text), a gap separates the last.
        let drawn = [
            at(0.0, 0.0, 1, "see "),
            at(40.0, 0.0, 1, "code"),
            at(100.0, 0.0, 1, "now"),
            at(0.0, 16.0, 1, "next row"),
        ];
        assert_eq!(sidecar_of(&drawn), "see code now\tnext row\n");
    }

    #[test]
    fn blank_lines_are_not_boxes() {
        let drawn = [at(0.0, 0.0, 1, "  "), at(0.0, 20.0, 2, "x  ")];
        assert_eq!(sidecar_of(&drawn), "x\n");
    }
}
