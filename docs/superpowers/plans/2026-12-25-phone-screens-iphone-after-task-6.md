# What the iPhone changes after task 6 A (Android at 2f519c149, with the re-check of task 6 and the first commit of task 7 A)

The list (`clients/phone-core/design/catalogue.json`) is the whole answer for what a page says: `CatalogueEntry.read` is every stop
(`spoken`, what the boards draw, with the further states in their places) and `actions` is what a stop offers besides a tap. Compare with
`read` exactly, not with `spoken`. Every built page of sign-in, the components and joining has an order, K-4-sheets and the K-6 pages too.
**Where the actions are compared (N1).** A UI test sees no list of an element's custom actions, so `actions` needs a test inside the app's
own process, beside `Gallery/ScreenTests`: it opens each page, walks the accessibility elements and compares their
`accessibilityCustomActions`, names and order, with the list. `read` may stay with the UI test (`SweepUITests`), which must compare it in
place of `spoken` in the same change that adds the further states. Without the inner test the actions of messages, files and long presses are untested.
**An empty list means none (N7).** Five stops of the generated Swift have an empty list ("Message actions", "Attach …", "Emoji", "Delete this
message?", "Sound output"): what they offer on Android is `null` here. Treat no entry and an empty one alike: the element has no actions.

Seen on the iPhone's side: only its report. Nothing here was run on a Mac; the Swift files are generated and not compiled.

## Rules for the shared types and the message

1. **C1.** Up to `Sizes.messagePartsAsActions` (12) things to press in a message are actions of its one stop, after its own. With more, each is a stop of its own after the message's, in reading order, and the message keeps its own actions and "Who reacted". Parts: original, names, channels, links, hidden text, files with their buttons, preview, drawn reactions, "n more", "More emoji", thread. The same target twice counts once. "Who reacted" and the sheet's actions do not count.
2. **Order of the actions:** "Message actions", the sheet's own (Reply … Block {name}), the parts from the top down, with "Who reacted" after "More emoji" and before the thread. Your own name leads nowhere; a deleted original has no action. The action is "Retry", the drawn word stays "retry".
3. **I2.** Holding a reaction opens who reacted, and not the message's sheet as well.
4. **I3.** What a person has shown (a hidden text by its place, a blocked message, all reactions) is held by the conversation under the message's id (`OpenedParts`), and forgotten when they leave it. When the message is edited, its hidden texts are hidden again, as another text has other places in it; what was opened of a blocked message and of the reactions stays open.
5. **I4.** No type that holds a text, a draft, a name of a file or a preview prints more than its kind and lengths; what is typed into the search for emoji is such a text too. A name of a person, a channel, a server or a file is not printed either: the project logs no names. Kind, length and opaque id only.
6. **I5.** People and channels are opened by id. `Link` is made only by `Link.of`, and what opens is what is shown. It takes three kinds:
   - http or https in either case, then a host of ASCII letters, digits, dots and hyphens that begins with a letter or a digit (or an IPv6 address in brackets), then a port, a path, a query, a fragment. No user name or password in front of the host, no backslash.
   - The same without the scheme, where the host has a dot **and a letter**: then https is put in front. An address of numbers alone stays text: before Hebrew or Arabic letters it would be drawn turned round.
   - `mailto:` in either case and exactly one address: before the first `@` one or more of `A-Z a-z 0-9 . _ + -` (no `%`: a mail app decodes it, so `a%2Cb@host` would open with two recipients; the port and the host of a page take none either), after it a domain of `A-Z a-z 0-9 . -` whose first and last sign is a letter or a digit. No `?` (a query could attach a file), no comma, slash or second `@`; a dot is not needed. What opens is `mailto:` in small letters with the rest as it is; the host of it is the domain.

   Every other scheme stays plain text. Write the classes out (`[A-Za-z0-9]`) and do not ignore case for them: some engines then also take U+017F for s and U+212A for k.
   **Unseen signs** are refused anywhere in a link, as by `hostile` beside `safe_link` in `clients/desktop/dilla-desktop/src/screens/messages/markdown.rs`: controls, white space, every sign of the category Format (Cf: zero-width ones, joiners, U+00AD, U+2060, the signs that turn letters), U+2028, U+2029, U+034F, U+115F, U+1160, U+180E, U+206A to U+206F, U+2800, U+3164, U+FFA0, U+E0000 to U+E007F.
7. **I6.** A quote or a preview is an `Excerpt`: text, hidden or blocked. Hidden: "Hidden text". Blocked quote: "the original message is from someone you blocked", without the name. A row of a list (a channel, a DM, a thread) shows and says "Blocked message" there, also without the name. An `Excerpt` with text is made only from a message's body (`excerpt`), never from raw text: keep its initializer closed to other modules, so that nobody can put a hidden text there.
8. **I7.** Files, their buttons and the preview are said and done at the message's stop: "plan.pdf · Save", "up.mov · Retry", "Remove up.mov", "host · title · text".
9. **I8.** Every long press has a name and an action of the same name: "Channel actions", "Conversation actions", "Member actions", "Server actions".
10. **What others write.** Signs that turn letters round (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+206F) and controls but for a new line and a tab are never drawn or spoken; other signs that nobody sees stay in names, as on the desktop (N5), and the joiners in emoji and Persian must; a name or a text in a line of ours stands in its own isolate, and that isolate, not a search for the name, is what is bold in "Replying to …". File names go through the desktop's `safe_name` rule (`clients/desktop/dilla-client/src/features/attachments.rs`: the same signs and all controls taken out, `/` and `\` become `_`, no space at the ends, at most 255 bytes of UTF-8 cut at a whole sign, "file" when nothing is left) and are shortened in the middle, with their end in sight.
11. `FieldState.Open.canSend` is in the model, and the view-model ignores a Send without it (a second quick tap).
12. A toast that comes again while it leaves is a new showing, with its whole time; also when it comes again in the same moment in which it went, before the view saw it gone, and after a swipe.
13. On a phone lower than `Sizes.lowPhone` (700) a small sheet may take the whole height.
14. Shares are in the sizes now (swipes, emoji in text, value of a row, first of a group …), and "80 %" is `voice.volumeValue`.
15. `StageTileState.onStage` is gone; `UploadStep` has Reading and Preparing.
16. Pictures: the script should fail on two equal pictures of one look (`phone-shots-list.mjs --same`) and take long pages in parts (`_2.png`).
17. **Slow mode** no longer takes the place of the field. The notice "Slow mode is on. You can send again in 0:42." stands above it, the field keeps its text, the focus and the keyboard, and the person may write on. Only sending waits: `canSend` is false while `slowFor` is there, "Send" is off, and a Send that comes anyway is ignored. The notice is no live region (it changes every second). While a message is edited nothing waits and the notice is not there.

## Page by page

| Page | Says now | Shall say |
|---|---|---|
| ids | `:part=` header, home, call-bar, swipe, attachments, toast, steps, outputs, floating | headers, servers, callbar, swipes, cards, toasts, step, output, picture |
| K-1-navigation | four bars, 2 and 3 | two bars: 12; 2 and 3 |
| K-1 headers | without "5 members" | with it |
| K-1 servers | no "Close the server list"; grouped by instance | "Midgard Crew. Close the server list", three servers of one page |
| K-1 callbar | "Leave" | "Leave voice", "End the call" |
| K-1 banners | three lines, then banners | line, banners, then the two other lines |
| K-2-rows | preview in the hint | may stay so: the preview's own stop is Android's alone |
| K-2 categories | loot with a mention, planning, "0 of 2 shown", people without marks | the list; people with "sharing a screen", "muted", "deafened" |
| K-2 dms | other order, offline said | the list; state last, offline not said |
| K-2 members | other order, "bot · online · @rota" | the list, "Rota Bot · bot" |
| K-2 settings | Sync without its second line | with it |
| K-2 choices | On / Off in the stop | may stay: the phone's own state |
| K-2 fields | a password tells how many characters | "Password" and nothing more; no "Recovery key", "Paste" here |
| K-2 buttons | Try again, Continue, Not now; no "Already have an account? Sign in" | the list, with it and "Checking…" |
| K-2 chips | the "@Ada …" line as a message of Mira's with https; Gg, 2 reactions | the list |
| K-2 swipes | longer text, rows at rest | "packing list: rope, torches"; both rows held aside, as drawn |
| K-3-messages | begins with Björn's raid message | the board's two lines of Björn first |
| K-3-messages, blocked | names the person | hidden: "Blocked message — show", without the name and without an action; shown: "vex_44, 20:20 · Blocked message · …" |
| K-3 cards | messages around the cards, "+6" | the list's cards, "6 more"; loading is said |
| K-3 field | "failed (E-1042) · retry"; "Picture: map.jpg · 2.4 MB" | the file with its state, then "retry", then "Remove {file}"; no "Picture:" (no word for it yet) |
| K-3 field, slow mode | the notice alone | the notice, then "Attach a photo or file", "Message #general", "Send" (off): the list has them |
| K-3 attach | without the second line | "Attach · up to 10, 25 MB each" |
| K-3 emoji | own emoji by name only | the list; "No emoji found" when a search finds none |
| K-5-calls | "Muted", "Deafened" | "Unmute", "Undeafen", "Muted by a moderator" |
| K-5 people | Sam muted, Björn deafened, Lin idle | the list; all that lasts: "Finn · muted · sharing a screen" |
| K-5 stage | "live" together with "Starting…" or "Picture paused"; no way to the controls | "live" only when it is; "Show or hide the controls on the picture" |
| K-5 output | without "in use" | with it |
| K-5 picture | "…'s screen, live" for all | "Mira’s camera, live. Back to the room"; "Lin · screen · Starting…" |
| K-5 `:part=camera` | built | leave out: LATER in the list |

Android's alone, `null` for the iPhone in the list: "Sheet size · Half", the actions "Close" and "Expand" of a sheet, the preview's own stop.
