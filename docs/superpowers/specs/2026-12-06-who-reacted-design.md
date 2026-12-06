# Who reacted

Status: approved by Jonas, 2026-12-06 ("Hover only"). This is a small change.

## Intent

Today a reaction pill shows only an emoji, a count, and whether you reacted. You can't see who reacted. Discord shows
the names on hover.

## Design

- **The tooltip.** Hovering a reaction pill, or focusing it with the keyboard, shows a tooltip:
  - "Mira reacted with 👍"
  - "Mira and Ana reacted with 👍"
  - "Mira, Ana and 3 others reacted with 👍"

  "You" comes first when you reacted. A tooltip lists at most 3 names. Names are display names, resolved as everywhere
  else in the app.
- **Where the names come from.** The names come from the reaction rows the app has already decrypted: each reaction's
  authenticated sender. Nothing new is sent to or asked of the server.
- **The data.** The core's reaction summary, and the client's `Reaction`, gain the reactors' user ids, newest first and
  capped at what the tooltip needs plus the total count. `Debug` keeps printing lengths only, because this is message
  content.
- **WCAG.** The pill's accessible name becomes "👍, 5 reactions, Mira, Ana and 3 others".
- **Copy.** The strings live in `packages/web/src/strings/` and use the plural rules the strings already use.

## Approaches

Three options were weighed:
- a hover tooltip only (chosen);
- a tooltip plus a "Who reacted" list in the message menu;
- the list only.

Jonas chose the tooltip only.

## Non-goals

- A full list of everyone who reacted.
- Reaction notifications.

## Tests

- The core summary carries the reactors, and the cap holds.
- The tooltip text covers 1, 2, 3 and more than 3 reactors, with "You" first.
- The accessible name is as given above.
- A golden of the tooltip.
