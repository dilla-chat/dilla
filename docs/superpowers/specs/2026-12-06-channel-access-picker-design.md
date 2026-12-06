# The channel access picker

Status: draft for Jonas's review, 2026-12-06.

## Intent

Jonas: "Its still unclear who has access." It's unclear in two moments: when **setting up** a channel and when
**checking it later**.

Today, a channel's edit view shows:
- a "private channel" switch;
- a list titled "Who has settings here", where each entry opens an Allow / Default / Deny grid over every permission.

To learn who can see a channel, you have to combine `@everyone`, every role's bits, every override, and the owner and
administrator rules in your head.

## Decision (Jonas, 2026-12-06)

**A Discord-style access picker** replaces the override list as the way to decide who can see a channel.

## Approaches considered

1. **A "Who can see" box that lists the people, grouped by reason, with a live preview.** Not chosen.
2. **A one-line summary.** Not chosen, because it can't answer "who exactly".
3. **An access picker (chosen).** Access is a set of chips you add and remove. It's the clearest way to set a channel
   up, and the chips make the current state readable at a glance.

## Design

### The picker

It sits at the top of the channel's Permissions section, in the edit view and in the create-channel dialog.

```
Who can access #dev
  [Owner and admins · always]  [crew · 4 ×]  [Kim ×]   [+ Add role or person]
```

- **Everyone.** A public channel shows a single `[Everyone · 23 ×]` chip.
  - Removing it makes the channel private. This replaces the "private channel" switch.
  - Adding Everyone back makes it public again. The confirm dialogs the switch uses today stay.
- **Roles and people.** In a private channel, each chip is a role or a person who can see it. A role chip shows how
  many members hold the role *(my call: a count, so the chip answers "who" roughly without a list)*. Hovering or
  focusing a role chip lists up to 10 member names, then "and N more".
- **Fixed chip.** `Owner and admins · always` is muted and can't be removed. They always see every channel, and the chip
  says so.
- **The Add menu.** It is one search over roles and members. Roles come first.
- **Saving.** Under the hood, the picker writes the same overwrites the server already enforces:
  - private means `@everyone` denies `view_channel`;
  - each chip is a `view_channel` allow, on a role or member overwrite.

  No server rule changes.

### Exceptions

Some public channels have a role denied: "everyone except muted". The picker shows those as a second row, only when
there are any, or when "Add exception" is used:

```
  [Everyone · 23]   Except: [muted · 2 ×]  [+ Add exception]
```

*(my call: so the picker can show every state a channel can be in today, and nothing is hidden.)*

### Rules that keep the picker honest (my calls, after the builder check)

1. **Counts are real.** A chip's count, and its hover list, come from the client's resolver (`resolve::channel`), not
   from the raw overwrite. They count the people who actually see the channel through that chip. If some of a chip's
   members can't see the channel, because a server-wide role denies it, a higher role denies it, or the member is
   denied, the chip says "crew · 4, 1 can't see" and the hover names them with the reason.
2. **No state is lost.**
   - The Except row takes **roles and people**, in public and in private channels.
   - In a public channel, the access row can also hold roles or people beside Everyone. Those are allows that cancel a
     lower deny.
   - Every `view_channel` overwrite that can exist today has a place.
3. **Draft, then Save.** Chip changes are a draft until the edit view's existing Save. Save writes adds before removes,
   so a manager without Owner or Administrator rights never trips `E_WOULD_HIDE`. If saving would still hide the
   channel from the manager, the picker says so before Save. The create dialog sends one request as today, and gains
   people as well as roles; the server already accepts members at create.
4. **Locked chips.** A chip for a role or member at or above the manager's highest role is shown locked, with no remove,
   and a hover saying why.
5. **Removing a chip** clears only `view_channel` on that overwrite. The overwrite is deleted only when no bits are left,
   so Advanced settings survive.
6. **The AFK channel** shows a fixed `Everyone · always` and no Add, because it accepts no overwrites.

### The rest of the permissions

- The Allow / Default / Deny grid moves under a collapsed **Advanced permissions** heading, unchanged except for one
  thing: **the "View channel" row leaves the grid**. Only the picker sets it, so the two never disagree.
- "Who has settings here" becomes the Advanced section's list, renamed **Custom permissions**.

### Checking later

The picker *is* the check: open a channel's edit view and the chips show who can access it now. The channel list keeps
its `PRIVATE` tag.

### Copy and WCAG

- The strings live in `packages/web/src/strings/chperm.ts`. They need the heading, the chip labels, "always", "Except",
  "Add role or person", "Add exception", the hover list, and the Advanced heading.
- No crypto words. The existing hint ("The host still knows who is in it") stays under the picker when the channel is
  private.
- **Accessibility:**
  - The chips are a list. Each chip is a button named "crew, 4 members, remove".
  - The fixed chip has no remove action and says "always".
  - Add is a combobox.
  - Every add or remove is announced ("crew can now see #dev").
- **Keyboard:** Tab moves through the chips, Delete or Backspace on a chip removes it, and Enter on Add opens the
  search.

## Non-goals

- New permission rules, category inheritance, or a server-side preview.
- A full people list. Jonas chose the picker over the list.
- Changing what the owner or administrators can see.

## Left to the builder

- The chip layout and wrapping, following the existing Signal design tokens.
- How the hover list gets role members (the client already holds role assignments).
- Migrating fixtures and goldens: the channel-permissions references are re-shot.

## Tests

- **Turning a public channel private:**
  - removing Everyone makes it private;
  - adding crew gives an allow overwrite;
  - adding Kim gives a member allow;
  - the server's `/members` list matches the chips.
- **Exceptions:** an existing deny shows under Except, and removing it deletes the overwrite.
- **The grid:** the "View channel" row is gone from the Advanced grid, and the other bits still work.
- **The create dialog:** the same picker creates a private channel in one step.
- **Accessibility and goldens:** keyboard and accessible names; goldens for public, private, the exceptions row, and the
  create dialog.
