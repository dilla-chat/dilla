# iPhone, conversation (b2): the sheets over a conversation, and the review of (b1) — report

## Open list

- **M3:** `check-phone-sources.test.mjs` "both phones change the same colours for more contrast, under the same names" is red (Android's `Sizes.icSpeakingRing`). It is not mine and is taken with part B's voice screens.
- The connected keyboard is part (e).

## Review of 1432d2a01

- **I1:** given-back words at the field's opening.
  - The cause: the init took them in and counted their number. The first `shows` then saw no typing yet, and the state's empty text replaced them.
  - Now the first `shows` takes them in and tells an `edit`. Taking them in counts as typed, so a state that has not heard of them takes nothing away.
  - Tests: model whatWasGivenBackAsTheFieldOpensStaysAndIsTold; hosted whatWasGivenBackAsThePageOpensIsThere.
- **M1:** a change whose message is removed.
  - The field's side: when `editing` ends without a new `writing` number, the field takes the state's text, like another number. So the change's words never stay behind to be sent as a new message.
  - Model test: aChangeThatEndsWithoutAnotherNumberLeavesNoWordsToSend, for `open` and for `failed`.
  - The row with "copy the text" and "discard" is part (f). iOS has no change rows yet.
- **M2:** a selection is rounded to whole characters before it is counted: the start back, the end and a cursor forward.
  - The rounded cursor is put back into the text view, also when nothing is told.
  - Tests: model aSelectionIsRoundedToWholeCharacters; hosted aCursorWithinAnEmojiStandsBehindIt.
  - The hosted test calls the delegate as a finger does. Setting `selectedRange` in code tells no delegate.
- **M3:** see the open list above.

## (b2): what changed

- `ConversationState.sheet: ConversationSheet?`, with three cases:
  - `attach(cameraIsOpen:)`;
  - `tooLarge(file, name, size, smaller?)`;
  - `pickEmoji(id, EmojiState)`.
- `AttachFrom` and the actions `closeSheet`, `attach(AttachFrom)`, `openSettings`, `sendSmaller(file:)` and `ofEmoji(EmojiAction)`.
- `FileCard.upload(…, isCleaned:)`. "The place it was taken and other hidden details are removed." shows only when it is true of every picture, and it is never cut.
- The page draws its sheet with `withSheet`.
  - Under a sheet the field keeps its words and takes no letters.
  - A pick-emoji sheet for a message that takes no reaction any more is not drawn, as on Android.
- **Attach:** a refused camera reads "Camera · The camera is blocked… · blocked · open Settings", and its row sends `openSettings`. `SheetAction.hint` is drawn in the side's place and said after the detail.
- **Too large:** "Send a smaller version · about 18 MB" and "Don’t send it". Without `smaller`, only "Don’t send it".
- **Over a conversation, the title of a sheet also has "Close" as an action**, as the list has for every conversation sheet. Home's sheets have none in the list and none on the phone.
- **The pick-emoji sheet can grow:**
  - A finger on the handle pulls it up to the full height and down again. The size never changes while the grid scrolls.
  - A reader has "Sheet size · Half" with "Expand", or "Full" with "Collapse", right after the title.
  - With less motion the other size is there at once.
  - Only this sheet grows (`canGrow`): the same picker on the components page has no such stop in the list.
- Fixture pages: DM:start=attach, E-1.3, E-2.1, E-2.2, E-2.3 and 44-2.1, taken off the list still to come.
  - A page with a sheet keeps it whatever is pressed in it (see below).
  - The hosted tests use `onConversation`, where pressing closes the sheet.

## Found by the sweeps, not by a plant

- **"Gone after a pull" on the sheet pages.** The sweep drags fast, holds, and lifts. On E-2.2 its finger started on "Send a smaller version" and lifted about 70 pt below. A system button takes that for a tap, and `sendSmaller` closed the sheet.
  - I proved it by keeping the sheet for `sendSmaller` alone: the sweep passed.
  - The sheet's pull never takes a touch that starts on a button. A guard on "moved" changed nothing, and I took it out again, with an unproven reset of the pull.
  - Like Home and Dms, the sheet pages now keep their sheet, for every action.
- **The sweep's scrolling of the emoji grid grew the sheet.** Now only a finger on the handle changes the size. This was the "grows by any drag" fault, seen red by the sweep before the fix; no hosted test catches it.
- **The size stop** first lay over the search field ("covered"), then was too small for a finger ("Hit area is too small"). It is now a touch target high, from the handle's lower edge up.
- **The tray's sentence was cut** on E-2.1 at the largest letters and on the small phone. It now takes the lines it needs.
- **On low screens (568 and 640 high) one text of the tray was still cut** (CutTextTests). The tray now keeps its whole height, as the closed field's notice does, and the messages above give way. Part (e) 8 orders what gives way. If it wants the tray to scroll instead, that comes with (e).

## Green on the last build

- Hosted (ScreenTests): 290 tests, 1 known issue. This includes 6 new SheetsOverAConversationTests and 9 WritingTests.
- Sweeps: all four of conversation (with the six new pages), components and home.
- Touch: 24.
- ScreenModels: 102.
- check-phone-sources: 269 files, 0 findings. Its tests: 20 green, plus the 1 known red (M3). check-private-refs: none.
- Not run again: the sweep's self-tests. They are unchanged; the sweep was changed only for a temporary print, which is reverted.

## Seen red by a planted fault (reverted before the commit)

| Fault | Red |
|---|---|
| I1: the init takes given-back words in | model whatWasGivenBackAsTheFieldOpensStaysAndIsTold; hosted whatWasGivenBackAsThePageOpensIsThere |
| I1: taking them in is not typing | model whatWasGivenBackAsTheFieldOpensStaysAndIsTold |
| M1: a change that ends keeps its words | model aChangeThatEndsWithoutAnotherNumberLeavesNoWordsToSend |
| M2: no rounding | model aSelectionIsRoundedToWholeCharacters; hosted aCursorWithinAnEmojiStandsBehindIt |
| Letters get in under a sheet | hosted underASheetTheFieldKeepsItsWordsAndTakesNoLetters |
| The camera is never blocked | hosted aRefusedCameraLeadsToTheSettings |
| The row's hint is not said | hosted aRefusedCameraLeadsToTheSettings |
| Never a smaller one | hosted aFileTooLargeOffersASmallerOneOnlyWhereOneCanBeMade |
| Emoji sheet drawn for a message without reactions | hosted theEmojiOfAMessageThatTakesNoReactionAreNotDrawn |
| No size stop | hosted aReaderMakesTheEmojiSheetFullAndHalfAgain |
| The size change moves under less motion | hosted aReaderMakesTheEmojiSheetFullAndHalfAgain |
| The size changes by any drag | no hosted test. The E-1.3 sweep, with this exact code before the fix |
| "Cleaned" said where a picture is not | hosted whereAPictureMayStillTellWhereItWasTakenNothingSaysOtherwise |

## Never checked

- A real finger pulling the emoji sheet up and down. The sweep's synthetic drags start in the list, not on the handle.
- The system's photo picker, camera and file picker behind `attach`: the view-model's part.
- Opening the pick-emoji sheet from a message ("more emoji"): the message sheets are not on iOS yet.
- VoiceOver by ear, iOS 18–25, a real phone.

## Against the contract or Android

- On Android every half sheet can grow. Here only the one the list shows with a size stop can, the conversation's emoji sheet. The design wins.
- A system button fires when a drag lifts close to it. That is how the platform works, and I changed nothing about it.

## After the review of 76de5eb76

- **I1, the cleaned line:** `FileCard.upload` has `details: HiddenDetails` in place of `isCleaned`, with no default: `notAPhotoOrVideo`, `notKnownYet`, `kept` or `removed`. The line stands only where every photo and video that will be sent is known to be `removed`, whether it has a preview or not. One that is too large is never sent and is not counted: the design reads the line on E-2.1 beside the too-large video, and the coordinator kept that rule.
  - Model: `HiddenDetailsTests`, red with the old rule planted (only uploads with a preview counted): the video without a preview and the photo whose preview had not come.
  - Hosted: `whereAPictureMayStillTellWhereItWasTakenNothingSaysOtherwise` also puts an uncleaned video, and a photo without a preview, beside the cleaned ones.
  - Unused words came with the merge (`e3_hidden_details.*`, "may still carry…", "details kept"). No page uses them yet.
- **Minor, which actions close a sheet:** `SheetsCloseTests` holds it on `onConversation`: closeSheet, attach (all three), openSettings, sendSmaller and choosing an emoji close it; search and the tab keep the picker; another conversation's action changes nothing; and the gallery page keeps its sheet. It was red with sendSmaller planted to keep the sheet.
- The merge of feat/phone-screens at f9cafb6b3 (8f47aef20): the conflict in check-phone-sources.test.mjs was two new tests side by side, and both are kept.
- Green on this build: hosted 290 (1 known issue), all four sweeps of conversation, components and home, touch 24, models 104, check-phone-sources 0 findings, private refs clean.
