# Releasing dilla

Dilla ships two products from this repository, each with its own tags, release notes, workflows and version line:

| | Server | Desktop |
|---|---|---|
| What | `dillad`, `dillabot`, the Bot's native helper, the wasm core and the two installers | the native app `dilla-desktop` (Linux, macOS, Windows) |
| Tag | `server-v0.2.0` (`v0.1.0-gpui17` and older keep the old `v` form) | `desktop-v0.2.0-alpha.29` (`desktop-gpui-v0.2.0-alpha.28` and older keep the old form) |
| Notes | `docs/releases/server/<version>.md` | `docs/releases/desktop/<version>.md` |
| Workflow | `server-release.yml` ("server release") | `desktop-release.yml` ("desktop release"), then `desktop-sign.yml` ("desktop sign") |
| Needs a green | `server` run on the tagged tree | nightly or release `desktop-gpui` run on the tagged tree |

`<version>` is the tag without its prefix. A version has exactly one tag: a server version below 0.2.0 is a `v` tag
and 0.2.0 or later is a `server-v` tag. A desktop version must be 0.2.0 or later in either form, so Electron's
`desktop-v0.1.0-beta.5` is never a native release. A release is a prerelease exactly when its version holds a `-`.

Both products share two things: the releases feed (`releases.json`, the newest 20 releases with their notes, which
`dillad` polls so the Bot can post them) and the Pages site that serves the feeds.

Never edit a published release. Releases here are immutable once published; a mistake is fixed forward with the next
version.

## The notes and their Wire line

Write the notes before you tag, as the pull request that ships the release:

- `docs/releases/server/<version>.md` for the server, for example `0.2.0.md`;
- `docs/releases/desktop/<version>.md` for the desktop, for example `0.2.0-alpha.29.md`.

The notes are for the people who run or use the product, in plain words: what changes for them, what to do before
upgrading and what to do to roll back. Notes for tags from before the split stay in `docs/deploy/releases/`, where the
old tags find them.

Desktop notes above `0.2.0-alpha.54` also have a `## What's new` section, after the opening paragraph about server
compatibility. It becomes the Microsoft Store listing's "What's new in this version", so write it for a Store customer:
2 to 4 lines, as paragraphs or list items, about what they will notice. No ids, no issue or pull request numbers, no
wire or server version talk.

```markdown
## What's new

- A new device gets your message history within minutes.
- Messages show as soon as they arrive after a reconnect.
```

`npm run check:release-notes` demands a non-empty section. The submission sends it as plain text, cut at the end of a
sentence or line within 1500 characters, and fails before it asks the Store anything when the section is missing.

Every notes file has **exactly one line** that reads `Wire: <N>`, for example `Wire: 7`: the wire version that
release speaks. The newest file of each product (by version, not by name) must state the wire the code speaks now,
which is `WireVersion` in `internal/auth/session.go` and `WIRE_VERSION` in `core/dilla-core/src/lib.rs`; those two must
agree. An older file keeps the wire it shipped. `npm run check:release-notes` checks this in CI, so a wire bump
cannot merge with notes that still say the old number.

Desktop notes may also have **one line** that reads `Server: <version>`, for example `Server: 0.6.0`, next to the
`Wire:` line. It says that this desktop release goes out together with that server release, and must wait for it
([Release the server and the desktop together](#release-the-server-and-the-desktop-together)). The rules, which the
same check enforces:

- `<version>` is a server version whose notes file `docs/releases/server/<version>.md` exists, so both notes ship in
  the one pull request, and that file states the same `Wire:` as the desktop notes: the line cannot name a server
  release that speaks another wire;
- desktop notes **must** have the line when their `Wire:` differs from the desktop notes before them (the next lower
  version). Every notes file above `0.2.0-alpha.47` is asked, not only the newest, so the notes of a later alpha
  that exist already do not hide the file that changes the wire;
- any other desktop release may have it, when it needs its server release for another reason;
- server notes never have it, and no notes file has two.

One case the check cannot see, because it does not know which release went public: a release that named its server
release and was then given up. **Rename its notes file for the alpha that replaces it, and keep the `Server:` line.
Never leave the old file beside a new one.** The new file would state the same wire as the old one, would not be
asked for the line, and the replacing release would go out unheld, on a new wire with no server release.

The line is a promise the sign workflow keeps: for a release whose notes have it, "desktop sign" refuses at its gate
unless the release will really be held.

What the GitHub release shows:

- **Server:** the notes file, then a generated table of which files changed since the previous server release
  (`changed`, `byte-identical`, `new`, `removed`, and whether `dillad.prev` and the other rollback files are real).
  Never write that table, or the words "byte-identical", by hand: the check refuses them. Without a notes file the
  release shows the generated table and then GitHub's own list of changes.
- **Desktop:** the notes file, then the alpha banner, the install table for every Linux file, how to check a download,
  and the pull requests merged since the previous desktop release. The workflow refuses a desktop tag whose notes file
  is missing.

## Server

### Cut a release

1. Write `docs/releases/server/<version>.md` (with its `Wire:` line) and merge the pull request. A server tag
   without its notes file still releases, but with only the generated change table and GitHub's list of changes, and
   a published release cannot be edited: write the notes first.
2. Tag the merge commit and push the tag, once:

   ```sh
   git tag server-v0.2.0 <merge sha>
   git push origin server-v0.2.0
   ```

   **Until the tagged commit's own `server` run on `main` has started, merge nothing to `main`.** Pushes to `main` run
   one at a time and only the newest one waits, so another merge would replace a run that is still waiting, and the
   gate then refuses the tag. See whether it has started:

   ```sh
   gh run list --workflow server.yml --branch main --event push --commit <merge sha> \
     --json databaseId,status,conclusion --jq '.[] | "run \(.databaseId): \(.status) \(.conclusion)"'
   ```

   It prints one line, such as `run 51786016212: in_progress`. **`in_progress` means started**, and `completed success`
   means done: a later merge cancels neither. `completed` with
   any other word means the gate will refuse the tag: `docs/dev/testing.md`, "When the gate refuses". With `pending`,
   any other status or no line at all, wait and ask again. Without `--json`, a terminal shows
   the same `*` for a waiting run and a started one.

3. Watch "server release". The `tag` job checks that the tag is the ref the run is on, that the commit is on `main`
   and that the tree has a green `server` run on `main` (never a pull request run; the gate waits up to 150 minutes for
   one that is still running: `scripts/server-release-gate.mjs`). The build jobs make `dillad` and `dillabot` for
   amd64 and arm64, the Bot's native helper and the wasm core. The `release` job stamps the tag into
   `install.sh` and `install-bot.sh`, writes `SHA256SUMS` over the nine files, builds the notes, attests all ten files
   (a signed statement of which workflow and commit built them, with one retry when Sigstore answers an error) and
   creates the release in one step, so an incomplete release is never public. Without the attestations there is no
   release: re-run the failed job.
4. When it succeeds, "releases feed" starts by itself and lists the new release (below).
5. Check the published release, every file of it (`gh attestation verify` takes one file at a time):

   ```sh
   gh release download server-v0.6.1 --dir check && cd check
   sha256sum --check --strict SHA256SUMS
   for file in *; do
     gh attestation verify "$file" --repo dilla-chat/dilla \
       --signer-workflow dilla-chat/dilla/.github/workflows/server-release.yml \
       --source-ref refs/tags/server-v0.6.1 || { echo "NOT VERIFIED: $file"; break; }
   done
   ```

   Releases before `server-v0.6.1` have no attestations.
6. Tell the person who runs production to upgrade: `install.sh --upgrade` and then `install-bot.sh --upgrade` of the
   same release, as `docs/deploy/README.md` describes.

Nothing in a server release changes the desktop app, and no desktop workflow runs.

### Dry run

The tag `v0.0.0-dryrun.<n>` (for example `v0.0.0-dryrun.1`) runs every job and stops at a **draft** release: nothing
is published and the releases feed lists nothing new. "server release" reads the version `0.0.0-dryrun.<n>` from that
tag and treats exactly that version as a dry run. It is always the old `v` form: `server-v0.0.0-dryrun.<n>` is not
a valid tag, because a `server-v` version must be 0.2.0 or later. The release-tag ruleset protects every `v*` tag
from deletion but excludes `refs/tags/v0.0.0-dryrun.*`, so you can delete the draft and the tag afterwards:

```sh
gh release delete v0.0.0-dryrun.1 --yes
git push origin :refs/tags/v0.0.0-dryrun.1
```

### When a server run fails

- Failed before the release was created: fix the cause on `main`, then re-run the failed jobs. Or run the workflow by
  hand (Actions, "server release", Run workflow, **Use workflow from: the tag itself**, and type the same tag). The
  `tag` job refuses a mismatch.
- Failed during the upload: it may have left a **draft**. Delete it (`gh release delete <tag> --yes`, keeping the tag)
  and run the workflow by hand as above. A release that already exists, draft or published, is refused.
- A tag on the wrong commit, or a fix needed after tagging: the "release tags" ruleset refuses to delete or move a
  release tag, published or not. Delete its draft if there is one, land the fix, and release the next version (bump
  the version in the notes file name) from the fixed commit. The old tag stays, unreleased.
- A refused gate: no green `server` run on the tree, or a tag on a `main` commit whose `server` run was cancelled.
  `docs/dev/testing.md` has the recovery for each.

## Desktop

The native app is released as an **alpha**: `dilla-<v>-linux-x64.{AppImage,tar.gz,deb,rpm,aur.tar.gz}`,
`dilla-<v>-mac-arm64.{dmg,zip}`, `dilla-<v>-win-x64-setup.exe` and `SHA256SUMS` over all eight, each with a GitHub
build-provenance attestation. The Windows MSIX for the Microsoft Store is a workflow artifact
(`desktop-gpui-win-msix`), never a release asset ([Microsoft Store](#microsoft-store)). The AUR recipe is a release asset only: nobody publishes it to the AUR.

A desktop release is two workflows. "desktop release" runs from the tag, uses no secret and leaves a **draft** with
the Linux files. When it goes green, "desktop sign" starts by itself. GitHub always runs **main's** copy of it, never
the tag's, and it is the only workflow that touches the Apple and update-signing keys.

### Cut a release

1. In the pull request that ships the release, set `version` in `clients/desktop/dilla-desktop/Cargo.toml` to the
   release's version (`0.2.0-alpha.N`), with its `Cargo.lock` line, and write
   `docs/releases/desktop/0.2.0-alpha.N.md` with its `Wire:` line and its `## What's new` section. The tag must equal the
   Cargo version: the gate refuses anything else.
2. Merge it. You do not wait for a second CI run on the merge commit. The tag job needs a green `desktop-gpui`
   `[nightly]` or `[release]` run on the tagged commit's tree and no open `ci-nightly` issue; a `[pr]` run never
   counts. With no such run it starts a `[release]` run on the tag and waits up to 150 minutes for it
   (`scripts/server-release-gate.mjs --workflow=desktop-gpui`). That run leaves out the two Bot shards when main's push
   run on the tree has both Bot jobs green or running, and the gate counts the push jobs instead. You may merge to
   `main` while the gate waits: a merge does not cancel a push run that has started, and the gate does not count on one
   that has not. The tiers, and what to do when the gate refuses, are in `docs/dev/testing.md`.
3. First check the pinned Windows bridge, on the merge commit. A wrong pin cannot be fixed after the tag:

   ```sh
   node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json
   ```

   Then tag the merge commit and push the tag, once:

   ```sh
   git tag desktop-v0.2.0-alpha.N <merge sha>
   git push origin desktop-v0.2.0-alpha.N
   ```

   Never put a new desktop tag on a commit from before the Bot's test job was split in two. The gates count the jobs by
   the names they have now, `gpui-linux-x64-bot` **and** `gpui-linux-x64-bot-app`, and runs on an older tree have only
   the first. The tag's own copy of the gate may pass it, but "desktop sign" runs main's copy, which refuses ("does not
   have both ... jobs green") on every run, a fresh one too. For the same reason the pull request with the split may
   merge only when 0.2.0-alpha.48, the last release from an older tree, is **public**, not merely gated; it has been
   since 2026-12-25. The same holds for any later change of those two names. If a draft is stranded this way, put the
   old one-job rule back on `main`. Changing `BOT_JOBS` alone fails the gate's tests, so take both files whole from
   the last tag that had the rule:

   ```sh
   git checkout desktop-v0.2.0-alpha.48 -- scripts/server-release-gate.mjs scripts/server-release-gate.test.mjs
   ```

   Merge that, dispatch a fresh "desktop sign", and restore the new files afterwards. This is untried: nobody has had to
   do it yet. A server tag is not affected: its gate reads only the `server` workflow's runs.

4. Watch "desktop release": `tag` checks the tag, the [Windows bridge pin](#microsoft-store) and the notes file,
   `build-linux` builds and packages, `smoke` installs every asset in clean Ubuntu, Debian, Fedora and Arch containers
   (and over beta.5's deb and rpm) and launches the AppImage, and `publish` creates the **draft** prerelease with every
   Linux file and checks it against `SHA256SUMS`.
5. "desktop sign" then runs on its own:
   - `gate` re-derives everything from the API: the tag and its commit, that the triggering run is the release run for
     that tag, that the commit is on `main`, that the Cargo version is the tag's, that the tree still has a green
     nightly or release run and no `ci-nightly` issue is open (this gate never starts a run), that no newer desktop
     release is public, and that the draft holds exactly the Linux files from `github-actions[bot]`. When the desktop
     notes name a server release (a `Server:` line), it also checks that the hold is on and lets `main` deploy. It
     checks them against `SHA256SUMS` and runs
     `gh attestation verify` on each.
   - `build-mac` (signed, notarized and stapled) and `build-win` (the MSIX) build the gated commit. `build-win` also
     fetches the pinned Windows setup, unsigned for the alpha ([Microsoft Store](#microsoft-store)).
   - `sign` signs the update feed over all eight files. For a `desktop-v` tag it also re-signs the frozen
     `gpui-alpha/` feed (below).
   - `attach` attaches the macOS and Windows files, rewrites `SHA256SUMS` over all eight, re-downloads everything and
     checks it against `SHA256SUMS` and the signed feed. The release is still a draft, now complete.
   - `publish` checks the release once more (the same release, nine files, the `SHA256SUMS` that `attach` uploaded,
     every file the signed feed's). Then it asks again whether a newer desktop release is public and, for a release
     whose notes name a server release, whether the hold still has its reviewer. Only then does it publish. It starts by itself when `attach` is done, unless the
     release is held
     ([Release the server and the desktop together](#release-the-server-and-the-desktop-together)).
   - `store-submit` sends the MSIX to the Microsoft Store (below). It never holds back the release or the feed.
   - `feed` checks that the release is public, commits the signed feed to the Pages branch (below) and checks that the
     live site serves it.
6. Check the published release:

   ```sh
   gh release download desktop-v0.2.0-alpha.N --dir check && cd check
   sha256sum --check SHA256SUMS
   gh attestation verify dilla-0.2.0-alpha.N-linux-x64.AppImage --repo dilla-chat/dilla
   curl -fsSLO https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json
   curl -fsSLO https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json.sig
   node scripts/desktop-gpui-feed.mjs verify desktop-alpha.json desktop-alpha.json.sig --format 2
   ```

A desktop release has no server change, so no server upgrade follows it. A release that does need a server release
with it is held and published together with that one:
[Release the server and the desktop together](#release-the-server-and-the-desktop-together).

### Signing keys

| Secret | Where it lives | The only step that names it |
|---|---|---|
| `DESKTOP_METADATA_KEY_A` | `desktop-release` environment | "desktop sign", job `sign`: "Sign the feed". "releases feed", job `sign`: "Sign the releases feed" |
| `CSC_LINK`, `CSC_KEY_PASSWORD` | repository secrets today | "desktop sign", job `build-mac`: "Package, sign and notarize" |
| `APPLE_API_KEY`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | repository secrets today | the same step |
| `GH_PAGES_DEPLOY_KEY` | `desktop-release` environment | "desktop sign", job `feed`, and "releases feed", job `pages`: "Push gh-pages with the deploy key" |
| `MS_STORE_TENANT_ID`, `MS_STORE_CLIENT_ID`, `MS_STORE_PRODUCT_ID`, `MS_STORE_SELLER_ID` | vars, `desktop-release` environment | "desktop sign", job `store-submit`: "Submit to the Microsoft Store", the same step of `store-submit.yml`, and `store-auth-check.yml` |
| `MS_STORE_CLIENT_SECRET` | secret, `desktop-release` environment (fallback only) | the same three steps |

The jobs that sign, and the two that push to the Pages branch, enter `environment: desktop-release`, whose deployment
policy admits `main` only. `GH_PAGES_DEPLOY_KEY` is never in the same step as `DESKTOP_METADATA_KEY_A`. Planned,
not done yet (Jonas's decision, pending): the `CSC_*` and `APPLE_API_*` secrets move from the repository into the
`desktop-release` environment too, so no job outside it can read them; `build-mac` already runs there, so the move
needs no workflow change. The signing key and the key `dillad` pins (`clients/desktop/release-trust.json`) never
change. `scripts/check-ci-workflow.mjs` fails if a secret appears anywhere else, or if a tag workflow names a secret,
enters an environment or publishes. The Windows setup is unsigned for the alpha; `scripts/desktop-gpui-package-win.ps1` has a
disabled `signtool` hook for later. The Store signs the MSIX itself.

`publish` in "desktop sign" enters a second environment, `desktop-publish`. It holds **no secret and no variable**,
and none may be added: it exists only so that a required reviewer can hold a release back
([Release the server and the desktop together](#release-the-server-and-the-desktop-together)). The job uses the run's
own token and no key. `publish` is the only job that enters it: `scripts/check-ci-workflow.mjs` fails if any other job
in any workflow does, if `publish` enters `desktop-release` instead, or if a job in `desktop-publish` names a secret.

### Microsoft Store

Windows ships through the Microsoft Store as an MSIX (`https://apps.microsoft.com/detail/9MVL8G660SP7`). The design
is `docs/superpowers/specs/2026-12-14-windows-store-design.md`. The privacy policy the listing points to is
`docs/privacy.md`.

**Where the MSIX comes from.** `build-win` in "desktop sign" builds `dilla-<v>-win-x64.msix` and uploads it as the
workflow artifact `desktop-gpui-win-msix` (30 days). It is never a release asset, and it is not in `SHA256SUMS`. The
dry-run tag builds no MSIX (its version cannot map to a Store version).

**The `listed` gate and the bridge.** `clients/desktop/packaging/windows/store-identity.json` holds `"listed"`. It was
`false` until the first certification passed (2026-12-16, version 2.0.39.0). While it is false, the installer updates as
before, the feed names no Store page, and `store-submit` skips with the notice "Store submission skipped: not listed
yet". **It is `true` from desktop-v0.2.0-alpha.43**, the switch release, and alpha.43 is the first CI Store submission.
The switch release's pull request flipped it together with dropping the "until the Store listing is live" sentences from
the README and `docs/user/desktop.md`. With it true, `build-win` builds a **bridge**: a last installer that
tells its users to move to the Store, and the feed names the Store page, so `/download/win-x64` redirects there.

**The bridge is pinned to desktop-v0.2.0-alpha.48.** `clients/desktop/packaging/windows/bridge.json` holds that tag and
the SHA-256 of its setup. alpha.43 to alpha.48 each built their own bridge. Every release tagged with the pin in its
tree carries alpha.48's setup instead: `build-win` downloads it, checks it against the pin and attaches it under the
new release's name (`dilla-<v>-win-x64-setup.exe`), so what it installs says 0.2.0-alpha.48. That is intended: the
people who still update from an old installer land on it once, and it sends them to the Store. The MSIX is still built
from source every time. The pin names the newest bridge there was, not the switch release's, so that it carries the
Windows fixes made since. It may never name a tag below alpha.43: those setups update themselves and never show the
Store notice, and `scripts/desktop-gpui-win-bridge.mjs` refuses them.

The `tag` job of "desktop release" runs `desktop-gpui-win-bridge.mjs check` right after it has checked the tag, before
anything is built. It reads the pinned release from GitHub, without a download, and fails unless that release is
published and holds exactly one Windows setup whose digest is the pin's. Run it before you tag, too:

```sh
node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json
```

The pin is read at the tagged commit, so a fix on `main` does not help a tag that already has a wrong one: that tag
stays unreleased, and the next alpha takes its place.

- **To pin another release** (a fix matters to people who have not moved yet): first ship one release with
  `{"tag":null,"sha256":null}` in `bridge.json`. `check` passes when nothing is pinned, and that release builds a new
  bridge. When it is public, commit its tag and its setup's SHA-256, from its `SHA256SUMS`. Change the test
  `the_committed_pin_is_a_published_bridge` with the file each time.
- **Never delete the pinned release.** If it is gone, `check` fails with "the pinned release could not be read". Pin
  another published release from alpha.43 on, or ship one release with nothing pinned, as above. The same message
  comes from a GitHub outage (`check` has then tried three times): re-run the failed job.
- **If the digest no longer matches the pin**, do not copy the new digest into `bridge.json`. A published release is
  immutable, so its setup cannot change by itself. Either the pin was edited (compare it with the release's
  `SHA256SUMS` and with this file's history), or the release was replaced: then find out by whom, and pin another
  release.
- **If `build-win` in "desktop sign" fails at "Build the Windows setup"**, read its message. Never re-run that sign
  run: `build-win` runs on the first attempt only.
  - "gh release download of the pinned bridge failed 3 times": read `gh`'s own line above it. If it says
    that the release was not found or that no asset matches, a fresh run fails the same way: go on as in the next point.
    Otherwise GitHub did not deliver the file. The draft still holds only the five Linux files. When the run has ended,
    dispatch a fresh "desktop sign", with the command and the rules in
    [When a desktop run fails](#when-a-desktop-run-fails). It is a full run, with a new Mac job.
  - "a file of the failed bridge download could not be removed": something on the runner held a partial file (a virus
    scanner, as a rule) after a failed try. Nothing was carried. Go on as for a failed download: a fresh "desktop sign"
    when the run has ended.
  - "SHA-256 does not match the pin", or "must hold exactly one": a fresh run fails the same way. Do as for a digest
    that does not match, above. This tag stays unreleased and the next alpha takes its place.

**Store checklist for the switch release (alpha.43).**
1. `store-identity.json` says `"listed": true`, and the README and the desktop guide no longer say the listing is not
   live (the Microsoft Store build updates through the Store).
2. Finish or submit any manual draft in Partner Center first: `store-submit` deletes a pending draft.
3. Tag the release. Watch `build-win` build the bridge and `store-submit` send the MSIX (it never holds back the
   release or the feed).
4. After the release is published, pin the bridge in `bridge.json`. Done on 2026-12-25, with alpha.48's setup (above).

**`store-submit`** runs after `publish`, in the `desktop-release` environment, and is `continue-on-error`: a failed
submission shows as an annotation, never as a red release. It authenticates with OIDC federation first (the Entra app
`dilla-store-submission`, with the vars `MS_STORE_TENANT_ID`, `MS_STORE_CLIENT_ID`, `MS_STORE_PRODUCT_ID` and
`MS_STORE_SELLER_ID`), and falls back to the environment secret `MS_STORE_CLIENT_SECRET` when Entra refuses the
federated exchange or the job has no OIDC token. The federated credential's subject must match this repository's token format. This repository
uses GitHub's immutable subject, so the credential `github-dilla-desktop-release-immutable` has the subject
`repo:dilla-chat@269003311/dilla@1383013214:environment:desktop-release`. Check the format with
`gh api repos/dilla-chat/dilla/actions/oidc/customization/sub`.

**A release's `store-submit` deletes any pending draft submission in Partner Center**, including one someone is
editing by hand. Finish or submit a manual draft before you tag a release, or it is lost.

**Submit a published release by hand: `store-submit.yml`.** Never drag the MSIX into Partner Center. Run **Actions,
"store submit", Run workflow** on `main` and type the release's tag (for example `desktop-v0.2.0-alpha.41`). It
checks the tag is a `desktop-v<x.y.z>-alpha.<n>` tag whose release is published, finds that tag's newest successful
"desktop sign" run, downloads its `desktop-gpui-win-msix` artifact, checks it is exactly `dilla-<v>-win-x64.msix` and
that `gh attestation verify` ties it to `build-win`'s build-provenance attestation in that very run, then runs
`scripts/msstore-submit.mjs` like `store-submit` does. Running it is your decision that the app is listed: it submits
even while `store-identity.json` still says `"listed": false`. Like `store-submit`, it deletes a pending draft
submission first and refuses a version at or below what the Store already has, so a re-run is safe. The listing's text comes from the
notes' `## What's new` section on `main`, so it refuses a release up to alpha.54 unless its notes gain one. It works
while the artifact lasts (30 days after the release). Use it for a release whose `store-submit` skipped or failed.

**`store-auth-check.yml`** (Run workflow, on `main`) proves the credentials without submitting anything: it makes one
read-only call and prints `token: federated` (or `token: secret`) and `app: readable`. It fails unless auth is
proven, meaning a token and a readable app. Run it after any change to the Entra app, the vars or the secret. A
secret has an expiry: write it down.

**Certification takes hours to a few days.** Watch it in Partner Center › Apps and games › Dilla › Submissions, or in
the job's status line.

**If certification fails:**
1. Read the certification report in Partner Center.
2. Fix it in the next desktop release, or run "store submit" (`store-submit.yml`, above) with the release's tag
   while its `desktop-gpui-win-msix` artifact lasts (30 days). Re-running the `store-submit` job of the release's
   "desktop sign" run works too, for as long ([Re-run the jobs after attach](#re-run-the-jobs-after-attach)).
3. A failed submission never blocks the GitHub release or the feed.

**A skipped submission** (the previous one is still in certification) catches up with the next release.

**The first submission was by hand** (2.0.39.0, certified 2026-12-16). The API cannot create a first one; later ones
are made by `store-submit`.

### Dry run

The throwaway tag `desktop-gpui-v0.0.0-alpha.0` runs both workflows end to end except publishing: the tag run leaves
its draft, the sign run notarizes and signs a feed (kept only as a workflow artifact, for 30 days) and `attach`
completes the draft. `publish` checks the draft again but skips its last step, and `feed` does not run. It needs no
notes file.

It needs `dilla-desktop` at version `0.0.0-alpha.0` in `Cargo.toml` on the tagged commit, and that commit must be on
`main` (both gates check it). `main` never carries that version, so a dry run is not run against `main` as it is:
make a throwaway branch whose only change sets the Cargo version (and its `Cargo.lock` line) to `0.0.0-alpha.0`, merge
it for the purpose, tag that merge commit, and set the version back in the next pull request. The tag needs a green
`desktop-gpui` `[nightly]` or `[release]` run on its tree like any desktop tag. It is the only desktop dry run, and
only in the old tag form: the release-tag ruleset protects `desktop-v*` and `desktop-gpui-v*` tags from deletion but
excludes exactly `refs/tags/desktop-gpui-v0.0.0-alpha.0`. Afterwards delete the draft and the tag:

```sh
gh release delete desktop-gpui-v0.0.0-alpha.0 --yes
git push origin :refs/tags/desktop-gpui-v0.0.0-alpha.0
```

### When a desktop run fails

- A "desktop release" run that failed before its `publish` job left no release: fix the cause on `main`, then re-run
  the failed jobs, or run "desktop release" by hand (Run workflow, **Use workflow from: the tag itself**, and type the
  same tag).
- A "desktop release" run whose `tag` job refused the Windows bridge pin built nothing. What to do depends on the
  message: [Microsoft Store](#microsoft-store), the bridge.
- A "desktop release" run that failed inside its `publish` job may have left a **draft**. Delete it
  (`gh release delete <tag>`, keeping the tag) and run the workflow by hand from the tag. A release that already
  exists, draft or published, is refused.
- `gate`, `build-mac`, `build-win`, `sign` and `attach` run on the first attempt only: a partial re-run would reuse
  the gate's outputs without checking them, and these are the jobs that hold a key or write the draft. For them a
  fresh dispatch is the retry (below). The jobs after `attach` (`publish`, `store-submit`, `feed` and
  `ask-releases-feed`) may be re-run: [Re-run the jobs after attach](#re-run-the-jobs-after-attach).
- A job of a "desktop-gpui" or "server" run that never got a runner: `ci-rerun-starved` re-runs it by itself, up to
  attempt 40 and within 24 hours of the run's creation, whichever comes first, unless a job really failed or a newer
  commit or run replaced the run. A fork's pull request gets one re-run. A nightly that only starved opens no tracking
  issue while a re-run follows, so it does not block a release by itself (the gate still needs a green run on the tree).
  It needs you only when the issue says that `ci-rerun-starved` has given up: `gh run rerun <run id> --failed`. When a
  "ci-rerun-starved" run is itself red, it re-ran nothing (its log says why, for example that it stayed unclear whether a
  job had ended): look at the run it names and re-run that one yourself. The
  `[release]` run is the exception. The release gate that dispatched it re-runs it, for up to 340 minutes in all (GitHub ends a job after 6
  hours), then refuses. Re-run the failed "desktop release" run then: its gate waits for the `[release]` run if that is
  still queued or running, takes it if it is green, and dispatches a new one if it ended red.
- A sign job that never got a runner (GitHub cancels a hosted job it cannot place within about 15 minutes, with
  "The job was not acquired by Runner of type hosted"): ci-rerun-starved dispatches one fresh "desktop sign" on
  `main` for the same tag and release run, by itself. The draft stays; do not delete it.
  - When a build of that fresh run starves too, the next one follows, and so on: at most 20 fresh runs for a tag, and
    none later than 24 hours after the green "desktop release" run started. Then it is left to you, as below. To stop
    this earlier, cancel the sign run that is unfinished.
  - When the job was `build-mac` or `build-win`, the run does not wait for the other build: its `starved-watchdog` job
    asks GitHub to cancel it, so it usually ends **Cancelled** within a minute or two. That is safe, since nothing touches the draft before
    both builds are done. The step "A build job never got a runner" in that job says it was the watchdog.
  - A sign run that **you** cancel has no such step and is never dispatched afresh: cancelling stops the release.
    To go on, wait until it has ended and dispatch as below (while the draft holds only the five Linux files).
    One gap: when your cancel comes within the seconds in which the watchdog cancels too, the automation may not be able
    to tell them apart, and a fresh run can follow. GitHub's job list does not name who cancelled. Look a few minutes
    later, and cancel the fresh run too if there is one.
  - The fresh run asks for the releases feed itself, in its last job, `ask-releases-feed`: no
    `workflow_run` workflow was seen to start when a run that the automation dispatched ended (three runs, 2026-12-16
    to 2026-12-25). It fits GitHub's rule that events caused by `GITHUB_TOKEN` start no workflow. For the same reason
    its `starved-watchdog` starts "ci-rerun-starved" itself, in the step "Ask for the answer", before it cancels the run.
    Only a starved `build-mac` or `build-win` is answered this way: when another job of a fresh run never got a runner,
    dispatch yourself.
  - If GitHub accepted the watchdog's cancel but its answer was lost, the step "Cancel this run" can fail although the
    run ends **Cancelled**. No fresh run is dispatched then: dispatch it yourself, as below.
  - Never dispatch by hand while a sign run for the tag is queued or running. The automation refuses to add a second
    one, but a hand dispatch does not: the extra run fails at its gate while the first is unfinished, and while it
    runs the automation sends no fresh one. It looks twice, up to a minute apart, before it dispatches, so a run you
    start in that time normally wins; if both start within the same seconds, both gates refuse, and you dispatch again.
  - When it is left to you (the 20 runs or the 24 hours are used up, or a sign run that you dispatched starves), wait
    until the run has ended, then dispatch the next yourself:
    `gh workflow run desktop-sign.yml --ref main -f tag=<tag> -f release_run=<desktop release run id>`. The gate
    refuses it if the draft holds anything but the five Linux files.
  - If "ci-rerun-starved" itself failed, it dispatched nothing (the list of sign runs could not be read or was not
    whole, for example, or the run that asked had not ended within 10 minutes).
    Check that no sign run for the tag is unfinished, then dispatch as above.
- The release is public, but the run is red because only `starved-watchdog` was cancelled (it never got a runner
  itself): "releases feed" then does not sign. Run "releases feed" by hand on `main`
  (`gh workflow run releases-feed.yml --ref main`). Nothing else is missing.
- A gate that refused with "names a server release ... must wait for the owner's go": the notes have a `Server:`
  line, and `desktop-publish` has no required reviewer, does not let `main` deploy (`main` is not in its branch
  list), or could not be read. The message says which. Nothing was built and the draft is untouched. Switch the hold
  on, or add `main` to the list
  ([Release the server and the desktop together](#release-the-server-and-the-desktop-together), step 2), and dispatch
  "desktop sign" yourself, with the command above.
- Anything else that failed in "desktop sign" before `publish`'s last step left the release a **draft**. Fix the cause on
  `main`, then either dispatch desktop sign as above (when the draft holds only the five Linux files; the draft
  stays), or delete the draft (`gh release delete <tag> --yes`, keeping the tag) and run "desktop release" by hand
  from the tag; its success starts a fresh sign run, which runs main's current file.
- Once `attach` has uploaded anything, the draft holds more than the Linux files, and the gate refuses a fresh
  dispatch. So after a failure inside `attach`, at or after that upload, only the second way is left: delete the
  draft and run "desktop release" by hand from the tag. That builds, notarizes and signs again, on a new Mac job.
- A failure after `attach`, in `publish`, `store-submit`, `feed` or `ask-releases-feed`, costs no Mac job:
  [re-run those jobs](#re-run-the-jobs-after-attach). ci-rerun-starved does not do that for you. Once `attach` has
  succeeded it dispatches nothing and re-runs nothing, even when a later job never got a runner.
- A run whose `publish` job shows **Waiting** has not failed: the release is held
  ([Release the server and the desktop together](#release-the-server-and-the-desktop-together)). Nothing is public and
  the run stays that way until its reviewer approves or rejects it. Anything that watches the run must treat this as
  the intended stop, not as a stall. While it waits, every other "desktop sign" run fails at its gate ("another
  desktop-sign run is waiting; one release at a time"), so a newer release can never overtake a held one. The gate
  refuses on any other sign run that has not completed, whatever its status is called. A hotfix release therefore
  needs the held one approved or rejected first. **Never re-run or cancel a waiting run.** Approve it or reject it.
- A held run that was **rejected** fails. The draft stays, complete, and nothing was published. If it was rejected
  by mistake, [re-run the failed jobs](#re-run-the-jobs-after-attach) and approve. If the release is given up,
  **delete the draft** (`gh release delete <tag> --yes`, keeping the tag): a rejected run can be re-run, and only a
  deleted draft can never be published. Do not count on GitHub to end a forgotten hold by itself: reject it. The
  alpha that replaces it takes over its notes file: rename the file, keep its `Server:` line, and never leave the
  old file beside a new one ([The notes and their Wire line](#the-notes-and-their-wire-line)).
- If `publish` finished but `feed` failed, the release is public and its feed is missing.
  [Re-run the failed jobs](#re-run-the-jobs-after-attach) within 30 days, while the signed-feed artifact still exists.
  After 30 days the only fix is the next release.
- A tag on the wrong commit, or a fix needed after tagging: the "release tags" ruleset refuses to delete or move a
  release tag, published or not. Delete its draft if there is one, land the fix, and release the next alpha (bump
  `version` in `clients/desktop/dilla-desktop/Cargo.toml` with its `Cargo.lock` line, and rename the notes file) from the
  fixed commit. Rename, never copy: the old file must not stay beside the new one, and a `Server:` line moves with
  it. The old tag stays, unreleased: alpha.42 was skipped this way.
- A sign run that never started: the release run failed, or was not for a desktop tag. The gate's log says which check
  refused.

#### Re-run the jobs after attach

`publish`, `store-submit` and `feed` may run again, on a later attempt of the same run. None of them builds or signs,
and each checks what it acts on: `publish` the release against the signed feed and the `SHA256SUMS` that `attach`
uploaded, `feed` that the release is public, `store-submit` the MSIX against the digest `build-win` recorded. So when
one of them failed and `attach` had succeeded, nothing is signed again and no Mac job runs. The same holds for
`ask-releases-feed`, which only starts "releases feed":

```sh
gh run rerun <desktop sign run id> --failed
```

or **Re-run failed jobs** on the run's page. Only the failed job and the jobs that need it run. `gate`, the builds,
`sign` and `attach` keep their results.

- **`publish` failed** (the call that publishes, a network error): re-run. It checks the release again and publishes
  it. If the first attempt did publish and only reported a failure, the re-run finds the release public, checks
  every file, leaves it alone, and `feed` and `store-submit` follow.
- **`publish` was rejected by mistake:** re-run, and approve when it asks. Expect a held release to wait for its
  approval again.
- **Before you re-run `publish` of a held release, read the hold back** (the second command of
  [step 2](#the-steps)): it must print `[false,"<your login>"]`. If it prints nothing, switch the hold on first. A
  re-run waits for an approval only while the environment has its reviewer. `publish` checks this itself: for a
  release whose notes have a `Server:` line it reads the environment again before it publishes, and refuses when no
  reviewer is there ("this release is published only on the owner's go ..."). Nothing is published then and the draft
  stays complete: switch the hold on, re-run the failed jobs, and approve.
- **`publish` was refused by the environment** (the job failed before its first step, with a message that the
  branch `main` is not allowed to deploy to `desktop-publish`): `main` is not in the environment's branch list. Add
  it with the `POST` of [Once: create the environment](#once-create-the-environment), read the list back
  (`["main"]`), then re-run. The draft is complete and nothing is signed again.
- **`feed` failed** after the release went public: re-run. It commits the same signed files, and a folder that did
  not change commits nothing.
- **`ask-releases-feed` failed:** the release and its update feed are public, but `releases.json` does not list it.
  Re-run, or run "releases feed" by hand on `main`. Doing both is harmless. Re-run rather than only running "releases
  feed" by hand if you still need "store submit": it looks for a green sign run.
- **`store-submit` failed:** that job may fail without failing the run, and `--failed` may then find nothing to
  re-run. Re-run that one job. It comes after `publish`, so this spends nothing:

  ```sh
  gh run rerun --job "$(gh run view <desktop sign run id> --json jobs --jq '.jobs[] | select(.name == "store-submit") | .databaseId')"
  ```

  Or run "store submit" by hand ([Microsoft Store](#microsoft-store)). Either way it deletes a stale draft
  submission, skips while one is in certification and refuses a version the Store already has.

A re-run does not help when:

- **`publish` refused the release itself:** "the release is not `<tag>` with nine files", a checksum that does not
  match, or the signed feed disagreeing. The draft was changed after `attach`, and a re-run refuses it again. Delete
  the draft and run "desktop release" by hand from the tag.
- **`publish` cannot see the release's own draft:** "the release list GitHub answered does not hold `<tag>` itself". One
  re-run is worth a try. If it refuses again, the job's token most likely cannot read drafts, and the release
  itself is not what was refused. Check on the releases page that no newer desktop release is public and that this draft has its nine files,
  and that a held release has the owner's go. Then publish it by hand and re-run the failed jobs: `publish` finds it
  public, checks every file and does not ask again, and `feed` follows.

  ```sh
  gh release edit <tag> --draft=false
  gh run rerun <desktop sign run id> --failed
  ```

- **the signed feed is gone:** the artifact is kept for 30 days after the `sign` job, and the MSIX as long.
- **a newer desktop release went public meanwhile:** `publish` refuses ("`<newer tag>` is already public and is
  newer than `<tag>`"). An older desktop release is never published after a newer one: no feed could name it, because
  the site never goes back to an older feed, and the releases feed would list it as the newest. A re-run refuses
  again. Delete the old draft (`gh release delete <tag> --yes`, keeping the tag). The gate refuses the same way,
  before any Mac job, when "desktop release" is run by hand from an older tag that was never released.

Three rules:

- **Never "Re-run all jobs"** (`gh run rerun` without `--failed`), **or a single job before `publish`** (the re-run
  button beside `gate`, a build, `sign` or `attach`, or `gh run rerun --job` with one of them). Either one re-runs a
  job that refuses a second attempt, and the jobs that need it are skipped. The run is then spent: `attach`'s success
  is no longer its latest result, so no later re-run can reach `publish`, and only deleting the draft and signing
  again is left.
- **Never re-run or cancel a run that is waiting for approval.** It has not failed. Approve it or reject it.
- **Only a person re-runs a sign run.** ci-rerun-starved never does, and nothing that watches a run may.

### Pins

Everything the release downloads is pinned in the repository:

- `scripts/fetch-libwebrtc.sh`: LiveKit's prebuilt libwebrtc per target (SHA-256). A `Cargo.lock` bump of
  `webrtc-sys-build` fails `scripts/fetch-libwebrtc.test.mjs` until the tag and digests are re-reviewed.
- `scripts/install-ci-tool.sh`: `appimagetool` 1.9.1, the AppImage `type2-runtime` 20251108 (dated releases, never
  `continuous`) and `nfpm` 2.49.2.
- `scripts/desktop-gpui-smoke-linux.sh`: beta.5's deb and rpm for the upgrade checks.
- Actions by full commit, one commit per action in all workflows ([CONTRIBUTING.md](CONTRIBUTING.md#dependency-updates));
  `scripts/check-ci-workflow.mjs` checks that and pins each workflow's shape.

`lintian` on the deb reports `dir-or-file-in-opt` (the app lives in `/opt/Dilla`, beta.5's layout),
`malformed-contact` and `no-changelog` (the project has no maintainer address to put in either). `namcap` on the Arch
package reports `ELF files outside of a valid path ('opt/')` for the same layout, and warns about libraries the app
loads at run time (Vulkan, Wayland, X11). Those are accepted; anything else is a bug.

## Android

The Android app is released as a **pre-release** on GitHub: `dilla-android-<v>.apk` (for 64-bit phones and the
emulator, arm64-v8a and x86_64) and `SHA256SUMS`. The tag is `android-v<X.Y.Z>-alpha.<N>`; the notes are
`docs/releases/android/<version>.md`. No other release reads these tags: the releases feed skips them, and a pre-release
is never the latest.

"android release" (`android-release.yml`) has four jobs, and building never shares a runner with the key:

- **build** (no environment, no secret) builds the phone engine (`clients/phone-engine/build-android.sh`) and the release
  APK (Gradle `:app:assembleRelease`, unsigned, with the verification metadata in force), checks that it is not
  debuggable, and hands it on with its SHA-256.
- **sign** (a tag only, in the environment `android-release`) runs no checkout and no build tool. It takes the build's
  APK, checks its hash, and signs it with the `zipalign` and `apksigner` that sdkmanager installs on its own runner,
  called by absolute path: APK Signature Scheme v2 and v3. It refuses the APK unless exactly one signer signed it and
  that signer's certificate has the SHA-256 fingerprint pinned in the workflow (and in `scripts/check-ci-workflow.mjs`):
  `E8:5F:D2:36:A2:3D:93:7F:77:48:16:46:7A:A3:D2:49:FE:18:CD:8B:3E:B0:C7:E5:B7:B8:D6:F7:92:D6:47:34`.
- **rehearse** (a dispatch only, no environment) is the dry run's signing: the same steps with a key it makes and throws
  away. Nothing signed is kept.
- **publish** (a tag only, no environment, no secret, the only job that writes) checks `SHA256SUMS`, verifies the
  signature against the pinned fingerprint once more, and creates the pre-release with both files at once.

An update must be signed by the same key, or Android refuses to install it over the app: the key cannot change without
every user reinstalling.

The key is three secrets of the environment `android-release`: `ANDROID_KEYSTORE_B64` (the PKCS12 keystore, base64),
`ANDROID_KEYSTORE_PASSWORD` (the store's and the key's) and `ANDROID_KEY_ALIAS`. Only sign's signing step names them: it
decodes the keystore into a 0600 file in `$RUNNER_TEMP` for apksigner and removes it when the step ends.

The release build is not debuggable, so the app takes no loopback address, and it is not shrunk (R8 would need keep rules
for JNA and the UniFFI glue). Its `versionName` is the version and its `versionCode` is X*10^7 + Y*10^5 + Z*10^3 + N, so
every release installs over the one before.

### Required before the first tag

A tag push runs the workflow **as the tagged commit has it**, and the environment lets a tag `android-v*` in. The check
that the commit is on main is a step of that same workflow, so on its own it does not keep the key from a commit that
leaves the check out. Before the first `android-v*` tag, both of these must be set in the repository's settings:

- **A tag ruleset** for `refs/tags/android-v*`: nobody may create, move or delete such a tag but the owner, who is on
  its bypass list.
- **Required reviewers** on the environment `android-release`: the owner approves each run that enters it.

Check both in Settings before you push a tag; without them, do not tag.

### Cut an Android release

1. In the pull request that ships it, write `docs/releases/android/<version>.md` with its `Wire:` line.
2. Merge it, then tag the merge commit on main and push the tag:
   `git tag android-v<version> <commit> && git push origin android-v<version>`. The build refuses a tag whose commit is
   not on main, a version that is not `X.Y.Z-alpha.N`, and a version without its notes.
3. Approve the run's entry into `android-release` once build is green. Then publish creates the pre-release. Check that
   the release lists both files, and that `apksigner verify --print-certs` on the downloaded APK names the fingerprint
   above.

A dry run builds and rehearses the signing without the key: run "android release" from main by hand (workflow_dispatch)
with the version to build as. It keeps the unsigned APK as a workflow artifact for 3 days, and nothing signed.

## Release the server and the desktop together

A release that changes what the server and the app must agree on (a new wire version, or server behaviour the new app
needs) goes out as two releases, published within minutes of each other. The desktop release is the slow one: it
needs a Mac build and a notarization. So it is cut first and **waits as a draft, signed and complete**. The server
release is cut while it waits. Then the desktop release is published.

The waiting is done by `publish` in "desktop sign". That job enters the environment `desktop-publish`. While the
environment has a **required reviewer**, the job does not start until that reviewer approves the run. Everything
before it has finished by then: the draft holds all nine files and the feed is signed. Nothing is public yet: the
draft cannot be seen, the update feed is unchanged, the Microsoft Store has nothing and the releases feed lists nothing
new. With no reviewer on the environment, `publish` starts by itself and the release goes out as under
[Desktop](#desktop).

So the hold is a switch on the environment, not an option of the workflow: there is no input for it, and the same
jobs run either way. Only the owner approves. Nothing in the workflows publishes a held release by itself.

### Once: create the environment

`desktop-publish` admits `main` only and holds nothing. **Run this block before the first hold, also when the
environment already exists.** If the environment does not exist when a sign run reaches `publish`, GitHub creates it
with no rules at all, and an ordinary release goes out as always. But switching the hold on (step 2) sets a branch
list, and this block is the only place that puts `main` on it. With an empty list the environment lets no branch
deploy: the reviewer read-back still passes, and `publish` is then refused by the environment, after the Mac build.

```sh
printf '{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' \
  | gh api -X PUT repos/dilla-chat/dilla/environments/desktop-publish --input -
gh api -X POST repos/dilla-chat/dilla/environments/desktop-publish/deployment-branch-policies -f name=main -f type=branch
gh api repos/dilla-chat/dilla/environments/desktop-publish --jq '[.protection_rules[].type]'
gh api repos/dilla-chat/dilla/environments/desktop-publish/deployment-branch-policies --jq '[.branch_policies[].name]'
```

The last two commands read it back: they must print `["branch_policy"]` and `["main"]`. If the second prints `[]`,
the `POST` did not take: run it again, and tag nothing until it prints `["main"]`. Never add a secret or a variable to
this environment ([Signing keys](#signing-keys)).

The commands in this section that change a setting were written from GitHub's documentation and had not been run
against this repository when they were written (2026-12-24). Each is followed by a read-back. Believe the read-back,
not the command.

### Before you rely on it

Two things must have been seen to work before a wire release depends on the hold. Each is a real release, and each
has a list of what it must show. Nothing on these lists has been seen in a run yet: the workflow and its tests rest
on GitHub's documentation for them.

1. **One ordinary release** through `attach` and `publish` with no reviewer set, to the live feed. It must show:
   - `publish` started by itself when `attach` was done, and published;
   - its step "The release is still the complete, signed one" printed "no newer desktop release than `<tag>` is
     public": the job's token may read the release list, this release's own draft included (without it the step refuses:
     "the release list GitHub answered does not hold `<tag>` itself");
   - that step asked nothing about a hold (no line about `desktop-publish` in its log);
   - `feed` and `store-submit` followed, and the live feed names the release.
2. **One rehearsal:** an ordinary release held for ten minutes (steps 2, 3, 5 and 7 below, with no server release),
   then approved. Give its desktop notes a `Server:` line that names the current server release: then the gate's own
   checks of the environment run for the first time, with the workflow's token, and a wrong assumption costs a
   refused gate and not a Mac build. It must show:
   - the gate printed "names a server release: desktop-publish has a required reviewer and lets main deploy": its
     token may read the environment and the branch list;
   - the run waited at `publish`, and a second release could not overtake it. Every other sign run's gate asks these
     two questions, and refuses when either answer names another run. The first should list the waiting run. The
     second must show it with a status other than `completed`:

     ```sh
     gh api 'repos/dilla-chat/dilla/actions/workflows/desktop-sign.yml/runs?status=waiting' --jq '[.workflow_runs[].id]'
     gh api 'repos/dilla-chat/dilla/actions/workflows/desktop-sign.yml/runs?per_page=100' --jq '[.workflow_runs[] | select(.status != "completed") | [.id, .status]]'
     ```

   - after the approval `publish` ran as **attempt 1**, with the gate's outputs and the signed-feed artifact still
     readable;
   - its re-check printed "desktop-publish still has a required reviewer: the hold is on": the `publish` job's own
     token, which may only write releases, may read the environment (GitHub documents that a public repository's
     environment needs no permission to read). If it cannot, `publish` refuses here, and a re-run refuses again,
     because a re-run uses the run's own workflow file. The fix is then one line on `main` (`actions: read` on
     `publish`, with its pin in `scripts/check-ci-workflow.mjs`), and the rehearsal release is signed again: delete
     its draft and run "desktop release" by hand from the tag;
   - the environment let `main` in (the job did not fail before its first step).

   To see the re-run path as well, **reject the rehearsal first**, then re-run and approve. That must show:
   - the rejected run failed, and started neither `feed` nor `store-submit`;
   - "Re-run failed jobs" picked up the rejected `publish`, and ran only `publish`, `feed` and `store-submit`: the
     gate, the builds, `sign` and `attach` kept their results (GitHub's re-run rule, as the workflow's tests model it);
   - the re-run `publish` **waited for an approval again**. If it does not, a re-run of a held release publishes
     without a new go, and the rule becomes: re-run only on the owner's go;
   - on attempt 2, `publish` and `feed` could still read the signed-feed artifact of attempt 1.

Two things about the branch list are on neither list, because no trial has a reason to break it: that an environment
with an empty list refuses `main`, and that a `publish` refused for its branch can be re-run once `main` is back on the
list. Both are read from GitHub's documentation. The gate refuses a held release whose list lacks `main`, whichever way
the first turns out. If the second turns out wrong, delete the draft and run "desktop release" by hand from the tag.

### The steps

1. **The pull request.** It ships both releases: `docs/releases/server/<version>.md` and
   `docs/releases/desktop/<version>.md`, the desktop version in `Cargo.toml`, and the change itself. The desktop notes
   name the server release on one line, `Server: <version>`
   ([The notes and their Wire line](#the-notes-and-their-wire-line)). `npm run check:release-notes` demands the line
   when the wire changes. Merge it.
2. **Switch the hold on**, and read it back. The reviewer is you:

   ```sh
   printf '{"reviewers":[{"type":"User","id":%s}],"prevent_self_review":false,"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' "$(gh api user --jq .id)" \
     | gh api -X PUT repos/dilla-chat/dilla/environments/desktop-publish --input -
   gh api repos/dilla-chat/dilla/environments/desktop-publish \
     --jq '.protection_rules[] | select(.type == "required_reviewers") | [.prevent_self_review, (.reviewers[].reviewer.login)]'
   gh api repos/dilla-chat/dilla/environments/desktop-publish/deployment-branch-policies --jq '[.branch_policies[].name]'
   ```

   The second command must print `[false,"<your login>"]`. If it prints nothing, there is no hold: do not tag. Send
   the whole body every time, because a `PUT` may reset what it leaves out, and trust only what the read-back shows.
   `prevent_self_review` must stay `false`: the same person pushes the tag and approves.

   The third command must print `["main"]`. If it prints `[]`, the environment lets no branch deploy and would
   refuse `publish`: run the `POST` of [Once: create the environment](#once-create-the-environment) and read the list
   again, before anything is tagged.

   The gate checks both for you. For a release whose notes have a `Server:` line, `gate` reads the environment and
   refuses, before the Mac and Windows builds start, unless it finds a required reviewer there and `main` in the
   branch list (or no branch policy at all). It also refuses when it cannot read the environment or the list. A
   refused gate costs no build: the draft still holds only the Linux files, so fix what it names and dispatch
   "desktop sign" again ([When a desktop run fails](#when-a-desktop-run-fails)). `publish` asks for the reviewer
   again, after the wait and on every re-run, so the reviewer must stay on the environment until the release is
   public (step 7 comes last). A release **without** the line is not checked, by the gate or by `publish`: there,
   the read-backs above are all there is.
3. **Tag the desktop only**, as in [Cut a release](#cut-a-release-1), and watch "desktop release" and then "desktop
   sign". A Mac job that never got a runner is retried as always. Wait until the sign run's page shows `publish` as
   *Waiting*, with a "Review deployments" button, and check that the draft is complete:

   ```sh
   run=<desktop sign run id>
   gh api "repos/dilla-chat/dilla/actions/runs/$run/pending_deployments" --jq '[.[] | [.environment.name, .current_user_can_approve]]'
   gh release view desktop-v0.2.0-alpha.N --json isDraft,assets --jq '[.isDraft, (.assets | length)]'
   ```

   They must print `[["desktop-publish",true]]` and `[true,9]`. The release can wait like this for days; the signed
   feed it needs is kept for 30.
4. **On the owner's go, tag the server**, as in [Cut a release](#cut-a-release). Wait until "server release" has
   published it, and until the "releases feed" run that starts after it has finished. (That run and the desktop's
   `feed` job both push the Pages branch, in the `pages` group, which keeps only one job waiting and drops it when
   another queues. Approve when the group is idle, so the desktop's `feed` cannot be the one dropped.)
5. **Approve the desktop release**: press "Review deployments" on the sign run and approve `desktop-publish`, or:

   ```sh
   id=$(gh api "repos/dilla-chat/dilla/actions/runs/$run/pending_deployments" --jq '.[] | select(.environment.name == "desktop-publish") | .environment.id')
   gh api -X POST "repos/dilla-chat/dilla/actions/runs/$run/pending_deployments" -F "environment_ids[]=$id" -f state=approved -f comment='with server-v<version>'
   ```

   `publish` checks the draft again and publishes it, in about a minute. `feed` and `store-submit` follow; the live
   feed changes a few minutes later. Check the published release as in "Cut a release", step 6. If `publish` or
   `feed` fails here, nothing has to be signed again:
   [Re-run the jobs after attach](#re-run-the-jobs-after-attach).
6. **Tell the person who runs production to upgrade**, as in the server's "Cut a release", step 5.
7. **Switch the hold off**, and read it back. Do this only when no "desktop sign" run is unfinished: a held release
   that is still building or waiting needs the reviewer to be there when its `publish` runs, and `publish` refuses
   without it. (A held release whose `publish` failed needs the hold on again before it is re-run:
   [Re-run the jobs after attach](#re-run-the-jobs-after-attach).) This must print `[]`:

   ```sh
   gh api 'repos/dilla-chat/dilla/actions/workflows/desktop-sign.yml/runs?per_page=100' --jq '[.workflow_runs[] | select(.status != "completed") | [.id, .status]]'
   ```

   Then:

   ```sh
   printf '{"reviewers":null,"prevent_self_review":false,"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' \
     | gh api -X PUT repos/dilla-chat/dilla/environments/desktop-publish --input -
   gh api repos/dilla-chat/dilla/environments/desktop-publish --jq '[.protection_rules[].type]'
   gh api repos/dilla-chat/dilla/environments/desktop-publish/deployment-branch-policies --jq '[.branch_policies[].name]'
   ```

   They must print `["branch_policy"]` again, and `["main"]`. If the second prints `[]`, run the `POST` of
   [Once: create the environment](#once-create-the-environment) now: no gate checks the list for an ordinary
   release, and its `publish` would be refused by the environment. If the hold stays on, the next ordinary release
   waits too: nothing is lost, and approving it publishes it.

To give a held release up instead, reject it (the same button, or `state=rejected` in the command of step 5) and
**delete its draft** (`gh release delete <tag> --yes`, keeping the tag). The rejection alone is not final: a rejected
run can be re-run, and then asks for the go again. Then follow
[When a desktop run fails](#when-a-desktop-run-fails). The next alpha takes over the notes file of the release that
was given up: rename it, with its `Server:` line, and never keep it beside a new file, or the new release is not
asked for the line and is not held. Never re-run or cancel a run while it waits.

### What a hold does not do

- **Windows is not held together.** Windows ships through the Microsoft Store only, `store-submit` runs after
  `publish`, and certification takes hours to a few days. After a wire change, people on the Store build stay on the
  old wire for that long, hold or no hold.
- **It hides nothing.** Anyone signed in to GitHub can download the run's artifacts, the binaries among them, for
  three days (the MSIX and the signed feed for 30). The hold only decides when apps, `/download`, the Store and the
  releases feed are told.
- **It is not a lock against an admin.** A repository admin can start a waiting job without the review. Here the one
  admin is the owner.
- **It does not hold the server.** The server release is created published, in one step, on purpose. Tag it only when
  the desktop draft is waiting.
- **The gate guards only a declared hold.** Without a `Server:` line in the notes, nothing checks that the reviewer is
  set, and a forgotten switch publishes at once. The line also does not check which server release is public: the
  approval is the moment to look.

## The feeds and the Pages site

The site `https://dilla-chat.github.io/dilla/` is served from the **`gh-pages` branch**, one folder per workflow, so
two workflows never overwrite each other's files:

| Folder | Written by | What |
|---|---|---|
| `desktop/` | "desktop sign", job `feed` | the update feed the new apps read (`desktop-alpha.json` and `.sig`); its entries name the exact tag each download comes from |
| `gpui-alpha/` | "desktop sign", job `feed`, every desktop release | the old feed; frozen at `desktop-gpui-v0.2.0-alpha.28`, so every older install updates to that release first, and re-signed by every later desktop release (below) |
| `releases/` | "releases feed", job `pages` | `releases.json` and `.sig` |
| `beta/` | nothing now | Electron beta.5's feed and appcast, kept byte for byte |

These feed URLs, and each one's `.sig`, never change:

- `https://dilla-chat.github.io/dilla/beta/desktop-beta.json` (frozen, with `beta/appcast-arm64.xml`)
- `https://dilla-chat.github.io/dilla/gpui-alpha/desktop-gpui-alpha.json` (frozen at alpha.28, re-signed by each
  desktop release)
- `https://dilla-chat.github.io/dilla/releases/releases.json`

`https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json` is the current desktop feed, and the one `dillad`'s
`gpui-alpha` download channel reads.

A job that publishes a folder clones the branch, commits only its own folder as `github-actions[bot]`, pushes a plain
fast-forward with the deploy key (below; never a force push, and the branch has rules that forbid it and forbid
deleting it), and then waits for the live site to serve exactly those bytes. All of them run one at a time, in the
`pages` concurrency group, so every push is a fast-forward and nothing retries.

### The `gh-pages` deploy key

Only one actor can update `gh-pages`: a write **deploy key** of the repository, whose private half is the secret
`GH_PAGES_DEPLOY_KEY` of the `desktop-release` environment (deployment policy: `main` only). Two rulesets hold the
branch:

- "gh-pages: no deletion, no force push" (`deletion`, `non_fast_forward`), with no bypass at all, so not even the
  deploy key or an admin can delete or rewrite the branch;
- "gh-pages: only the deploy key updates" (`creation`, `update`), whose only bypass is deploy keys. A
  `GITHUB_TOKEN` with `contents: write`, a maintainer's own credentials and any other workflow are refused.

The two pushing jobs ("desktop sign" `feed`, "releases feed" `pages`) hold only `contents: read`. Their push step is
the only step that names the secret: it writes the key with `umask 077` to a file under `$RUNNER_TEMP`, pushes over
SSH to `git@github.com:dilla-chat/dilla.git` with github.com's host keys pinned in `.github/github-known-hosts`
(never scanned at run time, and host-key checking is never switched off), and deletes the file when the step ends.
`scripts/check-ci-workflow.mjs` fails if the secret appears anywhere else, if a pushing job holds `contents: write`,
or if any workflow uses `StrictHostKeyChecking=no` or `ssh-keyscan`. Because any job in `desktop-release` receives
every secret of it, it also fails if a job outside its list (the signing and publishing jobs) enters that
environment, if any job names its environment through an expression, if any workflow reads `toJSON(secrets)` or
`secrets[...]`, or if a workflow with a job in an environment runs on `pull_request_target`. If GitHub ever rotates
its SSH host keys, replace the lines of `.github/github-known-hosts` and `GITHUB_KNOWN_HOSTS` in
`scripts/check-ci-workflow.mjs` with the ones GitHub publishes, and check their fingerprints.

#### Rotate the deploy key

Do this whenever the key may have leaked, and otherwise once a year. Work in a fresh temporary directory and never
copy the private key anywhere else:

1. Generate a new key, with no passphrase (a workflow cannot type one):

   ```sh
   K=$(mktemp -d)
   ssh-keygen -t ed25519 -N '' -C "gh-pages push $(date +%F)" -f "$K/key"
   ```

2. Add its public half as a deploy key **with write access**:

   ```sh
   gh repo deploy-key add "$K/key.pub" --repo dilla-chat/dilla --allow-write --title "gh-pages push $(date +%F)"
   ```

3. Replace the environment secret, then delete the private key:

   ```sh
   gh secret set GH_PAGES_DEPLOY_KEY --repo dilla-chat/dilla --env desktop-release < "$K/key"
   rm -rf "$K"
   ```

4. Check that the new key pushes: run "releases feed" by hand on `main` (Actions, "releases feed", Run workflow) and
   wait for its `pages` job to pass.
5. Remove the old key: `gh repo deploy-key list --repo dilla-chat/dilla`, then
   `gh repo deploy-key delete <old id> --repo dilla-chat/dilla`. There must be exactly one deploy key with write
   access afterwards.

#### If the deploy key may have leaked

Cut the old key off first, then make a new one, then look at what it may have pushed:

1. **Delete the old deploy key at once:** `gh repo deploy-key list --repo dilla-chat/dilla`, then
   `gh repo deploy-key delete <old id> --repo dilla-chat/dilla`. From now on `gh-pages` cannot be updated, so a
   release's feed job fails until step 2 is done; that is the safe failure.
2. **Set up the new key:** steps 1 to 4 of "Rotate the deploy key" (generate, add with write access, set the secret,
   delete the local private key, check with a "releases feed" run).
3. **Audit what was pushed since the leak** (the earliest moment the key could have been out, not when you noticed):
   - the branch: `git fetch origin gh-pages` and `git log --format='%H %an %cI %s' origin/gh-pages`; every commit must
     be a workflow's (`github-actions[bot]`, a `desktop:`, `gpui-alpha:` or `releases re-signed` message) or a hand
     fix you know of. Check the served feeds as in "Cut a release", step 6, and the releases feed with
     `node scripts/releases-feed.mjs verify`;
   - every other ref: `git ls-remote origin` and compare branches and tags with what you expect. The rulesets
     "branches: only people create and update" and "tags: only admins create" should have refused the key everywhere
     but `gh-pages`; check that both were active the whole time (`gh api repos/dilla-chat/dilla/rulesets`), and treat
     any branch or tag you do not recognise as the key's;
   - tags: `gh api repos/dilla-chat/dilla/tags --paginate --jq '.[].name'`, and for each release tag since the leak,
     that its commit is on `main` and was tagged by you;
   - release assets: for each release published since the leak, `gh release download <tag> --dir check` and
     `sha256sum --check SHA256SUMS`, plus `gh attestation verify` on every asset (as in "Cut a release"), and that no
     asset was added or replaced after publication (`gh release view <tag> --json assets`).

   Fix anything wrong forward (a new commit on `gh-pages`, a deleted rogue branch or tag), and write down what was
   found.

GitHub builds the site from the branch as a deployment to the `github-pages` environment, so that environment's
deployment-branch policy must include `gh-pages`; without it every build from the branch is refused and the live site
never changes. It is set once, when the site is switched to the branch:

```sh
gh api -X POST repos/dilla-chat/dilla/environments/github-pages/deployment-branch-policies -f name=gh-pages -f type=branch
gh api repos/dilla-chat/dilla/environments/github-pages/deployment-branch-policies --jq '[.branch_policies[].name]'
```

The second command must list `gh-pages`.

### The frozen `gpui-alpha/` feed

Apps on alpha.27 or older, and `dillad` gpui16's `/download`, read only the old feed at `gpui-alpha/`. Its last
release is `desktop-gpui-v0.2.0-alpha.28`, the bridge: that app reads the new `desktop/` feed. A signed feed expires
90 days after it is signed, and an expired feed is refused, so a frozen feed that nobody re-signed would strand those
installs on their old version. Every `desktop-v` release therefore re-signs it:

- `sign` reads `gpui-alpha/` from the `gh-pages` branch in a step of its own, and the signing step writes the same
  document (the same version, alpha.28, and the same files and digests) with only `publishedAt` and `expiresAt` new.
  It refuses a document whose signature does not verify under the pinned key, one that is missing or malformed, and
  one that names any version but alpha.28. An authentic feed that has already expired is re-signed.
- The next step checks that only the dates changed; `feed` checks it again against the branch it is about to commit
  to (the dates may not go back), commits `gpui-alpha/` beside `desktop/`, and checks that the live site serves
  alpha.28 there.

So the old feed stays valid for 90 days after the newest desktop release. If no desktop release ships for 90 days,
the old feed expires; ship a desktop release, and it is re-signed.

### The releases feed

"releases feed" (`releases-feed.yml`) signs `releases/releases.json`: dilla's newest 20 server and desktop releases
and their notes. It runs by itself when "server release" or "desktop sign" completes, or by hand: **Actions, "releases
feed", Run workflow, on `main`**. A hand run re-signs the list from the API and changes nothing else. One case differs:
no `workflow_run` was seen to follow a run that a workflow's own token dispatched (three runs, 2026-12-16 to
2026-12-25; it fits GitHub's rule that events caused by `GITHUB_TOKEN` start no workflow). A "desktop sign" run that
ci-rerun-starved dispatched therefore starts "releases feed" from its job `ask-releases-feed`, once its `feed` job is
done. A "desktop sign" that you dispatch by hand is followed as usual.

- **What is listed.** A keyless step lists only vetted releases and skips any other with a warning that names its
  tag. A release is vetted when `github-actions[bot]` made it, its tag's commit is on `main`, and its release
  workflow succeeded for that tag and commit. A step that has only the key, and no network, then signs that list.
- **Tags no rule knows.** An entry whose tag `dillad` does not recognise is skipped, never an error, and the rest of
  the list is still read. That is why a server must be upgraded to a release that knows the new tag forms
  (`v0.1.0-gpui17`) before `server-v0.2.0` is listed: an older server stops showing the releases channel.
- **Accepted trust assumptions**, both at the trust level of write access: anyone with write access can still edit a
  vetted release's notes after publication, and the next signing run lists the edit; and a maintainer who publishes a
  bot-made draft by hand gets it listed.

### When a feed is missing from the live site

Every job that publishes a folder checks the live site after it pushes, and fails loudly when the bytes are not
served. Find the message in the failed job and follow it:

- **"desktop/ serves X, but the newest vetted desktop release is Y".** The desktop release's `feed` job was
  cancelled, or never ran. Re-run that "desktop sign" run's `feed` job (Actions, that run, `feed`, Re-run) within 30
  days. After that the only fix is the next desktop release.
- **"gpui-alpha/ serves X, but after the bridge it is the frozen 0.2.0-alpha.28".** The old feed on the branch is not
  the bridge's. Nothing re-signs any other version: restore alpha.28's signed `gpui-alpha/` files from the branch's
  history (see "Fix a wrong file on `gh-pages` by hand"), and the next desktop release re-signs them.
- **"releases.json does not list the newest vetted releases".** A "releases feed" run was cancelled, or a release
  landed in between. Run "releases feed" by hand on `main` as above. If it fails because a desktop `feed` job has not
  finished yet, run it again once that job is done.
- **The live site still serves the old bytes and the job times out after about five minutes.** The push worked, but
  GitHub did not build the site. Check that the `github-pages` environment admits `gh-pages` (above), ask for a
  build, then re-run the failed job:

  ```sh
  gh api -X POST repos/dilla-chat/dilla/pages/builds
  ```

- **The push is refused.** Either the key is wrong or a rule blocks it.
  - "GH_PAGES_DEPLOY_KEY is not set", or `Permission denied (publickey)`: the secret is missing from the
    `desktop-release` environment or its deploy key was removed. Rotate the key (above), then re-run the failed job.
  - `Host key verification failed`: GitHub changed its SSH host keys. Update `.github/github-known-hosts` (above).
  - A rule refused it: the branch must carry exactly four rules, from the two rulesets above. Check them with
    `gh api repos/dilla-chat/dilla/rules/branches/gh-pages --jq '[.[].type] | sort'`, which must print
    `["creation","deletion","non_fast_forward","update"]`, and check that "gh-pages: only the deploy key updates"
    still lists deploy keys as its bypass.
- **Never** switch the site back to a workflow deploy, delete `gh-pages` or force-push it: nothing else deploys the
  site any more, and the feeds are what keeps installed apps updating.

#### Fix a wrong file on `gh-pages` by hand

Your own credentials cannot update `gh-pages`: only a deploy key can. Fix forward with a plain fast-forward commit that
touches only the wrong files, in one of two ways.

**With a temporary deploy key** (preferred: no ruleset changes):

1. Make a temporary key and add it with write access:

   ```sh
   K=$(mktemp -d)
   ssh-keygen -t ed25519 -N '' -C "gh-pages hand fix $(date +%F)" -f "$K/key"
   gh repo deploy-key add "$K/key.pub" --repo dilla-chat/dilla --allow-write --title "gh-pages hand fix $(date +%F)"
   ```

2. Clone the tip, fix the files and commit:

   ```sh
   git clone --branch gh-pages --single-branch https://github.com/dilla-chat/dilla.git "$K/pages"
   # fix only the wrong files under "$K/pages", then:
   git -C "$K/pages" commit -am 'pages: fix <what>'
   ```

3. Push it with the temporary key, as a plain fast-forward:

   ```sh
   GIT_SSH_COMMAND="ssh -F /dev/null -i \"$K/key\" -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile=\"$PWD/.github/github-known-hosts\"" \
     git -C "$K/pages" push git@github.com:dilla-chat/dilla.git HEAD:gh-pages
   ```

   Run it from the repository's top, so `$PWD/.github/github-known-hosts` is the pinned file.
4. Remove the temporary key at once (`gh repo deploy-key list`, then `gh repo deploy-key delete <id>`), and delete
   the private key: `rm -rf "$K"`.

**With the ruleset lifted** (needs a repository admin):

1. Find the ruleset's id:
   `gh api repos/dilla-chat/dilla/rulesets --jq '.[] | select(.name == "gh-pages: only the deploy key updates") | .id'`.
2. Disable it: `gh api -X PUT repos/dilla-chat/dilla/rulesets/<id> -f enforcement=disabled`.
3. Clone, fix, commit and push the tip with your own credentials, as a plain fast-forward (`git push origin
   HEAD:gh-pages`, never `--force`; the other ruleset refuses that anyway).
4. Enable it again at once: `gh api -X PUT repos/dilla-chat/dilla/rulesets/<id> -f enforcement=active`, and check the
   four rules as above.

Either way, ask for a Pages build afterwards (`gh api -X POST repos/dilla-chat/dilla/pages/builds`) and re-check the
live URLs.

A "desktop sign" job that waits for a deployment reviewer or a wait timer would hold both pushing jobs; the
`desktop-release` environment has neither today, and must not get one. A release is held with the reviewer of
`desktop-publish`, which only `publish` enters
([Release the server and the desktop together](#release-the-server-and-the-desktop-together)).

### Setting up the Pages branch (once)

These are the steps that moved the site to `gh-pages`, in order; the full commands and checks are in the release-split
plan's Task 11 and its Task 9 landing steps. Do them all before the first release after the switch.

1. Let the `github-pages` environment deploy from `gh-pages` (the deployment-branch policy above).
2. Seed the branch: `node scripts/pages-branch.mjs seed "$SEED"` (it fetches and checks the live files), then commit
   the seed and push it as the new orphan branch `gh-pages` **with your own credentials**, before any ruleset covers
   the branch.
3. Add the ruleset "gh-pages: no deletion, no force push" (`deletion`, `non_fast_forward`, no bypass).
4. Create the deploy key: `ssh-keygen` into a temporary directory as in "Rotate the deploy key", add its public half
   with **write access** (`gh repo deploy-key add ... --allow-write`), set it as the secret `GH_PAGES_DEPLOY_KEY` of the
   `desktop-release` environment (`gh secret set GH_PAGES_DEPLOY_KEY --env desktop-release < key`), and delete the
   local private key.
5. Add the ruleset "gh-pages: only the deploy key updates" (`creation`, `update`), with deploy keys as its only
   bypass:

   ```sh
   id=$(printf '%s' '{"name":"gh-pages: only the deploy key updates","target":"branch","enforcement":"active","conditions":{"ref_name":{"include":["refs/heads/gh-pages"],"exclude":[]}},"rules":[{"type":"creation"},{"type":"update"}],"bypass_actors":[{"actor_type":"DeployKey","bypass_mode":"always"}]}' | gh api -X POST repos/dilla-chat/dilla/rulesets --input - --jq .id)
   gh api "repos/dilla-chat/dilla/rulesets/$id" --jq '[.bypass_actors[] | {actor_type, bypass_mode}]'
   gh api repos/dilla-chat/dilla/rules/branches/gh-pages --jq '[.[].type] | sort'
   ```

   Read the ruleset back: its bypass list must be exactly one actor, `{"actor_type":"DeployKey","bypass_mode":"always"}`.
   The last command must print `["creation","deletion","non_fast_forward","update"]`.
6. Switch Pages to the branch, and check that the live files did not change.
7. A write deploy key can push any ref, so **every** tag gets a `creation` rule that only a repository admin
   bypasses: the ruleset "tags: only admins create" on `~ALL` tags, with the rule `creation` and the bypass
   `{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}` (5 is the admin role). It covers every tag,
   not only the release patterns, so the key can create none, and the dry-run tags too are pushed by an admin. It is a
   ruleset of its own, so the admin bypass never lifts the release-tag ruleset's deletion rule:

   ```sh
   id=$(printf '%s' '{"name":"tags: only admins create","target":"tag","enforcement":"active","conditions":{"ref_name":{"include":["~ALL"],"exclude":[]}},"rules":[{"type":"creation"}],"bypass_actors":[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}]}' | gh api -X POST repos/dilla-chat/dilla/rulesets --input - --jq .id)
   gh api "repos/dilla-chat/dilla/rulesets/$id" --jq '[.bypass_actors[] | {actor_id, actor_type, bypass_mode}]'
   ```

   Read it back: the bypass list must be exactly one actor, `{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}`,
   the repository admin role. If it shows anything else, fix the ruleset before the next release.
8. A write deploy key can also push any **branch**, and a branch's own workflow files run on its push with the
   repository-level secrets. So every branch but `main` (its own protection) and `gh-pages` (above) gets the ruleset
   "branches: only people create and update": the rules `creation` and `update`, bypassed only by the repository
   roles maintain (2), write (4) and admin (5). People with write access push branches as before; a deploy key, or any
   other actor without one of those roles, cannot:

   ```sh
   id=$(printf '%s' '{"name":"branches: only people create and update","target":"branch","enforcement":"active","conditions":{"ref_name":{"include":["~ALL"],"exclude":["refs/heads/main","refs/heads/gh-pages"]}},"rules":[{"type":"creation"},{"type":"update"}],"bypass_actors":[{"actor_id":2,"actor_type":"RepositoryRole","bypass_mode":"always"},{"actor_id":4,"actor_type":"RepositoryRole","bypass_mode":"always"},{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}]}' | gh api -X POST repos/dilla-chat/dilla/rulesets --input - --jq .id)
   gh api "repos/dilla-chat/dilla/rulesets/$id" --jq '[.bypass_actors[] | {actor_id, actor_type, bypass_mode}]'
   ```

   Read it back: the bypass list must be exactly the three actors `{"actor_id":2,...}`, `{"actor_id":4,...}` and
   `{"actor_id":5,...}`, each `"actor_type":"RepositoryRole","bypass_mode":"always"`. No bot or workflow pushes a branch
   today; a future one that does (a GitHub App, a bot account) needs its own bypass entry here, and must not be a deploy
   key.
