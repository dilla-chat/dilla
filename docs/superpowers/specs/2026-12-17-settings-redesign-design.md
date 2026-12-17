# Settings redesign: design

**Status:** approved by Jonas 2026-12-17 (his answers below), ready to plan.
**Design:** Claude Design's return, in `docs/design/settings-redesign/`. It is the authority for layout, copy and
behaviour:
- README.md: decisions, nav tree, row grammar, save model, migration table, copy, dialogs, search, roles accordions,
  states;
- METRICS.md: every measurement;
- prototypes/*.html and shots/*.png.
**Brief it answers:** `docs/design/settings-handoff/README.md`, a snapshot of alpha.42.

## Why

Jonas, 2026-12-17: "make the settings much better and maybe rearrange some". Settings grew to 25 sections in one flat
list, with four save models, mixed controls, hidden right-click-only actions, settings split across sections, and no
search inside the frame.

## Jonas's decisions (2026-12-17)

These answer the return's section 11.
1. **Two lists + switch.** The side column shows You or one server, switched by "You | {Server}" at the top. The gear
   and Ctrl+, open on You; the server menu opens on that server.
2. **Profile uses the Save bar.** Its 700 ms autosave goes away.
3. **"No effect yet" permissions stay switchable**, tagged, as designed.
4. **Theme row removed.**
5. **AFK timeout and Music do NOT save at once.** Jonas unchecked that call.
   - Ruling: Overview's Inactive timeout stays part of the Overview draft (Save bar), and Music's rows share one section
     draft (Save bar).
   - This replaces the return's section 4 rows for Overview and Music. Every other choice saves at once.
6. **Wide column is 920 px.**
7. Return's open decision 5, resolved from the code: Ctrl+/ opens the same search palette as Ctrl+K
   (`screens/search/keys.rs:18`), not search in the open conversation.
   - Ruling: the Keyboard row is "Open search (alternate key)" with Ctrl+/, beside "Open search" with Ctrl+K. Do not
     use the return's "Search in the open conversation".

## Goals

- Build the return as specified: nav tree (§2), frame and one row family (§3), save model (§4, as amended above),
  migration table (§5) including search anchors, copy (§6), destructive rules and dialogs (§7), in-frame search
  (§8), roles accordions (§8b), and states (§9).
- Keep every constraint from the brief: keyboard-first with roving nav, focus rings, screen-reader names, word-start
  search, Signal tokens only, encryption silent except recovery key/devices/sign-in/safety numbers, WCAG 2.2 AA,
  and the dirty-draft guard.

## Non-goals (as the return §10)

Drag reorder of roles, an emoji picker for the role panel's reaction, a redesign of the channel-edit access picker,
a light theme, a phone layout, per-channel notification overrides in Settings.

## Anti-goals

- No setting may lose its value in the move.
- No row may lose its keyboard path or accessible name.
- No E2EE or secret text may enter the search index.
- The design is not ported as HTML or CSS. It is built with the client's own GPUI components.

## Approach

Sequencing: frame and grammar first, then sections in waves.
- **Alternative:** a big-bang rewrite of all 25 sections in one go. Rejected because it can't be reviewed.
- **Alternative:** restyling only, keeping the structure. Rejected because Jonas chose the two lists.

Waves:
1. Frame: audience switch, grouped roving nav, in-frame search with result ring, draft bar, row and state
   components, and a per-row Saved status.
2. You sections.
3. Server sections, including the roles accordions.
4. Copy, anchors, goldens, docs and screenshots.

## Release

This ships after alpha.42, in the next desktop alpha, with the PR held until alpha.42 is published. It is client
only, with no wire change.
