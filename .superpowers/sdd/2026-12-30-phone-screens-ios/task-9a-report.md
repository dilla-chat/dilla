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
