# iPhone, conversation (a): the list drawn upside down — report

Commit e4f98fe1f on feat/phone-screens-ios (with the WIP 6181e338e before it). Pictures: 3e3c361e2 on feat/phone-screens-ios-shots.

## Green on the last build

- Hosted (ScreenTests): 272 tests, 1 known issue.
- Sweeps: the four of the conversation family (its first full sweep), home, components; the sweep's self-tests.
- Touch (TouchUITests, WalkUITests): 22.
- ScreenModels tests: 81. check-phone-sources: 249 files, 0 findings. check-private-refs: none.

## Seen red by a planted fault (reverted before the commit)

| Fault | Red |
|---|---|
| older ones asked for always | olderOnesAreAskedForOnce, aShortPageAsksAtOnce |
| no scroll bar | theScrollBarStandsRightAndGoesTheRightWay |
| no room for the typing line | whoTypes, aLongName |
| a failure not told | whatFailsIsTold |
| who has left is called | whoHasLeft |
| older ones move the rows | olderOnesComeAtTheTop (the first, additive plant stayed green; corrected) |
| led there anyway after a scroll | aMessageThatComesLate |
| let back in twice | aPhoneThatIsLetBackIn |
| a large title on one line | aLargeTitleStandsAlone |
| the keyboard jumps the list | the keyboard test ("on the way", share), whoTypes |
| a sticky edge to the newest | whatWasSent, whetherSomebodyIsAtTheEnd |
| the three-finger scroll on the list | whoHearsThePageReadsTheOldestFirstAndGoesUpToOlderOnes |
| no keeping of the first row | whoHasGoneUp |
| no start position | itOpensAtAMessage, itOpensAtTheLineOfTheNewMessages |
| rows not turned back | eachRowStandsTheRightWayUp |
| the way back takes no touch | testTheWayBackTakesATapOverTheMessages (touch) |

Not planted: words kept under a finger (it needs a field that does not exist); the model test whatAFingerFoundShowsNoOldWords covers it.

## The five points of the ruling

1. VoiceOver: scroll by ear goes up to older ones, the reading order is oldest to newest, the first stop is "Back to Midgard Crew" (hosted).
2. The scroll bar stands on the right and moves the right way (hosted).
3. Long press: the list has no system preview, menu or text selection; it opens the page's own sheet. The touch test that holds a message passes. The sheet's preview comes with (c1) and is checked there.
4. Older ones come at the top, the way back stands at the bottom (hosted); the way back takes a real tap where it lies over a message (touch).
5. The keyboard: checked per frame with an animated inset (hosted), not with the real keyboard.

## Never checked

VoiceOver by ear; a real keyboard animation; iOS 18–25; a real phone; the SE in the real shell; markedTextRange during dictation; engine rows; the app-switcher cover.

## Against the list or the contract

- News have no "Dismiss" reader action (the contract has swipe up and going by themselves).
- The opening row is one stop only on an empty page, joined with " · ".
- The header, the field's row, the preview line and a missed call are read from the leading side (sort priority in a container).
- The field's hint and sign, and the header's picture, are unheard (XCUI sees hidden elements).
- Loading, could-not-load and missed-call lines are found over a touch's height, drawn as before (`contentShape(.accessibility)`).
- ListTests: of what is to come, only pages the list has words for; the jump line of a page that opens far up as read at phone size.
- The sweep: a fixed stop is never under a row; the way back is marked `Floats`; a hint inside its field covers nothing; after a newly covered row the next move is a third as long and starts mid-list; a sideways page's window is as wide as the phone is high; TEST_RUNNER_IDS.
- Small phone cut texts noted: D-6.1 preview text; DM:state=group field hint; Open-3.1 channel name and hint.
- Picture comparisons allow a noise of 32 per pixel.

## Catching up with Android (review I1, News, M1–M4)

After the merge of feat/phone-screens at 12bfd7f56.

| Rule | Test | Planted fault, seen red |
| --- | --- | --- |
| A message removed under a finger keeps its height and stays empty | testAMessageRemovedUnderTheFingerKeepsItsPlaceEmpty (touch) | gone rows filtered out: "559.3 vs 487.3 – the one before it stays where it was" |
| Hundreds at once, also while the oldest leave | hundredsAtOnceMoveNobody(way:) at 700 and 3000 | no finding again by id: "300 came" |
| The last 50 messages of others | theLastFiftyOfOthersAreKnown (model) | 51 for 50 |
| An edit that hides its words, a removal | olderOnesAndWhatIsLeftAreNotNew (model) | edits taken for new messages |
| Led to a message never comes: said once, over the foot | aMessageThatNeverComesIsSaidOnce | never said |
| Another `number` leads there again | anotherNumberLeadsThereAgain | a new number ignored |
| News go by a reader's two-finger scrub | theNewsLeadThereAndGoByThemselves | no escape action |
| M2: a link's tap and a long press in the list upside down | testALinkAndALongPressInAMessage (touch) | rows take no touch |

Found by the full run after the merge: keeping the place, on its first try, also ran after one's own message had taken the list to the newest, so whatWasSentFromHereIsSeen was red until keeping stopped there. That is the red of that fault. Keeping now runs after each layout until the place stays, at most 30, and stops only once the row has stayed twice. In the whole run hundredsAtOnceMoveNobody at 3000 failed now and then (about one run in two). Pictures of a failing run showed the same rows, 0.17 pt lower: keeping took up to 0.5 pt for "in place", and a fraction of a pixel changes the edges of every letter. Keeping now moves for anything over 0.01 pt. A thread's field has no files button, as in the merged catalogue (ListTests and the components sweep held it).

"Led to a message" ending when the person writes was already in aMessageThatComesLateIsStillGoneTo. That test now opens with older ones offered, as the contract has it. A page that has all its older ones says at once that the message never comes.

Against the contract, for iOS: an announcement that has been made cannot be taken back. So "an edit that hides its words, or a removal, takes them out of what is said" holds for what comes after. Nothing more is said of that message, and a later count leaves it out. VoiceOver may still be reading the words out at that moment.

Part (i)'s rows (gaps, "Shared by", "Getting earlier", "not on this phone") are not on the iPhone yet. They are checked once in the list upside down when they come with (d)/(i).

M1 and M4 are written down by MessageList. M3 ("page 1 of 5" may count from the newest) is on the list for the sitting with the owner.

The catalogue's 23 new pages are on the list of those to come, for (c2), (g), (h) and (i).

## Review of 3e48075f3: J1–J4

- J1: writing gives up the wait for a message that has not come, as looking around does (`awaited` is dropped when the page may lead no more). aMessageThatComesLateIsStillGoneTo, red with both the drop and the guard on arrival taken out. With the guard alone it was already green: the page counted any field action as writing.
- J2: between keeping rounds the list waits for the next frame the screen draws (CADisplayLink), not a main-queue hop. Still at most 30. Not planted: no test tells a hop from a frame. The hundreds test and the 6-suite mix are green with it.
- J3: clients/ios/.gitignore also has `xcuserdata/` and `*.xcuserstate`. The Gallery project and its Info.plist were ignored already, and `git add -f` took them anyway, so check-phone-sources now refuses tracked files that a tool makes for one person or one Mac (xcuserdata, .xcuserstate, .swiftpm, the generated Gallery project, its Info.plist). Its own test passes.
- J4: anEditThatHidesItsWordsSaysNothingMore (model), red with edits taken for new messages.

check-phone-sources.test.mjs: "both phones change the same colours for more contrast" fails, also without this change: Android has Sizes.icSpeakingRing for the speaking ring and the iPhone not yet. That belongs to the voice screens of part B.
