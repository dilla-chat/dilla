# Check: account and warnings

Artifact `67943f5e-ac73-4ae8-8428-c17daf27296d`, version `1798246909-7ea4`, saved 26 December 2026: 221 files in `canvas/` (220 boards and `canvas.json`), all hashes match the list (`SHA256SUMS`). The version before it, `1798244452-684e`, had 207; 14 are new, and the other 207 all changed, because the shared style is in each file. Checked against `.superpowers/design-briefs-2026-12-26/account-and-warnings/README.md` and the code at 702e94a58. Nothing was rendered or played; boards and prototypes were read as source.

`file:129` means the board's one content line in the first version; it is line 131 now (two lines of style were added above it), and the prototypes' lines moved by about as much. Boards exist as `-1280` and `-900`; the pair is named without the size.
Prefixes: `U` = `clients/desktop/dilla-desktop-ui/src`, `D` = `clients/desktop/dilla-desktop/src`, `C` = `clients/desktop/dilla-client/src`.

**Verdict.** Complete, and it can be built. All proposals of sections A to C were accepted on 26 December, and Claude Design has drawn them in the version above. Sections A to C stay as the record of what was found; the last column of each says how it stands now. What is still open is in the next section. None of it needs a new board.

## Still open in version `1798246909-7ea4`

| # | Finding | Where | What the plan does |
|---|---|---|---|
| O1 | **D32 draws a proof by the outside provider**: "You sign in with Midgard ID. Sign in there again to delete your account. Your browser opens." and **Continue with Midgard ID**. Trust ruling 7: the provider is not asked again. The host cannot take such a proof, and the app knows neither the provider's name nor whether an account came from one (`C/features/factors.rs:162-194`) | `D32`; `S-5-copy` (Proof, outside provider); `S-6-host` ("Not established": it does not) | Not built. An account without a password proves its second factor: D31 with a passkey only; else D13's field with "This account has no password. Type the code from your authenticator app, or a backup code, to delete your account." (my words) and D31's "This only confirms it is you. Nothing is deleted yet." |
| O2 | **L13 says more than the app knows**: "from before this device was added. Nobody removed this device, and your account is still there." The app knows two things: the host's generation is another one, and the host does not accept this device. If somebody removed the device after the restore, or the account itself is younger than the backup, the sentence is untrue | `L13`, `S-5-copy` (Host restored from a backup) | "{host} was restored from an older backup and no longer knows this device. That does not mean that somebody removed it." (my words; the rest as drawn) |
| O3 | L11 to L13 have a draft, but the focus is on **Start again** or **Try again**. The keyboard map says: with a draft it starts on **Copy draft**. On L11 one Enter restarts, under the words "Copy it first. It may not be there after the restart." | `L11` to `L13` against `S-2-keyboard` (Last screens) | The keyboard map |
| O4 | The map still says that Enter does nothing until the name is right; D21 shows its error on Enter (B4) | `S-2-keyboard` (step 2) against `D21` | Enter with a wrong, not empty, name shows the error |
| O5 | "Both confirmations are used up." An account without a password gave one | `D24` | "Your confirmation is used up. To delete the account, confirm it is you again." for those (my words) |
| O6 | The key dialogs now keep their buttons, but the boards write **Cancel** and **Sign out and remove**; the app says **Close** and **Sign out** (`dialog.close`, `devices.confirmSignOut`) | `S09`, `S10`, `S12` against `S-5-copy` ("keep the app's own titles and buttons") | The app's |
| O7 | Several drafts are drawn on L07's screen only, and L11 only for an app that was running | `L14`, `L11` | The same group on all; the note in the plural; at a start "Dilla could not start on this device" (my words, plan Task 3.2) |
| O8 | D31 offers no backup code, though the host takes one from an account with a passkey only | `D31`; trust plan, "The proof" | Nothing: as drawn, and as the app's other step-up does. One text button if wanted |

Old messages of a deleted person follow the trust plan's A7, not the copy sheet's "deleted account (over old messages)".

### What else changed

| Board | Now |
|---|---|
| Every shell board | No bottom bar |
| Main, B-16 to B-18, B-live, the component sheet | Offline (or "too old"; they exclude each other) always has its own line and is never counted; only the servers left are, as "1 more" on it |
| D25 | No field and no red button: **Keep account**, **Back to the page** |
| S10, S12 | The confirming button is there and unavailable; the sentence "The key is not asked for…" is gone |
| D27 | No button; the dialog holds the focus |
| All dialogs | Can take the focus themselves (`tabindex=-1`) |
| Neutral buttons on tinted cards | `fg-3` edge |
| New: L11 to L14, D30, D31, D32 | Both sizes. L11 stopped, L12 another host, L13 a restored host, L14 three drafts, D30 a host that is too old, D31 a passkey only, D32 see O1 |

The new boards use no colour or size that the others do not have: the shared style grew by two rules, both with tokens of the app. Their names for a screen reader are complete ("Copy the draft for # plans", group "3 unsent drafts"). One addition: L13's **Forget this device** needs the sentence before it as its description. L13's cause does not exist in the client yet; `fix/quiet-failures` builds it (its ruling I1).

## A. Had to be settled before building

| # | Finding | Where | Proposal | Now |
|---|---|---|---|---|
| A1 | **The app has no bottom bar.** Every shell board draws one, and three rules lean on it: "Offline is also always in the bottom bar", the 5 seconds before the offline banner, and "Back online". The user guide says "There is no status bar" (`docs/user/getting-started.md:1019`); `BOTTOMBAR` has no use outside `U/tokens.rs:315`. Our brief caused it (`README.md:420` lists "bottom bar 26") | `B-01-offline` and every shell board `:129`; `S-1-answers:129` (Q16); `S-5-copy:129` (row Bottom bar) | Do not build a bar. Keep the 5 seconds. In the shared line, put Offline **above** "servers left", so it is never hidden behind "1 more". "Back online." is read out only. Plan decision 1 | Done |
| A2 | **"Remove any device you do not recognise" cannot be done while the recovery data is wrong.** Removing a listed device needs the recovery key (`D/screens/user_settings/section.rs:598-606`), and `B-24` says in the same dialog that the key "cannot add a device or remove one". Only a device that was never listed goes without a key (banner 3b) | `B-24-means:129`, `B-08-own-a:129`, `B-16`, `B-17`, `Main:129`; `S-5-copy:129` (banner 3a, What this means) | In `B-24`: "Look through your devices. If you do not recognise one, tell the people who run this host: they can remove it." When 3a and 4 stand together, 3a says the same. The operator has the command (`dillad admin device revoke --id`) | Done |
| A3 | **The held Enter says the message was sent.** The board and the copy sheet: "Sent to # general, not # plans. Press Enter again to send." The sheets for readers: "Not sent. This goes to # general. Press Enter again to send." | `W03:129`, `S-5-copy:129` (Channel gone) against `S-3-reader:129`, `W-sheet:131` | One sentence for both: "Not sent yet. This goes to {new}, not {old}. Press Enter again to send." | Done |
| A4 | **"This account was deleted from another device" can be untrue.** The host gives the same answer after a deletion by the operator, and on the very device that deleted when it was closed before the answer came | `L05:129`, `L08:129`, `S-5-copy:129` (Other device, once known) | "The account {username} on {host} was deleted. It cannot be brought back, and nobody can sign in to it." The device that asked for the deletion remembers that it asked, and shows `L01` | Done (L05, L08) |

## B. Contradicts the host or itself

| # | Finding | Where | Proposal | Now |
|---|---|---|---|---|
| B1 | After a refusal the red button stays live, but the host has spent both proofs (trust plan A4: the owner check comes after the tokens). A second press can only fail | `D24:129` (`dfill`) | As in `D28`: no red button, **Start again**, which goes back to step 1 | Done; see O5 |
| B2 | "Your profile picture may stay" stands under *What stays*. The trust plan proved that it goes: no longer served at once, the file about a day later | `D01` to `D08`, `D-flow:129`, `S-5-copy:129` | Move it to *What goes*: "Your profile picture. The host deletes the file within about a day." | Done |
| B3 | On screen "You were removed from this server, so you left its voice."; for a reader "You were removed from Midgard Crew, …". The sheet says the words are the same, and "this server" is wrong for someone who now looks at another one | `W14` to `W16:129`, `S-5-copy:129` against `W-sheet:131` | The name in both | Done |
| B4 | An error under a wrong name is drawn, while the keyboard map says that Enter does nothing until the name is right | `D21:129` against `S-2-keyboard:129`; `D-flow:157-158` does show it on Enter | Enter with a wrong, not empty, name shows the error. The button stays unavailable; it is never red | D21 as proposed; the map not, O4 |
| B5 | While the answer is unknown every control is disabled, Esc does nothing and nothing can hold the focus. "Keep account" promises something that nobody can keep at that moment | `D27:129` | The dialog itself takes the focus. No button. Closing the window is allowed, and the next start asks the host again | Done |
| B6 | `W04-900` says "This server has no other text channel…", `W04-1280` and the copy sheet "{server} has no other text channel…" | `W04-900:129` | `{server}`, wrapped | Done |
| B7 | The key dialogs mix two dialogs of the app: the title "Sign out and remove this device?" (this device) with the button **Remove device** and another device's case | `S09:129`, `S10:129` | Keep the app's two dialogs, titles and buttons. Only the error, the box and the missing field are new | Done but for two labels, O6 |
| B8 | A deleted person is "a former member" under old messages, but `L10` titles the direct message "deleted account", and the app's string is "a deleted account" (`admin.bans.unknownUser`) | `L09`, `L10:129`, `S-5-copy:129` | The existing string everywhere, as the trust plan's A7 does | Done (L10) |
| B9 | "Direct messages … no new messages can be sent": the host does not refuse them; the app must | `L10:129` | The app closes the composer from A6's mark. No host work | App work |

## C. Missing

| # | Missing | Proposal | Now |
|---|---|---|---|
| C1 | **Words for a stop by a fault in the app or its storage** and for **a host that is not the known one**. The design says only that they take the full-window form (`S-6-host:129`) | Words proposed; now the design's own, see "Words" | Drawn: L11, L12 |
| C2 | The change from password to code. Both are "Step 1 of 2" (`D10`, `D13`), so a reader hears nothing new | Focus moves to the new field; its name and "Type the code…" are read out | App work |
| C3 | An account with a passkey only, and one from an outside provider. The provider's extra line is only in the copy sheet | Step 1 opens on what the host needs (table in the trust plan, "The proof"). The line stands under the two lists. The app cannot name the provider, so: "You can make a new account later with the same outside sign-in. It will be empty and needs another username." | Drawn: D31, D32; see O1 |
| C4 | A host older than 0.7.0 | The row stays, the button is unavailable: "This host is too old to delete accounts from the app. Ask the people who run it." Learned when the step-up is refused with 400. Plan decision 6 | Drawn: D30 |
| C5 | Several drafts at the last screen. The design draws one, quiet-failures keeps all | One draft: as drawn. More: "Unsent drafts in {a}, {b} and {n} others." with **Copy drafts** | Drawn: L14, better than proposed |
| C6 | A server that is gone with the channel on screen: the banner names the server, but the draft is told nowhere | The same line under the banner as for a channel. Same held Enter | App work |
| C7 | A deletion while another window of the same account is open | Every window of that host shows the last screen | App work |
| C8 | An answer to a deletion can come after the host was asked "is it gone?" | "Not deleted" is said only after two such answers, 3 seconds apart | App work |

### Words

The design's own words for C1 replace the ones proposed here first: `L11`, `L12`, `L13`, and the rows "Dilla stopped", "Another host answers" and "Host restored from a backup" of `S-5-copy`. The words that are still mine: O1, O2, O5, O7, and the page's line in C3.

## D. Coverage of section 6

| Area | Boards | Complete |
|---|---|---|
| Delete account: rest, focus, none, one and eight owned, no other member, handed over | D01 to D06 | yes |
| Offline, in a call, the ownership page | D07, D08, D09 | yes |
| Proof: password, code, passkey, each refused and each too late; without a password | D10 to D18, Checking D19, D31, D32 | yes, see O1 |
| A host that is too old | D30 | yes |
| Typed name empty, wrong, right; working | D20 to D23 | yes |
| Refused, owner meanwhile, offline, lost, not deleted, in a call | D24 to D29 | yes |
| Last screens | L01 to L08, L11 to L14; others' view L09, L10 | yes, see O2, O3, O7 |
| Channel gone, with a draft, held Enter, no other channel | W01 to W04 | yes; C6 is not drawn |
| Call end: five reasons, from a text channel, the stage, a direct message | W05 to W19; other notices W20 to W23; W-sheet | yes |
| Banners: each kind alone, four, folded, three numbers, last closed, ends by itself | B-01 to B-24; the 1280 of B-16 is `Main` | yes |
| Small fixes | S01 to S12 | yes |
| Sheets: answers, keyboard, reader, contrast, copy, host, component | S-1 to S-6, B-sheet-component | yes |

The brief asked for five HTML files; the return has boards and two prototypes (`B-live`, `D-flow`). Last screens, lost warnings and small fixes have no prototype, so their focus order is known from `S-2-keyboard` only.

## E. The 23 questions

All answered (`S-1-answers:129`). Different from our recommendation, all accepted: Q1 a page of its own, Q5 two steps, Q11 a line and a held Enter, Q16 the order, Q23 one radius. The rest agree. Where an answer meets the code:

| Q | Note |
|---|---|
| Q2, Q3, Q8, Q10 | Host work, all four in the trust plan's Part A |
| Q4 | "Spaces at the ends ignored": the username is compared exactly otherwise, upper and lower case included |
| Q9 | See B5, C8, A4 |
| Q12 | The app's toast is one line and 2.4 s without an action (`U/components/toast.rs`); wrapping and 8 s are new |
| Q15, Q16 | See A1; Q16 is corrected in the sheet |
| Q18 | The announcer holds one line and the later one wins (`U/a11y.rs:139-192`); priority is new |
| Q19 | The octagon icon does not exist (below) |
| Q20 | The command does not exist (`README.md:140`); the only new host work |

## F. Tokens

Every CSS variable in the boards exists in `clients/desktop/design/tokens.ts` with the same value (dark theme). Not in the app:

| Missing | Where used | Proposal |
|---|---|---|
| The danger glyph, an octagon with an exclamation mark | every danger banner | Lucide `octagon-alert`, vendored in `design/icons.ts` with its hash, as the others |
| The word "toast" is drawn on `surface-2` with an `edge` border; the app has a token `toast` (#141820) of its own | W05 to W23 | Keep the app's token. Not a new look of the toast, only wrapping. The design now says so too |

`Banner`'s danger glyph today is an X (`U/components/banner.rs`, test `tone_is_never_colour_alone`); that test changes with it.

## G. Contrast

`S-4-contrast` was recomputed: right within rounding. The first version left out three pairs that the boards used; they are in the sheet now, and the boards follow the proposal below. The neutral button's 1 px `edge` on a tinted card is under 3:1:

| Edge on | Ratio | Boards |
|---|---|---|
| warn-soft over surface-2 | 2.82 | W06, W09, W12, W18 and the other stage cards |
| danger-soft over surface | 2.80 | S10, S12 |
| danger-soft over surface-2 | 2.74 | D25 |

Neutral buttons inside a tinted card take `fg-3` as their edge (at least 4.0). `fg-3` as **text** on `surface-hi` is 4.16 and on `hover` 4.33: an unavailable button gets no hover fill.

## H. Keyboard and reader

- **F6 and Shift+F6 do not exist in the app.** The map leans on them in three places (`S-2-keyboard:129`): regions, the notices, the toast's "Join again". A task of its own.
- Focus after Dismiss goes to the next banner; today always to the composer (`D/screens/diagnostics/removed.rs`).
- The names of controls are complete. Two gaps: C2 above, and the toast's region has no name; "Message from Dilla" is proposed.
- `S-3-reader` names banner groups "Danger", "Warning", "Notice". Good: today only the text is read.

## I. The two prototypes against the boards

| Prototype | Differs | Follow |
|---|---|---|
| `B-live:141` | Dismiss sticks for good: a server lost later shows nothing | Board and Q16: dismissing clears the servers named, not later ones |
| `B-live:151`, `:165` | Offline shows at once, no 5 seconds | Sheet |
| `B-live:153-156` | "N more" stays open after the list shrank to one; the button has no arrow, the boards have one | Boards |
| `B-live:150` | Dismiss moves no focus | `S-2-keyboard` |
| `B-live` | No too-new host, no conversation notices, nothing read out | Boards and sheets |
| `D-flow:156` | Password only; no second factor, no passkey, no "Use a passkey instead" | Q3 and the ruling: both |
| `D-flow:157-161` | Always succeeds after 1.4 s; no refusal, too late, offline, lost, owner | Boards |
| `D-flow:143-149`, `:168` | Closing the dialog gives no focus back to "Delete account…"; Tab can leave the dialog | `S-2-keyboard` |
| `D-flow:155` | The name is compared with spaces trimmed | Agrees with Q4 |

Everything else in the two agrees with the boards.
