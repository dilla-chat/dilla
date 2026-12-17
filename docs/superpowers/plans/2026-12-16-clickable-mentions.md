# Clickable people in messages — plan

> For agentic workers: REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.

**Goal:** an `@person` mention in a message, and a message's author name and avatar, open that person's profile card,
by pointer or keyboard.

**Why:** Jonas (2026-12-16): "mentions should be clickable?". Today only `#channel` pills take a press
(`screens/messages/links.rs` `hrefs`, `channel_href`); `@person` pills and authors do nothing, while the profile card
(`screens/members/mod.rs` `open_card`, ProfileCard.tsx rules) opens only from the member list and voice tiles. Discord
opens a profile popover from both.

**Spec:** this plan. The card itself, its placement (right of the pointer by 14 px, else left; 24 px above; 8 px from
the edges), focus handling (focus into the card, back to the opener on close) and its actions are the existing
member-list card, unchanged.

## Global Constraints

- The card opened from a message is the same `ProfileCard` with the same actions and rules as the member list's, for the
  channel's community (a DM: the DM's person, with the actions a DM card has today, or the community-less card).
- A mention of a person who is not a member, or an unknown/removed user, is not pressable (it stays plain pill text).
- `@everyone`, `@here` and role mentions are not pressable (unchanged).
- A mention inside a hidden spoiler takes no press and no tab stop (same rule as links in `hrefs`).
- Keyboard: a pressable mention is a tab stop in reading order with links and `#channel` pills; Enter or Space opens the
  card (placed by `key_anchor` beside the pill); Escape closes it and gives focus back to the pill. Author name: the
  same, one stop per message group header.
- Pointer: the pill and author name show the pointer cursor and the link hover style already used for `#channel` pills.
- Accessibility label for a pressable mention: the person's name, then "open profile" (new string key).
- Never log a user id or name.

## Task 1: Mentions and authors open the profile card

**Files:** `clients/desktop/dilla-desktop/src/screens/messages/{links.rs,body.rs,mentions.rs,ui.rs}` and the message
group header code that draws the author name/avatar; `clients/desktop/dilla-desktop/src/screens/members/mod.rs` (expose
an `open_card_for(window, community, user, at, opener, cx)` that the messages screen can call); the thread pane's rows
(`screens/threads/view.rs` pills) get the same press; `strings.rs`; tests.

- [ ] A failing automation test: clicking an `@person` pill in the log opens that person's card; Escape closes it and
  focus returns to the pill. Same for the author name. Same in the thread pane.
- [ ] A failing automation test: Tab reaches the mention after a preceding link, Enter opens the card.
- [ ] A unit test: `@everyone`, a role mention, an unknown user and a mention inside a hidden spoiler are not pressable.
- [ ] Implement; reuse the `#channel` pill's press/tab-stop path (`hrefs` grows a person href, or a parallel list).
- [ ] Commit: "desktop: people in messages open their profile card".

Verification: the new and existing messages/links/threads automation tests, desktop lib, parity `screen` tests,
clippy `--all-targets -D warnings`, rustfmt on changed files.
