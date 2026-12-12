# Role display options in the role editor — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task by task.

**Goal:** A server admin can see and set a role's two display options in the role editor:
- "show separately in the member list" (`hoist`)
- "anyone can mention this role" (`mentionable`)

A role with "show separately" on gets its own section in the right-hand member list.

**Why:** Jonas created a VIP role, gave it to one user, and saw no VIP section in the member list (2026-12-12).
- The member list groups only hoisted roles (`dilla-client/src/features/members.rs:386`).
- "New role" creates roles with `hoist: false` (`screens/members/roles.rs:453`).
- The only control for the option is the role row's right-click menu (`roles.rs` `RolesView::menu`), which nothing on screen points to.
- The role editor draws only the name, colour and permissions. The strings `roles.editor.hoist`, `roles.editor.mentionable` and `roles.editor.mentionableHint` exist in `clients/desktop/strings/roles.ts`, but nothing draws them; the web client's editor showed them.

**Architecture:**
- **Component:** `RoleEditor` (`clients/desktop/dilla-desktop-ui/src/components/members/role_editor.rs`) gains an options block of two checkboxes, between the colour and the permissions.
- **Saving:** `screens/members/roles.rs` wires each toggle through the same save path the context menu's `"hoist"` and `"mentionable"` entries use (`on_menu` → `RolePatch { hoist | mentionable, .. }` → `Save` queue, with an optimistic override).
- **Context menu:** keeps its entries.

**Tech stack:** Rust, GPUI, `dilla-desktop-ui` components.

## Global Constraints

- **No new strings.** Use `roles.editor.hoist`, `roles.editor.mentionable` and `roles.editor.mentionableHint` exactly. If the desktop `strings.rs` lacks a key, add it from `roles.ts` verbatim.
- **No `px(<digit>)` in `screens/`.** Use the existing theme spacing tokens.
- **When the options don't show or are read-only:**
  - The options block is absent for @everyone.
  - It is read-only (shown, not changeable) when `RolesView` says the role is locked or I lack manage_roles.
- **Keyboard and screen reader:** each checkbox is one Tab stop, Space toggles it, and it has a checkbox role with its checked state for screen readers. Its label is the string, and the hint is its description.
- **Same behaviour as the menu:**
  - An editor toggle and a menu toggle share one code path, so the ordering of a fast run of toggles stays as it is (the `Save` queue).
  - A failed save reverts the box and shows the existing error status.
- **Privacy:** no logging of role names or ids.
- **Wire stays 7.** No server change: the role-update route already takes `hoist` and `mentionable`.
- **Cargo:** run one command at a time, with `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg`. Never `cargo clean`. Run `npm run target:cap` after the task.

## Review Focus

- A non-owner admin editing a role above their own top role: the options show read-only, as the menu is hidden for locked roles.
- Toggling "show separately" while the member list is open: the role's section appears or disappears without a restart.
- Toggling the box in the editor, then the same option in the right-click menu: both show the same state.

---

### Task 1: Display options in the role editor

**Files:**
- Modify: `clients/desktop/dilla-desktop-ui/src/components/members/role_editor.rs`: an options block with `RoleEditor::options(hoist: bool, mentionable: bool, editable: bool)` and `RoleEditor::on_option(f: impl Fn(&str /* "hoist" | "mentionable" */, bool, &mut Window, &mut App) + 'static)`.
- Modify: `clients/desktop/dilla-desktop/src/screens/members/roles.rs`:
  - pass the role's current (optimistic) `hoist` and `mentionable`;
  - route `on_option` through the menu's save path, so the menu and the editor share one function;
  - add focus handles and automation probes for the two boxes (`role-opt-hoist`, `role-opt-mentionable`).
- Modify: `clients/desktop/dilla-desktop/src/strings.rs`, only if a key is missing.
- Test: the existing roles tests module in `dilla-desktop` (lib), plus a gpui automation test in the existing members or roles test file.
- Modify: `docs/user/desktop.md`, in the roles section. Say a role's editor has "Show separately in the member list" (its own section in the member list) and "Anyone can mention this role". Keep the line saying the right-click menu has them too, if the guide mentions the menu.
- Create: `docs/releases/desktop/0.2.0-alpha.34.md`, notes in the voice of `0.2.0-alpha.33.md`. Bullet: **Roles can show separately.** A role's editor now has "show separately in the member list" and "anyone can mention this role"; turn the first on and the role gets its own section in the member list. End with `Wire: 7`. (The version bump itself comes with the next batch's release task.)

**Tests (write them first, show them RED):**
- `editor_shows_display_options_for_a_role`: a non-@everyone role I can manage. The editor has both boxes, enabled, with checked states matching the role.
- `editor_hides_display_options_for_everyone`: @everyone has no options block.
- `editor_display_options_are_read_only_when_locked`: a role above my top role shows both boxes disabled.
- `toggling_hoist_in_the_editor_saves_a_hoist_patch`: the toggle enqueues exactly one `RolePatch { hoist: Some(true), others None }`. Use the existing fake roles handle or the save-queue seam the menu tests use.
- gpui automation, `a_role_shown_separately_gets_its_own_member_list_section`: on a fixture where a member holds a non-hoisted role, the member list has no section for that role. Toggle `role-opt-hoist` in the editor, and the member list shows a section headed by the role with that member in it.

**Verify:**
- `cargo test -p dilla-desktop --lib roles`
- the new automation test with `--features automation`
- `cargo test -p dilla-desktop-ui --lib role_editor`, if the component has tests
- clippy `-D warnings` on both crates, including `--features automation --tests`
- `cargo fmt --check`
- `npm run check:release-notes`

**Commit:** `desktop: a role's editor sets its display options (show separately, mentionable)`.

### Task 2: Keyboard settings: the switch goes to the top

Jonas, 2026-12-12: "settings -> keyboard. move toggle to the top".

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/user_settings/keyboard.rs`. The page reads header, then "Shortcuts work in other apps" (`global_switch`), then the shortcut table, then the refusal prompt, which stays right under the table it speaks about.
  - Spacing: the switch takes the gap the table had under the header, and the table sits `SECTION_GAP` below the switch, using the existing constants.
  - Tab order follows the visual order: the switch first, then the table's rows.
  - Update the module doc ("Under the table, one switch" becomes "Above the table").
- Modify: `docs/user/desktop.md`, only if a line places the switch under or below the table.
- Release notes: add one bullet to `docs/releases/desktop/0.2.0-alpha.34.md` (created in Task 1): "**Keyboard settings:** the "Shortcuts work in other apps" switch now sits at the top of the page."

**Test (write it first, show it RED):** a gpui test in the existing `keyboard.rs` tests module, `the_global_switch_sits_above_the_shortcut_table`. The switch's drawn top is above the first shortcut row's top (use the existing automation probes or bounds), and the switch comes before the first row in Tab order.

**Verify:**
- `cargo test -p dilla-desktop --lib keyboard`
- clippy `-D warnings`
- `cargo fmt --check`

**Commit:** `desktop: Settings -> Keyboard shows its switch above the shortcut table`.
