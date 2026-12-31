# The phone apps' screens shell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every screen and state of the returned phone design exists in SwiftUI and in Jetpack Compose, driven by invented data, usable with large text and a screen reader, and can be opened on a simulator and an emulator.

**A deliberate reordering.** The spec builds screens in wave M2 step 3, after the client and the test kit, and Android one wave behind iOS. This plan builds only the view layer, now, on both platforms at once. What it risks: where a view-model's shape turns out wrong once the client exists, the screen and its fixtures are reworked, on two platforms instead of one. What limits it: each view-model is small, named after what the screen shows, and holds no transport type. The order of the client waves does not change.

**Architecture:** One script turns the design's data files into Swift, Kotlin and platform resources, and a check fails when they are stale. Each screen is a function of one immutable `State` and sends `Action`s to a `ScreenModel`; the client will implement that interface later, fixtures do so today. The library that ships (`:screens`, `DillaUI`) holds no fixture. A separate gallery app per platform opens any state by its id, plays the nine paths, and is what tests and shots run against.

**Tech Stack:**

| | Linux, Android | Mac, iOS |
|---|---|---|
| Already there | JDK 21.0.13, Gradle 8.14.3, Android plugin 8.13.0, Kotlin 2.0.21, SDK platform 36, build-tools, emulator with AVD `m0` (Android 35), Node 24.15.0, JUnit 4.13.2, podman with `swift:6.4.4` | macOS 27.2.1, Xcode 27.3, Swift 6.4.4, simulator runtime iOS 27.2 |
| Targets | min SDK 28, compile and target SDK 36 | iOS 18.0 |
| New, in the app | Compose `runtime`, `ui`, `foundation`, `animation` 1.10.6 (20 MB of archives; estimated 2 to 3 MB in a shrunk app); `androidx.activity:activity-compose` 1.10.1 (system back, edge to edge) | none: SwiftUI only |
| New, build and test only | Compose compiler plugin 2.0.21 (1 MB); `ui-test-junit4` and `ui-test-manifest` 1.10.6 (0.5 MB); Robolectric 4.18.1 with its Android 16 system jar (220 MB) | XcodeGen 2.49.1, 5.8 MB, `sha256:85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b` (`xcodegen.zip`) |

Why these: Compose 1.10.6 is the newest line made with Kotlin 2.0.21; 1.13.1 needs SDK 37 and Android plugin 9.1. An upgrade of Kotlin, the plugin and Compose together is a pull request of its own, and M3 forces it (the push libraries need a newer Kotlin). Robolectric runs Compose on the build machine, so most Android tests need no emulator. No Material library: the design has its own components. XcodeGen is the one the M0 plan already chose; the Mac may have it from there.

**Spec:** three sources.

- `D` = `docs/design/mobile-handoff/return-2026-12-25/`: the design as returned. It wins on looks and words.
- `docs/design/mobile-handoff/README.md`: the brief (blocks A to N, 4.1 to 4.14, rules R1 to R16).
- `docs/superpowers/specs/2026-12-25-native-mobile-design.md`, sections 5.1, 5.11, 5.12, 7.1, 8, 10, 11.

In ten lines:

1. Two native apps, SwiftUI and Compose; one design; platforms differ only where `T-AN` says so.
2. Dark only, English only, upright; only watching a share and the picture viewer are designed sideways.
3. Fonts JetBrains Mono (400, 600, 700) and DM Serif Display italic, bundled; the system's font only in system-drawn parts.
4. Four tabs: Home, Messages, Activity, You. Everything else is pushed or a sheet (small, half, full).
5. Text follows the system up to 200 % for body, 175 % for small, 150 % for titles; layout changes are in `T-410`.
6. Targets 44 pt on iPhone, 48 dp on Android; 360 x 640 is the smallest size promised.
7. Increased contrast and reduced motion follow the system, with their own values.
8. Every gesture has a visible or spoken twin; `T-413` fixes the reading order.
9. No locks, shields or claims about encryption, except where a person must act (4.6).
10. Not in the first version: the 20 items of `HO-6`. Some are drawn "later"; they are not built here.

## What the data files hold, and do not

Found while writing this plan. Task 2 deals with each.

| Finding | What it means |
|---|---|
| `dilla-words.json` holds only the 406 texts **the desktop does not have** (`W-1` says so). The artboards also use several hundred desktop texts | Words come from two sources: the return, and named keys of `clients/desktop/strings/`. No text is copied from one to the other |
| 45 entries contain ` · `. Some are one text; some are several (`On · Off`, `Speaker · Earpiece · Earbuds`, `speaking · muted · deafened · idle`) | The overlay splits the second kind |
| Six texts have a fixture's name baked in (`Talk in Lounge`, `Mira speaking`, `Midgard Crew is set to…`, `…as Tor sent it…`, two in 4.6), one with "her screen" | The overlay puts `{name}`, `{room}`, `{server}`, `{channel}` there, and "their" |
| Eleven texts say iPhone or App Store | Android gets its own text, or none |
| `{n} online · {n} conversations` uses one name for two values | Renamed to `{online}`, `{conversations}` |
| 19 texts count something and have no singular ("1 mentions") | The overlay adds the singular where 1 can occur |
| `m_h4_about.shown_in_place_of_the` is a note of the designer, not a text | Left out |
| The 67 sizes do not hold the gaps between and inside parts (`V-2` and the artboards do), nor the 55 drawn icons, nor shadows | They go into `values.json` and `icons.json`, each with the artboard it was read from |

## Folders

```
clients/phone-core/design/   words.json values.json icons.json cast.json catalogue.json   (written by hand, small)
clients/android/             settings, :screens (library), :gallery (app, fixtures, tests), scripts/
clients/ios/                 ScreenModels/ (package, builds on Linux: states, actions, fixtures)
                             DillaUI/ (package: values, words, components, screens), Gallery/ (app, tests), scripts/
scripts/gen-phone-design.mjs, scripts/check-phone-sources.mjs, scripts/phone-shots.mjs, each with a .test.mjs
```

`clients/phone-core/**` starts both phones' CI (spec 7.1), which is what a change of a shared value should do. `:client`, `DillaClient` and the real apps join these folders in M2 and use `:screens` and `DillaUI` as they are.

## Global Constraints

- **The design wins.** Values and words come from the data files. Every deviation is a row in "Deviations" below; an implementer who needs another one stops and reports it.
- **No value or word typed in a view.** `check-phone-sources.mjs` (Task 2) fails on a text literal, a hex colour, or a `dp`, `sp` or point literal other than 0 and 1 in the source folders of components and screens.
- **View-models carry no transport type:** no bytes, URL, wire or store id type, error text or core type. Ids are opaque strings. Times and sizes arrive as finished short text, because formatting is a client rule with its own test vectors. A failure is a named case, with at most a `code`.
- **The shell calls nothing:** no network, core, store, push, microphone, camera or picker. Such a wish is an `Action`. The Android manifest holds no permission at all.
- No analytics, crash reporter, third-party UI kit or web font.
- **Nothing logged** that names a person, device, channel or server. The shell logs nothing at all; the check forbids `Log.`, `println`, `print(`, `os_log`, `Logger` in shipped folders.
- **Fixture data is invented and neutral:** the cast of the artboards (Ada, Mira, Sam, Björn, Lin, Kari, Tor; Midgard Crew, Vanaheim, Bridge Watch) and hosts under `.example` only. The recovery key is the visibly fake `0123 4567 …` of the artboards.
- No locks, shields or claims about encryption outside the parts of 4.6. A state is never shown by colour alone. People are circles, bots rounded squares.
- Nothing needs `sudo`, a password, a signing team, a real phone or a GUI prompt. iOS builds use `CODE_SIGNING_ALLOWED=NO`.
- **Downloads are pinned and checked.** Gradle dependency verification is on (SHA-256, own `verification-metadata.xml`). For each direct dependency the implementer compares the digest with the one its repository publishes. A Swift package, if ever needed, is pinned by revision; none is planned.
- **Tests need no device by default.** Android: JVM and Robolectric. iOS: `ScreenModels` on Linux or the Mac; everything else needs the simulator, because SwiftUI does. The checks that need a running device are exactly these: `shoot.sh` on both, `systemSettingsAreFollowed` on both, and on iOS all of `ScreenTests` and `SweepUITests`.
- No test sleeps to let something happen. Compose tests drive the clock (`mainClock.advanceTimeBy`); a script polls a marker with a deadline.
- **Builds on Linux:** source the prelude; always `nice -n 19`, at most 2 parallel jobs, one Gradle at a time (`sgradle` takes a lock), the spike's Gradle home.
- **Disk.** Linux: everything under `$SHELL_OUT` = the release worktree's `target/mobile-shell`, a sibling of the spike's `mobile-m0`: build output about 1.5 GB, shots about 0.3 GB; Gradle's home grows by about 0.5 GB. Mac: `$SHELL_OUT` = `<clone>/target/mobile-shell`: derived data 3 to 5 GB, one simulator device about 2 GB. These are estimates. Stop and report above 8 GB in `$SHELL_OUT`, or under 80 GB free on Linux and 40 GB on the Mac.
- **The repository is public:** no home directory, host name or account in a tracked file (`npm run check:private-refs`). Machine paths live in the untracked prelude.
- **Shared files change on Linux only.** `clients/phone-core/design/*` and everything generated are written by Linux tasks. A Mac task that misses a word, value, icon or id reports it, and the controller has it added.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>`, with the attribution trailers of the implementer's own session. No `add -A`, stash, amend, rebase, `--no-verify` or push. Moving commits between the two machines is the controller's work; Linux and Mac parts touch different folders.
- An implementer runs only the tests named in their task. A temporary change made to prove a test is reverted before the commit.
- **Merging waits for the owner:** decision 8 of the spec (the licence of the phone apps) is to be written before the first phone code is merged. Building does not wait.

## Review Focus

1. **The main button or the message field cannot be reached** with the keyboard open, the largest text and the smallest phone, all at once. Task 5: `theMainButtonIsReachableAtTheWorst`; Task 9: `theFieldAndOneMessageAreVisibleAtTheWorst`.
2. **A swipe meant as "back" starts a reply** on Android, or the reverse. Task 6: `aSwipeFromTheEdgeNeverReplies`; Task 9 repeats it on the real list.
3. **A sheet acts on the wrong message,** because a new one arrived while it was open. For a report that sends somebody's words to the host. Task 9: `theSheetKeepsItsMessageWhenTheListMoves`; Task 10: `theReportNamesTheMessageThatWasPressed`.
4. **What was typed is gone** after a banner, a lost connection, a turned phone or a trip to the authenticator app. Task 5: `whatWasTypedSurvivesEveryStateOfTheScreen`; Task 9 repeats it for the draft.
5. **A screen reader walks behind an open sheet,** or hears a toast twice. Task 6: `behindASheetNothingIsReachable`, `aToastIsSpokenOnce`.

## Order

| Task | Machine | Must follow | May run beside |
|---|---|---|---|
| 1. Branch, prelude and CI area | [Linux] | none | none |
| 2. Values, words and icons as code | [Linux] | 1 | none |
| 3. The list of screens and states | [Linux] | 2 | none |
| 4A / 4B. Foundation and gallery | [Linux] / [Mac] | 3 | each other |
| 5A / 5B. **The slice:** sign in and first look at Home | [Linux] / [Mac] | 4 of its letter | each other |
| **Gate:** the controller compares the slice with the artboards | – | 5A and 5B | 6 |
| 6A / 6B. The rest of the component library | [Linux] / [Mac] | 5 of its letter | each other |
| 7. Join by invite, create an account | A / B | 6, the gate | 8, 9, 13, 14 |
| 8. Home, Messages, Activity, search | A / B | 6, the gate | 7, 9, 13, 14 |
| 9. The conversation and writing | A / B | 6, the gate | 7, 8, 13, 14 |
| 10. People, report, block, safety numbers | A / B | 9 | 11, 12, 13, 14 |
| 11. Voice and watching | A / B | 9 | 10, 12, 13, 14 |
| 12. DM calls | A / B | 9 | 10, 11, 13, 14 |
| 13. You, settings, deleting the account | A / B | 6, the gate | 7 to 12, 14 |
| 14. Explainers and whole-screen messages | A / B | 6, the gate | 7 to 13 |
| 15. Proof, CI jobs, READMEs | [Linux], one step [Mac] | all | none |

In every task from 4 on, part A is [Linux] and part B is [Mac]. **A and B never share a file**, so the two machines always work at the same time. Two families on one machine also touch disjoint files, but take turns at the build and the emulator or simulator. The gate may change values, words, the list or the `ScreenModel` shape; after it those are fixed, and a change needs the controller.

## Decisions

### The 18 items the design leaves to the builders

| # | Item | Answer |
|---|---|---|
| 1 | Delete account: what goes, what stays | **Waits for M6** (the server's deletion). The lines come from the view-model as a list of cases, so a line can go without touching the screen |
| 2 | An owner cannot delete | **Waits for M6**, the server's rule. Drawn as a state |
| 3 | Wrong recovery key, or damaged data | **Decided:** two cases, `WrongKey` and `DamagedData`. **Waits for M2** step 1: until the two can be told apart, the client sends the first |
| 4 | Marking the wrong group | **Decided:** `wrongGroups: [Int]`; empty marks the whole key. **Waits for M2:** the key format would need a check per group |
| 5 | Does removing an instance need the recovery key | **Waits for M2** step 1. Drawn without it, as designed |
| 6 | Mute from the iPhone's lock screen | **Waits for M4.** Drawn by the system, so not in the shell |
| 7 | "Missed call" line under do not disturb | **Decided:** a row kind of the conversation. **Waits for M4** for who writes it |
| 8 | "Passwords" and "Scan text" | **Decided:** the view-model says which helpers exist (`helpers: Set<KeyHelper>`), so a platform without one shows no dead button. **Waits for M2** for the system calls |
| 9 | Coming back from the system settings | **Decided:** no view remembers a permission; it shows the state it is given. **Waits for M2** (network, camera), **M3** (notifications), **M4** (microphone) |
| 10 | "New message" without a name | **Waits for M3** and the owner's decision 7: the design draws the phone telling its host what is muted (choice b), the spec recommends a phone that does not (choice a). Not in the shell |
| 11 | Notification of a running call on Android | **Waits for M4** |
| 12 | Android version for calls over the lock screen | **Waits for M4** for the check. Expected: Android 14, where the permission became one a person can refuse. The explainer is built |
| 13 | When each system asks for the local network | **Waits for M2** step 1. On Android not before the app targets SDK 37; this plan targets 36. The explainer is built on both |
| 14 | How text steps map to the largest sizes | **Decided:** size = design size x the system's factor, never above the token's `largest_size`; line height moves along between `line` and `largest_line`. iPhone's factor is `UIFontMetrics(.body)` at 17, over 17; Android's is `fontScale`. So iPhone reaches the largest size at its third accessibility step, and the two steps above it change nothing. Styles of 12 and less never go under their design size |
| 15 | Sound output list | **Decided:** the rows come from the view-model; "More…" is a flag that only iPhone sets. **Waits for M4** for the contents |
| 16 | Picture in picture | **Decided:** inside the app it is our view, built here. **Waits for M4** for handing it to the system |
| 17 | Habits of each platform | **Decided** as `T-AN` has them. Back on Android closes keyboard, sheet, viewer, screen, in that order; Task 6 tests it. Long press opens our sheet, with no system preview |
| 18 | Claims about iOS 27 and Android 17 | **Waits for M2** (the target SDK 37 step) and for screen sharing, which has no wave. Nothing built here depends on them |

### Deviations from the design

| What | Why |
|---|---|
| "this iPhone" reads "this phone" on Android (`i2.on_this_iphone`, the output row of the sound sheet) | The sentence is true there too |
| On Android the sentence "For now this iPhone may still show…" is left out of the two blocking texts | Android can hide a notification |
| iPhone only, no Android text: `a.passkeys_cant_be_used_with`, `c2.on_this_iphone_channels_notify`, `i1.mentions_may_not_reach_this`, `i1.while_dilla_is_closed_this`, `i2.a_mention_in_a_channel`, `d_e_a.this_is_the_iphones_own`, `m_about.updates_come_through_the_app` | They describe the iPhone. How an Android build is updated is settled in M5 |
| "their screen" for "her screen" (4.6) | The app does not know |
| Singulars added to counted texts | "1 mentions" is wrong |
| Android before 14 does not follow increased contrast | There is no public way to ask before `UiModeManager.getContrast()` |
| The 360 x 640 iPhone is a frame inside a simulator | No iPhone with iOS 18 is that small (the smallest is 375 x 667) |

Pictures, videos and avatars with a photo are drawn placeholders; the interface that supplies them is `PictureSource` (Task 4).

---

### Task 1: The branch, the prelude and the CI area [Linux]

**Why first:** `clients/ios/**` and `clients/android/**` match no rule, and an unknown path turns every CI area on (spec 7.1). `feat/mobile-m0` is never merged, so this code needs a branch of its own.

**Files:**
- Create: the clone `~/.cache/dg/phone-screens` with branch `feat/phone-screens`; `$SHELL_OUT/env.sh` (untracked)
- Modify: `scripts/ci-areas.mjs`, `scripts/ci-areas.test.mjs`, `scripts/check-ci-workflow.mjs`, `scripts/check-ci-workflow.test.mjs`
- Create: `.github/workflows/mobile.yml`
- Bring in: `docs/design/mobile-handoff/return-2026-12-25/**`, this plan

**Interfaces:**
- Consumes: `areasFor(files)`, `PATH_RULES`, `DOC_RULES`, `WORKFLOWS`, `JOB_GATES`, `REQUIRED_JOBS`.
- Produces: the area `mobile`; the workflow `mobile` with the check `mobile-ok`; the shell functions `sgradle <args>` and `sshots`; the variables `SHELL_ROOT`, `SHELL_OUT`.

- [ ] **Step 1: Make the clone** from the branch that holds the brief: `main` once PR #313 is merged, until then `fix/winter-followups`. Fetch commit `b46aa20db` (the return; documents only) from the spike's clone and `git cherry-pick` it, and copy this plan. Check with `sha256sum -c SHA256SUMS` in the return's folder. Expected: every line OK.
- [ ] **Step 2: Write `$SHELL_OUT/env.sh`:** `JAVA_HOME`, `ANDROID_HOME`, `ANDROID_USER_HOME`, `ANDROID_AVD_HOME` and `GRADLE_USER_HOME` as in the spike's `scripts/env.sh`; `SHELL_ROOT`; `SHELL_OUT`; `sgradle() { flock "$SHELL_OUT/gradle.lock" nice -n 19 "$SHELL_ROOT/clients/android/gradlew" -p "$SHELL_ROOT/clients/android" --project-cache-dir "$SHELL_OUT/gradle/cache" --max-workers=2 "$@"; }`. On the Mac only `SHELL_ROOT`, `SHELL_OUT` and the path of XcodeGen.
- [ ] **Step 3: Write the failing tests** in `ci-areas.test.mjs`:
  - `a phone file runs the mobile area alone`: `clients/ios/x.swift`, `clients/android/x.kt` and `clients/phone-core/design/words.json`, one at a time, give `['mobile']`.
  - `the design return's data runs mobile, its artboards nothing`.
  - `a desktop string runs desktop and mobile`: `clients/desktop/strings/home.ts`.
- [ ] **Step 4: Run** `node --test scripts/ci-areas.test.mjs`. Expected: the three fail; the first gives every area.
- [ ] **Step 5: Implement.** `mobile` joins `AREAS`. Rules: the three `clients/` folders and `scripts/{gen,check}-phone-*`, `scripts/phone-shots*`; `clients/desktop/strings/**` and `scripts/gen-gpui-strings*` gain `mobile`; a `DOC_RULES` entry for `docs/design/mobile-handoff/return-2026-12-25/data/**`. `mobile.yml` has the jobs `changes` and `mobile-ok`, written like those of `server.yml`. Teach `REQUIRED_JOBS` and `WORKFLOWS` the workflow (`nightly: false`, `mirrored: false`).
- [ ] **Step 6: Run** `npm run test:ci-check && npm run check:ci && npm run check:private-refs`. Expected: PASS.
- [ ] **Step 7: Commit** twice: `docs: the plan of the phone screens shell`, then `ci: phone code has an area and a check of its own`

### Task 2: Values, words and icons as code [Linux]

**Files:**
- Create: `scripts/gen-phone-design.mjs`, `scripts/gen-phone-design.test.mjs`, `scripts/check-phone-sources.mjs`, `scripts/check-phone-sources.test.mjs`
- Create in `clients/phone-core/design/`: `words.json`, `values.json`, `icons.json`
- Generated, committed: `clients/android/screens/src/main/kotlin/chat/dilla/design/{Values,Words}.kt`, `clients/android/screens/src/main/res/{values/words.xml,drawable/ic_*.xml,font/*.ttf}`, `clients/ios/DillaUI/Sources/DillaUI/Generated/{Values,Words}.swift`, `clients/ios/DillaUI/Sources/DillaUI/Resources/{Words.xcstrings,Icons.xcassets,Fonts/*.ttf}`
- Modify: `.github/workflows/mobile.yml` (job `design`), `scripts/check-ci-workflow.mjs`, `package.json` (`check:phone-design`)

**Interfaces:**
- Consumes: `D/data/dilla-tokens.json`, `D/data/dilla-words.json`; `entries()` from `scripts/gen-gpui-strings.mjs`.
- Produces: `node scripts/gen-phone-design.mjs [--check]` (exit 1 when a file is stale), and:

```ts
// words.json
{ desktop: string[],                                    // keys of clients/desktop/strings used on the phone
  change: { [key]: { text?, one?, android?: string|null, ios?: string|null, split?: {[newKey]: string}, drop?: true, why } } }
// values.json: { [token]: { ios: number, android: number, from: "<artboard>" } }     icons.json: { [name]: { view: "24", shapes: [...], from } }
```
```kotlin
object Colors { val ground: Color /* … */ }     object Sizes { val tabs: Dp /* … */ }
object Type { val body: TypeToken /* … */ }     data class TypeToken(size, line, weight, tracking, largestSize, largestLine, family, capitals)
object Motion { val sheetUp: MotionToken /* … */ }   data class MotionToken(ms: Int, reducedMs: Int)
object Words { @Composable fun a1CheckingHost(host: String): String /* one function per word */ }
```

  Swift has the same names: `Colors.ground`, `Sizes.tabs: CGFloat`, `Type.body: TypeToken`, `Motion.sheetUp: MotionToken`, `Words.a1CheckingHost(host:) -> String`. A key's name is its words in camel case; one that starts with a digit gets `s` in front (`4_1.checking…` is `s41Checking…`).

- [ ] **Step 1: Write the failing generator tests:**
  - `every token of the return is in both languages`: 42 of the 43 colours, because the one marked "desktop only" keeps its name and the two glows become gradient values; 16 styles, 67 sizes and 24 motion values.
  - `a token without a unit in px is not a length`: per cent, lines, rows and characters come out as plain numbers.
  - `two keys that make one name are refused`; `a change of a key that does not exist is refused`; `a change without a reason is refused`.
  - `placeholders keep their order and their names in both languages`: `m_delete.delete_handle`, `voice_room.name_left_room_so_the`.
  - `a counted word has a singular`: every text with `{n}` either has `one` or is on the list `neverOne`, with a reason.
  - `Android's file survives quotes, percent signs and ampersands`: `don't`, `100 %`, `A & B`, `@name`, a leading `?`.
  - `no word names a fixture`: no text holds a name of the cast.
  - `the committed files are current` runs `--check`.
- [ ] **Step 2: Write the failing coverage test,** `every text of the artboards has a source`: take the visible texts and `aria-label`s of every artboard in `canvas/` except `HO-*`, `W-*`, `T-*`, `V-*`, with a plain parser that runs nothing. Each must match a word of the return, a desktop key in `words.json`, a text of the cast (Task 3 moves these into `cast.json`; until then a list in the test's data file `scripts/testdata/phone-drawn-texts.json`), or an entry there marked `system`, `label` or `later`. Matching a pattern that is almost all placeholder does not count.
- [ ] **Step 3: Run** `node --test scripts/gen-phone-design.test.mjs`. Expected: FAIL, no such module.
- [ ] **Step 4: Implement the generator** and write the three data files. `words.json` settles every row of "What the data files hold" and of "Deviations". Android counts become `<plurals>`, iPhone counts variations of the string catalogue. `icons.json` takes the 55 drawings from the artboards' `<svg>`; circles become arcs, because an Android vector has paths only. Fonts are copied, with their licence files, from `clients/desktop/dilla-desktop-ui/assets/fonts/` and the test compares their hashes with the originals.
- [ ] **Step 5: Write the failing tests of the source check:** `a text in a view is refused`, `a colour in a view is refused`, `a length other than 0 and 1 is refused`, `a log call is refused`, `a network import is refused` (`java.net`, `okhttp`, `URLSession`, `Network`), `a preview and a test tag are allowed`. Run, see them fail, implement `check-phone-sources.mjs [folder…]`.
- [ ] **Step 6: Run** `node --test scripts/gen-phone-design.test.mjs scripts/check-phone-sources.test.mjs && npm run check:phone-design`. Expected: PASS. Change one digit in a generated file by hand, run the check again (expected: exit 1, naming the file), revert.
- [ ] **Step 7: Add the job `design`** to `mobile.yml`: both tests and both checks. Run `npm run check:ci`. Expected: PASS.
- [ ] **Step 8: Commit:** `phones: the design's values, words and icons are generated, and a check finds a stale file`

**Report** the number of desktop keys taken, and every text that had no source.

### Task 3: The list of screens and states [Linux]

**Why:** two implementers on two machines must build the same set, and "every state" must be countable.

**Files:**
- Create: `clients/phone-core/design/catalogue.json`, `clients/phone-core/design/cast.json`
- Modify: `scripts/gen-phone-design.mjs` and its test; generated: `clients/android/gallery/src/main/kotlin/chat/dilla/gallery/{Catalogue,Cast}.kt`, `clients/ios/ScreenModels/Sources/ScreenFixtures/Generated/{Catalogue,Cast}.swift`

**Interfaces:**
- Consumes: `D/data/dilla-screens.json`.
- Produces:

```ts
// one entry per state. id: "Start" | "A-1.2" (second drawing of States-A-1) | "VoiceRoom:banner=left" | "K-2-rows"
{ id, artboard, title, family: "signin"|"components"|"join"|"home"|"conversation"|"people"|"voice"|"call"|"you"|"system-messages",
  kind: "screen"|"component"|"system"|"web"|"later"|"table", platforms: ["ios","android"], looks: Look[], spoken?: string[], why? }
type Look = "normal"|"large"|"small"|"contrast"          // large = largest text, small = 360 x 640
```
```kotlin
data class CatalogueEntry(val id: String, val title: String, val family: Family, val looks: List<Look>, val spoken: List<String>)
object Catalogue { val entries: List<CatalogueEntry>; fun of(family: Family): List<CatalogueEntry> }   // this platform's screens and components
object Cast { val ada: CastPerson; val midgard: CastServer; /* … channels, messages, files */ }
```

- [ ] **Step 1: Write the failing tests:**
  - `every artboard and every drawn state of the index is in the list`: 167 entries, the 177 states drawn together, and every value of the nine artboards with a `states` list. Nothing is there twice.
  - `what is not built says why`: kinds `system`, `web`, `later` have `why`; `later` is only what `HO-6` names.
  - `an Android artboard is not on the iPhone's list`.
  - `every family has a large-text look, a small one and a reading order`.
- [ ] **Step 2: Run** `node --test scripts/gen-phone-design.test.mjs`. Expected: FAIL, no `catalogue.json`.
- [ ] **Step 3: Write the two files and extend the generator.** The families are those of Tasks 5 to 14, with the ids listed there. `looks` holds `large` and `small` for every `screen`, and `contrast` for `Channel`, `414-1.2` and each component board. `spoken` is what a screen reader says in order, from `T-413`, for at least the ids named in the tasks.

  | Kind | Ids |
  |---|---|
  | `system` (drawn by the phone; the words exist, the rest comes with M2 to M4) | `Lock`, `CallIncoming`, `CallSystem`, `PipOutside`, `StatusBar`, `A-3.1`, `A-8.2`, `E-3.1`, `48-1.3`, `DM:start=picker`, `I-1.*`, `J-6.1`, `K-1.*`, `K-2.1`, `AN3-1.*`, `AN3-2.*`, `AN5-1.1`, `AN5-1.2`, `AN5-2.2`, `K-6-system` except the icon and the launch screen |
  | `web` (the instance's own page) | `DeleteWeb:*` |
  | `later` (`HO-6`) | `B-1.3`, `L-2.2`, `RoomSounds`, `RoomChat`, `RoomWatchChat`, `RoomWideChat`, `RoomWide:chat=on`, `VoiceRoom:sheet=sounds`, `VoiceRoom:sheet=chat`, `VoiceRoom:selfcam=on`, `VoiceRoom:tools=full` |

- [ ] **Step 4: Run** the tests, `npm run check:phone-design`. Expected: PASS.
- [ ] **Step 5: Commit:** `phones: one list names every screen and state, and says what is not built and why`

**Report** the number of ids per family and per platform.

### Task 4: Foundation and gallery

**Files A [Linux]**, in `clients/android/`:
- Create: `settings.gradle.kts`, `build.gradle.kts`, `gradle.properties`, `gradlew`, `gradle/wrapper/*`, `gradle/verification-metadata.xml`, `.gitignore`, `screens/build.gradle.kts`, `gallery/build.gradle.kts`, both `AndroidManifest.xml`
- Create in `screens/src/main/kotlin/chat/dilla/`: `model/ScreenModel.kt`, `model/Shared.kt`, `design/{Theme,TextScale,Look}.kt`
- Create in `gallery/src/main/kotlin/chat/dilla/gallery/`: `GalleryActivity.kt`, `Fixture.kt`, `families/*.kt` (one empty list per family, so that no later task edits a shared file)
- Create: `gallery/src/test/kotlin/chat/dilla/gallery/{ScreenTest,FoundationTest,SweepTest}.kt`, `scripts/{emulator,shoot}.sh`

**Files B [Mac]**, in `clients/ios/`:
- Create: `ScreenModels/Package.swift`, `ScreenModels/Sources/ScreenModels/{ScreenModel,Shared}.swift`, `ScreenModels/Sources/ScreenFixtures/{Fixture}.swift` and `Families/*.swift` (empty lists), `ScreenModels/Tests/ScreenModelTests/FixtureTests.swift`
- Create: `DillaUI/Package.swift`, `DillaUI/Sources/DillaUI/Design/{Theme,TextScale,Look}.swift`
- Create: `Gallery/project.yml`, `Gallery/App/{GalleryApp,GalleryScreen}.swift`, `Gallery/ScreenTests/FoundationTests.swift`, `Gallery/SweepUITests/SweepUITests.swift`, `scripts/{generate,shoot}.sh`, `.gitignore`

**Interfaces:**
- Consumes: Tasks 2 and 3.
- Produces, the same on both sides:

```kotlin
interface ScreenModel<S, A> { val state: StateFlow<S>; fun send(action: A) }
class PictureRef(val id: String)            // a picture the platform's PictureSource paints
@Composable fun DillaTheme(look: LookSettings = systemLook(), pictures: PictureSource, content: @Composable () -> Unit)
data class LookSettings(val textFactor: Float, val contrast: Boolean, val reducedMotion: Boolean)
fun TypeToken.at(factor: Float): ScaledType  // size and line, decision 14
class Fixture(val id: String, val screen: @Composable () -> Unit)
class FixtureModel<S, A>(start: S, val next: (S, A) -> S = { s, _ -> s }) : ScreenModel<S, A> { val sent: List<A> }
```
```swift
@MainActor public protocol ScreenModel<State, Action>: AnyObject, Observable {
  associatedtype State: Equatable & Sendable; associatedtype Action: Equatable & Sendable
  var state: State { get }; func send(_ action: Action) }
```

  `Shared` holds what several screens show: `Person(id, name, handle, initials, picture: PictureRef?, isBot, presence: Online|Idle|DoNotDisturb|Offline)`, `ConnectionLine(Offline|Connecting(node)|CatchingUp)`, `Banner(kind: News|Warning|Error, …)` as cases named by meaning, `Mark(None|New(n)|Mention(n))`, `CallBar(place, time?, state: Connected|Muted|Rejoining)`, `Loadable`, `NotifyChoice`, `Trust` and `TrustStop` (written out in Tasks 8 and 10, made here because several families use them).

  A state in this plan lists its fields; its actions are one case for each thing that can be tapped or typed on its artboards, named like the examples of Task 5. Both platforms use one name: whichever part is written first commits it, and the controller hands the list to the other.

  The gallery opens with `id`, `text` (factor), `contrast`, `motion`, `frame` (`360x640`) and `walk`, as intent extras on Android and launch arguments on iPhone. With no `id` it shows the list by family. When the state is drawn it writes the id into the file `drawn` in its own files folder. `shoot.sh <family|id> [--look <look>]` starts it, polls that file with a deadline, and saves `$SHELL_OUT/shots/<android|ios>/<family>/<id>[@<look>].png`.

- [ ] **Step A1 / B1: Set up the project.** A: as the spike's (plugins by `buildscript`, verification on, build folders under `$SHELL_OUT/gradle`), without its libraries. `:screens` is a library; `:gallery` is the app `chat.dilla.gallery`. Robolectric runs offline from a folder that Gradle fills with the system jar that Robolectric 4.18.1 names, so the jar is verified too. **First prove** that a one-line Compose test compiles and runs under Robolectric 4.18.1 with Kotlin 2.0.21; if a library made with a newer Kotlin stops the compiler, use Robolectric 4.16.1 and report it. B: `xcodebuild -checkFirstLaunchStatus` must exit 0, else stop and report. Fetch XcodeGen only if the pinned version is missing; compare the digest. `generate.sh` writes `Gallery.xcodeproj`, which is not committed. `shoot.sh` makes a simulator `dilla-shell` (an iPhone 17, runtime iOS 27.2) if there is none.
- [ ] **Step A2 / B2: Write the failing tests** (`FoundationTest` / `FoundationTests`; same names):
  - `textGrowsWithTheSystemAndStopsAtTheDesignsLargest`: body at 1.0, 1.5, 2.0 and 3.1 is 15, 22.5, 30, 30; `micro` stops at 16; `tab-label` at 0.85 stays 11; line heights at the ends are the token's.
  - `contrastSwapsTheSixValues`: the colours `T-414` names are replaced, and no other.
  - `reducedMotionUsesTheReducedTime`.
  - `theFontsAreOurs`: the four faces load from the bundle.
  - A only: `theAppAsksForNothing`: the merged manifest has no `uses-permission`, `INTERNET` included.
  - A only: `theGalleryOpensAnIdFromAnIntent`.
- [ ] **Step A3 / B3: Write the sweep,** which every later family passes without new code. It runs over `Catalogue.of(family)` for the families that have fixtures:
  - `everyIdOfTheFamilyOpens`; `noTextIsCutAtTheLargestSize` (an ellipsis is allowed only where `T-410` allows it); `everyTargetIsLargeEnough` (44 or 48); `everyControlHasAName`; `nothingLeavesTheSmallPhone` (360 wide: no node beyond the side edges); `itIsReadInTheOrderOfTheList` for ids with `spoken`.
  - A: `SweepTest`, Robolectric, from the semantics tree at `w360dp-h640dp` and `w412dp-h915dp`. B: `SweepUITests`, from `app.snapshot()` and `performAccessibilityAudit()`, one launch per family with ids switched inside the app. An audit issue may be excused only by id and type in a list with a reason.
- [ ] **Step A4 / B4: Run.** A: `sgradle :gallery:testDebugUnitTest`. B: `swift test --package-path clients/ios/ScreenModels`, then `xcodebuild test -project clients/ios/Gallery/Gallery.xcodeproj -scheme Gallery -destination 'platform=iOS Simulator,name=dilla-shell' -derivedDataPath "$SHELL_OUT/ios/derived" CODE_SIGNING_ALLOWED=NO` (below: `xtest`). Expected: FAIL, the names are missing.
- [ ] **Step A5 / B5: Implement.** The factor and the contrast switch come from the system unless the gallery overrides them: Android `Configuration.fontScale`, `UiModeManager.getContrast() >= 0.5` from API 34, `ANIMATOR_DURATION_SCALE == 0`; iPhone `UIFontMetrics`, `colorSchemeContrast`, `accessibilityReduceMotion`. Text is drawn with the scaled size and must not be scaled a second time by the system.
- [ ] **Step A6 / B6: On the device,** `systemSettingsAreFollowed`, a step of `shoot.sh --check-system`: set the system's text size to its largest (`settings put system font_scale 2.0`; `simctl ui … content_size` and `increase_contrast enabled`), open the gallery without overrides, read the factor it writes beside `drawn`, put the settings back. Expected: 2.0 on Android; the capped sizes and contrast on, on iPhone.
- [ ] **Step A7 / B7: Run** Step 4 again and `node scripts/check-phone-sources.mjs`. Expected: PASS. **Commit:** A `android: a gallery opens any state of the design, with its text size, contrast and motion`; B `ios: …` likewise.

**A person can open:** the gallery with its list of every id, most of them "not built yet".

### Task 5: The slice: sign in, and the first look at Home

Path 2 of the brief. It proves forms, the keyboard, long texts, tabs, rows and errors before the rest fans out.

**Ids:** `Start`, `SignIn`, `SignInCode`, `AddDevice`, `Added`, `Main`, `Tabs:active=*`, `A-1.*`, `A-2.*`, `A-3.2`, `A-3.3`, `A-4.1`, `B-1.1`, `B-1.2`, `44-5.3`, `C-1.*`, `410-1.1`; Android also `AN1-1.1`.

**Files:**
- A: `screens/src/main/kotlin/chat/dilla/`: `components/{Buttons,TextFields,Headers,Tabs,ConnectionLine,Banners,StepCard,ChannelRows,Avatars,Marks}.kt`, `signin/{SignInModel,SignInScreens}.kt`, `home/{HomeModel,HomeScreen}.kt`; `gallery/…/families/SignIn.kt`, `gallery/src/test/…/SignInTest.kt`
- B: `ScreenModels/Sources/ScreenModels/{SignIn,Home}.swift`, `ScreenFixtures/Families/SignIn.swift`; `DillaUI/Sources/DillaUI/{Components,SignIn,Home}/` with the same file names; `Gallery/ScreenTests/SignInTests.swift`

**Interfaces** (the same names and fields in Swift and Kotlin; `sealed interface` and `data class` there, `enum` and `struct` here):

```kotlin
data class StartState(val invite: String, val address: String, val instances: List<InstanceRow>, val checking: Boolean, val problem: StartProblem?)
enum class StartProblem { CouldNotConnect, BadInvite }
sealed interface StartAction { EditInvite(text); PasteInvite; EditAddress(text); Connect; Open(instanceId) }

data class SignInState(val instance: String, val name: String, val password: String, val passkey: PasskeyWay, val problem: SignInProblem?, val busy: Boolean)
sealed interface SignInProblem { WrongPassword; TooManyTries(seconds); PasskeyClosed; PasskeyUnknown; NoSecondFactor; NoRecoveryData; ConnectionDropped }
enum class PasskeyWay { Offered, Waiting, NotPossibleHere }        // the last on iPhone only
data class CodeState(val instance: String, val handle: String, val digits: String, val wrong: Boolean, val busy: Boolean)
data class AddDeviceState(val instance: String, val handle: String, val key: String, val helpers: Set<KeyHelper>, val problem: KeyProblem?, val adding: Boolean)
sealed interface KeyProblem { WrongKey(wrongGroups: List<Int>); DamagedData; TooShort; BackupCodeTyped; TooManyDevices; SignInRanOut }
enum class KeyHelper { Paste, ScanText, Passwords }
data class AddedState(val instance: String, val handle: String, val deviceName: String, val restored: Progress?)

data class HomeState(val server: ServerHead?, val connection: ConnectionLine?, val rows: HomeRows, val callBar: CallBar?, val tabs: TabMarks, val notice: HomeNotice?)
data class ServerHead(val name: String, val online: Int, val inVoice: Int, val mentionsElsewhere: Int)
sealed interface HomeRows { Loading; Failed; Ready(rows: List<HomeRow>) }
sealed interface HomeRow { Channel(id, name, preview, mark, isPrivate, isSlow, muted, checking); Voice(id, name, people: List<VoicePerson>); Category(id, name, folded, shown, total) }
sealed interface HomeAction { OpenChannel(id); OpenVoice(id); ToggleCategory(id); ChannelActions(id); MarkRead(id); OpenServers; Search; Tab(tab) }
```

- [ ] **Step 1: Write the state types and the fixtures,** from `Cast`. Test `everyIdOfTheFamilyOpens` for `signin`.
- [ ] **Step 2: Write the failing tests** (`SignInTest` / `SignInTests`):
  - `theMainButtonIsReachableAtTheWorst`: `SignIn`, `SignInCode`, `AddDevice` at 360 x 640, largest text, a keyboard inset of 236. Bring the main button into view by scrolling; it is whole and above the keyboard. The focused field stays visible.
  - `whatWasTypedSurvivesEveryStateOfTheScreen`: type half a key, then give the screen each state of `AddDevice` in turn (problem, adding, connection dropped) with the same `key`, turn the phone, and stop and restore the screen. Text and cursor are the same.
  - `theKeyIsReadGroupByGroup`: 13 stops of four characters.
  - `aWrongGroupIsMarkedInWordsToo`: `WrongKey([4])` says "Look at group 4."; an empty list marks the field and names no group.
  - `theCodeFieldTakesAPastedCode`: "123 456" gives six digits and sends one action.
  - `aLongChannelNameWrapsAtTheLargestTextAndIsSpokenWhole`: `410-1.1`: two lines, the mark under the name.
  - `oneMentionIsNotOneMentions`: a server with one mention elsewhere.
  - `theTabsStopGrowing`: labels are 15 at the largest text.
- [ ] **Step 3: Run** A: `sgradle :gallery:testDebugUnitTest --tests '*SignInTest'`. B: `xtest -only-testing:ScreenTests/SignInTests`. Expected: FAIL, no such screens.
- [ ] **Step 4: Implement** the listed components with every state `HO-3` names for them, then the screens. A screen is a function of its state and holds only what is purely visual: scroll place, focus, an open sheet. A text field keeps its text in the view-model's state, and its cursor itself.
- [ ] **Step 5: The walk.** `walk=2` plays Start → SignIn → SignInCode → AddDevice → Added → Main in the gallery with `FixtureModel`s. Test `pathTwoCanBeWalkedByTouch`: tap from the first to the last screen, and back from `SignInCode` to `SignIn`.
- [ ] **Step 6: Run** the tests of Step 2 and 5, the sweep for `signin`, `check-phone-sources`. Expected: PASS. Then `shoot.sh signin` and `shoot.sh signin --look large`, `small`. Look at every picture beside its artboard's numbers and texts, and list what differs.
- [ ] **Step 7: Commit:** A `android: sign in, add the phone and see Home`; B `ios: sign in, add the phone and see Home`

**Gate.** The controller compares the shots of both platforms with the artboards, and reads `HomeState` and `AddDeviceState` for fitness with the client's plan. The outcome is a list of corrections to Tasks 2 to 5, done before Task 7. If the same error would repeat in every family, this is the place to stop it.

### Task 6: The rest of the component library

**Ids:** `K-1-navigation` to `K-5-calls` as gallery pages with every state of `HO-3`, and the icon and launch screen of `K-6-system`.

**Files:** A: `screens/…/components/{Sheets,Toasts,CallBar,DmRows,MemberRows,Settings,Choices,Chips,Message,Attachments,MessageField,EmojiPicker,Dock,StageTile,FloatingPicture,EmptyAndLoading}.kt`, `gallery/…/families/Components.kt`, `gallery/src/test/…/ComponentTest.kt`, `gallery/src/main/res/mipmap-*` and the splash theme. B: `DillaUI/Sources/DillaUI/Components/` with the same names, `ScreenFixtures/Families/Components.swift`, `Gallery/ScreenTests/ComponentTests.swift`, the gallery's `Assets.xcassets/AppIcon` with dark and tinted versions.

**Interfaces:**
- Consumes: Task 5's components.
- Produces (Kotlin; the Swift views have the same names and arguments):

```kotlin
@Composable fun BottomSheet(size: SheetSize /* Small, Half, Full */, title: String, onClose: () -> Unit, content: @Composable () -> Unit)
@Composable fun ActionSheet(title: String, actions: List<SheetAction>, onClose: () -> Unit)
@Composable fun Question(title: String, text: String, main: SheetAction, onCancel: () -> Unit)
@Composable fun MessageView(message: MessageRow, onAction: (MessageAction) -> Unit)
@Composable fun MessageField(state: FieldState, onAction: (FieldAction) -> Unit)
@Composable fun ToastHost(toast: Toast?, onGone: () -> Unit)
data class MessageRow(val id: String, val author: Person, val own: Boolean, val time: String, val startsGroup: Boolean, val body: MessageBody,
  val replyTo: ReplyLine?, val files: List<FileCard>, val preview: LinkPreview?, val reactions: List<Reaction>, val thread: ThreadChip?, val marks: Set<MessageMark>, val actions: List<MessageActionKind>)
sealed interface MessageBody { Text(spans: List<Span>); Deleted; Unreadable; Blocked(shown: Text?) }
sealed interface Span { Plain(text); Mention(name, you); ChannelLink(name); Link(text); Spoiler(text); Code(text); Emoji(PictureRef, name) }
sealed interface FieldState { Open(text, place, reply: ReplyLine?, editing, files: List<FileCard>, suggestions: List<Suggestion>, left: Int?, slowFor: String?); Closed(reason: FieldClosed) }
```

  `actions` comes from the view-model: what a person may do is the client's rule, and the view shows the list it is given in the order of `K-3`.

- [ ] **Step 1: Write the failing tests** (`ComponentTest` / `ComponentTests`):
  - `behindASheetNothingIsReachable`: with a sheet open the semantics tree holds the sheet alone, its title first; after closing, focus is on what opened it.
  - `aToastIsSpokenOnce`: shown, state repeated with the same toast, 6 s on the clock: one announcement, then gone; `onGone` called once.
  - `aSwipeFromTheEdgeNeverReplies`: a drag right that starts 23 from either edge sends nothing on Android; one from 24 sends `Reply`. On iPhone a drag that starts in the system's edge zone pops the screen and sends nothing.
  - `everySwipeAndLongPressHasASpokenTwin`: the custom actions of a message and of a row equal the actions of its sheet.
  - `backClosesOneThingAtATime` (Android): keyboard, sheet, viewer, screen: four backs.
  - `aSheetFollowsTheFingerAndReducedMotionFades`: with reduced motion no position is animated.
  - `theStateIsInWordsNotOnlyInColour`: dock buttons, switches, presence and marks each carry a word.
  - `theFieldGrowsToFiveLinesThenScrolls`; at the largest text it starts at 64 and grows to three.
- [ ] **Step 2: Run** with `--tests '*ComponentTest'` / `-only-testing:ScreenTests/ComponentTests`. Expected: FAIL.
- [ ] **Step 3: Implement.** Sheets are our own on both platforms, because their heights, scrim and top edge are the design's. The switch is the system's on iPhone, tinted; on Android it is drawn in that shape, with the switch role. The icon is drawn from `icons.json`, not from a bitmap.
- [ ] **Step 4: Run** the tests, the sweep for `components`, `check-phone-sources`; `shoot.sh components` in all four looks. Expected: PASS; every state of `HO-3` is on a page.
- [ ] **Step 5: Commit:** A `android: the design's components, with every state`; B `ios: …` likewise.

---

## The family steps

Tasks 7 to 14 each build one family, part A on Android and part B on iPhone, and follow these steps. Each task names its ids, its types, and the tests that are its own.

**Files** of a family (`<F>` is `Join`, `Home`, `Conversation`, `People`, `Voice`, `Call`, `You`, `Notices` for Tasks 7 to 14; `<f>` is the same in small letters; Task 8 adds to the `home` files of Task 5): A: `screens/src/main/kotlin/chat/dilla/<f>/{<F>Model,<F>Screens}.kt`, `gallery/…/families/<F>.kt`, `gallery/src/test/…/<F>Test.kt`. B: `ScreenModels/Sources/ScreenModels/<F>.swift`, `ScreenFixtures/Families/<F>.swift`, `DillaUI/Sources/DillaUI/<F>/`, `Gallery/ScreenTests/<F>Tests.swift`. No other file, unless the task says so. **Consumes:** `ScreenModel`, `Shared`, the components of Tasks 5 and 6, `Catalogue.of(family)`.

- [ ] **F1: Write the types** given in the task, and a fixture for every id, made from `Cast`. Run `everyIdOfTheFamilyOpens`. Expected: FAIL, the ids have no screen.
- [ ] **F2: Write the task's own tests.** Run A: `sgradle :gallery:testDebugUnitTest --tests '*<F>Test'`; B: `xtest -only-testing:ScreenTests/<F>Tests`. Expected: FAIL.
- [ ] **F3: Implement the screens** from the artboards and the family's `T-` table. Where the table gives a behaviour that is the client's (a retry, a count, an order), the view shows the state and sends the action, and does no more.
- [ ] **F4: Add the family's walks** to the gallery, and `pathNCanBeWalkedByTouch`: every tap of the path from first to last, and back once.
- [ ] **F5: Run** F2's command, the sweep for the family, `check-phone-sources`. Expected: PASS.
- [ ] **F6: Shoot** `shoot.sh <family>`, and with `--look large` and `--look small`. Compare with the artboards; report every difference with its id.
- [ ] **F7: Commit** with the task's message.

### Task 7: Join by an invite, create an account

**Ids** (`join`): `Join`, `Account`, `RecoveryKey`, `SecondFactor`, `Code`, `Done`, `A-5.*`, `A-6.*`, `A-7.*`, `C-6.*`. **Table:** `T-A`, C4 in `T-C`. **Walk:** path 1.

```kotlin
data class JoinState(val invite: String, val host: String, val known: Boolean, val problem: InviteProblem?, val busy: Boolean)
enum class InviteProblem { Expired, NotAccepted, NotForAServer, NotAnInvite, NoNewAccounts, Failed }
data class AccountState(val instance: String, val name: String, val password: String, val nameTaken: Boolean, val passwordTooShort: Boolean, val terms: Terms?, val dropped: Boolean, val busy: Boolean)
data class RecoveryKeyState(val instance: String, val handle: String, val groups: List<String>, val saved: Boolean)
data class FactorState(val instance: String, val handle: String, val passkeyPossible: Boolean)
data class AuthenticatorState(val setupKey: List<String>, val digits: String, val wrong: Boolean, val busy: Boolean)
data class BackupCodesState(val codes: List<String>, val saved: Boolean)
data class WelcomeState(val instance: String, val handle: String, val history: Restoring?)      // A-7
data class JoinServerState(val server: String, val handle: String, val instance: String, val problem: InviteProblem?, val busy: Boolean)  // C-6
```

**Tests:** `theKeyScreenOffersNoCopy` (no action, menu or selection copies the key; `T-A` forbids it); `theNextStepWaitsForTheTick`; `theKeyIsReadAloudGroupByGroup`; `fourGroupsStayInARowAtTheLargestText` (the key stops at 25); `bothFieldProblemsShowAtOnce`; `aDroppedConnectionKeepsEveryField`; `theTermsAreShownOnlyWhenGiven` (they belong to the store version).

**Commit:** `android: join by an invite and create an account` / `ios: …`

### Task 8: Home, Messages, Activity and search

**Ids** (`home`): `Servers`, `DMs`, `Activity`, `C-2.*` to `C-5.*`, `G-1.*`, `G-2.2`, `G-2.3`, `G-3.*`, `41-3.1`. **Tables:** `T-C`, `T-G`, `T-41`. **Changes also:** `home/HomeScreen` (the dropdown and the sheets). **Walk:** none of its own; the four tabs and the server switch are connected.

```kotlin
data class ServersState(val groups: List<InstanceGroup>)       // one group: no instance line is shown (T-C)
data class InstanceGroup(val host: String, val handle: String, val reachable: Boolean, val lastSeen: String?, val servers: List<ServerRow>)
data class DmsState(val rows: Loadable<List<DmRow>>, val online: Int, val connection: ConnectionLine?, val callBar: CallBar?, val tabs: TabMarks)
data class DmRow(val id: String, val people: List<Person>, val title: String, val preview: DmPreview, val time: String, val mark: Mark, val muted: Boolean, val callTime: String?)
data class NewDmState(val query: String, val people: List<Pickable>, val button: NewDmButton)
data class ActivityState(val fresh: Loadable<List<ActivityRow>>, val earlier: List<ActivityRow>, val canShowOlder: Boolean)
sealed interface ActivityRow { Mention(id, person, channel, server, text, time, unread); UnreadDm(id, person, text, count, time); MissedCall(id, person, time); Gone(id, channel); DeletedMessage(id, place, time) }
data class Pickable(val person: Person, val picked: Boolean)        enum class NewDmButton { Off, Message, StartGroup }
sealed interface Loadable<out T> { Loading; Failed; Ready(value: T) }   // in Shared
data class SearchState(val query: String, val scope: SearchScope, val channels: List<HomeRow.Channel>, val people: List<Person>, val messages: Loadable<List<Hit>>, val since: String?)
data class Hit(val id: String, val person: Person, val place: String, val time: String, val text: List<Span>, val gone: Boolean)
sealed interface SearchScope { Everywhere; Channel(name); DirectMessages; ThisConversation }        enum class NotifyChoice { All, Mentions, Nothing }
data class NotifyChoiceState(val channel: String, val choice: NotifyChoice, val serverDefault: NotifyChoice)
sealed interface LeaveState { Asked(server); Leaving(server); Owner(server); Failed(server, code) }
```

**Tests:** `aLoadingListKeepsItsHeaderAndTabs`; `aRowThatIsStillCheckedShowsNoFalseCount` (`41-3.1`); `aMutedChannelSaysSoAndShowsNoCount`; `aFoldedCategoryKeepsItsUnreadChannels`; `anUnreachableInstanceDoesNotGreyTheOthers`; `anEmptyActivityIsNotALoadingOne`; `aHundredChannelsScrollUnderTheHeader`; `theListDoesNotJumpWhenARowMovesUp` (a new message reorders the DMs while the finger is down: the press opens the row it began on).

**Commit:** `android: Home, Messages, Activity and search` / `ios: …`

### Task 9: The conversation and writing

**Ids** (`conversation`): `Channel:*` without `messageType=proportional` (see below), `DM:*`, `D-1.*` to `D-6.*`, `E-1.*`, `E-2.*`, `E-3.2`, `F-1.*`, `I-3.*`, `K-4.2`, `41-1.*`, `41-2.*`, `41-3.2`, `41-4.3`, `44-2.*`, `48-1.1`, `48-1.2`, `410-1.2`, `414-1.*`; Android also `AN1-1.2`, `AN1-1.3`, `AN1-2.1`. **Tables:** `T-D`, `T-E`, `T-F`, `T-41`, `T-48`, `T-413`. **Walks:** paths 3 (from the message; the notification is the system's) and 4 (the picker is a stand-in with one placeholder picture).

`messageType=proportional` is an alternative the designer drew for Q9; the values name one family for messages, mono. Its entry in the list is `later`, with that reason.

```kotlin
data class ConversationState(val place: Place, val connection: ConnectionLine?, val banner: ConversationBanner?, val callBar: CallBar?, val content: Content, val field: FieldState, val news: NewsLine?)
sealed interface Place { Channel(name, server, members: Int, canSeeInfo); Dm(person, status: String?); Group(title, people); Thread(channel, server) }
sealed interface Content { Loading(slow: Boolean); WaitingForConnection; WaitingForUpdate(instance); Rows(rows: List<ConversationRow>, atOldest: Boolean) }
sealed interface ConversationRow { Day(text); NewMessages; Message(MessageRow); QuietCall(time); MissingBefore(date); Beginning(place); NotOnThisDevice }
sealed interface ConversationAction { Act(messageId, action); OpenActions(messageId); LoadOlder; Field(FieldAction); Banner; OpenInfo; Call; OpenPicture(messageId, fileId); OpenThread(messageId); OpenNews; Back }
sealed interface ConversationBanner { BackAfterNinetyDays; MessageGone; TrustStop(TrustStop) }        // TrustStop, Trust: Shared, because Tasks 9 to 11 use them
sealed interface NewsLine { Direct(person); Mention(person, channel, server) }
data class ViewerState(val pictures: List<PictureRef>, val index: Int, val author: String, val time: String, val saving: SaveProblem?)
data class PinsState(val pins: Loadable<List<MessageRow>>)
data class ThreadsState(val threads: Loadable<List<ThreadRow>>)      data class ThreadRow(val id: String, val first: String, val replies: Int, val last: String)
data class AttachState(val cameraBlocked: Boolean)                   enum class SaveProblem { Blocked, Failed }
data class TooLargeState(val name: String, val size: String, val smaller: String?)
```

**Tests:**
- `theFieldAndOneMessageAreVisibleAtTheWorst`: `48-1.1` at 360 x 640, largest text, keyboard 236, a reply, the mention list and three files. The field is whole; at least one line of the conversation shows.
- `theSheetKeepsItsMessageWhenTheListMoves`: open the actions of one message, insert two rows above and delete a third, choose "Delete": the action names the first message's id. If that message itself is deleted meanwhile, the sheet closes and sends nothing.
- `aSwipeFromTheEdgeNeverReplies`, on the real list.
- `theDraftSurvivesEveryStateOfTheScreen`: as in Task 5, with `Closed` and back to `Open` included.
- `theViewStaysOnTheMessageWhenOlderOnesLoad`; `nothingJumpsWhenMessagesComeIn` (`41-2.2`): the message under a fixed point keeps its place within 1.
- `aNewMessageIsSpokenOnlyInTheOpenConversation`, once, as "{name}: {text}".
- `aMessageIsReadInTheDesignsOrder`: `D-3.1` against `T-413`.
- `aBlockedMessageShowsNothingUntilAsked`: neither text nor preview is in the tree, spoken or drawn. The same for a spoiler.
- `aThousandRowsAreNotAllBuilt`: a list of 1,000 rows composes fewer than 60.

**Commit:** `android: conversations, threads and writing` / `ios: …`

### Task 10: People, reporting, blocking and safety numbers

**Ids** (`people`): `ChannelReport:*`, `ReportLate`, `H-1.*` to `H-4.*`, `G-2.1`, `44-4.*`, `44-5.1`, `44-5.2`. **Tables:** `T-H`, `T-44`. **Walk:** path 8.

```kotlin
data class MembersState(val groups: Loadable<List<MemberGroup>>)   data class ProfileState(val person: Person, val roles: List<Role>, val moreRoles: Int, val bio: String?, val relation: Relation, val trust: Trust, val actions: List<ProfileActionKind>)
data class StatusState(val chosen: Presence, val message: String, val failed: Boolean)
data class ReportState(val message: MessageRow, val channel: String?, val instance: String, val alsoBlock: Boolean, val step: ReportStep)
sealed interface ReportStep { Asking; Sending; Sent(blocked: Boolean); Deleted; Refused(code); Offline; TooLate }
data class DmInfoState(val person: Person, val muted: Boolean, val history: HistorySharing, val trust: Trust)
data class CompareState(val name: String, val blocks: List<String>, val ticked: Boolean)
data class MemberGroup(val title: String, val members: List<Person>)   data class Role(val name: String)
enum class Relation { You, Other, Blocked, Left, Bot }                  enum class HistorySharing { Off, OnForYou, OnForEveryone }
enum class ProfileActionKind { Message, Call, Mute, ReportAMessage, Block, Unblock, Compare }
// in Shared since Task 4: enum class Trust { FirstSeen, NotCompared, Verified, Changed }
// sealed interface TrustStop { PersonChanged(name); UnknownDevice; OtherIdentity; NothingToCompare }
```

**Tests:** `theReportNamesTheMessageThatWasPressed` (the list moves between press and sheet; the sheet shows and sends the pressed one); `aReportIsNeverSentTwice` (two quick taps give one action, and `Sending` takes none); `blockingIsNotTickedForYou`; `theSheetSaysWhoReadsIt` (instance named, "without a reason"); `aStopNeverAccuses` (the texts of `44-4` and `44-5` are the ones used); `verifiedNeedsTheTick`; `twelveBlocksStayFourInARow`; `yourOwnProfileOffersNoBlock`.

**Commit:** `android: people, reports, blocking and safety numbers` / `ios: …`

### Task 11: Voice channels and watching

**Ids** (`voice`): `VoicePreview`, `VoiceRoom:*` and the `Room…` artboards except those marked `later`, `RoomWide:*`, `RoomWideZoom`, `HomeVoice`, `ChannelVoice`, `HomePip`, `J-1.*` to `J-5.*`, `J-6.2`, `J-6.3`, `L-1.*`, `L-2.1`, `410-2.2`. The first version's room (`RoomV1`) has none of the tools marked later. **Tables:** `T-J`, `T-413`. **Walks:** paths 5 and 7.

```kotlin
data class VoicePreviewState(val room: String, val server: String, val people: List<VoicePerson>, val door: Door)
sealed interface Door { Open(leaves: String?); Full(n, max); HeldBack(TrustStop?); NetworkBlocks(instance); Gone; Failed; Joining }
data class RoomState(val room: String, val server: String, val people: List<VoicePerson>, val stage: Stage, val banner: RoomBanner?, val dock: DockState, val sheet: RoomSheet?)
data class VoicePerson(val person: Person, val you: Boolean, val speaking: Boolean, val voice: VoiceMark /* None, Muted, Deafened, MutedByModerator, Idle */, val sharing: Boolean, val camera: Boolean)
sealed interface Stage { None; Offered(by, quality, watchers, mobileData); Watching(tiles: List<StageTileState>, volume: Int?) }
sealed interface RoomBanner { SharingRuns(by); ShareStarted(by, quality); ShareOnMobileData(by); ShareEnded(by); SharerLeft(by, room); Weak; Rejoining(room); Moved(room, back: String?);
  MutedByModerator; NoMicrophone; MicrophoneBlocked; PausedSafetyNumber(name); PausedUncheckedDevice; OnHoldForPhoneCall }
enum class OutputKind { Speaker, Earpiece, Headset }   data class Output(val id: String, val name: String, val kind: OutputKind, val inUse: Boolean)
sealed interface RoomSheet { Outputs(OutputState); PersonMenu(person: VoicePerson, volume: Int, mutedForYou: Boolean) }
data class StageTileState(val id: String, val by: String, val picture: PictureRef, val isCamera: Boolean, val quality: String, val lowered: Boolean, val watchers: Int, val phase: TilePhase /* Starting, Live, Paused */, val hasSound: Boolean, val onStage: Boolean)
data class DockState(val mic: Mic /* On, Muted, Off */, val deafened: Boolean, val output: OutputKind)
data class OutputState(val outputs: List<Output>, val more: Boolean)
sealed interface RoomEnd { Lost; Closed; TakenOver; Disconnected; Removed(server) }
```

The picture on the stage is a `PictureRef`; M4 replaces its source by a video view behind the same interface.

**Tests:** `everyBannerHasItsWords` (all 14); `mutedReadsMutedEverywhere` (dock, call bar, list, spoken); `leaveIsAlwaysThere` (every state of the room, the largest text and sideways included); `fiveJoiningAreSpokenAndASixthIsNot`; `theRoomIsAListAtLargeText` (from a factor of 1.5); `turningThePhoneKeepsTheShareAndTheMute`; `hiddenControlsCanBeFoundByAScreenReader`; `zoomHasButtonsForAScreenReader`; `theSmallPictureKeepsClearOfTheFieldAndTheCallBar`; `watchingNeverStartsByItself` (the first `Watch` action comes from a tap).

**Commit:** `android: voice channels and watching` / `ios: …`

### Task 12: DM calls

**Ids** (`call`): `Call:*`, `Calling`, `DMInCall`, `K-2.2`, `K-3.*`, `K-4.1`, `410-1.3`. **Table:** `T-K`. **Walk:** path 6 from the moment our screen opens; the ringing screen is the system's (M4).

```kotlin
data class CallState(val people: List<Person>, val title: String, val phase: CallPhase, val dock: DockState, val outputs: OutputState?)
sealed interface CallPhase { Ringing; Live(time, speaking: Boolean); Ended(time); NoAnswer; Declined; NotRung; Offline; ListeningOnly }
enum class CallAction { Mute, Unmute, ChooseOutput, Message, End, CallAgain, BackToConversation, OpenSettings }
```

**Tests:** `endIsWhereTheDesignPutsItInEveryPhase`; `endingCannotBePressedTwice`; `fourButtonsBecomeTwoRowsAtTheLargestText` (`410-1.3`, each with its word); `everyEndSaysWhatHappened`; `readingTheConversationKeepsTheCallBar`; `theTimeIsNotSpokenEverySecond`.

**Commit:** `android: calls with one person or a group` / `ios: …`

### Task 13: You, settings, and deleting the account

**Ids** (`you`): `You`, `M-1.*` to `M-4.*`, `I-2.*`, `Delete`, `DeleteApp:*`, `DeleteOwner`, `Deleted`, `410-2.1`. **Table:** `T-M`. **Walk:** path 9 twice: the first version up to "Continue on {instance}", then `Deleted`; the store version inside the app.

```kotlin
data class YouState(val me: Person, val instance: String, val groups: List<SettingsGroup>)
data class SettingsGroup(val title: String?, val rows: List<SettingsRowKind>)
data class ProfileEditState(val me: Person, val displayName: String, val status: String, val bio: String, val saving: Saving /* Idle, Busy, Saved, Failed */)
data class SecurityState(val factors: List<Factor>, val backupCodesLeft: Int)             data class Factor(val id: String, val name: String, val isPasskey: Boolean)
data class DevicesState(val own: Device, val others: List<Device>, val sync: Boolean, val backup: BackupUse?)
data class Device(val id: String, val name: String, val lastSeen: DeviceSeen /* AddedToday, Now, LongAgo, At(time) */)
data class VoiceSettingsState(val noiseSuppression: Boolean, val callSounds: Boolean, val ring: Boolean)       data class AppearanceState(val animations: Animations /* System, Reduce, Full */)
data class PrivacyState(val blocked: List<Person>, val previews: Boolean)                 data class SafetyNumbersState(val people: List<PersonTrust>)      data class PersonTrust(val person: Person, val trust: Trust)
data class AboutState(val version: String, val instance: String, val connected: Boolean, val contact: String?)
data class StorageState(val total: String, val instances: List<Used>, val pictures: String, val oldMessages: String, val backup: BackupUse?)
data class Used(val name: String, val size: String)      data class BackupUse(val used: String, val of: String)
data class DiagnosticsState(val connected: Boolean, val delay: String?, val node: String?, val inVoice: Boolean, val errors: List<LastError>)     data class LastError(val code: String, val time: String)
data class NotifyGroup(val server: String, val choice: NotifyChoice, val everyone: Boolean)     enum class LockScreenCalls { Allowed, Off }
data class NotificationSettingsState(val doNotDisturb: Boolean, val blockedBySystem: Boolean, val servers: List<NotifyGroup>, val direct: NotifyChoice, val lockScreenCalls: LockScreenCalls?)   // the last on Android only
data class SignOutState(val key: String, val helpers: Set<KeyHelper>, val problem: KeyProblem?, val busy: Boolean)
data class DeleteState(val handle: String, val instance: String, val goes: List<DeleteLine>, val stays: List<DeleteLine>, val way: DeleteWay)
sealed interface DeleteWay { InstancePage; InApp(step, password, understood, busy); OwnsServer(server, members) }
data class ConfirmState(val way: ConfirmWay, val wrong: Boolean, val tookTooLong: Boolean, val busy: Boolean)
```

`SettingsRowKind` has one case for each row of `You`; `DeleteLine` one for each line of `Delete` and `DeleteApp`. Item 1 of the decisions is why they are cases and not texts.

**Tests:** `signOutWaitsForAllFiftyTwo`; `deletingNeedsBothThePasswordAndTheTick`; `deletingCannotBePressedTwice`; `aSwitchSaysOnOrOff` (seen and spoken); `aHintMovesUnderItsRowAtTheLargestText` (`410-2.1`); `diagnosticsNameNobody` (no handle, server or device is on the page beyond what `M-4.2` draws); `whatWasTypedInAProfileSurvivesASaveThatFails`; Android: `theLockScreenRowIsThereOnlyWhenAsked`.

**Commit:** `android: you, settings and deleting the account` / `ios: …`

### Task 14: Explainers and whole-screen messages

**Ids** (`system-messages`): `A-8.1`, `A-8.3` (iPhone only), `A-9.*`, `41-4.1`, `41-4.2`, `44-1.1`, `44-3.*`, `44-6.1`, `N-1.*`, `N-2.*`; Android also `AN5-1.3`, `AN5-2.1`, `AN5-2.3`, `AN5-3.1`. **Tables:** `T-A` (A5), `T-41`, `T-44`, `T-N`, `T-AN`.

```kotlin
data class ExplainerState(val need: Need, val refusedForGood: Boolean)
sealed interface Need { Notifications; Microphone(room); Camera; SavePictures; HomeNetwork(instance); LockScreenCalls; Headset; NoPushService }   // the last three on Android only
sealed interface WholeScreen { Starting; CouldNotStart(code); DataUnreadable; AppTooOld(instance, inStore: Boolean); InstanceTooOld(instance); SignedOut(instance); AppOlderThanData }
sealed interface Notice { ActionFailed(code); CouldNotSave; Unreachable }
```

**Tests:** `everyExplainerSaysWhatWorksWithout`; `refusedForGoodLeadsToTheSettings` (the main button's word and action change); `cameraAndPhotosAreDrawnToo` (in `T-A` only as text, so they have fixtures beyond the artboards); `anotherInstanceIsAlwaysOneTapAway` (every `WholeScreen` that concerns one instance); `resettingAsksFirst`; `theLaunchScreenDoesNotFlash` (its ground is `ground`, and `Starting` draws the same mark in the same place).

**Commit:** `android: explainers and whole-screen messages` / `ios: …`

---

### Task 15: Proof, CI jobs and READMEs [Linux], one step [Mac]

**Files:**
- Create: `scripts/phone-shots.mjs`, `scripts/phone-shots.test.mjs`, `clients/android/README.md`, `clients/ios/README.md`, `clients/phone-core/README.md`
- Modify: `.github/workflows/mobile.yml`, `scripts/check-ci-workflow.mjs` and its test, `.github/dependabot.yml` (Gradle in `clients/android`)

**Interfaces:**
- Produces: `node scripts/phone-shots.mjs [--check]`: writes `$SHELL_OUT/shots/index.html` (by family: id, title, iPhone and Android side by side, every look), and with `--check` exits 1 when a shot that the list asks for is missing, or is older than the newest commit of its platform's folder.

- [ ] **Step 1: Write the failing tests:** `a missing shot is named`; `a shot no list asks for is named`; `the page loads nothing from outside`. Run `node --test scripts/phone-shots.test.mjs`. Expected: FAIL. Implement. Expected: PASS.
- [ ] **Step 2: Turn the family filter of both sweeps off,** so that an id without a screen fails. Run both sweeps in full. Expected: PASS. The kinds left out are `system`, `web`, `later` and `table`.
- [ ] **Step 3 [Mac]:** `shoot.sh all` in every look, and all nine walks as recordings of at most 20 s (`simctl io recordVideo`). The controller copies `$SHELL_OUT/shots/ios` to Linux.
- [ ] **Step 4:** the same on the emulator, then `phone-shots.mjs --check`. Expected: exit 0.
- [ ] **Step 5: One pass by ear** on each device with the screen reader's own order: Android `uiautomator dump` of five screens (`Main`, `Channel`, `AddDevice`, `RoomWatch`, `ChannelReport:start=report`) compared with `spoken`. On iPhone `SweepUITests` has done it. **Say in the report** that nobody has listened to TalkBack or VoiceOver on a phone.
- [ ] **Step 6: Add the CI jobs.** `android` (Linux: `:gallery:testDebugUnitTest`, `:gallery:assembleDebug`, no emulator), `ios-models` (Linux, the Swift image pinned by the digest the spike uses), `ios` (one Mac, `concurrency` group `mobile-mac`, only for `clients/ios/**` and `clients/phone-core/**`: `ScreenTests` and `SweepUITests`, unsigned). `mobile-ok` needs all of them. Run `npm run test:ci-check && npm run check:ci`. Expected: PASS.
- [ ] **Step 7: Write the READMEs,** a page each at most: build, run on the emulator or simulator, open one id, regenerate values and words, re-shoot, where a new word goes, and what is not here (network, core, push, calls). No machine's paths.
- [ ] **Step 8: Run** `npm test`. Expected: PASS. **Commit:** `phones: every state is shot side by side, and CI builds and tests both`

**For the owner:** `$SHELL_OUT/shots/index.html`, to open in a browser. The report gives the number of states per platform, the differences from the artboards that remain, and what waits for M2, M3, M4 and M6.
