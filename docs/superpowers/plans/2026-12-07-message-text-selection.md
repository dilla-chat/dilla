# Message Text Selection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Execution is subagent-driven: one builder per task, then a reviewer, then the next task.

**Goal:** Jonas, 2026-12-07: "cant mark text and copy it from the chat", and "remove border from messages when you click it".
In the GPUI desktop app:
- a message gets the focus ring only when the keyboard put the focus there;
- the person can drag-select text in the message log, within one message and across messages;
- Ctrl+C (Cmd+C on macOS) copies the selection as the plain text shown;
- every message menu has **Copy text**.

All four apply to the **thread side pane** in the same round (Jonas, 2026-12-07), with the same model and behaviour:
drag, double/triple click, Shift+click, Ctrl/Cmd+C, Escape, right-click Copy, Copy text in its message menu, and the
keyboard-only focus ring.

**Architecture:** The log already places every glyph itself. `body.rs` lays out the body in mono cells at computed
positions and paints them with `Line::exact`. There is no `StyledText`/`TextLayout` and no `uniform_list`. So the
selection is a log-level model: an anchor and a head, each a **(message key, character offset)** into that message's
**copy text**. The copy text is the plain text the layout draws, built by the same layout pass that places the glyphs.
That pass also returns a **text map**, a list of glyph runs (offset range, x, line top, height, advance). The map gives
hit-testing (point to offset) and the highlight (range to rectangles) by arithmetic, with no shaping. Each drawn row
records its body's window bounds and map every frame. A drag tracked by window-level mouse listeners resolves the pointer
to a `TextPoint` through those records. Copying builds text from the model, never from what is drawn, so rows that
scrolled out of the drawn window copy too.

The thread pane reuses all of it. Its rows draw a plain wrapped paragraph (`ThreadRow`, `text::paragraph`), so its
`TextMap` comes from the same `wrap_mono` line breaks (one function returns both the lines and their char ranges).
- Every selection carries the **pane** it was made in: `Pane::Log` or `Pane::Thread(root)`.
- The per-frame geometry tags each row with its pane, and hit-testing only looks at rows of the drag's own pane. A
  drag therefore never crosses from the log into the thread pane, or back.
- A window holds one selection at a time, so a press in the other pane clears it.

**Tech Stack:** Rust 2024, GPUI (`gpui-pre` 0.3.12, vendored at `core/vendor/gpui-pre`), `gpui-component` 0.9.1,
`unicode-segmentation` (already in `Cargo.lock`; added as a direct dependency of `dilla-desktop`).

---

## Survey (what the code does today)

1. **The log** (`clients/desktop/dilla-desktop/src/screens/timeline.rs`, `render` at :1965, `draw_row` at :1482).
   - It is one `overflow_y_scroll` div with absolutely placed children (the `Placer`). It is not `uniform_list` or
     `list`.
   - Row tops come from CSS arithmetic (`row_tops`). Only rows within one viewport above and two below the scroll
     position are drawn (:2367-2400). The active row (the tab stop) is always drawn.
   - Each row is a `div` with an `id`, an `a11y(Role::Article, spoken)` name holding the author, time and body text
     (`spoken_row`, :902), `track_focus(&handle.tab_stop(stop))` and `on_key_down` (arrows, Home, End, Escape).
   - The body box is pushed at :1693-1704: `div().absolute().left(CONTENT_X).top(snap(body_top)).w(content_w)` holding
     `laid.elements`.
2. **The body** (`screens/messages/body.rs`).
   - `markdown::Body` (text, mention pills, strong/em/strike, code spans, links, named links, quotes, headings, lists,
     tables, code blocks) is flattened into a `Flow` of `Cell::Ch(char, style) | Pad | Break`. Every char is
     `size * MONO_ADVANCE` wide.
   - `break_lines` wraps the flow, and `draw_line` paints each style run with
     `line(text).exact(x, top)`, plus frames, pills, rules and the link press areas (`Acts::hit`).
   - Headings: `layout_heading`. Lists: `layout_list`, which draws the marker `•`/`N.` as its own line. Tables:
     `layout_table`, with cells laid out into a `kids` container that scrolls sideways when the table is wider than the
     column (`Acts::table_box`, `ScrollHandle` in `links::TableState`). Code cards: `code_card`, with per-token `line`s
     clipped by `overflow_hidden`, a line-number gutter, and a head with the language, the count and **Copy**.
3. **The text element** (`dilla-desktop-ui/src/text.rs`): `Line` lays out an invisible copy for width and paints
   `ShapedLine`s itself at Chromium's baseline. It has no selection, index-for-position or position-for-index.
4. **The composer** is gpui-component's `Input`. Its selection is painted in `gpui_component::Theme::selection`. dilla
   leaves that colour at the library default (`dilla-desktop/src/lib.rs:135-151`, `signal_theme`). **The log uses the
   same value, read at draw time**, so the two match by construction.
5. **Selectable text in the tree.** `gpui-base` 0.9.1 (in the lock, under gpui-component) has `SelectableText` and a
   window-scoped `TextSelection` (5.8k lines). Both work only on `StyledText`/`TextLayout` runs and need a root
   `TextSelectionLayer`. **Rejected:** adopting them would mean dropping `Line::exact` painting, which carries the
   pixel parity with the web reference. Its word-boundary helper (`text_boundary`) is private, so
   `unicode-segmentation` is used directly.
6. **Clicks that must keep working:**
   - Links: `Acts::hit` stops propagation on left and right mouse-down, opens on `on_click`, and opens its own menu on
     right-click.
   - Code card **Copy**: `on_click`. It does **not** stop mouse-down propagation today.
   - Table scroll box: a focus stop, with Left and Right.
   - The toolbar: absolutely placed over the row's top edge, a sibling of the body box.
   - Blocked rows: `on_click` shows them.
   - The log root: `on_mouse_down(Left)` focuses the log unless a child took the focus.
   - GPUI focuses any `track_focus` element on mouse-down and calls `prevent_default` (`div.rs:2830-2845`), so **a press
     on a row focuses the row**.
7. **The border Jonas sees** is `row.shadow(inset_ring())` whenever `handle.contains_focused(window, cx)` (`draw_row`
   :1806-1808). That is focus-within, whatever the input. GPUI has `Window::last_input_was_keyboard()` and
   `.focus_visible()`. But `dispatch_event` (`window.rs:5989-5995`) switches the modality to Mouse on **every mouse
   move**, so reading it live would drop a keyboard user's ring when the mouse is nudged. The plan latches the modality
   at focus time instead (Task 1).
8. **The message menu** is the toolbar's `⋯` `ActionMenu` (`toolbar.rs`), filled from `slots::message_actions`. The row
   has **no** right-click menu and **no** Shift+F10 path today: `draw_row`'s key handler returns on any modifier. Only
   links have one (`links::menu`, `opens_context_menu`).
9. **The thread pane** (`screens/threads/view.rs` `ThreadView::row` :448; component
   `dilla-desktop-ui/src/components/threads/thread_row.rs`; frame `components/threads/pane.rs`).
   - The root message and the replies sit in two `overflow_y_scroll` boxes. The replies' box tracks
     `ThreadView.scroll`. Neither is virtualised: every row is drawn.
   - A row is `ThreadRow` with author, time and a **plain** body string (`thread_body`: the raw text or a poll
     sentence, with no markdown). The body is drawn by `text::paragraph`, which calls `wrap_mono` (hanging spaces
     trimmed) and lays its lines out in a flex column, one `body_line()` (12.5px × 1.5) each.
   - The body is replaced by the inline editor while editing. A poll card is an `extra` under the body.
   - The hover toolbar is absolutely placed IconButtons (mark unread, edit, delete, remove for everyone), chosen by
     `row_actions`. There is no `⋯` menu and no context menu.
   - Rows are **not focusable** today. Only the collapsed "Blocked message — show" row is (`collapsed_row`, a tab stop
     with a `focus_visible` fill). A pane row therefore has no ring yet. It gets the keyboard-only ring when it
     becomes focusable (T10).
10. **Copy feedback today:** the code card writes `ClipboardItem::new_string` and calls
   `dilla_desktop_ui::a11y::announce(t("shell.code.copied"))` ("Copied"). It shows no toast. Selection copies do the
   same.

---

## Decisions

Jonas confirmed four of these on 2026-12-07:
- D1, the "Author, time" lines;
- D9, no PRIMARY selection;
- D9, the Copied cue for screen readers only;
- D11, the thread pane in the same round.

The rest were made here, and he may overrule them.

- **D1 Cross-message format.** When a selection spans two or more messages, each message in the span becomes
  `"<author>, <time>"` on its own line, then its selected text. Messages are joined by one `\n`, with no blank line
  (Discord's copy has none either).
  - The head uses the same author name and `format::time_in` time the row shows. It is also the start of the row's
    accessible name (`spoken_row` is `"{name}, {time}: {body}"`), so what is heard and what is copied agree.
  - If the span crosses a day boundary, every head carries the day: `"<author>, <day label> <time>"` (`day_label`),
    so the copy is unambiguous.
  - A selection inside one message copies only the selected text, with no head.
  - Every message gets a head, grouped follow-ups included: a pasted line must not take an author from the line above.
  - Collapsed (blocked) rows, the history gap row, and rows whose selected slice is empty are left out.
- **D2 What is text.** Only message bodies are selectable.
  - Not selectable: the head (name, tag, marks, gutter time), attachments, reactions, threads, dividers, the code
    card head and the line-number gutter.
  - A drag over a head or a divider keeps selecting, resolving to the nearest body edge (D5).
- **D3 Copy text, as displayed:**
  - Inline text as drawn: code spans without backticks, mention pills as their label (`@name`), emoji as their
    characters.
  - A link as its visible text. A named link as its drawn text, then ` (host)`, because that is what the row shows.
  - A quote's text, with no `> ` (the rule is decoration).
  - A heading's text.
  - Each list item on its own line, as `• ` / `N. ` plus its text. A nested item adds two spaces per level before its
    marker, because the indent is visible.
  - Code card lines joined by `\n`.
  - A table: cells joined by `\t`, rows by `\n`, header first (Task 8).
  - Blocks are separated by one `\n`. A soft wrap adds nothing.
- **D4 Offsets** are `char` indices into the copy text. Every endpoint is snapped to a grapheme boundary
  (`unicode-segmentation`), so a selection never splits an emoji sequence or a flag.
- **D5 Hit rules** for a window point during a drag:
  - Inside a drawn row's body: the nearest offset on the nearest line, rounding at half a cell.
  - In the row above the body (head, reply line): offset 0. Below the body (extras): the end.
  - Between rows (dividers): the end of the row above.
  - Above or below every drawn row: the log autoscrolls (Task 5) and the point clamps to the first or last drawn row.
- **D6 Granularity.**
  - Double-click selects a word (`unicode-segmentation` word bounds; a run of spaces or punctuation is its own unit).
  - Triple-click selects the line of copy text between `\n`s: a paragraph, list item, code line or table row.
  - A drag after a double- or triple-click extends by whole words or lines, as browsers do.
  - Shift+click extends from the anchor in the current unit.
- **D7 Clearing.**
  - Any left press clears the current selection. A press on body text then starts a new one at once.
  - Escape clears it. It only clears: the second Escape goes to the composer, as today.
  - A channel switch clears it, and so does an edit, delete or unmount of a message holding an endpoint.
  - A right press does **not** clear: right-clicking a selection must offer Copy.
- **D8 The row context menu.** A right-click on a row's text or surface, or Shift+F10 or the Menu key on a focused row,
  opens one context menu at the pointer (or at the row for the keyboard). It holds:
  - **Copy**, only while a non-empty selection touches this row;
  - every entry of `slots::message_actions`, which now starts with **Copy text**.

  The toolbar's `⋯` menu gets **Copy text** from the same `MessageAction`.
- **D9 Feedback and privacy.**
  - Copy calls `a11y::announce(t("shell.code.copied"))` ("Copied"), as the code card does. No toast: the existing
    copy in the log shows none.
  - The clipboard is written only by Ctrl/Cmd+C, the menu's Copy, or Copy text.
  - The Linux PRIMARY selection is **not** written. Middle-click paste is given up on purpose: Jonas's rule is that
    selecting alone writes no clipboard.
  - Nothing is logged. `LogSelection` holds no text, and its `Debug` prints only the unit and whether it is empty.
- **D10 The focus ring** (coordinator's ruling).
  - The inset ring shows only while the focus in the row arrived by keyboard: Tab, the arrows, Home or End, Escape
    back to the row, or a keyboard jump.
  - A pointer press shows no ring. The row's focus fill (`RowFill::Focused`) and its toolbar stay, because the ruling
    is about the border only.
- **D11 The thread pane.**
  - One selection per window, tagged with its pane (`Pane::Log` or `Pane::Thread(root)`). A press in either pane
    clears the other's selection.
  - **A drag stays in the pane where it started.** Past the pane's edge, the point clamps to that pane's first or last
    row, and the replies' box autoscrolls. A drag that started in the root area may continue into the replies and
    back, because both are the same pane.
  - The pane's order is the root, then the replies top to bottom.
  - The copy text of a pane row is its body **as the pane draws it**: the plain `thread_body` string, with no markdown
    rendering, because the pane renders none today.
  - Note rows (deleted, cannot read) and collapsed rows are not selectable and are left out of a copy.
  - The cross-row format is D1's, using the pane's `name_of` and `time_of`.
  - Pane rows become focusable with **one roving tab stop**, as the log has: Up, Down, Home and End move between
    rows, and the last focused row (else the newest) is the stop. Each row is an `Article` named `"{name}, {time}:
    {body}"`, like the log's `spoken_row`.
  - The ring follows D10: keyboard only, with the same latch.
  - The pane's message menu is a context menu (right-click, Shift+F10, Menu). It holds Copy (while a selection
    touches the row), **Copy text**, then the row's existing toolbar actions (`row_actions`: mark unread, edit,
    delete, remove for everyone), each running the same code as its toolbar button.

---

## Global Constraints

### Order, branch and models

- **Branch:** `feat/message-text-selection`, cut from `main`. One PR for the whole plan (Jonas: fewer PRs).
- **Order:** T1 (ring) → T2 (strings) → T3 (text map) → T4 (model) → T5 (pointer) → T6 (copy keys) → T7 (menus) → T9
  (pane text map) → T10 (pane rows: focus, ring, menu) → T11 (pane selection and copy) → T12 (docs) → T13 (review,
  ci:local, push). T8 (tables) runs whenever its precondition holds, after T7.
  - T2 and T4 touch no shared file with T1 or T3, so they may run beside them.
  - T9 touches only `dilla-desktop-ui` text and thread-row files and `selection.rs`'s `TextMap` impl, so it may run
    beside T5-T7 once T4 is in.
  - T8 and T9-T11 share no file except `selection.rs`, where they edit different functions. They may run side by
    side.
  - **T8 starts only after the in-flight markdown-table horizontal-scroll fix is merged into `main` and this branch is
    rebased on it.** T8 builds on that fix's `layout_table` / `Acts::table_box` / `TableState` shape. If the fix is
    still open when T7 is done, the controller waits rather than writing T8 against the old code.
- **Model tiers** (Jonas's cost rules):
  - **opus** builds and reviews T5 (the event ordering and the virtualised drag) and T11 (the pane confinement and
    the cross-pane clearing).
  - **sonnet** builds T1, T3, T4, T6, T7, T8, T9 and T10. Opus reviews T3 and T9, where the copy text and the drawn
    text must not drift. Sonnet reviews the rest.
  - **haiku** writes T2 and the T12 docs. Sonnet reviews them.
- Two builders may share the worktree only on disjoint files. Each formats and stages only its own files.

### Project rules

- **Owned files.** The shared hot spots are `timeline.rs`, `messages/ui.rs`, `messages/body.rs`,
  `messages/selection.rs` and `threads/view.rs`.
  - T1, T5, T6 and T7 all edit `timeline.rs`, so they run in order, never at once.
  - T10 and T11 both edit `threads/view.rs`, so they run in order.
- **UI strings** live in `packages/web/src/strings/*.ts`. Run `node scripts/gen-gpui-strings.mjs`, then
  `node scripts/check-ui-copy.mjs`. Use sentence case.
- **Never log** selection contents, message text, keys, ids or names. Any new type that holds a key or text gets a
  hand-written `Debug` that prints counts only.
- **The clipboard** is written only on an explicit copy (D9). No `write_to_primary`.
- **WCAG:** keep the row's accessible name (the article's name is still `spoken_item_of`). The ring must stay visible
  for keyboard focus (2.4.7). The context menu is reachable by keyboard (Shift+F10, Menu). Copy is announced (4.1.3).
- **No pixel change** to a row with no selection. The highlight is only drawn under a selection. Existing parity
  goldens must pass unblessed; T1 may bless only goldens that showed a pointer-focus ring, and the reviewer looks at
  each one.
- **Flakes are bugs.** No sleeps, retries or raised timeouts. Drive time through `vcx.executor().advance_clock`, and
  wait with `run_until_parked`.
- **Docs:** `docs/user/desktop.md` and the README's "What works today" are updated in T12, with the screenshots
  re-shot.

### Build and test environment

- `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`.
- Run one cargo command at a time. Check `df -h /home` first.
- After each build or test run, delete `target/debug/incremental` and prune stale deps.
- Desktop behaviour tests: `cargo test -p dilla-desktop --features automation --locked --test <name>`.
- Unit tests: `cargo test -p dilla-desktop --lib --locked screens::messages` (and `screens::timeline`).
- Format only your own files: `rustfmt --edition 2024 <files>`.
- Plain, separate git commands: no `&&`, `;` or `cd`. `git commit -s`, style `desktop: sentence`, with the session
  trailers. No push before T13.
- Before push: `npm run ci:local -- --changed --keep-going --jobs 8`.

---

## Review Focus

The five likeliest real-world breakages, each with the tests that guard it.

1. **The selection handlers eat existing clicks.** A body-level mouse-down could start a selection on, or swallow the
   press of:
   - a link;
   - the code card's Copy;
   - a toolbar button (the toolbar overlaps the body's top);
   - a reaction chip;
   - a blocked row's "show";
   - the link menu;
   - in the thread pane, the hover IconButtons (mark unread, edit, delete, remove for everyone), the collapsed row's
     "show", and the poll card.

   A drag that ends on a link must not open it.
   Tests:
   - T5 `a_link_still_opens_on_a_single_click`;
   - T5 `a_drag_that_ends_on_a_link_opens_nothing`;
   - T5 `the_code_copy_and_the_toolbar_still_act_and_start_no_selection`;
   - T7 `a_right_click_on_a_link_still_opens_the_link_menu`;
   - T11 `the_panes_toolbar_buttons_still_act_and_start_no_selection`.
2. **The copied text differs from the drawn text.** If the map's offsets drift from the copy text (a block separator
   counted in one and not the other, a list marker, a pill pad, a hanging trailing space, an emoji of several
   codepoints), Ctrl+C copies the wrong characters.
   Tests:
   - T3 `every_drawn_glyph_maps_to_its_own_char_of_the_copy_text`, run over a corpus of every `Body` kind;
   - T4 `a_selection_never_splits_a_grapheme`;
   - T6 `dragging_across_words_and_ctrl_c_copies_them`;
   - T9 `the_paragraph_map_matches_wrap_mono_lines`, where the pane's hanging spaces and hard breaks must land on the
     same chars.
3. **Scrolling and two panes.** The log and the thread pane are both drawn in one window and record geometry into one
   frame.
   - Rows that scroll out of the log's drawn window during a drag lose their geometry. The selection must not jump,
     clear or panic, and the copy must still include those rows.
   - A drag that leaves its pane must not pick up the other pane's rows, nor a stale geometry from a pane that closed.
   - The two panes' selections must never both be live.

   Tests:
   - T5 `a_drag_past_the_bottom_edge_scrolls_and_keeps_earlier_rows_selected`;
   - T6 `a_copy_includes_rows_that_are_no_longer_drawn`;
   - T5 `point_at_only_sees_the_drags_pane`;
   - T11 `a_drag_from_the_log_into_the_thread_pane_stays_in_the_log`;
   - T11 `a_drag_from_the_pane_into_the_log_stays_in_the_pane`;
   - T11 `a_press_in_the_pane_clears_the_logs_selection`;
   - T11 `closing_the_thread_clears_its_selection`.
4. **The clipboard or a log gets text unasked.** Selecting alone must write nothing. PRIMARY must stay untouched.
   `Debug` must hold no text or key.
   Tests:
   - T5 `a_selection_alone_writes_no_clipboard`;
   - T4 `a_selections_debug_holds_no_key_or_offset`.
5. **Keyboard regressions.**
   - Ctrl+C in the composer or the inline editor must stay the field's.
   - Escape's order must hold: clear first, then the composer.
   - The keyboard ring must not be lost (WCAG 2.4.7), including after the mouse moves.
   - The thread pane's rows become focusable. A tab stop per row would make Tab crawl through every reply before the
     thread composer, so the pane must keep **one** roving stop. The thread composer's Ctrl+C must stay its own.

   Tests:
   - T6 `ctrl_c_in_the_composer_copies_the_composers_text`;
   - T6 `escape_clears_the_selection_then_goes_to_the_composer`;
   - T1 `tab_onto_a_message_draws_the_ring_and_a_mouse_move_keeps_it`;
   - T10 `the_pane_is_one_tab_stop_and_the_arrows_move_between_its_rows`;
   - T11 `ctrl_c_in_the_thread_composer_copies_its_own_text`.

Also exercised:
- the message article keeps its accessible name while selected (T5 `selecting_keeps_the_rows_accessible_name`);
- the pane's new articles pass the tree lint (T10 `--test a11y`).

---

## Task overview

| Task | What | Model | Runs beside |
|---|---|---|---|
| T1 | Focus ring only for keyboard focus | sonnet | T2, T4 |
| T2 | Strings: Copy, Copy text | haiku | T1, T3 |
| T3 | Body layout returns the copy text, the text map and the highlight | sonnet (opus review) | T2, T4 |
| T4 | Selection model, units, hit-test and copy assembly (pure) | sonnet | T1, T3 |
| T5 | Pointer selection in the log | opus | — |
| T6 | Ctrl/Cmd+C, Escape, announce | sonnet | — |
| T7 | Row context menu, Shift+F10, Copy text | sonnet | — |
| T8 | Tables: tab-separated cells (after the table-scroll fix) | sonnet | T9–T11 |
| T9 | Thread pane: the paragraph text map and the row's underlay | sonnet (opus review) | T5–T8 |
| T10 | Thread pane rows: one roving stop, the keyboard-only ring, the context menu with Copy text | sonnet | T8 |
| T11 | Thread pane selection and copy, confined to its pane | opus | T8 |
| T12 | User docs and README row | haiku | T8 |
| T13 | Final review, ci:local, push (controller) | opus review | — |

Shared test fixture, made in T1:
- `clients/desktop/parity/fixtures/messages/selection.json`, copied from `links.json`'s shape (same people, server and
  clock):
  - `s1` ada: `hello brave new world`
  - `s2` bjorn: `second **bold** line`
  - `s3` ada: `see https://example.com/a now`
  - `s4` mira: ```` ```bash\necho hi\n``` ````
  - `s5` ada: `👍🏽 thumbs`
- `selection-long.json`: the same people, 60 messages `line 01` … `line 60` alternating ada and bjorn, 10 minutes
  apart, so no two fold. Made in T5.
- `clients/desktop/parity/fixtures/threads/selection-pane.json`, copied from `threads/pane-open.json` (its people, its
  root `m1` with replies `t1` and `t2`, and its log rows `m2` and `m3`). Change `t2`'s body to
  `great, ping me when it is green and the macos run is done` so it wraps in the 340px pane. Keep the
  `thread-chip` step. Tests open the pane by clicking `vcx.debug_bounds("thread-chip")`, because a `VisualTestContext`
  runs no fixture steps. Made in T10.

---

### Task 1: Focus ring only for keyboard focus

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs` (`MessageUi`: fields and a focus-in
  subscription).
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`:
  - `draw_row`, :1806-1808: the ring condition;
  - `render`, :2496-2520: the log root's capture handlers.
- Create: `clients/desktop/parity/fixtures/messages/selection.json` (above).
- Create: `clients/desktop/dilla-desktop/tests/selection.rs`, with
  `#![cfg(feature = "automation")]` and helpers `app_of`, `click`, `clipboard`, `selector` copied from
  `tests/links.rs:17-66`. Add a `[[test]] name = "selection" required-features = ["automation"]` entry only if the
  crate's other automation tests have one (check `Cargo.toml:126-134`).

**Interfaces:**
```rust
// ui.rs, MessageUi
/// The focus in the log arrived by keyboard (latched; GPUI's own modality flips to Mouse on every mouse move).
pub keyboard_focus: bool,
/// The row the last frame drew with the focus ring (test seam; no text).
pub ringed: Option<String>,
focus_in: Vec<gpui::Subscription>,

/// Writers (b) and (c) below on `el` (a log or, from T10, the thread pane's message area): reused, not copied.
pub(crate) fn latch_modality<E: InteractiveElement>(el: E, ui: &Entity<MessageUi>) -> E
/// Writer (a) for `focus` (the log's focus, or the pane's from T10), made once and kept in `focus_in`.
pub(crate) fn latch_on_focus_in(&mut self, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>)

// timeline.rs
/// MessageRow.css `:focus-visible`: the ring shows for focus in the row that the keyboard put there.
pub(crate) fn shows_ring(focused_in: bool, keyboard_focus: bool) -> bool
```

The latch has three writers:
- (a) `cx.on_focus_in(&log_focus, window, |u, window, _| u.keyboard_focus = window.last_input_was_keyboard())`,
  created once, when `log_focus` is first made in `render`. It covers Tab from the composer and keyboard jumps.
- (b) The log root's `.capture_key_down`: any key other than a bare modifier sets `keyboard_focus = true`. It covers
  the arrows, Home, End, Escape and Tab between rows.
- (c) The log root's `.capture_any_mouse_down`: sets `keyboard_focus = false`.

`draw_row` draws `inset_ring()` only when `shows_ring(focused_in, ui.keyboard_focus)`, and records `ringed`.

- [ ] **Step 1: Write the failing tests.**
  - Unit (`timeline.rs` tests): `the_ring_needs_keyboard_focus`, asserting
    `shows_ring(true, true) && !shows_ring(true, false) && !shows_ring(false, true)`.
  - `tests/selection.rs`, on `messages/selection`:
    - `a_click_on_a_message_draws_no_ring`: click the centre of `message-row-0`'s probe (`vcx.debug_bounds`). Assert
      the row is focused (`row_focus["s1"].is_focused`) and `ui.read(cx).ringed == None`.
    - `tab_onto_a_message_draws_the_ring_and_a_mouse_move_keeps_it`: focus the composer, then
      `simulate_keystrokes("shift-tab")` until a row holds the focus (the `tab_until` pattern, `links.rs:343`). Assert
      `ringed == Some(<that key>)`. Then `simulate_mouse_move` over the log and assert `ringed` is unchanged.
    - `arrowing_onto_a_message_draws_the_ring`: click `s1` (no ring), press `down`, assert `ringed == Some("s2")`.
    - `a_click_after_keyboard_use_clears_the_ring`: from the arrowed state, click `s2`'s row and assert
      `ringed == None`.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop --lib --locked screens::timeline`;
  - `cargo test -p dilla-desktop --features automation --locked --test selection`.
- [ ] **Step 3: Implement** as above. Keep `RowFill::Focused` and the toolbar's `focused_in` visibility unchanged.
- [ ] **Step 4:** Run `--test selection`, `--test messages`, `--test links` and the parity tests of
  `tests/messages.rs`: all PASS. A golden that changes did so only because it showed a pointer ring: bless it alone
  (`DILLA_PARITY_BLESS=1`), look at it, and name it in the commit.
- [ ] **Step 5: Commit:** `desktop: a message shows its focus ring only for keyboard focus`.

---

### Task 2: Strings: Copy and Copy text

**Files:**
- Modify: `packages/web/src/strings/batch4.ts`, beside `messages.link.copy`.
- Regenerate: `clients/desktop/dilla-desktop/src/strings.rs`.

Keys:
- `messages.menu.copy`: `Copy`
- `messages.menu.copyText`: `Copy text`
- `messages.menu.label`: `Message actions` (the context menu's accessible name)

The announcement reuses `shell.code.copied` ("Copied").

- [ ] **Step 1:** Add the keys.
- [ ] **Step 2:** Run `node scripts/gen-gpui-strings.mjs`.
- [ ] **Step 3:** Run `node scripts/check-ui-copy.mjs` and `node --test scripts/gen-gpui-strings.test.mjs`: PASS.
- [ ] **Step 4: Commit:** `strings: copy and copy text in the message menu`.

---

### Task 3: Body layout returns the copy text, the text map and the highlight

No behaviour change: nothing calls the new outputs yet.

**Files:**
- Create: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs`. This task adds only the `TextMap` and
  `GlyphRun` types; T4 adds the rest. Register it in `messages/mod.rs`.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/body.rs`:
  - `Flow` and `break_lines` (it returns cell index ranges, so offsets survive the wrap);
  - `draw_line`, `layout_inline`, `layout_run`, `layout_heading`, `layout_list` and `code_card`;
  - `Draw` and `Laid`, plus the new entry points below.
  - **Do not edit `layout_table`.** Tables add no text or runs in this task: the cell `layout_inline` calls run with
    a `Draw` whose `mapping` is off. T8 adds them.

**Interfaces:**
```rust
// selection.rs
/// A run of glyphs that are text: chars `start..start + len` of the copy text, one `advance` apart from `x`, on a line
/// box `top..top + height` (body-local px). `scroller`: the index of the scroll box it sits in (T8), `None` in the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphRun { pub start: usize, pub len: usize, pub x: f32, pub top: f32, pub height: f32, pub advance: f32, pub scroller: Option<usize> }

/// A body's copy text and where its glyphs are. `Debug` prints the char count and the run count only.
#[derive(Clone, Default)]
pub struct TextMap { pub text: String, pub chars: usize, pub runs: Vec<GlyphRun> }

// body.rs
pub struct Laid { pub height: f32, pub elements: Vec<AnyElement>, pub map: TextMap }
/// The body's plain text as shown (Decision D3).
pub fn copy_text(parts: &[Body]) -> String
/// `layout_entering` that also draws `selected` (a char range of the copy text) as a fill of `fill` behind the glyphs.
pub fn layout_selecting(parts: &[Body], width: f32, fg: Hsla, y0: f32, entered: Option<Duration>,
                        acts: Option<(&Acts, &gpui::App)>, selected: Option<(Range<usize>, Hsla)>) -> Laid
```

How it works:
- `layout_entering` calls `layout_selecting(.., None)`.
- `copy_text` is `layout(parts, f32::MAX / 4.0, color::FG_BODY).map.text`: one code path, so the two cannot drift.
- `Draw` gains:
  - `text: String` and `chars: usize`;
  - `runs: Vec<GlyphRun>`;
  - `selected: Option<(Range<usize>, Hsla)>`;
  - `mapping: bool`;
  - `fn sep(&mut self)`, which appends `\n` unless the text is empty or already ends in `\n`.
- `Flow` gets its cells' offsets at flush:
  - `Ch` and `Break` count one char each (`Break` is `\n` in the text);
  - `Pad` counts none.
- `draw_line` takes the run's first cell index and pushes one `GlyphRun` per style run of `Ch` cells. It covers hung
  trailing spaces too: they are text and selectable, though not drawn.
- When `selected` intersects a run, `draw_line` pushes a fill rect **before** the glyph line, so it sits behind the
  text. The rect is `x + (a - start) * advance`, the run's top, `(b - a) * advance` wide and one line high.
- List markers are mapped as text, with `  ` per nesting level before the marker (D3).
- Code card lines are mapped from each token's `x` and `top` in the card's coordinates plus the card's slot offset.
  The head and the gutter are not mapped.
- Each block calls `d.sep()` before it adds text.

- [ ] **Step 1: Write the failing unit tests** (`body.rs` tests):
  - `copy_text_is_the_shown_text`, with one assertion per D3 rule:
    - `parse("**b** `c` [t](https://e.x)")` gives `"b c t (e.x)"`;
    - a mention pill gives `"@Mira"`;
    - a quote gives its text with no `>`;
    - a heading gives its text;
    - a list gives `"• one\n• two"`, and a nested list `"• a\n  • b"`;
    - a code block between two lines gives `"x\necho hi\ny"`;
    - `"👍🏽 ok"` keeps the emoji.
  - `every_drawn_glyph_maps_to_its_own_char_of_the_copy_text`: for a corpus of every `Body` kind except tables, at
    widths 80 and 600, every `GlyphRun` satisfies `start + len <= chars`, and the runs' chars in order equal the
    copy text with only the separators (`\n`) and hung spaces missing.
  - `a_soft_wrap_adds_no_newline`: a 200-char paragraph at width 80 gives a copy text with no `\n`.
  - `no_selection_draws_the_same_elements`: `layout_selecting(.., None).elements.len()` equals what the code drew
    before (snapshot the count for three bodies).
  - `a_selection_fills_behind_its_glyphs`: with `selected = 6..11` on `"hello brave new"`, exactly one fill element is
    pushed, before the line element.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::messages::body`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run the unit tests, `--test messages` and `--test links`. The parity goldens must pass unblessed.
- [ ] **Step 5: Commit:** `desktop: the message body lays out its copy text and a map of its glyphs`.

---

### Task 4: Selection model, units, hit-test and copy assembly (pure)

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs`.
- Modify: `clients/desktop/dilla-desktop/Cargo.toml`: add `unicode-segmentation` at the version in `Cargo.lock`.

**Interfaces:**
```rust
#[derive(Clone, PartialEq, Eq)]
pub struct TextPoint { pub key: String, pub offset: usize }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit { #[default] Char, Word, Line }
/// Where a selection lives (Decision D11): the channel's log, or the thread pane of the thread rooted at the id.
/// `Debug` is hand-written and prints `Log` or `Thread(..)`: the root is an id and must not reach a log.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pane { Log, Thread(MessageId) }
/// Debug: `LogSelection { unit, empty }` only (no key, no offset, no pane id).
#[derive(Clone)]
pub struct LogSelection { pub channel: ChannelId, pub pane: Pane, pub anchor: TextPoint, pub head: TextPoint,
                          pub unit: Unit, pub dragging: bool, pub anchor_span: Range<usize> }
impl LogSelection {
    pub fn is_empty(&self) -> bool;
    /// The endpoints in log order (`order`: the log's keys top to bottom); `None` if either key left the log.
    pub fn ordered<'a>(&'a self, order: &[String]) -> Option<(&'a TextPoint, &'a TextPoint)>;
    /// The selected chars of row `key` whose copy text has `chars` chars; `None` when the row is outside.
    pub fn range_in(&self, key: &str, order: &[String], chars: usize) -> Option<Range<usize>>;
    /// Moves the head to `p`, widened to `unit` (the anchor side keeps `anchor_span`).
    pub fn extend_to(&mut self, p: TextPoint, text_of: impl Fn(&str) -> Option<String>, order: &[String]);
}
pub fn snap_grapheme(text: &str, offset: usize) -> usize;
pub fn word_at(text: &str, offset: usize) -> Range<usize>;
pub fn line_at(text: &str, offset: usize) -> Range<usize>;
impl TextMap {
    /// The offset nearest body-local (`x`, `y`): the nearest line box, then half-cell rounding, then grapheme snap.
    /// `scroll[k]` is scroller k's current offset (T8; empty before).
    pub fn offset_at(&self, x: f32, y: f32, scroll: &[(f32, f32)]) -> usize;
}
pub struct CopyRow<'a> { pub author: &'a str, pub when: &'a str, pub day: &'a str, pub text: &'a str, pub range: Range<usize> }
/// Decision D1: one row is its slice; more rows are "author, when" heads (with `day` when the rows span days).
pub fn assemble(rows: &[CopyRow<'_>]) -> String;
```

- [ ] **Step 1: Write the failing unit tests** (`selection.rs` tests):
  - `the_endpoints_order_by_the_log_not_by_the_drag`: the head above the anchor gives `(head, anchor)`.
  - `range_in_covers_whole_middle_rows_and_partial_ends`: over `[a, b, c]`, from `a@3` to `c@2`: `a` gives `3..len`,
    `b` gives `0..len`, `c` gives `0..2`, and a row outside gives `None`.
  - `a_selection_never_splits_a_grapheme`: `snap_grapheme("👍🏽 x", 1) == 0`, and a flag `🇸🇪` snaps to 0 or 2.
  - `a_word_is_a_word_bound_and_spaces_are_their_own_unit`: `word_at("hello brave", 7) == 6..11`;
    `word_at("a  b", 1) == 1..3`.
  - `a_line_is_between_newlines`: `line_at("x\necho hi\ny", 4) == 2..9`.
  - `the_nearest_line_and_half_cell_rounding`: on a two-run map, a point above the first line gives 0, below the last
    gives `chars`, x at 0.4 of a cell gives the left offset, x at 0.6 the right.
  - `one_row_copies_its_slice_with_no_head`.
  - `two_rows_copy_each_with_author_and_time`:
    `assemble` gives `"Ada, 20:15\nbrave new world\nBjörn, 20:16\nsecond"`.
  - `rows_across_days_carry_the_day`.
  - `empty_slices_are_left_out`.
  - `a_selections_debug_holds_no_key_or_offset`: `format!("{sel:?}")` contains neither the key nor the offset digits.
- [ ] **Step 2: Run them and see them fail:** `cargo test -p dilla-desktop --lib --locked screens::messages::selection`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** The tests PASS. Run `cargo clippy -p dilla-desktop --locked -- -D warnings`: clean.
- [ ] **Step 5: Commit:** `desktop: a log selection model with words, lines and the copy format`.

---

### Task 5: Pointer selection in the log

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs`. `MessageUi` gains
  `pub selection: Option<LogSelection>` and `pub(crate) geometry: Rc<RefCell<Geometry>>`. Clear the selection in
  `release` and `forget_row_memos`.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs` (`Geometry`, `point_at`, and the test
  seam below).
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`:
  - `draw_row`: body box listeners, the geometry recorder and the highlight;
  - `Plan::laid`: it calls `layout_selecting`;
  - `render`: clear on channel switch or edit, the window-level drag listeners and the autoscroll.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/links.rs`: `copy_button` stops mouse-down propagation,
  as `hit` does.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/toolbar.rs`: `.occlude()` on the bar, but only if
  `the_code_copy_and_the_toolbar_still_act_and_start_no_selection` fails without it.
- Create: `clients/desktop/parity/fixtures/messages/selection-long.json`.
- Test: `clients/desktop/dilla-desktop/tests/selection.rs`.

**Interfaces:**
```rust
// selection.rs
pub struct RowGeom { pub pane: Pane, pub key: String, pub row: Bounds<Pixels>, pub body: Bounds<Pixels>, pub map: Rc<TextMap>, pub scrollers: Vec<ScrollHandle> }
/// One pane's visible box and the scroll its drag autoscrolls (the log's scroll; the thread pane's replies, T11).
pub struct PaneGeom { pub pane: Pane, pub bounds: Bounds<Pixels>, pub scroll: ScrollHandle }
/// Debug: counts only.
#[derive(Default)]
pub struct Geometry { pub panes: Vec<PaneGeom>, pub rows: Vec<RowGeom> }   // rows in each pane's order, refilled each frame
impl Geometry {
    /// Called once a frame, from the log's `render` (the pane is drawn only beside its channel's log, so the log always
    /// draws when the pane does): forgets the last frame's panes and rows. A closed pane records nothing again.
    pub fn begin_frame(&mut self);
}
/// Decision D5 within `pane` (D11): the text point under window point `p` among `pane`'s rows only; `None` when that pane
/// drew no row. Rows of other panes are never considered, even under `p`.
pub fn point_at(g: &Geometry, pane: Pane, p: Point<Pixels>) -> Option<TextPoint>;
/// The window-level drag listeners (item 4 below), shared by the log and the thread pane (T11): while `ui`'s selection is
/// dragging, moves extend it through `point_at` in its own pane, autoscroll that pane's `PaneGeom.scroll`, and the up
/// ends the drag. Returned as a `canvas` element for the pane's root to add once.
pub fn drag_tracker(ui: &Entity<MessageUi>) -> impl IntoElement;
/// Test seam (automation builds): the window point of char `offset` of row `key`, from the last frame.
#[cfg(feature = "automation")]
pub fn window_point_of(window: &Window, cx: &App, key: &str, offset: usize) -> Option<Point<Pixels>>;
```

Wiring:
1. **Clearing per D7.** In `render`, before rows are drawn:
   - call `geometry.begin_frame()`, and push the log's `PaneGeom { pane: Pane::Log, .. }` from a canvas on the log's
     box;
   - drop the selection if its `channel != channel.id` (in either pane);
   - only for a `Pane::Log` selection:
     - drop it if an endpoint's key is no longer in `order`;
     - drop it if an endpoint row's `RowMemo::body_print` changed since it was made (store the prints in
       `LogSelection`, still hidden from `Debug`).
2. **The body box.** In `draw_row`, the body box (:1693) gets:
   - a `canvas` child whose prepaint pushes a `RowGeom` (window bounds of the row and the body, `Rc` of `laid.map`);
   - an `on_mouse_down(Left)`:
     - a plain press sets an empty selection at `point_at` with the unit from `click_count` (1 Char, 2 Word,
       3+ Line), widened by `word_at` or `line_at` for 2 and 3, and `dragging = true`;
     - with Shift and a selection in this channel, it calls `extend_to` instead.

   It does **not** call `prevent_default`, so the row still takes the focus, as today.
3. **Clear on any left press** (D7): the log root's `capture_any_mouse_down`, Left only, sets `selection = None` before
   the children see the press. The right button leaves it alone.
4. **The drag** is `selection::drag_tracker`, added once at the end of the log. While `selection.dragging`, its
   `canvas` registers `window.on_mouse_event` for `MouseMoveEvent` and `MouseUpEvent` in its paint. Every lookup goes
   through `point_at(g, sel.pane, ..)`, and the autoscroll uses the selection's pane's `PaneGeom`. These listeners
   are window-level and not hover-gated, unlike `div`'s `on_mouse_move`.
   - A move calls `extend_to(point_at(..))` and `cx.notify()`.
   - A move above the pane's `bounds.top()` or below its `bottom()` scrolls that pane's `scroll` by
     `(distance / 4).clamp(2, 24)` px a frame, through `set_offset`, and asks for `window.request_animation_frame()`
     while the button is held outside. Each frame re-resolves the last pointer position.
   - A pointer over the **other** pane counts as outside this one, clamped vertically by its y, so it can only scroll
     and clamp this pane.
   - The up event sets `dragging = false`.
5. **The highlight.** `Plan::laid` passes `selected = sel.range_in(key, order, map.chars)` with the fill colour
   `gpui_component::Theme::global(cx).selection`.

   The map's char count is needed before the layout. Take it from `body::copy_text(parts).chars().count()`, cached in
   `RowMemo` beside the parts (keyed like the parts, freed by `forget_memos`).
6. **A drag ending on a link opens nothing.** `on_click` needs the down and up on the same element, which holds as
   long as the link's own mouse-down handling is unchanged. Do not change it.

- [ ] **Step 1: Write the failing tests** in `tests/selection.rs`, using `window_point_of` and
  `simulate_mouse_down/move/up`:
  - `dragging_selects_within_a_message`: drag from `s1@6` to `s1@11`. The selection's ordered endpoints are
    `("s1", 6)` and `("s1", 11)`.
  - `a_drag_across_two_messages_spans_both`: drag from `s1@6` to `s2@6`. `range_in` gives `6..21` for `s1` and `0..6`
    for `s2`.
  - `a_double_click_selects_a_word`: `simulate_event` a `MouseDownEvent` with `click_count: 2` at `s1@8`, then the up.
    The range in `s1` is `6..11`.
  - `a_triple_click_selects_the_line`: `click_count: 3` at `s4`'s code line gives the range of `"echo hi"`.
  - `shift_click_extends_the_selection`: click at `s1@0`, then Shift+click at `s2@6`. It spans both rows.
  - `a_link_still_opens_on_a_single_click`: click the centre of `message-link-s3-0-0`. `vcx.opened_url()` is
    `Some("https://example.com/a")`, and there is no selection.
  - `a_drag_that_ends_on_a_link_opens_nothing`: down at `s3@0`, up on the link. `opened_url()` is `None` and the
    selection is not empty.
  - `the_code_copy_and_the_toolbar_still_act_and_start_no_selection`:
    - click `code-copy-s4-0`: the clipboard is `"echo hi"` and there is no selection;
    - hover `s2`, then click `message-action-reply-1`: the reply bar opens and there is no selection.
  - `a_click_elsewhere_clears_the_selection`: drag-select, then click the log's empty top. The selection is `None`.
  - `a_channel_switch_clears_the_selection`: select, `simulate_keystrokes("alt-down")`, then back. The selection is
    `None`.
  - `a_selection_alone_writes_no_clipboard`: after a drag, the clipboard is `None` (it starts empty).
  - `selecting_keeps_the_rows_accessible_name`: activate a11y (the `a11y_components.rs:63-81` pattern). The article
    node for `s1` is still named `"Ada, <time>: hello brave new world"`.
  - `a_drag_past_the_bottom_edge_scrolls_and_keeps_earlier_rows_selected` (`selection-long`):
    - scroll to the top and press on `line 01`;
    - move to 40px below the log's bottom;
    - advance the clock through animation frames until the last row is drawn, then release.

    The ordered endpoints are `("<key of line 01>", 0)` and the last row's key. `line 01`'s row is no longer in
    `geometry.rows`.
  - The highlight unit test (`timeline.rs`): `a_selected_row_lays_out_its_fill_in_the_theme_selection_colour`.
  - `selection.rs` unit tests:
    - `point_at_only_sees_the_drags_pane`: a `Geometry` with a `Log` row and a `Thread(r)` row side by side, at a
      point inside the thread row. `point_at(g, Pane::Log, p)` clamps to a log row (never the thread row's key), and
      `point_at(g, Pane::Thread(r), p)` gives the thread row.
    - `begin_frame_forgets_a_closed_panes_rows`.
- [ ] **Step 2: Run them and see them fail:** `--test selection`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection`, `--test links`, `--test messages`, `--test reactions`, `--test threads` and
  `--test a11y`: all PASS, with no golden blessed.
- [ ] **Step 5: Commit:** `desktop: drag, double-click and Shift+click select text in the message log`.

---

### Task 6: Ctrl/Cmd+C, Escape and the announcement

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`:
  - `actions!` gains `CopySelection`;
  - the log root's `on_action(CopySelection)` and its Escape capture;
  - `pub(crate) fn selection_text`.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs`: the shared action handlers below, so T11
  reuses them.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/keys.rs`: `pub fn copy_bindings(mac: bool) -> Vec<KeyBinding>`, called from `bind`.
- Test: `tests/selection.rs`; the `keys.rs` unit tests.

**Interfaces:**
```rust
// keys.rs: one chord per OS (the settings_bindings pattern, shell/keys.rs:79-85)
// Two bindings: the chord in `Some("MessageLog")` and in `Some("ThreadPaneLog")` (the pane's message area, T11).
pub fn copy_bindings(mac: bool) -> Vec<KeyBinding> // [if mac {"cmd-c"} else {"ctrl-c"}] → CopySelection
// selection.rs: one copy and one Escape path for both panes
/// Writes `text` to the clipboard and announces "Copied" (Decision D9).
pub fn copy_and_announce(text: String, window: &mut Window, cx: &mut App);
/// Escape with a non-empty selection in `pane`: clears it and stops the key; `false` (the key goes on) otherwise.
pub fn escape_clears(ui: &Entity<MessageUi>, pane: Pane, event: &KeyDownEvent, cx: &mut App) -> bool;
// timeline.rs
/// The selection's text (Decision D1) from the model: every row in the span, drawn or not.
pub(crate) fn selection_text(sel: &LogSelection, order: &[String], state: &AppState, members: &[Member],
                             community: CommunityId, items: &[&TimelineItem], clock: Clock, live: bool) -> Option<String>
```

How it works:
- `selection_text` builds one `CopyRow` per row in the span:
  - `author` from `author(..)`;
  - `when` from `format::time_in`;
  - `day` from `day_label`;
  - `text` from `RowMemo`'s parts when present, else `body_parts(..)`, then `body::copy_text`.

  It then calls `selection::assemble`.
- `on_action(CopySelection)` on the log: with a non-empty `Pane::Log` selection in this channel, call
  `copy_and_announce(text)`. This writes `ClipboardItem::new_string(text)` and calls
  `a11y::announce(t("shell.code.copied"), window, cx)`. With none, call `cx.propagate()`.
- The context is `MessageLog`, so the composer and the inline editor never see this binding. The inline editor sits
  inside the log: its own Input handles `ctrl-c` first, because the deeper context wins. Check this in the test.
- Escape: the log root's `capture_key_down`. With no modifier and a non-empty selection, it clears the selection and
  calls `cx.stop_propagation()`. Otherwise it does nothing, so the row's Escape handler runs as today.

- [ ] **Step 1: Write the failing tests:**
  - `keys.rs`: `copy_is_cmd_c_on_macos_and_ctrl_c_elsewhere`.
  - `tests/selection.rs`:
    - `dragging_across_words_and_ctrl_c_copies_them`: drag from `s1@6` to `s1@15`, `simulate_keystrokes("ctrl-c")`
      (on macOS test runs, `cmd-c`, chosen by `cfg!(target_os = "macos")`). The clipboard is `"brave new"`, and
      `a11y::last_announcement` is `"Copied"`.
    - `a_selection_across_two_messages_copies_each_with_its_author_and_time`: drag from `s1@6` to `s2@6`, then copy.
      The clipboard is `"Ada, {t1}\nbrave new world\nBjörn, {t2}\nsecond"`. `t1` and `t2` are read from the rows'
      accessible names (the text before `": "`).
    - `a_double_clicked_word_copies`: a double-click on `s1@8`, then copy, gives `"brave"`.
    - `markdown_copies_as_shown`: a drag over all of `s2`, then copy, gives `"second bold line"`.
    - `an_emoji_copies_whole`: select `s5` from 0 to 1 char, then copy. The result is `"👍🏽"`, all its codepoints.
    - `a_copy_includes_rows_that_are_no_longer_drawn` (`selection-long`): the T5 drag, then copy. The clipboard starts
      with `"Ada, "` and contains `"line 01"` and `"line 60"`.
    - `escape_clears_the_selection_then_goes_to_the_composer`: select, press `escape` (the selection is `None`, the
      row keeps the focus), then `escape` again (the composer is focused).
    - `ctrl_c_in_the_composer_copies_the_composers_text`: select in the log, then click the composer. The selection
      clears. Type `abc`, select all (`ctrl-a`), copy (`ctrl-c`): the clipboard is `"abc"`.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection` and `--test links`, plus `cargo test -p dilla-desktop --lib --locked keys`:
  PASS.
- [ ] **Step 5: Commit:** `desktop: Ctrl+C copies the message selection as shown text; Escape clears it`.

---

### Task 7: The row context menu, Shift+F10 and Copy text

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/actions.rs`: `message_actions` puts **Copy text** first,
  with id `copy-text`, `IconName::Copy` and the `Area` of the other entries in that file. It is offered for a readable,
  non-collapsed, non-gap item whose copy text is not empty.
- Create: `clients/desktop/dilla-desktop/src/screens/messages/row_menu.rs`, registered in `mod.rs`.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs`: `pub row_menu: Option<RowMenu>`.
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`:
  - `draw_row`: an `on_mouse_down(Right)` on the row, and `opens_context_menu` in the row's key handler. The row's
    handler now returns early on modifiers except for Shift+F10.
  - The row's children gain `row_menu::menu(..)`.
- Test: `tests/selection.rs`, `actions.rs` unit tests.

**Interfaces:**
```rust
// row_menu.rs: pane-neutral, so the thread pane (T10) opens the same menu with its own entries
#[derive(Clone)]
pub struct RowMenu { pub pane: Pane, pub row: String, pub at: Point<Pixels>, pub keyboard: bool }   // Debug: none derived
/// One entry: its automation id (`menu-item-<id>`), label, danger look, and what it runs.
#[derive(Clone)]
pub struct Entry { pub id: SharedString, pub label: SharedString, pub danger: bool, pub run: Rc<dyn Fn(&mut Window, &mut App)> }
/// Opens the menu for row `row` of `pane` (pointer: at `at`; keyboard: at `keyboard_menu_at(row bounds)`).
pub fn open(ui: &Entity<MessageUi>, pane: Pane, row: &str, at: Point<Pixels>, keyboard: bool, cx: &mut App);
/// Row `row` of `pane`'s open context menu, if it is open (Decision D8): Copy first while the window's selection is in
/// `pane` and touches the row, then `entries`. Closing it from the keyboard refocuses `back`.
pub fn menu(ui: &Entity<MessageUi>, pane: Pane, row: &str, entries: Vec<Entry>, back: Option<&FocusHandle>, cx: &App) -> Option<AnyElement>
// timeline.rs: the log's entries
fn log_entries(item: &TimelineItem, ctx: &SlotCx) -> Vec<row_menu::Entry>   // from slots::message_actions
// actions.rs
pub const COPY_TEXT: &str = "copy-text";
/// Copies `item`'s whole body as the log shows it (`body::copy_text`) and announces "Copied" (`selection::copy_and_announce`).
fn copy_text(ctx: &SlotCx, item: &TimelineItem, window: &mut Window, cx: &mut App)
```

How it works:
- The menu is `ActionMenu::new("message-menu", t("messages.menu.label"), items)`, built like `links::menu` (:582):
  - `.open(true).at(at)`;
  - `.no_trigger(keyboard.then_some(row_handle))`;
  - `on_select` runs the matching `Entry`. Copy dispatches `CopySelection`, which reaches the pane that holds the
    focus.
- The keyboard menu is placed at `channel_list::keyboard_menu_at(row_bounds)`, using the bounds recorded in
  `Geometry`.
- A right-click on a link is still the link's: its handler stops propagation first.
- The `⋯` menu shows Copy text with no extra code: it is a non-direct `MessageAction`.

- [ ] **Step 1: Write the failing tests:**
  - `actions.rs`:
    - `copy_text_is_the_first_action_of_a_readable_message`;
    - `a_collapsed_or_gap_row_offers_no_copy_text`.
  - `tests/selection.rs`:
    - `copy_text_from_the_message_menu_by_keyboard`: arrow onto `s2` (from a click on `s1`, then `down`), press
      `shift-f10`. `menu-item-copy-text` is shown. Press `down` until it is focused (it is first, so none), then
      `enter`. The clipboard is `"second bold line"`, the announcement is `"Copied"`, the menu is closed and `s2`'s row
      has the focus again.
    - `the_menu_key_opens_it_too`: the same with `simulate_keystrokes("menu")`, up to `menu-item-copy-text` being
      shown.
    - `a_right_click_on_a_selection_offers_copy`: drag-select in `s1`, right-click inside it. `menu-item-copy` and
      `menu-item-copy-text` are both shown. Choose Copy: the clipboard is the selection, and the selection is kept.
    - `a_right_click_with_no_selection_offers_no_copy`: `menu-item-copy` is absent and `menu-item-copy-text` is
      shown.
    - `the_toolbar_more_menu_has_copy_text`: hover `s2`, click `message-more-1`. `menu-item-copy-text` is shown.
    - `a_right_click_on_a_link_still_opens_the_link_menu`: right-click `message-link-s3-0-0`. `menu-item-open` is
      shown and `menu-item-copy-text` is absent.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection`, `--test links`, `--test messages` and `--test a11y` (the tree lint over every
  fixture): PASS.
- [ ] **Step 5: Commit:** `desktop: a message's context menu with Copy and Copy text, by right-click or Shift+F10`.

---

### Task 8: Tables: tab-separated cells (after the table-scroll fix)

**Precondition:** the markdown-table horizontal-scroll fix is merged and this branch is rebased on it. Before writing
code, re-read `layout_table`, `Acts::table_box` and `links::TableState` as they now are. The steps below name the
pieces by role (the table's content container, its `ScrollHandle`), not by line numbers.

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/body.rs` (`layout_table`: mapping on).
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs`: `point_at` applies `RowGeom.scrollers`
  offsets, and the highlight sits inside the table's content.
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`: the `RowGeom.scrollers` come from the row's
  `Acts` tables, or from the handle the fix gives every table.
- Create: `clients/desktop/parity/fixtures/messages/selection-table.json`. One message `t1`:
  `| a | b |\n|---|---|\n| 1 | 2 |`, and one wide table `t2` (copy `wide-table.json`'s body).
- Test: the `body.rs` unit tests and `tests/selection.rs`.

How it works:
- Table text in `Draw`:
  - `d.sep()` before the table;
  - cells of a row joined by `\t`, rows by `\n`, the header row first;
  - an empty cell adds nothing between its tabs.
- Each cell's runs get `scroller: Some(k)`, the table's index among the row's scrollers.
- Each run's `x` and `top` are in the table content's coordinates plus the table box's offset in the body.
- The selection fill is pushed into the table's `kids`, so it scrolls and clips with the cells.
- `offset_at` adds the scroller's current x offset before the lookup.

- [ ] **Step 1: Write the failing tests:**
  - `body.rs`:
    - `a_table_copies_cells_with_tabs_and_rows_on_lines`: `copy_text` of `t1` is `"a\tb\n1\t2"`.
    - `every_drawn_glyph_maps_to_its_own_char_of_the_copy_text` extended with tables.
  - `tests/selection.rs`:
    - `table_cells_copied_with_tabs`: drag from `t1@0` to the end of `t1`, then copy. The clipboard is `"a\tb\n1\t2"`.
    - `a_scrolled_wide_table_hit_tests_its_shifted_cells`: focus `t2`'s table, press `right` three times (the
      table scrolls), then double-click the first visible cell's text. The selected word is that cell's text, not
      the text that sat there before the scroll.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection` and `--test links` (`a_wide_table_scrolls_with_the_arrow_keys` still
  passes), and the parity goldens unblessed.
- [ ] **Step 5: Commit:** `desktop: a table selection copies its cells tab-separated`.

---

### Task 9: Thread pane: the paragraph text map and the row's underlay

No behaviour change: nothing draws the underlay yet.

**Files:**
- Modify: `clients/desktop/dilla-desktop-ui/src/text.rs`. Add `wrap_mono_ranges`, and make `wrap_mono` call it, so
  the drawn lines and the map share one break rule.
- Modify: `clients/desktop/dilla-desktop-ui/src/components/threads/thread_row.rs`:
  - `ThreadRow::underlay`;
  - the body box becomes `relative()`, with the underlay as its first, absolutely placed child, so it paints behind
    the lines.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs` (`TextMap::paragraph`).
- Test: the unit tests in `text.rs`, `thread_row.rs` and `selection.rs`.

**Interfaces:**
```rust
// dilla-desktop-ui text.rs
/// `wrap_mono`'s lines as char ranges of `text`: each the drawn chars (hanging spaces left out of the range, as
/// `wrap_mono` trims them), in order; a hard break ends a line and is not in any range.
pub fn wrap_mono_ranges(text: &str, columns: usize) -> Vec<std::ops::Range<usize>>;
// thread_row.rs
/// Draws `element` behind the body's lines, over the body's box (the selection fill, the geometry recorder and the
/// press handlers of the thread pane's selection). Ignored when the body is replaced (the editor).
pub fn underlay(mut self, element: impl IntoElement) -> Self;
/// The body's line height, for a caller that maps the paragraph (now `pub`).
pub fn body_line() -> f32;
/// The body's text size.
pub const BODY_SIZE: Pixels = text::SM;
// selection.rs
impl TextMap {
    /// The map of a plain paragraph as `text::paragraph` draws it: `text` is the copy text, and each wrapped line is one
    /// run at `top = k * lh`, `x = 0`, `advance = size * MONO_ADVANCE`.
    pub fn paragraph(text: &str, size: Pixels, lh: f32, width: f32) -> TextMap;
    /// The fill rects (body-local) of `range` on this map, for a caller that draws its own highlight (the pane).
    pub fn fill_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>>;
}
```

- [ ] **Step 1: Write the failing tests:**
  - `text.rs`:
    - `wrap_mono_ranges_rebuild_wrap_mono`: for a corpus (hard breaks, double spaces at a break, a word longer than
      the line, an empty line, emoji), `wrap_mono(t, c)` equals the ranges' substrings.
  - `selection.rs`:
    - `the_paragraph_map_matches_wrap_mono_lines`: for `t2`'s fixture body at the pane's `body_width(340.0)`, the
      runs' chars in order are the wrapped lines, and `text == body`.
    - `a_paragraph_hit_test_finds_the_second_line`.
    - `fill_rects_split_at_the_wrap`: a range across a wrap gives two rects.
  - `thread_row.rs`:
    - `an_underlay_sits_behind_the_body_lines`: draw a `ThreadRow` with an underlay in a test window. The underlay's
      `debug_bounds` equal the body box.
    - `a_replaced_body_draws_no_underlay`.
- [ ] **Step 2: Run them and see them fail:**
  - `cargo test -p dilla-desktop-ui --locked text`;
  - `cargo test -p dilla-desktop-ui --locked thread_row`;
  - `cargo test -p dilla-desktop --lib --locked screens::messages::selection`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `cargo test -p dilla-desktop --features automation --locked --test threads` (the parity goldens
  pass unblessed) and the `dilla-desktop-ui` tests: PASS.
- [ ] **Step 5: Commit:** `ui: a thread row maps its wrapped body and takes an underlay`.

---

### Task 10: Thread pane rows: one roving stop, the keyboard-only ring, the context menu with Copy text

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/threads/view.rs`:
  - `ThreadView` gains `row_focus: HashMap<String, FocusHandle>` and `active: Option<String>`;
  - `ThreadView::row` (:448) makes the hover wrapper focusable, named, keyed, ringed and right-clickable;
  - `render` puts `key_context("ThreadPaneLog")` on the pane's message area (root and replies, not the composer),
    with `latch_modality`.
- Modify: `clients/desktop/dilla-desktop/src/screens/threads/mod.rs`: `pub(crate) fn pane_entries`.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/ui.rs`: the pane's focus-in latch, via
  `latch_on_focus_in`.
- Create: `clients/desktop/parity/fixtures/threads/selection-pane.json` (above).
- Test: `clients/desktop/dilla-desktop/tests/selection.rs`; the unit tests in `threads/mod.rs`.

**Interfaces:**
```rust
// threads/mod.rs
/// The pane row's context menu entries (Decision D11): Copy text (when the row has text), then the toolbar's own
/// actions from `view::row_actions`, each running the same code as its IconButton (`edit_row`, `delete_row`,
/// `ask_moderate_remove`, mark unread).
pub(crate) fn pane_entries(item: &TimelineItem, ctx: &SlotCx, thread: Option<MessageId>) -> Vec<row_menu::Entry>;
/// The pane row's copy text: `view::thread_body` for an Ok row, the body for Pending and Failed, `None` for a note row.
pub(crate) fn pane_copy_text(item: &TimelineItem, ctx: &SlotCx, thread: Option<MessageId>) -> Option<String>;
/// The row's accessible name: "{name}, {time}: {body}" (the log's `spoken_row`, made `pub(crate)`).
// threads/view.rs
/// Up, Down, Home and End over the pane's rows (`timeline::arrow_target`), from the focused row.
fn pane_keys(&self, key: &str, order: Rc<Vec<String>>, ui: Entity<MessageUi>) -> impl Fn(&KeyDownEvent, &mut Window, &mut App);
```

How it works:
- **One roving tab stop.** The stop is `active`, else the newest reply, else the root. Each row is
  `track_focus(&handle.tab_stop(is_active))` with `a11y(Role::Article, name)`.
- Focusing a row makes it active, as the log does.
- The hover toolbar's IconButtons stay focusable after the row, so Tab from a row reaches them. Check them
  `.when(focused_in, ..)` as the log's toolbar does.
- **The ring:** `row.shadow(inset_ring())` only when `timeline::shows_ring(focused_in, ui.keyboard_focus)`. Record the
  row in `MessageUi.ringed` as the log does. There is no focus fill, because the pane has none today.
- **The menu.** `on_mouse_down(Right)` on the row calls `row_menu::open(ui, Pane::Thread(root), key, e.position,
  false)`. Shift+F10 or Menu in `pane_keys` opens it at the row's bounds. The row's children gain
  `row_menu::menu(ui, Pane::Thread(root), key, pane_entries(..), Some(&handle), cx)`.
- Copy text runs `selection::copy_and_announce(pane_copy_text(..))`.
- The collapsed row stays as it is: its own tab stop, with no menu.

- [ ] **Step 1: Write the failing tests:**
  - `threads/mod.rs`:
    - `pane_entries_start_with_copy_text_then_the_toolbar_actions`: own message: Copy text, Edit, Delete. Another's
      message, for a moderator: Copy text, Remove for everyone.
    - `a_note_row_offers_no_copy_text`.
  - `tests/selection.rs` (`threads/selection-pane`, the pane opened by clicking `thread-chip`):
    - `the_pane_is_one_tab_stop_and_the_arrows_move_between_its_rows`: Shift+Tab from the thread composer focuses
      exactly one pane row, `t2`. `up` focuses `t1`, and `up` again the root `m1`. One more Shift+Tab leaves the pane's
      rows; it never lands on `t1`.
    - `a_click_on_a_pane_row_draws_no_ring`: click `thread-row-t1`. The row is focused and `ringed` is `None`.
    - `arrowing_in_the_pane_draws_the_ring`: from that click, `down` gives `ringed == Some("t2")`.
    - `a_click_after_keyboard_use_clears_the_panes_ring`.
    - `copy_text_from_the_panes_menu_by_keyboard`: focus `t1` by keyboard, press `shift-f10`. `menu-item-copy-text`
      is shown; press `enter`. The clipboard is `"friday works for me, I will watch the macos run"`, the
      announcement is `"Copied"`, and `t1` has the focus again.
    - `a_right_click_on_a_pane_row_offers_copy_text_and_its_actions`: right-click `t2` (ada's own, the viewer).
      `menu-item-copy-text`, `menu-item-edit` and `menu-item-delete` are shown. Choosing Edit opens the inline editor
      in the pane, as the toolbar's Edit does.
    - `the_pane_rows_are_named_articles`: in the a11y tree, `t1` is an `Article` named
      `"Björn, <time>: friday works for me, I will watch the macos run"`.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection`, `--test threads` (goldens unblessed; the ring is keyboard-only, so no shot
  changes) and `--test a11y` (the tree lint and the tab-order test over every fixture, threads included): PASS.
- [ ] **Step 5: Commit:** `desktop: thread pane messages are one keyboard stop with a menu and Copy text`.

---

### Task 11: Thread pane selection and copy, confined to its pane

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/threads/view.rs`:
  - `ThreadView::row` gives each text row a `ThreadRow::underlay`;
  - `render` records the pane's `PaneGeom` and adds `selection::drag_tracker`, the copy action, Escape and the
    clearing rules.
- Modify: `clients/desktop/dilla-desktop/src/screens/messages/selection.rs`: the shared press handler, so the log and
  the pane start a selection with the same code.
- Modify: `clients/desktop/dilla-desktop/src/screens/timeline.rs`: the log's body box switches to that shared handler
  (no behaviour change).
- Test: `clients/desktop/dilla-desktop/tests/selection.rs`.

**Interfaces:**
```rust
// selection.rs
/// A left press at `p` on row `key` of `pane` (Decision D6/D7/D11): a new selection, or Shift extends one in the same
/// pane; a selection in the other pane is replaced (one per window). The log's body box and the pane's underlay call it.
pub fn press(ui: &Entity<MessageUi>, channel: ChannelId, pane: Pane, key: &str, e: &MouseDownEvent, cx: &mut App);
/// The selected text of `rows` (the pane's or the log's order, each with its author, time, day and copy text).
pub fn text_of(sel: &LogSelection, rows: &[(String, CopyRow<'_>)]) -> Option<String>;
/// The underlay of a pane row: the fill rects of `range` in the theme's selection colour, the `RowGeom` recorder, and
/// the press handler.
pub fn underlay(ui: &Entity<MessageUi>, channel: ChannelId, pane: Pane, key: &str, map: Rc<TextMap>,
                range: Option<Range<usize>>, fill: Hsla) -> AnyElement;
// threads/view.rs
/// The pane's selection text: root then replies, each `CopyRow { author: name_of, when: time_of, day, text:
/// pane_copy_text }`, note and collapsed rows left out.
fn pane_selection_text(&self, sel: &LogSelection, ctx: &SlotCx, cx: &App) -> Option<String>;
```

How it works:
- `pane = Pane::Thread(root)`. The map of each text row is `TextMap::paragraph(&body, BODY_SIZE, body_line(),
  body_width(pane_width))`, the same inputs `ThreadRow` draws with.
- The pane's `PaneGeom` uses the replies' box bounds and `ThreadView.scroll`. The root area's rows record their
  `RowGeom` with the same `pane`, so a drag runs from the root into the replies and back.
- **Clearing:**
  - a `Pane::Thread(r)` selection whose `r` is not the open thread (closed or switched) is dropped in `render`, and
    so is one whose endpoint key left the pane or whose row was edited;
  - the pane's message area gets `capture_any_mouse_down` (Left), which clears, exactly like the log's;
  - the log's capture also clears a pane selection, and the pane's clears a log selection (D11).
- **Copy:** `on_action(CopySelection)` on the `ThreadPaneLog` area, for a non-empty `Pane::Thread` selection, calls
  `copy_and_announce(pane_selection_text(..))`. Otherwise it propagates.
- **Escape:** `escape_clears(ui, Pane::Thread(root), ..)` in the area's `capture_key_down`.
- The thread composer is outside `ThreadPaneLog`, and its Input is deeper, so its Ctrl+C stays its own.
- **Confinement:** the drag tracker only ever calls `point_at(g, Pane::Thread(root), ..)`. Over the log, the pointer
  clamps to the pane's first or last row by y.

- [ ] **Step 1: Write the failing tests** (`tests/selection.rs`, `threads/selection-pane`, pane open):
  - `dragging_in_the_pane_selects_and_ctrl_c_copies`: drag from `t1@0` to `t1@6`, then `ctrl-c`. The clipboard is
    `"friday"` and the announcement is `"Copied"`.
  - `a_pane_selection_across_two_replies_has_author_and_time_heads`: drag from `t1@7` to `t2@5`, then copy. The
    clipboard is `"Björn, {t1}\nworks for me, I will watch the macos run\nAda, {t2}\ngreat"`.
  - `a_drag_from_the_root_into_the_replies_spans_both`.
  - `a_double_click_in_the_pane_selects_a_word`: a double-click on `t1@2` selects `0..6`.
  - `a_triple_click_in_the_pane_selects_the_wrapped_paragraph`: a triple-click on `t2`'s second drawn line selects
    `t2`'s whole body (one paragraph, no hard break).
  - `shift_click_extends_in_the_pane`.
  - `escape_clears_the_panes_selection_first`: select, then `escape`. The selection is `None` and the pane row keeps
    the focus.
  - `a_right_click_on_a_pane_selection_offers_copy`: `menu-item-copy` is shown. Choosing it copies the selection.
  - `a_drag_from_the_log_into_the_thread_pane_stays_in_the_log`: press at `m2@0` in the log and move into `t1`'s
    text. The selection's pane is `Log` and both endpoints are log keys. Copying gives log text only.
  - `a_drag_from_the_pane_into_the_log_stays_in_the_pane`: press at `t1@0`, move over `m3` in the log. Both endpoints
    are pane keys (`m1`, `t1` or `t2`).
  - `a_press_in_the_pane_clears_the_logs_selection`: select in the log, then click `t1`'s text. The log rows have no
    range and the selection's pane is `Thread`.
  - `closing_the_thread_clears_its_selection`: select in the pane, then close the pane (its close button). The
    selection is `None`, and Ctrl+C in the log writes nothing.
  - `ctrl_c_in_the_thread_composer_copies_its_own_text`: select in the pane, click the thread composer, type `xyz`,
    then `ctrl-a` and `ctrl-c`. The clipboard is `"xyz"`.
  - `the_panes_toolbar_buttons_still_act_and_start_no_selection`: hover `t2` and click `thread-edit-t2`. The editor
    opens and there is no selection. Click `thread-row-<collapsed>` in a fixture variant with a blocked reply: it
    shows the reply.
  - `a_pane_selection_alone_writes_no_clipboard`.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** Run `--test selection`, `--test threads`, `--test messages` and `--test links` (the log's
  behaviour is unchanged by the shared `press`), and `--test a11y`: PASS, no golden blessed.
- [ ] **Step 5: Commit:** `desktop: thread pane messages select and copy like the log's, within their pane`.

---

### Task 12: User docs and the README row

**Files:**
- Modify: `docs/user/desktop.md`:
  - "Everyday use", after the links bullet (:59-62): selecting text by drag, double-click (word), triple-click
    (line) and Shift+click; Ctrl+C / ⌘C; what a copy across messages looks like (D1); right-click or Shift+F10 for
    **Copy** and **Copy text**; that selecting alone copies nothing. The same works in the thread pane, and a selection
    stays in the pane it started in.
  - "Keyboard shortcuts" (:255): add Ctrl+C / ⌘C (copy the selected message text) and Shift+F10 / Menu on a message
    (its menu).
  - The screen-reader bullet (:334-337): a message's ring shows when the keyboard reaches it, and its menu has Copy
    text. A thread's messages are one Tab stop: Up, Down, Home and End move between them, and Shift+F10 opens a
    message's menu.
- Modify: `README.md` "What works today": a new row, `Message text selection (unreleased, 2026-12-07)`, in one
  paragraph in the house style.
- Re-shoot: `docs/user/screenshots/gpui-message-selection.png`, a selection across two messages with the context menu
  open. Use the parity driver's shot procedure used for the other `gpui-*.png`.

- [ ] **Step 1:** Write the docs: plain sentences, no crypto words.
- [ ] **Step 2:** Run `node scripts/check-ui-copy.mjs` (it lints the docs' UI names) and check the links.
- [ ] **Step 3: Commit:** `docs: selecting and copying message text`.

---

### Task 13: Final review, ci:local, push (controller)

- [ ] Opus reviews the whole diff against the Review Focus and the Decisions, and checks:
  - no `write_to_primary`;
  - no `log::`/`tracing::` of text;
  - the `Debug` impls;
  - the ring rule;
  - every existing click path, in the log and in the thread pane;
  - that no selection ever has endpoints in two panes.
- [ ] Run `df -h /home`, then `npm run ci:local -- --changed --keep-going --jobs 8`: green. Prune `target` afterwards.
- [ ] Push `feat/message-text-selection` and open one PR. The body:
  - lists the confirmed decisions (D1, D9, D11) and the others (D2-D8, D10) for Jonas to look over;
  - names the deliberate gaps: no PRIMARY selection, and no Ctrl+A in the log or the pane.
- [ ] After it merges and releases, tell the Homelab session to upgrade CT 144.
