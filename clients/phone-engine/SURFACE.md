# The phone engine's surface (v0), frozen 30 December 2026

What Kotlin and Swift call. The crate is `clients/phone-engine` (UniFFI 0.33.0 over `dilla-client`); the generated Kotlin package is
`chat.dilla.engine`, the Swift module `PhoneEngine`. Anything not written here is not in v0. A change of this file after it is frozen
comes with a note at its end, and both phones are told.

**Added after the freeze (30 December, the review of T2):** `MessageView.origin`, `MessageView.removalUnchecked`,
`MessageView.blocked`, the enum `Origin`, the row `RowView.HistoryGap`, `LineKind.Blocked`, `ReplyView.blocked`. **Changed:** `nextChange` throws
`E_STOPPED` after `stop` and waits at most 60 s; `SignInFlow.close()` is `end()`. Each is described below in its place, and in the
notes at the end.

**Added after the freeze (30 December, the rules from the data, the review's I1 and I3).** Both phones only translate these:
- **Added, then removed (31 December):** `MessageView.spans` and the enum `TextSpan`; `MessageView.body` replaced them.
- **Added:** `ConversationView.state: ConversationState` (`Ready`, `Joining`, `NotAMember(rejoin)`, `Unsupported`,
  `Failed(reason, code, canRetry)`) and the enum `FailReason` (`FeedRefused`, `FeedInvalid`, `Open`).
- **Added:** `ConversationView.earlier: Earlier` (`Idle`, `Loading`, `Failed`, `NoMore`).
- **Added:** `ConversationView.joinedLater: Boolean`.
- **Added:** `LastLine.day: DayHint` (`Today`, `Yesterday`, `ThisWeek`, `Older`).
- **Removed:** `ConversationView.group` and the enum `GroupState` (now `state`), `ConversationView.hasEarlier` (now `earlier`).
- **Changed:** `dms()` is `dms(utcOffsetMinutes: Int)`. `conversation(...)` answers a page, never `null`, from `open` on, also when
  the open failed or the timeline cannot be shown. `nextChange` also answers when `open` or `loadEarlier` begins or ends.
- **Written down:** when a phone calls `markRead` ("Read marking", below).

**Added after the freeze (31 December, a message's body by the desktop's markdown):** `MessageView.body: List<BlockView>`
and the types `BlockView`, `SpanView`, `MentionView`, `EmojiView`, `ListItemView`, `NestedListView`, `CellView`,
`TableRowView`; `SpanView.shown`, a bare link shortened by round 5's rule. `MessageView.spans` went once both phones drew `body`.

**Added after the freeze (30 December, the new device's history, plan part 1):** `StatusView.restore: RestoreView` and the enum
`RestorePhase` (`None`, `Restoring`, `Done`, and since 31 December `NoArchive`).

**Added after the freeze (31 December, the second final review):** `PhoneClient.copyText`. The engine's records print
no decrypted text in their Debug output. The live tests' hooks are behind the crate's `testing` feature, not in the shipped
library.

**Removed (31 December, once both phones drew `body`):** `MessageView.spans` and the enum `TextSpan`.

**Added after the freeze (31 December, round 5):** `RestorePhase.NoArchive`; `MessageView.sharedBelow` ("Shared by {name}"
under a group's run), which replaces the phones' own line per shared run; `ReplyView.mine` (a quote of one's own message
says "You").

**Added after the freeze (30 December, the ruling on M4):** `Engine.remove(instanceId)`. **Changed:** a removed device
(`Revoked`, a deleted account included) is erased by the engine before `Revoked` is reported: its store and its key go, and the
instance is no longer listed. `Engine.start` that finds the device removed (`E_REVOKED`) erases it the same way. **Changed:** an instance is held
(`Instances::hold`) by its running client (until its store has closed after `stop`), by an open `SignInFlow` (until `end()`),
and by a start that timed out (until its store has closed): meanwhile `start`, `signIn` and `remove` of that instance answer
`E_RUNNING`. So **`end()` the flow before `start`**, and **`stop` the client before signing in again** on the same instance
(a `NoAccount` phase, for one).

**Added after the freeze (1 January 2027, phone voice E1):** the section "Voice, v1" below, behind the crate's feature `voice`:
the `PhoneClient` calls `voicePreview`, `voiceJoin`, `voiceLeave`, `voiceMute`, `voiceDeafen`, `voiceRoom`, `voiceInterrupted`,
`voiceRouteChanged`, `voicePersonVolume`, `voiceMuteForMe`; `HomeView.voiceRows`; the records `VoiceRowView`, `VoicePersonView`,
`VoicePreviewView`, `Door`, `TrustStop`, `RoomView`, `CallPhaseView`, `DockView`, `MicView`, `RoomBanner`, `RoomEnd`; the codes
`E_CALL_BUSY` and `E_VOICE_NOT_READY`; Android's JNI entry points.

## Rules for every call

- **Everything is synchronous and may block.** Call it from a thread or a coroutine of the app's own (Android `Dispatchers.IO`, a Swift
  `Task.detached` or a serial queue), never from the main thread. Each call has its own time limit inside the engine and then fails
  with `E_TIMEOUT`.
- **State is pulled, never pushed.** One loop per running client calls `nextChange(waitMs)`; when it answers a number, the view-models
  ask again for what they show (`home()`, `dms()`, `conversation(...)`). Those three are cheap: a copy of the engine's last state,
  shaped for the screens, with no network.
- **Ids are lower-case hex strings** of 32 characters (16 bytes). A malformed id is `E_BAD_ID`.
- **Errors carry a code and nothing else** (`EngineError.Refused(code, seconds)`). `seconds` is only there for `E_RATE_LIMITED`: how
  long until the next try. No text of the instance, no secret, no message text is ever in an error. The codes are the desktop's
  (`ClientError::code`, `SignInError::code`) plus the engine's own, listed at the end.
- **Secrets** (password, codes, recovery key, keystore values) cross as `String` or `ByteArray`/`Data` and are wiped on the Rust side
  after use. The phone should not keep them either.
- Times are milliseconds since 1970 (UTC). Days are worked out in Rust for the offset the phone gives, so both phones agree.

## The keystore, written by each phone

```
interface KeyStore {                                  // Android: Keystore-wrapped files; iPhone: Keychain
  fun get(account: String): ByteArray?              // throws KeyStoreError.Unavailable
  fun set(account: String, secret: ByteArray)
  fun delete(account: String)                       // a missing entry is no error
}
```

The engine calls it from its own threads, at any time while a client runs. **It must answer at once**: a keystore that waits (an
iPhone Keychain before the first unlock) answers `Unavailable` instead, or `Engine.start` fails with `E_TIMEOUT` after 30 s.
**`set` hands over the store's key**: the app writes it where it belongs and then wipes its own copy (`ByteArray.fill(0)`,
`Data.resetBytes`). The engine wipes its own; the copy in UniFFI's buffer on the way is freed by the app's side without wiping.

## Top level

| Call | Answers | Notes |
|---|---|---|
| `setRoots(roots: List<ByteArray>)` | – | **Android only**: the system's trusted certificates, each one DER. Call once at app start, before `Engine.open`'s first sign-in or start. Each call replaces the last. Without it, a TLS connection fails with `E_TLS_NO_ROOTS`. The iPhone does not call it. |
| `canonicalAddress(text: String, allowLoopback: Boolean): String` | the instance's address as the engine keeps it | The desktop's rule: a whole `https://` address, no credentials, query or fragment. A host typed alone is `E_ADDRESS`; the app puts `https://` before it first. `allowLoopback` (plain `http` to this computer) only in test builds. |

## `Engine` (one per app)

| Call | Answers |
|---|---|
| `Engine.open(root: String, keys: KeyStore, allowLoopback: Boolean)` | the engine over the app's folder `root` (Android `noBackupFilesDir/dilla`, iPhone Application Support `engine`, excluded from backup) |
| `instances(): List<InstanceRow>` | the instances on this phone, in the order they were added |
| `signIn(address: String): SignInFlow` | starts adding this phone to an account at `address` (adds the instance if it is new) |
| `start(instanceId: String): PhoneClient` | starts the client of that instance; fails at once if another one runs (`E_RUNNING`). A device the instance removed: `E_REVOKED`, and the instance is erased first (as below) |
| `remove(instanceId: String)` | removes the instance by hand (Settings): its key is deleted from the KeyStore first, then its folder and its entry, as the desktop removes an instance. `E_RUNNING` while its client runs (`stop` it first), `E_NO_INSTANCE`, `E_KEYSTORE` (nothing was removed), `E_STORE` |

`InstanceRow { id: String, address: String, host: String }`

Whether an instance has an account on this phone is known only by starting it: a client whose `status().phase` is `NoAccount`
has none (an earlier sign-in did not finish), and Start offers to sign in there again.

## `SignInFlow` (the signin family: SignInState, CodeState, AddDeviceState)

| Call | Answers | Errors the screens show |
|---|---|---|
| `instanceId(): String`, `address(): String` | | |
| `login(username: String, password: String): Owed` | `Owed.Nothing`, `Owed.Code`, `Owed.Passkey` | `E_UNAUTHENTICATED` wrong name or password, `E_RATE_LIMITED` (with `seconds`), `E_NETWORK`, `E_TIMEOUT` |
| `code(code: String)` | – | `E_UNAUTHENTICATED` wrong code, `E_NO_ASSERTION` (log in again), `E_RATE_LIMITED`, `E_NETWORK`, `E_TIMEOUT` |
| `passkeyPage(): String` | the instance's page (`<instance>/desktop-auth/<request id>`), which the app opens in a sheet: alone (the passkey names the account) or after a `login` that owes `Owed.Passkey` | `E_RATE_LIMITED`, `E_UNSUPPORTED` (an instance older than the page), `E_NETWORK`, `E_TIMEOUT` |
| `passkeyResult(): Owed` | blocks until the page has a passkey (at most two minutes), then signs in with it: `Owed.Nothing`, or `Owed.Code` when the passkey did not verify the person | `E_PASSKEY_CANCELLED` (the page was closed, or `cancelPasskey`), `E_PASSKEY_WRONG_ADDRESS`, `E_PASSKEY_UNKNOWN`, `E_PASSKEY_OTHER_ACCOUNT`, `E_PASSKEY`, `E_NO_PASSKEY_PAGE`, `E_NETWORK`, `E_TIMEOUT` |
| `cancelPasskey()` | – | ends the ceremony under way at once: its `passkeyResult` answers `E_PASSKEY_CANCELLED`; nothing more is sent |

**`E_TIMEOUT` or `E_NETWORK` on `login` or `code`:** the step was dropped halfway, and the flow cannot go on from there. The view-model
ends the flow and signs in again from the name and password (a code of the authenticator app is then a new one).
| `addDevice(recoveryKey: String): Enrolled` | `Enrolled.Ready` or `Enrolled.FinishAtStart(code)`: both go on to `Engine.start` | `E_KEY_LENGTH`, `E_RECOVERY_KEY` (wrong key), `E_FORBIDDEN` (too many devices), `E_SIGNIN_EXPIRED` (log in again), `E_NETWORK`, `E_TIMEOUT`, `E_STORE` |
| `addDeviceWithBackupCode(backupCode: String, recoveryKey: String): Enrolled` | as `addDevice`, for a backup code in place of the authenticator's | as `addDevice`, and `E_UNAUTHENTICATED` for the backup code |
| `end()` | – | ends the flow; nothing of it is kept but the instance in the list |

**A passkey** is used on the instance's own page, as on the desktop: the phone's browser (Safari's view on iPhone, a Custom Tab on
Android) offers the phone's passkeys for the instance's address, so the app needs no entitlement and the instance no file of its
own. The view-model calls `passkeyResult` on its own thread once the sheet is open and closes the sheet when it answers; closing the
sheet by hand calls `cancelPasskey`. The engine sees only the page's response and keeps none of it.
The recovery key is passed as typed: the engine takes out spaces and dashes and checks its length and checksum.
**After a lost answer** (`E_NETWORK` or `E_TIMEOUT` on `addDevice`) the phone may already be a device of the account. The
view-model then starts the client (`Engine.start`): if its phase becomes `Ready`, the phone was added.

## `PhoneClient` (one running account)

| Call | Answers |
|---|---|
| `nextChange(waitMs: Long): Long?` | a number when something changed since the last answer, `null` after `waitMs` without a change. `waitMs` is at most 60,000; more waits 60 s. **Throws `E_STOPPED` after `stop`**: the loop ends there. No other call waits for it while it waits. |
| `status(): StatusView` | **A removed device** (phase `Revoked`; a deleted account is one too): before answering `Revoked` the engine stops the client and erases the instance (key, folder, entry), so a lost phone holds no decrypted history. After that `nextChange` throws `E_STOPPED`, every other call `E_STOPPED`, and `status()` keeps answering `Revoked`; with `failure` set (`E_KEYSTORE`, `E_STILL_OPEN`, `E_STORE`) while the erase is not done: never under a store that is still open (`E_STILL_OPEN`), and only under the hold this client took at its start, so it can never take a newer enrolment. Fail closed: the instance stays held and is no longer in `instances()` (the phone shows Start, with the error); each later `status()`, `stop`, and any `start`, `signIn` or `remove` of it tries the erase again before anything else. `stop` and dropping the object never let a removed device's instance go without the erase. `instances()` no longer lists it: the app opens at Start. `NoAccount` (a sign-in that did not finish) is not erased. |
| `home(): HomeView` | |
| `dms(utcOffsetMinutes: Int): DmsView` | each row's `last.day` is worked out for that offset, from now: read it again when the day turns |
| `open(conversationId: String)` | opens a channel or a DM for reading: its timeline is kept and the "new messages" line is placed. Answers when the group is joined, or fails (`E_NOT_MEMBER`, `E_TIMEOUT`, …); the page's `state` says the failure too, until the next `open` (Try again). Opening another closes the last. |
| `close(conversationId: String)` | the page is left |
| `conversation(conversationId: String, utcOffsetMinutes: Int): ConversationView?` | `null` only for one never opened whose timeline the engine does not hold; from `open` on a page, its `state` saying how it stands |
| `loadEarlier(conversationId: String)` | 100 older messages, or fails; meanwhile the page's `earlier` is `Loading`, after it `Idle`, `NoMore` or `Failed` |
| `markRead(conversationId: String)` | |
| `copyText(conversationId: String, key: String, revealedSpoilers: List<Int>): String?` | what "Copy text" copies of the row `key`, by the desktop's rule (`copy_text_revealed`, the ruling of 2026-12-17): what is shown; a spoiler whose number is not in `revealedSpoilers` copies as `\|\|spoiler\|\|`, an opened one as its text with its markers; a mention as its name, a channel as `#name` or `#unknown`; a bare link whole, a named one with " (host)"; a code block's text; one block a line; no raw token, no markdown mark, no bidi control. `null` for a row the page does not hold. Both phones copy this, never `text` |
| `send(conversationId: String, text: String, replyTo: String?): String` | the new message's id, once it is in the outbox: from then on its row has that `id`, and sending, sent and failed are the row's `state`. While the send waits for the group (a first message in a channel opens it), a row of its own stands at the end, `state = Sending`, `id = null`; it gives way to the outbox's row. A refusal before the outbox (`E_TOO_LONG`, `E_SLOWMODE`, `E_NOT_MEMBER`, …) is an error, and `takeBack` gives the text again. |
| `takeBack(conversationId: String): String?` | the text of a message the engine gave back, once |
| `react(conversationId: String, messageId: String, emoji: String, on: Boolean)` | point 5; may be left out of v0's screens |
| `reconnect()` | after the app comes back to the foreground or the network returns |
| `stop()` | ends the client; returns when no file of its store is open any more (at most 5 s, then `E_STILL_OPEN`). The object is dead after it. |

### Records

```
StatusView {
  phase: Phase                      // Loading, Ready, NoAccount, Revoked, Failed, TooOld, InstanceTooOld, FactorSetup
  failure: String?                  // the code, when phase is Failed or Revoked
  connection: Connection            // Offline, Connecting, Online
  userId: String?, username: String
  restore: RestoreView              // the history restore after a sign-in with the recovery key
}
RestoreView { phase: RestorePhase, done: Int, total: Int, joining: Int, gaps: Int }   // counts only, no names
  // None: nothing to restore yet, or not applicable (no restore owed, or the next attempt waits).
  // NoArchive: the account has no history archive at all: "No history backup was found." with the Sync hint. A manifest
  //   that appears later, while the device follows the archive, is restored and reads Done. Restoring: done of total chunks read, newest first: "Restoring your history… {done} of {total}".
  // Done: every chunk was tried; with gaps > 0, once: "Some history could not be restored" (restore.gaps). done and total are 0.
  // For 72 h after the sign-in the engine also takes the chunks the account's other devices upload later; the phase stays Done.
  // Joining: the chunks are read, joining conversations they name are still to join: "{joining} conversations to go".
  //   Also after a restart. gaps is kept; the phones say it at Done.

HomeView {
  loaded: Boolean                   // the list of servers was read at least once: no number before that
  servers: List<ServerView>         // in the server's order
  dmBadge: Badge                    // the DMs tab's count
}
ServerView { id, name, badge: Badge, channels: List<ChannelView> }
ChannelView {
  id, name, kind: ChannelKind       // Text, Voice, Category, Other: v0 opens only Text
  parentId: String?                 // its category
  position: Int, isPrivate: Boolean, badge: Badge
}
Badge { unread: Int, mentions: Int }

DmsView {
  loaded: Boolean
  rows: List<DmRowView>             // newest first; without conversations with one person who is blocked
}
DmRowView {
  id, isGroup: Boolean, title: String     // the other person's name, or the group's name or its people
  people: List<PersonView>                 // without this person
  last: LastLine?                          // the newest message, as one line
  badge: Badge
}
LastLine { authorIsMe: Boolean, author: String, text: String, atMs: Long, kind: LineKind, day: DayHint }   // Text, Picture, File, Other, Deleted, CannotRead, Blocked
  // day: atMs's calendar day against today's, in the offset dms() was given (the desktop's days_between):
  //   Today (or later, a clock ahead) "10:42", Yesterday "Yesterday", ThisWeek (2 to 6 days) the weekday "Mon", Older the date.
  //   The words and formats are the phone's own; which one is the engine's.
  // text: spoilers hidden, each "||…||" written as the word "spoiler" (the desktop's emoji.spoiler), as every preview of the desktop's.
  // Blocked: the newest message is from somebody this person blocked; text is empty, the line says "Blocked message" (block.collapsed's first part).
PersonView { id, name, handle, isBot: Boolean }

ConversationView {
  id, isDm: Boolean, title: String
  serverId: String?, serverName: String?
  people: List<PersonView>          // a DM's people without this person; empty for a channel
  state: ConversationState          // below: what the page shows besides its rows
  earlier: Earlier                  // Idle: "Load earlier" (shell.log.earlier); Loading: "Getting earlier messages…" (history.loading);
                                    //   Failed: the last loadEarlier failed, Try again; NoMore: the beginning
  joinedLater: Boolean              // an empty page says "nothing here yet. Messages sent before this device joined are not shown."
                                    //   (shell.log.empty); without it "nothing here yet." (shell.log.emptyMade). The desktop's rule:
                                    //   a channel this client did not make; a DM never (the desktop has no note there).
  rows: List<RowView>               // oldest first
  newFromKey: String?               // the "new messages" line stands before this row, as it stood when the page opened
}
ConversationState =                 // one mapping for both phones; the first that holds, in this order:
  | Failed(reason: FailReason, code: String, canRetry: Boolean)
                                    //   never empty, never loading. FeedRefused: "The server did not let this device check …"
                                    //   (shell.log.feedRefused); FeedInvalid: "This device could not read the server’s list …"
                                    //   (shell.log.feedInvalid); both without rows (the desktop shows none while a removal may be
                                    //   missing) and canRetry false (the words send the person to the admin). Open: the last
                                    //   open failed with code; canRetry unless E_UNKNOWN_CHANNEL, E_FORBIDDEN, E_NOT_FOUND, E_BAD_ID.
                                    //   Try again is open() once more.
  | NotAMember(rejoin: Boolean)     //   the field closed, "waits to be let in" (an open that failed E_NOT_MEMBER, or the group's
                                    //   NotMember). rejoin: the device was in and waits to be let back (the desktop's
                                    //   conversation.waitingRejoin.title/.body/.field); the rows stand.
  | Joining                         //   loading (slow after the phones' own time). The group is joining or resyncing, or the
                                    //   timeline is not read yet; rows the store holds may stand, and a send waits for the group.
  | Unsupported                     //   a channel this app cannot read: the update.
  | Ready                           //   the rows and the field.
RowView =
  | Day(key: String, dayStartMs: Long)          // a day begins, in the phone's offset
  | Message(MessageView)
  | HistoryGap(key: String, unchecked: Boolean)  // one line, no message: earlier messages that were not shared with this device,
                                               //   "Some earlier messages weren’t shared" (history.gap), or with unchecked
                                               //   "Some messages could not be checked yet." (history.unchecked). The message after it begins a group.
MessageView {
  key: String                       // stays the same from the outbox to sent; a row that waits for the group has a key of its own
  id: String?                       // null only for a row that waits for the group
  seq: Long?
  author: PersonView?               // null for one whose author is not known yet
  own: Boolean                      // this person, on any device
  fromThisPhone: Boolean            // written on this phone and still on its way or failed
  atMs: Long
  text: String                      // as written, spoilers included: never drawn nor copied (body and copyText are)
  body: List<BlockView>             // text as the desktop's markdown reads it (dilla-client's features::markdown, the desktop's
                                    //   own parser, moved there for both): draw this. Below.
  state: MessageState               // Sent, Sending, Failed, CannotRead, Deleted
  failure: String?                  // the code, for Failed
  edited: Boolean
  startsGroup: Boolean              // another author, another day, after the line of new messages, more than 7 minutes later, or an answer
  reply: ReplyView?
  reactions: List<ReactionView>
  mentionsMe: Boolean
  hasFiles: Boolean                 // v0 does not show files; the row says that something is attached
  origin: Origin                    // Live; Archive: "From your archive" (archive.label), heard and not drawn;
                                    //   Shared(by: PersonView?): "Shared by {name}" (history.sharedBy): the row rests on that member's word
  sharedBelow: PersonView?          // "Shared by {name}" (history.sharedBy) drawn under this message: set on the last message
                                    //   of a run, within one group, of messages one member shared; null elsewhere. One line
                                    //   per run, under the group, as round 5's boards; origin still says Shared on each row.
  removalUnchecked: Boolean         // with state Deleted: "message removed. This device could not check who removed it." (shell.message.deletedUnverified)
  blocked: Boolean                  // somebody this person blocked wrote it: one line "Blocked message — show" (block.collapsed); a press shows
                                    //   the text, until the page closes. The desktop's rule: stored, Sent, not one's own, its author blocked.
}
ReplyView { id: String, state: ReplyState, author: PersonView?, excerpt: String, blocked: Boolean, mine: Boolean }   // ReplyState: There, Deleted, Missing
  // excerpt: cut short by the sender's app, so everything from its first "||" is the word "spoiler".
  // mine: the quoted message is this person's own (any of their devices; MessageView.own's rule): the quote says "You".
  // blocked: Boolean, the quoted message is by somebody this person blocked: excerpt is empty, the quote reads "Blocked message".
ReactionView { emoji: String, count: Int, mine: Boolean }

BlockView =                         // in the body's order; inline parts in a row make one Text block
  | Text(spans: List<SpanView>)     //   runs; line breaks are in their text
  | Code(text: String, lang: String?)   // a fenced block, the language as the sender typed it
  | Quote(spans)                    //   "> " lines
  | Heading(level: Int, spans)      //   1 to 3
  | ListBlock(ordered: Boolean, start: Int, items: List<ListItemView>)   // ListItemView { spans, nested: NestedListView? }
                                    //   NestedListView { ordered, start, items: List<CellView> }: one level, as the desktop
  | Table(head: List<CellView>, rows: List<TableRowView>)            // CellView { spans }, TableRowView { cells }
SpanView {                          // one run, one style
  text: String                      // what is shown. A bare link: the address it opens, whole (the desktop shortens none);
                                    //   a mention: its pill's label; a custom emoji: ":name:"
  strong, em, strike: Boolean
  code: Boolean                     // inline code (a code block is its own block)
  muted: Boolean                    // the desktop's third ink: " (host)" after a named link's text, its destination in view
  spoiler: Int?                     // the spoiler it is in, numbered in the message's order: hidden until pressed
  link: String?                     // the full, normalised address it opens
  shown: String?                    // a bare link as the phones show it (round 5): without "https://" and "www.", at most 40
                                    //   characters, else its first 39 and "…"; the host is never cut (a longer one is shown
                                    //   whole, then "…"). Draw this; text keeps the whole address for copying. None elsewhere
  mention: MentionView?             // Person(id, me) "@name"; Everyone(me) / Here(me) "@everyone" / "@here";
                                    //   Unknown "@" and 8 digits; Channel(id?) "#name", or "#unknown" with id null: opens nothing
  emoji: EmojiView?                 // { name, id }: a custom emoji; text ":name:" until the phones draw its picture
}
  // Every text the body carries (runs, link words, labels, shown, a code block's text and language) is already cleaned of
  //   bidi controls (U+202A to U+202E, U+2066 to U+2069, U+200E, U+200F, U+061C: the desktop's unbidi), so a phone draws
  //   and copies it as it is; no "Trojan source" reordering.
  // The desktop's rules: a link always shows the address it opens; [text](url) shows its text and then " (host)"; a channel
  // is named only when this person may see it; a mention of somebody no member list knows is "@" and 8 digits.
```

### Read marking

One rule for both phones: **`markRead` is called when the newest message has been shown**, i.e. the list stands at its newest
row while the app is in the foreground (on opening at the newest, and each time a new one arrives there). Not when the page
opens at the line of new messages, not before the person has seen what is new. The engine's `markRead` marks everything the
conversation holds (`Client::mark_read`); the badges follow. (The desktop marks the conversation its focused window shows
(`Client::focus`): a window shows the newest rows on opening. A phone opens at the "new messages" line, so the newest is
what counts there.)

## Voice, v1 (frozen 1 January 2027; the crate's feature `voice`, on in the shipped phone builds)

Voice channels on both phones (notes/plan-phone-voice.md): see who is in a channel, join, talk, mute, deafen, pick the
audio route, see who speaks, leave, with the screen off or locked. **Not in v1:** video, watching or sending a share,
ringing 1:1 or DM calls, push, the soundboard, chat in the room. The phone joins only through `Client::voice().join`
and runs the desktop's call driver (`dilla-call-session`: its fail-closed epochs, the microphone's switches, the
bounded end); nothing of the call lives in Kotlin or Swift but the platform's call and audio session.

Since E2 (1 January 2027) the calls run the call driver (`src/voice.rs`). On Android every call that opens media still
answers `E_VOICE_NOT_READY` until the app has called `initAndroid` (task A2, below). What v1's engine does not produce yet, though the
records carry it: `Door.Full`, `Door.HeldBack` and `Door.NetworkBlocks` (a preview's door is `Open`, `Joining` or
`Gone`), `RoomBanner.Moved`, `VoicePersonView.idle` (always false), and `RoomEnd.TakenOver` (a takeover reads
`Removed`). `dock.mic` is `Off` only from the session's real state: a call running listen-only, or one whose microphone
follower failed (its microphone stays closed for the call, and the others are told muted and deafened).
`voiceMuteForMe(false)` sets the person's volume back to 100 %.

### Calls on `PhoneClient`

| Call | Answers |
|---|---|
| `voicePreview(channelId: String): VoicePreviewView` | J1: the channel before joining it, from what the client holds and `Voice::load_channel`. **Sends nothing.** `E_BAD_ID`, `E_UNKNOWN_CHANNEL` |
| `voiceJoin(channelId: String, micAllowed: Boolean)` | answers once the call's media is in, or fails: a `voiceRoom` read after the answer is `Live` and `connected`, however slowly the client publishes. `micAllowed` false (the person refused the microphone permission) joins listen-only: `dock.mic` is `Off`, the banner `MicrophoneBlocked`. A call elsewhere is left first (`Door.Open.leaves` named it). **One call per process:** a second `PhoneClient` joining while one is in a call: `E_CALL_BUSY`, the first call untouched (two joining at the very same moment: one call, the other `E_CALL_BUSY` or `E_CALL_ENDED`, left in no call). `voiceJoin` and `voiceLeave` run one at a time, but a `voiceLeave` acts at once (microphone off, the leave issued) and only its wait for the teardown queues behind a join in flight, which then answers `E_CANCELLED`; a `voiceLeave` sent right after a new `voiceJoin` cancels that join too, even when the person meant to leave only the call before it (UX, left as is); a join racing `stop` answers `E_STOPPED` and leaves nothing open. A failed join is left again and its microphone stays off. Android before `initAndroid`: `E_VOICE_NOT_READY`. Otherwise the client's and the media's own codes (`E_CALL_FULL`, `E_NOT_FOUND`, `E_NETWORK`, `E_TIMEOUT`, `E_ROOM`, `E_AUDIO`, `E_KEYS`, `E_NO_EPOCH`, …) |
| `voiceLeave()` | the acknowledged self-Remove (at most 2 s), then the media ends: microphone and playout closed, the room closed (bounded), the keys zeroized. No call: nothing is sent, but a move or an automatic rejoin still pending is undone (`E_CANCELLED` to its join). `E_LEAVE_UNACKNOWLEDGED`: the instance did not answer in time; the media ended all the same |
| `voiceMute(on: Boolean)`, `voiceDeafen(on: Boolean)` | the person's own switches (`Voice::set_muted` / `set_deafened`); a deafened person is muted too. A moderator's mute or deafen is not lifted by them (`dock.mic = MutedByModerator`, `dock.deafenedByModerator`) |
| `voiceRoom(): RoomView?` | the room while a call joins, runs, or has just ended (`end` set); `null` with no call. Cheap, as `home()` |
| `voiceInterrupted(on: Boolean)` | the platform's hold: while `true` the call's microphone and speaker are closed at the media and the person's own switches are left as they are, so what they chose comes back with `false`. `paused` is true and the banner `OnHoldForPhoneCall`. A hold belongs to one call: the call it is told in (starting, running or rejoining; a hold told during a `voiceJoin` holds the call that join starts), or the next call when told between calls. It ends with that call (its `voiceLeave`, the engine's own end, `wind_up`): every call starts un-held, its microphone as the person's own switches say, unless a hold was told for it |
| `voiceRouteChanged()` | the audio route changed: the microphone and the speaker reopen on the current default. The routes themselves (earpiece, speaker, wired, Bluetooth) are the phone's, never the engine's |
| `voicePersonVolume(personId: String, percent: Int)`, `voiceMuteForMe(personId: String, on: Boolean)` | the room's person sheet (`RoomSheet.PersonMenu`): 0 to 200 %, and muted for this person alone. The first thing cut if v1 runs late |

**Push to talk never applies on a phone** (a push-to-talk mode synced from a desktop mutes nothing) and a phone never reports
itself AFK. **`nextChange`** answers every voice change as it answers the rest; the speaking rings reach it at most five
times a second.

### Records

```
HomeView.voiceRows: List<VoiceRowView>     // the voice channels with people in them; empty until the voice list has come
VoiceRowView {                             // Android HomeRow.Voice, iPhone VoiceRow
  channelId: String, serverId: String, name: String
  people: List<VoicePersonView>            // empty while only the count is known
  count: Int                               // "n in voice"
  isAfk: Boolean                           // the server's AFK channel
}
VoicePersonView {                          // Android home.VoicePerson, iPhone VoicePerson (VoiceMark)
  person: PersonView
  isYou: Boolean
  speaking: Boolean                        // this device's own only while its microphone sends
  muted: Boolean, deafened: Boolean        // the person's own
  mutedByModerator: Boolean
  idle: Boolean                            // away for a while, as the instance says
}                                          // Android's live and iPhone's sharing stay false in v1 (no share)
VoicePreviewView {                         // Android voice.VoicePreviewState
  channelId: String, room: String, server: String
  people: List<VoicePersonView>?           // null until the voice list has come
  door: Door
}
Door =                                     // Android voice.Door
  | Open(leaves: String?, failed: Boolean) //   leaves: the call joining ends first, by its channel's name; failed: the last try
  | Joining
  | Full(here: Int, max: Int)
  | HeldBack(stop: TrustStop)              //   joining waits for a comparison
  | NetworkBlocks(instance: String)        //   calls do not get through on this network to the instance (its host)
  | Gone                                   //   the channel is gone, or the person can no longer see it
TrustStop = PersonChanged(name) | UnknownDevice | OtherIdentity | NothingToCompare | LeafFailed   // Android model.TrustStop
RoomView {                                 // Android voice.RoomState, v1: no chat, sounds, share, camera or stage
  channelId: String, room: String, server: String
  phase: CallPhaseView                     // Joining, Live, Rejoining, Ended
  connected: Boolean                       // the media is in
  people: List<VoicePersonView>            // the person among them (isYou)
  ping: Int?                               // ms; null until one is measured
  dock: DockView
  banner: RoomBanner?
  end: RoomEnd?                            // set once the call is over for this phone: the room gives way to why
  paused: Boolean                          // nothing sent or played: a changed safety number, an unchecked device, a hold
}
DockView { mic: MicView, deafened: Boolean, deafenedByModerator: Boolean }
                                           // Android DockState without output: the route is the phone's own
MicView = On | Muted | Off | MutedByModerator                                      // Android model.Mic
RoomBanner =                               // v1's part of Android's fourteen (the share banners come with shares)
  | Weak(ping: Int) | Rejoining | Moved(back: String?) | MutedByModerator | NoMicrophone | MicrophoneBlocked
  | PausedSafetyNumber(name: String) | PausedUncheckedDevice | OnHoldForPhoneCall
RoomEnd = Lost | Over | Closed | TakenOver(device: String) | Disconnected | Removed   // Android voice.RoomEnd; Lost alone offers Rejoin
```

The iPhone's `CallBar` is drawn from `RoomView`: `place` is `room(name: room, server: server)`, `state` is `rejoining` for
phase `Rejoining`, `muted` when `dock.mic` is not `On`, else `connected`. `RoomPeople` is `RoomView.people`.

### The call is `PhoneClient`'s

The call lives in the running client (`voice: Mutex<Option<CallSession>>`, no static). `stop`, dropping the last handle
and the `Revoked` path all run `wind_up`, which **ends the call first**: new joins are refused, `Voice::leave` gets 2 s,
then the call session goes (microphone and playout closed, the room closed within its bound, the keys zeroized), and only
then the client stops. A revoked device's microphone is closed before its store's erase begins. When the client's engine
stops, the media link turns `None` and the driver ends the media.

### The platform's side

The engine never calls the phone; the phone calls these from its own callbacks and pulls `voiceRoom()` after `nextChange`.

**Android** (androidx.core-telecom `CallsManager.addCall`, self-managed; a foreground service of type
`phoneCall|microphone` started from visible UI, with a CallStyle ongoing notification):
- Join button: the service starts, `addCall` is made, then `voiceJoin`. The system's call name is always "Dilla voice"
  with an opaque address: no channel, server or person ever reaches Telecom, a car or a watch.
- The notification's or Telecom's Mute: `voiceMute(on)`. Its Leave, Telecom's `onDisconnect`, the task swiped away
  (`onTaskRemoved`): `voiceLeave()`.
- `onSetInactive` / `onSetActive` (a GSM or another app's call): `voiceInterrupted(true)` / `voiceInterrupted(false)`.
- An endpoint change (`CallEndpointCompat`: earpiece, speaker, wired, Bluetooth): `voiceRouteChanged()`.
- **JNI, not UniFFI** (task A2): the library exports `JNI_OnLoad` (it hands the VM to libwebrtc) and
  `Java_chat_dilla_engine_NativeInit_initAndroid(env, class, context)`, the native half of
  `object NativeInit { external fun initAndroid(context: Context) }` in package `chat.dilla.engine`.
  `DillaApp.onCreate` calls `System.loadLibrary("phone_engine")` first (JNA's dlopen runs no `JNI_OnLoad`), then
  `NativeInit.initAndroid(this)`. Until then every voice call that opens media answers `E_VOICE_NOT_READY`.

**iPhone** (the owner's choice: **CallKit now**; a voice channel is reported as an outgoing call, generic handle
"Dilla voice", `includesCallsInRecents = false`, no video, no grouping, no holding UI beyond mute):
- Join button: `CXStartCallAction` is requested; the provider fulfils it, and in `provider(_:didActivate:)` (the audio
  session configured `.playAndRecord`, `.voiceChat`, `.allowBluetooth`) the app calls `voiceJoin`: the audio unit starts
  only once the session is active.
- `CXSetMutedCallAction` (the lock screen's and the Dynamic Island's mute): `voiceMute(isMuted)`. A mute pressed in the
  app is requested as a `CXSetMutedCallAction` too, so both show the same.
- `CXEndCallAction`: `voiceLeave()`.
- `CXSetHeldCallAction`, an `AVAudioSession` interruption that began, and `provider(_:didDeactivate:)`:
  `voiceInterrupted(true)`; the interruption's end or `didActivate` again: `voiceInterrupted(false)`, then
  `voiceRouteChanged()`.
- `AVAudioSession.routeChangeNotification`: `voiceRouteChanged()`.
- The China storefront (no CallKit): Join calls `voiceJoin` directly with the session configured; interruptions and
  route changes as above; mute only in the app (unlock to mute).
- No JNI, no entry point of its own.

### Privacy

Never in a log, an error, a notification's public version, Telecom's or CallKit's attributes, or analytics: an id (call,
group, channel, device, user), a name (person, channel, server, Bluetooth device, route), who speaks or is muted or
deafened, the safety code, keys, tokens, the TURN credential or the LiveKit address. Codes, kinds, counts and durations
only. The Android notification is `VISIBILITY_PRIVATE`, its public version "Voice connected".

## The engine's own codes

| Code | When |
|---|---|
| `E_BAD_ID` | an id that is not 32 hex digits |
| `E_NO_INSTANCE` | no instance with that id |
| `E_RUNNING` | `start` while another client runs |
| `E_STOPPED` | a call after `stop` |
| `E_TIMEOUT` | the engine's own time limit for the call |
| `E_STILL_OPEN` | `stop` found the store open after 5 s |
| `E_ADDRESS` | an address the engine does not take |
| `E_TLS_NO_ROOTS` | Android: a connection before `setRoots` |
| `E_KEYSTORE` | the phone's keystore failed |
| `E_CALL_BUSY` | `voiceJoin` while another call of this process has the media (one call per process) |
| `E_VOICE_NOT_READY` | a voice call that opens media before Android's `initAndroid`; every such call until E2 (task E1's stubs) |

**Every code is an `E_*` code.** Besides those above and the desktop's own `E_*` codes, the client's labels come written so:
`E_NETWORK`, `E_STOPPED`, `E_STORE`, `E_SYNC`, `E_REVOKED`, `E_SERVER_RESTORED`, `E_NO_IDENTITY`, `E_FACTOR_REQUIRED`,
`E_UNKNOWN_CHANNEL`, `E_RUNTIME`.

## Notes after the freeze

- 30 December, from the generated code: **the errors' names differ by language.** Kotlin: `EngineException.Refused(code, seconds)`, and
  a keystore throws `KeyStoreException.Unavailable()`. Swift: `EngineError.Refused(code:seconds:)` and `KeyStoreError.Unavailable`, as the Rust names are.
  Nothing else changed. Generate with `phone-engine-bindgen generate --library <the built library> --language kotlin|swift --out-dir <dir>`
  from `clients/phone-engine`: its `uniffi.toml` gives the package `chat.dilla.engine` and the module `PhoneEngine`.
- 30 December: **`SignInFlow.close()` is `end()`**: every Kotlin object has a `close()` of its own (`AutoCloseable`, it frees the
  object), and the two would not compile side by side. Kotlin's own `close()` stays, and ends the flow too.
- 30 December, the review of T2: the fields and the row named at the top. `nextChange` waits on its own copy of the state, so no read
  waits for it; it is capped at 60 s and throws `E_STOPPED` after `stop`. `Engine.start` has the 30 s limit too. Every code is `E_*`.
- 30 December: `ReplyView.blocked`. A quote of somebody this person blocked carries no excerpt, and reads "Blocked message" (the
  desktop gets the same rule in alpha.53).
- 30 December, the screens: **nothing marked blocked shows its author's name**: a blocked message's row ("Blocked message — show", as
  the desktop), a blocked quote, and a blocked last line in the DM list. The name stays in the records for the "show" press.
- 30 December, the rules from the data (the review's I1 and I3): the additions, removals and changes named at the top. Every rule a
  phone took from the data is now the engine's, tested once (`src/views/tests.rs`): spoilers, the page's state, the older
  messages' state, "joined later", a DM row's day. `group`/`GroupState` and `hasEarlier` are gone, so no phone keeps the old rule
  by mistake. The words stay each phone's own.
- 30 December, the new device's history (plan part 1): `StatusView.restore`. A device that restored keeps following the archive
  for 72 h after its sign-in (dilla-client), so the messages another device uploads later reach it; the phones only show the counts.
- 30 December, the ruling on M4: a phone is lost more often than a desktop, so a removed device keeps nothing. The engine erases
  the instance's store and key (`Instances::remove_erasing`, the desktop's removal) before it reports `Revoked`, and on a
  `start` that is refused as revoked. `Engine.remove` does the same by hand. `NoAccount` stays as it was.
- 30 December, the erase's races: one mechanism, the instance's hold, for the running client, the sign-in flow and a start that
  timed out, each until its store has closed. An erase runs only under the client's own hold (the halves of `remove_erasing`
  without taking it again), which binds it to this enrolment; `remove` is `remove_erasing` itself.
- 30 December, the erase rewritten: one owner (`src/slot.rs`), one mutex, one state per instance in use: `SigningIn`,
  `Starting` (abandoned after a timeout, a state rather than a lost answer), `Running`, `Stopping`. The only way out of
  `Stopping` waits for the store to close, erases a removed device's instance, and only then lets the hold go. No thread lets
  a hold go; a dropped object leaves its instance `Stopping` for the next settle. The probes, the gate and the release threads
  are gone.
- 30 December, the erase owed is durable: the moment the engine learns a device was removed, it writes a marker beside the
  instance's folder (`instances/<n>.erase-owed`: the server and the enrolment's nonce, nothing of the account) under the
  instance's hold, and only then winds the client up. The erase runs whenever the instance is closed (after `stop`, a late
  start, a drop) and at every `Engine.open`, `instances()` and `signIn`; the marker goes only once the store and its key
  are gone. Until then the instance is not in `instances()` and is never started or signed into: the phone shows Start, and
  `status().failure` says why. A start refused as revoked, also one that timed out, is marked the same way. Whether a
  removal came is read after the store has closed. A crash between the marker and the erase is finished at the next open.
- 30 December, the review of the erase as a whole (notes/reviews/phone-erase-review.md): the erase rests on what is known,
  not on the marker. A settle takes the removal its caller saw before the wait, tries the marker (a failed write, a full
  disk, is ignored), and once the store has closed erases under the hold whenever an erase is owed, then removes the
  marker. A marker that cannot be read is owed and blocks: the instance stays unlisted, never started or signed into, and
  nothing is erased until it reads. The enrolment's nonce names its folder, goes first in an erase, and is new at every
  enrolment (each sign-in flow's end).
- 30 December, two more on the erase: the removal is read again once the store has closed, so one heard during the close is
  not missed, and `status()` reports the erase done only when it happened (or a listing did it), never on an entry that went
  without one. An erase owed in memory whose marker could not be written keeps the instance unlisted; every settle tries the
  marker again, and `instances()` and `Engine.open` retry the erase.
- 30 December, the erase's whole family closed with one structure: each slot entry owns a sticky removal flag, shared with
  its client, set the moment it sees `Revoked` (a status read, a stop, a drop, a start refused) and never cleared until the
  erase is done. Every settle reads it once the store has closed; on a close that times out it is kept (and the marker
  written, best effort). A client whose entry went without an erase erases its own enrolment (its nonce) under a hold of
  its own. The samples and closures it replaces are gone.
- 30 December: a client's own erase (its entry gone without one) counts as done only when the instance is erased, or a
  newer enrolment's nonce was read as such with no erase owed; a missing or unreadable nonce, or a marker that stays, is
  not done (`failure` `E_STORE`, tried again). A sign-in flow gives the folder a new nonce only when it added this device
  (or its add lost the answer).
- 31 December, the body: the desktop's markdown parser (Tree, parse, safe_link, link_host, split_mentions) moved from
  dilla-desktop into dilla-client (`features::markdown`), unchanged; the desktop uses it from there, and the engine reads
  each message's `body` from the same tree, with the desktop's rules for mentions and channels.
- 31 December, a fix of the glue: `BlockView.List` is `BlockView.ListBlock`. In Kotlin a variant named `List` became a data
  class of that name inside the sealed class and shadowed `kotlin.collections.List` for every field in it, so the glue did
  not compile. Every other name of the surface was checked against Kotlin's and Swift's own types; `build-android.sh` now
  compiles the generated Kotlin (`:engine:compileDebugKotlin`) before it answers.
- 1 January, the new device's history, T7: `RestorePhase.Joining` and `RestoreView.joining` (before `gaps`), from
  `AppState.restore_joining`. Joining replaces `None` or `Done` while the count is above 0. Both phones say the count in
  the restoring card.
- 1 January 2027, phone voice E2: the voice calls run `dilla-call-session`'s `CallSession` with the phones' platform (no
  push to talk, the platform's hold, listen-only when the microphone is not allowed, a 2 s bound on the drop). The call
  is the `PhoneClient`'s; `wind_up` ends it first (no new join, the leave within 2 s, the session dropped) before the
  client stops or a removed device's store is erased. `voiceInterrupted` also tells the call's others this device is
  muted and deafened (`voice_self`, through dilla-client's `Voice::set_platform_hold`), its own switches untouched.
  `nextChange` answers a change of who speaks at most five times a second. The gates are `tests/voice_live.rs` (G1-G8,
  G10, the hold) and `tests/hook_enforced.rs` (G9).
- 1 January 2027, the security review of E2: a `voiceJoin` that fails after its join went out leaves before it answers
  (no microphone left open); a hold that lands while the call session starts holds the call; `voiceJoin(micAllowed:
  false)` in a running call closes its microphone at once and joins again listen-only (and `true` joins again with it),
  so `MicView.Off` is drawn only for a call that really is listen-only.
- 1 January 2027, the hold's lifetime (Android A4's M4 review): a call that ended while held no longer starts the next one
  held with its microphone closed. The hold is the call's it was told in and ends with it; a hold told during a join (or
  between calls) still holds the call that starts. The platforms need not lift a hold an earlier call left.
- 2 January 2027, `voiceJoin`'s answer (PR #342's CI): it answered once the media was in while the client's publisher had
  not yet shown the call in (dilla-client answers its join before the publisher shows it, by design: a desktop join goes
  through while the publisher is busy), so a `voiceRoom` read right after said `Joining`, not connected. `voiceJoin` now
  waits for the room as `voiceRoom` draws it connected, and an idle the publisher has not moved on from is no longer
  taken for the call's end (`E_CALL_ENDED` for a join that went through): only with the client's media link gone.
