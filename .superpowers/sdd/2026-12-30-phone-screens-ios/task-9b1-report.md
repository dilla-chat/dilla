# iPhone, conversation (b1): the field has the words — report

**Not forgotten:** `check-phone-sources.test.mjs` "both phones change the same colours for more contrast, under the same names" is still red (Android's `Sizes.icSpeakingRing`). It is not mine and is taken with part B's voice screens.

Part (b) is split in two. This is (b1), the field itself. (b2) is the sheets: attach, too large, pick an emoji, send smaller, `ofEmoji`. The connected keyboard stays with (e).

## What changed

- `Writing` (ScreenModels): the field's words, cursor and selection. It has no view and no clock: a test can drive it.
  - Until the first letter it shows the state's text. After that, only another `writing` number writes over it, with the cursor at the end.
  - Each letter goes out as `edit(Written)`, with the cursor in code points (nil while a word is marked or text is selected).
  - Send empties the field at once, except for a change. Two quick taps send once.
  - A pick follows Android's rules: from the sign to the cursor, no doubled space. A second tap, or a list that comes late, takes no other name.
  - `returned` goes before the words, oldest first, joined by an empty line, once per number, with the cursor kept. It waits while a word is marked and while a change is open.
- `FieldText` and `WritingField` (DillaUI): a `UITextView` in place of the SwiftUI `TextField`.
  - The design's exact line height comes from a paragraph style.
  - The field grows to 5 lines (3 at the largest letters), then scrolls.
  - While a change is saved it takes no letters. Whatever gets in anyway is put back.
- The strip for `Editing`:
  - `.open`: "Editing your message";
  - `.saving`: the same, with Cancel off;
  - `.failed(code)`: "Your change was not saved (E_…)." with Send on.
  - It stays one element, and a change of its words is told.
- "N to pick from" is told once for each list, not again as the list gets shorter.
- A channel suggestion shows `about` as a second, quiet line. A reader hears "#name · about".
- New types:
  - `Suggestion.channel(id:name:about:)` and `.ofEmoji(_, typed:)`;
  - `Editing`, `Returned`, `Written`;
  - `OpenField.writing/returned/filesAreFull/mostFiles`;
  - `FieldAction.edit/send/pick(…, Written)`, `cancel(writing:)`.
- `Color.forTheSystem` is now internal, so the new field can use it.

## Green on the last build

- Hosted (ScreenTests): 282 tests, 1 known issue. This includes 7 new WritingTests; the 100 tests of Component, List, Conversation, Dms and OthersNames were unchanged.
- Sweeps: all four of conversation, components and home.
- Touch (TouchUITests, WalkUITests): 24.
- ScreenModels: 99, 17 of them new in WritingTests.
- check-phone-sources: 268 files, 0 findings. check-phone-sources.test.mjs: 20 green, plus the 1 known red above. check-private-refs: none.
- Not run again: the sweep's self-tests. Nothing in them changed.

## Found by the sweeps, not by a plant

At the largest letters, a page where loose lines are allowed (`hasLooseLines`) lets a text take the font's own height when that is more than the design's. The hint did that, but the text view kept the design's line. So the hint stood out of the field, and the sweeps said "covered: Message #general under Message" on 30 pages. The text view now takes the same line as `LineBox`. Both sweeps are green with it.

## Seen red by a planted fault (reverted before the commit)

| Fault | Red |
|---|---|
| The state writes over typed words | model untilTheFirstLetterTheFieldShowsTheState, whatComesBack…; hosted eachLetterGoesOutAndTheStateDoesNotWriteOverTheField |
| Send keeps the words | model and hosted sendingEmptiesTheFieldAtOnce |
| Another `writing` number ignored | model and hosted anotherNumberBeginsAnotherText |
| Given-back words newest first | model whatComesBackStandsBeforeWhatIsTyped; hosted whatComesBackStandsBeforeTheWordsAndIsToldOnce |
| Given-back words break into a marked word | model and hosted whatComesBackWaitsForTheEndOfAWord |
| A pick forgets it was made (a second tap takes again) | model aSecondTapOrALateListTakesNoOtherName; hosted aPickTakesTheWordWithTheSignAndIsToldOnce |
| "to pick from" told on every change of the list | hosted aPickTakesTheWordWithTheSignAndIsToldOnce |
| Letters get in while a change is saved | hosted aChangeThatWasNotSavedKeepsItsWords |
| The strip's change is not told | hosted aChangeThatWasNotSavedKeepsItsWords |

A first try of the pick fault (`&& false` on the guard) crashed the model test run and was replaced by the fault above. No test stayed green with its fault in place.

## Never checked

- A real keyboard: autocorrect, dictation and marked text from a Japanese or Chinese keyboard. In the tests, marked text comes from `setMarkedText`.
- VoiceOver by ear: the hint, "Message Mira" at the largest letters, the strip's change.
- iOS 18–25, a real phone, the SE in the real shell.
- Enter makes a new line: this is the text view's own way, and no test presses Return.
- Over the limit, the count turning red and Send off: unchanged from before and not tested again here.
- With the keyboard open, the header has no second line and files are small: left for (e).

## Against the contract

- A pick's `at` and the cursor are counted in code points, as Android does. UIKit counts in UTF-16, and `Writing` converts.
