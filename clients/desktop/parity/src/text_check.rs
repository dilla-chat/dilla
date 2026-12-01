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

/// One box of the sidecar: its top left corner and its lines (top, left, text), top to bottom.
struct Boxed {
    x: f32,
    y: f32,
    lines: Vec<(f32, f32, String)>,
}

/// The sidecar of `lines`: one line per box (the lines that share a group), boxes in reading order. A box sits where its
/// top left corner is. Rows are tops within 2 logical px of each other, ordered top to bottom, then left to right. A
/// box's wrapped lines are joined with a tab, and a tab, backslash or line break in a string is escaped. A line with no
/// glyphs (blank or only spaces) is no box, and the spaces a line hangs at its end are not drawn.
pub fn sidecar_of(lines: &[TextLine]) -> String {
    let mut groups: Vec<u64> = Vec::new();
    let mut boxes: Vec<Boxed> = Vec::new();
    for line in lines {
        let text = line.text.trim_end();
        if text.is_empty() {
            continue;
        }
        let entry = (line.bounds.y, line.bounds.x, text.to_owned());
        match groups.iter().position(|g| *g == line.group) {
            Some(i) => boxes[i].lines.push(entry),
            None => {
                groups.push(line.group);
                boxes.push(Boxed {
                    x: 0.0,
                    y: 0.0,
                    lines: vec![entry],
                });
            }
        }
    }
    for b in &mut boxes {
        b.lines
            .sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
        b.y = b.lines.iter().map(|l| l.0).fold(f32::INFINITY, f32::min);
        b.x = b.lines.iter().map(|l| l.1).fold(f32::INFINITY, f32::min);
    }
    boxes.sort_by(|p, q| p.y.total_cmp(&q.y).then(p.x.total_cmp(&q.x)));
    // A box starts a new row when its top is more than the tolerance below the row's first box's top.
    let mut rows: Vec<Vec<&Boxed>> = Vec::new();
    let mut row_top = f32::NEG_INFINITY;
    for b in &boxes {
        if rows.is_empty() || b.y - row_top > ROW_TOLERANCE {
            rows.push(Vec::new());
            row_top = b.y;
        }
        rows.last_mut().expect("a row was just made").push(b);
    }
    let mut out = String::new();
    for row in &mut rows {
        row.sort_by(|p, q| p.x.total_cmp(&q.x));
        for b in row.iter() {
            let joined: Vec<String> = b.lines.iter().map(|l| escape(&l.2)).collect();
            out.push_str(&joined.join("\t"));
            out.push('\n');
        }
    }
    out
}

/// A box's text with its spaces and tabs removed, so wrap points do not count.
fn squeezed(line: &str) -> String {
    line.chars().filter(|c| *c != ' ' && *c != '\t').collect()
}

/// `WholeLines` on one box: exact once spaces and tabs are gone, except for a cut. A drawn box that ends in "…" must be
/// a prefix of the expected one (with its own trailing "…" removed); an expected box that ends in "…" (the Linux cut)
/// that is drawn in full must be a prefix of the drawn one.
fn whole_line_matches(expected: &str, drawn: &str) -> bool {
    let (e, d) = (squeezed(expected), squeezed(drawn));
    if let Some(shown) = d.strip_suffix('…') {
        return e.strip_suffix('…').unwrap_or(&e).starts_with(shown);
    }
    if let Some(shown) = e.strip_suffix('…') {
        return d.starts_with(shown);
    }
    e == d
}

/// Compares the golden's sidecar `expected` with the strings `drawn`. The `Err` holds a unified line diff of the
/// golden against the drawn sidecar.
pub fn compare_text(expected: &str, drawn: &[TextLine], rule: TextRule) -> Result<(), String> {
    let actual = sidecar_of(drawn);
    let want: Vec<&str> = expected.lines().collect();
    let got: Vec<&str> = actual.lines().collect();
    let same = match rule {
        TextRule::Exact => want == got,
        TextRule::WholeLines => {
            want.len() == got.len() && want.iter().zip(&got).all(|(e, d)| whole_line_matches(e, d))
        }
    };
    if same {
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
        assert!(compare_text(expected, &lines(&["Pick a conv…"]), TextRule::Exact).is_err());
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
    fn blank_lines_are_not_boxes() {
        let drawn = [at(0.0, 0.0, 1, "  "), at(0.0, 20.0, 2, "x  ")];
        assert_eq!(sidecar_of(&drawn), "x\n");
    }
}
