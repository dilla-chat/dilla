# Release hold and bridge pin: design check (backlog R4, R5)

2026-12-24. A read-only check against `origin/main` 9ac596b6f. Every `file:line` is that commit's, read with
`git show origin/main:<path>`. On `fix/winter-followups` the checker's lines are about 130 lower; the constant names
are the same. Nothing was run, rerun, cancelled, dispatched or downloaded. Facts about GitHub come from read-only API
calls and from GitHub's documentation as fetched today. Anything only a real run can prove is marked **unconfirmed**.

## Verdict

**Build both, in one pull request, in the order of section 6.**

- **The hold (R4).** Split `publish` in "desktop sign" into `attach` (complete and check the draft) and `publish`
  (take it out of draft). The new `publish` enters a new environment, `desktop-publish`, that holds no secret. With no
  protection rule on it the job starts at once, as today. With the owner as its required reviewer the job waits, the
  draft complete and signed, until the owner approves. The approval is the publish half. `feed` and `store-submit`
  keep needing `publish`, word for word. No new workflow, trigger, input or secret, and no Mac job.
- **The pin (R5).** Pinning is correct and overdue. It is a mechanical step, not the owner's decision. Pin the newest
  published bridge when the pull request is finalised (alpha.48 if it is out by then, else alpha.47), not alpha.43.
  The SHA-256 can be read from the API without a download.

**Needed from the owner:** no product decision. One settings step (create the environment), and a go for the trials
of section 5. **For the lead to rule:** the name of the notes line (`Server:`), and newest bridge instead of alpha.43.

One thing the hold does not solve, and the owner should hear it: Windows ships only through the Store, and
certification takes hours to days (`RELEASING.md:239`). A wire release leaves Windows people behind for that long,
hold or no hold (section 5, risk 8).

## 1. Today's sequence for a desktop release

| # | What happens | Evidence |
|---|---|---|
| 1 | A `desktop-v*` tag push starts "desktop release". It runs the tag's own file and reads no secret. | `desktop-release.yml:32-34`, `:10-12` |
| 2 | Its `publish` job **creates the GitHub release, as a draft prerelease**, with the five Linux files and `SHA256SUMS`, using the run's token. The author is therefore `github-actions[bot]`. It re-downloads the draft, checks it, and never publishes. | `desktop-release.yml:283-284`, `:315-322`, `:323-331`, `:313-314` |
| 3 | "desktop sign" starts when that run completes, or by a dispatch with `tag` and `release_run`. GitHub runs main's copy. The gate wants exactly one draft prerelease by the bot with exactly those six files, and checks digests and attestations. | `desktop-sign.yml:65-76`, `:82`; `desktop-gpui-gate.mjs:178-203`, `:205-233` |
| 4 | `build-mac` and `build-win` build. `sign` signs the feed over all eight files. Everything is still a workflow artifact (3 days, the MSIX 30). The release still holds six files. | `desktop-sign.yml:244-249`, `:390-395`, `:326-333`, `:471-475`, `:485-490` |
| 5 | `publish` checks the draft is still the gated one. **It uploads the dmg, the zip and the Windows setup, and replaces `SHA256SUMS` with the eight-line one.** It re-downloads all nine files and checks them against `SHA256SUMS` and the signed feed. | `desktop-sign.yml:549-558`, `:561-573`, `:574-583` |
| 6 | Its last step, `gh release edit "$TAG" --draft=false`, **makes the release public**. Only the dry-run tag skips it. From here the release is immutable (the API says `immutable: true` for alpha.47). | `desktop-sign.yml:585-589`; `RELEASING.md:20-21` |
| 7 | `feed` needs `publish` and never runs on the dry run. It commits `desktop/` and `gpui-alpha/` to `gh-pages` with the deploy key and waits for the live site. **This push is when the update feed changes.** `store-submit` runs beside it. | `desktop-sign.yml:668-670`, `:737-756`, `:759-762`, `:600-602` |
| 8 | When the sign run ends green, "releases feed" re-signs `releases.json`. It lists published, vetted releases only. | `releases-feed.yml:31-34`, `:41`; `releases-feed.mjs:133`, `:176-214` |

**What reads what.**

- **The desktop updater** reads `https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json` and its `.sig`, at
  start and every six hours (`clients/desktop/dilla-desktop/src/updater/mod.rs:57`, `:59`, `:252-258`). It takes only a
  strictly newer version (`updater/feed.rs:391-395`) and downloads
  `github.com/dilla-chat/dilla/releases/download/<tag>/<asset>` (`updater/feed.rs:35`, `:228-229`).
- **The server's `/download/{platform}`** (`internal/dillad/server.go:776-781`) reads the same feed, keeps a verified
  copy for ten minutes, and redirects to the same download address, or to the Store page for `win-x64`
  (`internal/desktopdownload/download.go:91-105`, `:44`, `:385-395`, `:303-323`).
- `dillad` also polls `releases/releases.json` for the Bot's release posts (`internal/config/config.go:440`).
- Apps on alpha.27 or older read the frozen `gpui-alpha/` feed (`RELEASING.md:434-450`).

**The rule "an app is never told about a release whose assets are not public" holds today in one way only:** `feed`
needs `publish`, and `publish` succeeding means "published" on every tag but the dry run, where `feed` has its own
`if` (`desktop-sign.yml:586`, `:670`). Nothing inside `feed` checks that the release is public before it pushes. The
check after the push would only notice afterwards (`desktop-gpui-pages.mjs:336-339`). So a hold that merely skipped
the publish step would let `feed` announce a draft. The design below keeps "`publish` succeeded" meaning "public".

**Measured.** alpha.47's good sign run (51320126244): `publish` 12:02:04 to 12:03:25, release public 12:03:22Z, `feed`
12:03:30 to 12:05:31. In each of these paired releases the server was public hours before the desktop:

| Server | Public | Desktop | Public | Gap |
|---|---|---|---|---|
| `server-v0.5.3` | 12-23 07:25Z | alpha.47 | 12-23 12:03Z | 4 h 38 min |
| `server-v0.5.2` | 12-22 18:09Z | alpha.46 | 12-22 21:41Z | 3 h 32 min |
| `server-v0.5.0` (wire 10) | 12-17 19:48Z | alpha.43 | 12-18 04:58Z | 9 h 10 min |

Both tags of 12-23 were pushed in the same second (runs 51267559917 and 51267560134, 06:37:05Z).

## 2. The smallest safe design for the hold

### What changes

`publish` is split at its last step.

| Job | Steps | Needs | Environment | Permissions | Secrets |
|---|---|---|---|---|---|
| `attach` (today's `publish`, renamed) | today's steps of `desktop-sign.yml:502-583`, unchanged, plus one output: the SHA-256 of the eight-line `SHA256SUMS` it uploaded | `gate, build-mac, build-win, sign` | none | `contents: write` | none |
| `publish` (new, about 40 lines) | first attempt only; fetch the signed feed; "the draft is still the complete, signed one"; `gh release edit "$TAG" --draft=false` with the same dry-run `if` | `gate, attach` | **`desktop-publish`** | `contents: write` | none |
| `feed`, `store-submit` | unchanged | unchanged: `[gate, publish]`, `[gate, build-win, publish]` | unchanged | unchanged | unchanged |

The first half (`gate` to `attach`) needs what it needs today: the Apple secrets in `build-mac`, the metadata key in
`sign`, both in `desktop-release`. The second half needs **no Mac and no signing key**: `publish` uses only the run's
token, and `feed` keeps its deploy key exactly as today.

`publish` re-checks after the wait, because a draft can be changed by anyone with write access while it waits:

```yaml
  publish:
    needs: [gate, attach]
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    environment: desktop-publish
    permissions:
      contents: write
    env:
      TAG: ${{ needs.gate.outputs.tag }}
      VERSION: ${{ needs.gate.outputs.version }}
    steps:
      - name: First attempt only
        run: test "$GITHUB_RUN_ATTEMPT" = 1
      # checkout (main, persist-credentials: false), setup-node, as in today's publish
      - name: Fetch the signed feed
        uses: actions/download-artifact@<pinned>
        with: { name: desktop-gpui-signed-feed, path: signed, digest-mismatch: error }
      - name: The draft is still the complete, signed one
        env:
          GH_TOKEN: ${{ github.token }}
          RELEASE_ID: ${{ needs.gate.outputs.release_id }}
          SUMS_SHA256: ${{ needs.attach.outputs.sums_sha256 }}
        run: |
          test "$(gh api "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID" --jq '[.tag_name, .draft, (.assets | length)] | @tsv')" = "$(printf '%s\ttrue\t9' "$TAG")"
          gh release download "$TAG" --dir "$RUNNER_TEMP/check"
          cd "$RUNNER_TEMP/check"
          test "$(ls | wc -l)" -eq 9
          printf '%s  SHA256SUMS\n' "$SUMS_SHA256" | sha256sum --check --strict
          sha256sum --check --strict SHA256SUMS
          node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" check-feed "$GITHUB_WORKSPACE/signed/desktop-alpha.json" "$GITHUB_WORKSPACE/signed/desktop-alpha.json.sig" "$VERSION" . --tag "$TAG"
      - name: Publish the release
        if: needs.gate.outputs.dry_run == 'false'
        env:
          GH_TOKEN: ${{ github.token }}
        run: gh release edit "$TAG" --draft=false
```

It runs the same checks in both modes, so the held path is not a rarely used branch. `check-feed` binds all eight
files to the signed feed by size and SHA-512 under the pinned key (`desktop-gpui-gate.mjs:248-259`), which is the
check `publish` relies on today (`desktop-sign.yml:583`).

Two small changes ride along:

- **`desktop-gpui-signed-feed` keeps 30 days, not 3** (`desktop-sign.yml:485-490`). It is two small files. It is the
  only artifact the second half still needs (the MSIX already keeps 30), so a hold is not lost after three days. An
  old run's `feed` cannot roll the site back with it: the re-sign check refuses dates earlier than the branch's
  (`desktop-sign.yml:731-736`, `desktop-gpui-feed.mjs:309`), and apps take no downgrade (`updater/feed.rs:393`).
- **`feed` checks that the release is public before it pushes** (hardening, three lines, after "Fetch the signed
  feed"): `test "$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$TAG" --jq .draft)" = false`. Its token only
  reads, and a draft is visible only to a token that can write (`desktop-sign.yml:85-86`). The rule of section 1 then
  holds inside the job that pushes.

### How a hold is asked for: a switch and a declared intent

No trigger and no input is added. The dispatch stays exactly `tag` and `release_run`, which the checker pins and
`ci-rerun-starved` sends (`check-ci-workflow.mjs:2371`, `ci-rerun-starved.mjs:130`). A hold must not be a dispatch
input: the first sign run starts by `workflow_run` with no inputs, and a fresh dispatch of a starved run would lose it.

- **The switch** is the environment. The owner's account is set as the required reviewer of `desktop-publish` before
  the sign run reaches `publish`, and removed afterwards. It can even be switched on while the Mac build runs.
  Required reviewers are available on public repositories on every plan; one approval is enough (GitHub docs,
  "Deployments and environments"). The repository is public, and its one admin is the only account with write access.
- **The declared intent** makes a forgotten switch impossible for a release that changes the wire, and for any other
  release that declares it. The desktop notes of a release that goes out with a server release carry one line,
  `Server: <version>`, next to `Wire: <N>`. `check-release-notes` requires it when the newest desktop notes change
  the wire, so a missing line is caught in the pull request. The gate reads the notes at the gated commit, as it
  reads `Cargo.toml` (`desktop-gpui-gate.mjs:172`). When the line is there and `desktop-publish` has no required
  reviewer, the gate refuses, **before any Mac job**. The draft still holds six files, so the retry is today's fresh
  dispatch (`RELEASING.md:281-285`). A release without the line never makes the extra API call.

The gate's check is needed because GitHub creates a missing environment with no protection rules (GitHub docs,
"Managing environments": "the newly created environment will not have any protection rules or secrets"). Without the
check, a typo or a forgotten switch would publish at once, silently. The environment's settings are readable without
a token (HTTP 200 for `…/environments/desktop-release` unauthenticated), so the gate's token can read them.

**The publish half** is the reviewer's approval of the waiting job: the "Review deployments" button on the run, or
`POST /repos/{owner}/{repo}/actions/runs/{run_id}/pending_deployments` with the environment's id, `state: approved`
and a comment. Only a required reviewer can do it (an admin can also start a waiting job, risk 10; here that is the
same account). It is given only on the owner's go. Nothing in the design publishes a held release by itself.

### How the default stays as today

- Same triggers, same inputs, same gate for every release whose notes have no `Server:` line.
- `attach` is today's `publish` up to its last step, word for word.
- `publish` enters an environment with no rule, so it starts at once. It publishes with the same command and the same
  dry-run condition, now pinned on the new job.
- `feed` and `store-submit` are unchanged in `needs`, `if`, environment and permissions. No job gains a status check.
- What does differ: one more hosted Ubuntu job (about a minute) between attaching and publishing, a deployment record
  for `desktop-publish`, the feed artifact's 30 days, and `feed`'s extra read. Nothing a user or an operator sees.

On the dry-run tag `publish` runs and skips its last step, and `feed` is skipped, as today (`RELEASING.md:256-258`).

### If the publish half is never run, or is run twice

**Never run.** The run stays `waiting`. Nothing is public: the draft is invisible, the feed is unchanged, the Store
has nothing, the releases feed lists nothing new. Meanwhile:

- Every other desktop sign run fails at its gate, because `waiting` is an active status there
  (`desktop-gpui-gate.mjs:62`, `:145-150`). So a newer release cannot overtake a held one and move the feed backwards.
  It also means a hotfix release needs the held run rejected first.
- To give up: reject the review. "If a job is rejected, the workflow will fail" (GitHub docs, "Reviewing
  deployments"). Then delete the draft (`gh release delete <tag> --yes`, the tag stays). After that the choice is the
  one for any sign run that failed late: run "desktop release" by hand from the same tag, which builds a new draft and
  starts a new sign run with a new Mac job, or release the next alpha (`RELEASING.md:286-295`). A fresh dispatch of
  desktop sign alone is refused, because the draft holds nine files (`desktop-gpui-gate.mjs:192-196`).
- GitHub has documented that a job not approved within 30 days fails by itself. I could not find the sentence in
  today's pages: **unconfirmed**, and the design does not rely on it.

**Run twice.** It cannot be. An approval answers one pending review. A second answer finds nothing pending. A re-run
of the run or of `publish` stops at "First attempt only", which the new jobs carry like every sign job but `feed`
(`check-ci-workflow.mjs:2536`). A second dispatch for the tag fails at the gate: while the first run waits ("another
desktop-sign run is waiting"), and after it published ("must be a draft prerelease", `desktop-gpui-gate.mjs:189`).

### What `RELEASING.md` gains

1. **Desktop, "Cut a release", step 5**: the job list names `attach` and `publish` (`RELEASING.md:146-147`).
2. **A new section, "Release the server and the desktop together"**:
   - once: create `desktop-publish` (main only, no reviewer);
   - in the release pull request: both notes files, and `Server: <version>` in the desktop notes;
   - switch the hold on and read it back;
   - tag **the desktop only**; wait until the sign run shows `publish` waiting and the draft holds nine files; a
     starved Mac job is retried as today;
   - on the owner's go: tag the server; wait for "server release" to publish and for the "releases feed" run it starts;
   - approve; `publish`, `feed` and `store-submit` follow (about a minute to public and a few more to the live feed,
     going by alpha.47's job times);
   - tell the person who runs production to upgrade (`RELEASING.md:71-72`);
   - switch the hold off and read it back.
3. **"The notes and their Wire line"**: the `Server:` line and when the check demands it.
4. **"When a desktop run fails"**: a held run that is rejected or expires; that a waiting run blocks other sign runs;
   that a fresh dispatch is refused once `attach` has run; `feed` can be re-run for 30 days, not 3
   (`RELEASING.md:290-291`).
5. **"Signing keys"**: `desktop-publish` holds nothing, and only `desktop-sign.yml`'s `publish` enters it.

Draft commands for that section. **Unconfirmed**: they change settings, so they were not run.

```sh
# once
printf '{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' \
  | gh api -X PUT repos/dilla-chat/dilla/environments/desktop-publish --input -
gh api -X POST repos/dilla-chat/dilla/environments/desktop-publish/deployment-branch-policies -f name=main -f type=branch

# hold on (send the whole body every time: PUT replaces the settings), then read back
printf '{"reviewers":[{"type":"User","id":%s}],"prevent_self_review":false,"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' "$(gh api user --jq .id)" \
  | gh api -X PUT repos/dilla-chat/dilla/environments/desktop-publish --input -
gh api repos/dilla-chat/dilla/environments/desktop-publish --jq '.protection_rules'

# the go
run=<desktop sign run id>
id=$(gh api "repos/dilla-chat/dilla/actions/runs/$run/pending_deployments" --jq '.[] | select(.environment.name == "desktop-publish") | .environment.id')
gh api -X POST "repos/dilla-chat/dilla/actions/runs/$run/pending_deployments" -F "environment_ids[]=$id" -f state=approved -f comment='with server-v<version>'

# hold off: the same PUT with "reviewers":null
```

`prevent_self_review` must stay `false`: the owner pushes the tag and approves.

### Why not the other shapes

| Shape | Why not |
|---|---|
| A `hold` input on the dispatch | The first sign run has no inputs (`desktop-sign.yml:66-68`), and the starved-run dispatch would drop it (`ci-rerun-starved.mjs:130`). |
| A second workflow, "desktop publish", dispatched by hand | It needs the signed feed from another run, which the sign checker forbids on principle ("only this run's jobs feed the release", `check-ci-workflow.mjs:2574`). It needs a second copy of the 95-line `feed` job, and a new job inside `desktop-release`, which hands that job the metadata key too (`check-ci-workflow.mjs:2785-2806`). A forgotten draft would not block the next release, so it needs its own guard against moving the feed backwards. It is the larger build by a wide margin, and a second path into the release environment. |
| Publish and feed in a workflow of their own, started by `workflow_run` | Desktop release, desktop sign, releases feed is already three levels, GitHub's limit (`releases-feed.yml:10-11`). |
| A `hold` job that is skipped by default, before `publish` | A job that needs a skipped job is skipped unless it carries a status check (GitHub docs, `jobs.<job_id>.needs`). `publish`, `feed` and `store-submit` would each need one, such as `!cancelled()`, which the checker refuses by design and by test (`check-ci-workflow.mjs:2527-2529`, `:1108`, `:2081`; `check-ci-workflow.test.mjs:2887`). |
| One job whose environment is an expression | GitHub allows it; the checker refuses any environment not named literally (`check-ci-workflow.mjs:2839-2840`). |
| A reviewer on `desktop-release` (no code at all) | `publish` enters no environment (`desktop-sign.yml:492-497`), so the release would still go public at once. `build-mac`, `sign` and every "releases feed" run would wait too (`RELEASING.md:548-549`). |
| `environment: desktop-publish` on today's whole `publish` job (one line, no split) | It works, and it is the absolute minimum. But the uploads and their check would run after the go, when the server is already out, and the waiting draft would not be complete. The split moves every write before the wait. |
| A hold on the server too | Not needed. The server release has no Mac job and takes 13 to 61 minutes. It is created published in one step on purpose (`check-ci-workflow.mjs:1130-1134`). Tag it once the desktop draft waits. |

## 3. The bridge pin

**What the procedure says, and when.** With `listed: true`, `build-win` builds a bridge: a last installer whose app
tells its user to move to the Store. "After the switch release is published, **pin the bridge**: commit
`clients/desktop/packaging/windows/bridge.json` with the switch release's tag and the setup's SHA-256 from its
`SHA256SUMS`. Later releases then carry that same setup (downloaded and checked against the pin) instead of building a
new one" (`RELEASING.md:198-202`, and step 4 of the checklist at `:204-210`). The approved design says the same and
calls it a follow-up commit (`docs/superpowers/specs/2026-12-14-windows-store-design.md:82-85`). The switch release
is alpha.43, published 2026-12-18 04:58Z. So the pin was due that day.

**What happened instead.** `bridge.json` is `{"tag":null,"sha256":null}` on main and at every tag from alpha.42 to
alpha.47, and `store-identity.json` says `"listed":true` at each of them (alpha.41: `false`; alpha.42 was never
released). So alpha.43 to alpha.47 each ran in `build-bridge` mode and built a new setup
(`desktop-gpui-win-bridge.mjs:59-64`). Each of those five setups is a bridge.

**What the workflow does once the file is filled.** `build-win` checks out the gated commit
(`desktop-sign.yml:273-279`), so the pin and the script are the tag's own. The mode becomes `carry`
(`desktop-sign.yml:337-348`): `gh release download <pin.tag> -p '*-win-x64-setup.exe'` into a new directory; exactly
one file of at most 200 MiB; its SHA-256 must equal the pin; it is copied out as this release's
`dilla-<v>-win-x64-setup.exe` (`desktop-gpui-win-bridge.mjs:66-96`). The rest is unchanged: digest, attestation,
artifact, the feed lists it, `attach` uploads it (`desktop-sign.yml:349-395`). The MSIX is still built from source.
The pin takes effect with the first tag cut after it is on main.

**Is pinning now correct?** Yes. The condition (the switch release is published) has held since 12-18, and nothing
needs a rebuilt bridge. Installer copies that read the feed are alpha.41 or older; any bridge is newer than all of
them. A copy that already is a bridge reads no feed (`updater/apply_win.rs:11-13`, `:52-53`), so a carried file never
reaches it and nothing can go backwards.

**Is there a suitable published setup, and can its SHA-256 come from the API?** Yes to both.
`gh api repos/dilla-chat/dilla/releases/tags/<tag> --jq '.assets[] | [.name, .size, .digest]'` gives:

| Tag | Setup | Size | SHA-256 (the API's `digest`) |
|---|---|---|---|
| `desktop-v0.2.0-alpha.47` (newest) | `dilla-0.2.0-alpha.47-win-x64-setup.exe` | 45,052,630 | `344fddb460c3441387ffe147364110858a21760e5ebfce3af0031e54131c3045` |
| `desktop-v0.2.0-alpha.43` (the switch release) | `dilla-0.2.0-alpha.43-win-x64-setup.exe` | 42,545,890 | `b636e5f428031f7b936245487d7ac0ddddddea6c542b1ed298f352c9d204b62b` |

Both assets are `uploaded` by `github-actions[bot]`, and both releases are `immutable: true`. Each digest was
confirmed twice more without a download, with `gh api repos/dilla-chat/dilla/attestations/sha256:<digest>`:

- the release attestation (`in-toto.io/attestation/release/v0.2`), which names the tag, its commit and all nine files;
- `build-win`'s build provenance from the successful sign run (51320126244 for alpha.47, 50225146584 for alpha.43),
  whose subjects are the setup and the MSIX.

I did not read `SHA256SUMS`, since that is a release asset. Whoever commits the pin can compare it too
(`gh release download <tag> -p SHA256SUMS`), to follow `RELEASING.md` to the letter.

**Which one to pin: the newest published bridge, not alpha.43.** Everyone who still updates from an old installer
lands on this binary and never updates again. It should therefore carry the fixes since the switch: the Windows
title-bar drag fix (#277), the Windows overlay frame (#286) and the dependency catch-up (#284, 207 crates).
alpha.48 adds the log privacy and Windows error fixes of #303. Wire is 10 from alpha.43 to alpha.47, so no
candidate differs there. The plan holds this pull request until alpha.48 is published, and alpha.48 will be built
with a null pin, so it will be a bridge: **pin alpha.48 with its digest taken then; if the pull request opens before
alpha.48 exists, pin alpha.47 with the digest above.** This needs one sentence changed in `RELEASING.md:200-201`
("the switch release's tag" becomes "the newest published release at or after the switch release").

**What breaks if it is pinned to the wrong thing.**

| Wrong pin | What happens |
|---|---|
| A wrong SHA-256, an unpublished tag, or a release without a setup | `carry` fails, so `build-win` and the sign run fail. `build-mac` runs beside it, so a Mac job and a notarization are spent. The pin is read at the tagged commit, so a fix on main does not help: that tag stays unreleased, like alpha.42. |
| A tag before the switch (alpha.41 or older, built with `listed: false`) | The worst case, and silent. Old installer copies "update" to a self-updating old build. It sees the newer feed version again and is offered the same bytes at every check, for ever. Nobody reaches the Store notice. `validatePin` accepts any `desktop-v` release tag today (`desktop-gpui-win-bridge.mjs:34`, `:47`); its own test uses alpha.40 as a valid pin (`desktop-gpui-win-bridge.test.mjs:15`). |
| A bridge older than a later wire bump | People who move late land on an app that cannot sign in to an upgraded server. It still shows the Store notice ten seconds after launch (`updater/mod.rs:66-68`), which is its job. Acceptable. |

Nothing in CI runs `carry` before a real sign run: `bridge.json` is used only at `desktop-sign.yml:342-346`. Hence the
guards in section 4.

**Decision or mechanical step?** Mechanical. The owner decided Store-only on 2026-12-14, and the approved design and
`RELEASING.md` both prescribe the pin. It is reversible: set the pin to null for one release (which builds a fresh
bridge) and pin that one. Do that when a fix matters to people who have not moved yet. The one judgment call, newest
instead of alpha.43, can be ruled by the lead: if it is wrong, one line and one test constant change.

Not part of this step: deleting Inno Setup from the build (`windows-store-design.md:85`). A re-pin needs it.

## 4. Tests

Names follow the plans' style. `npm run check:ci` and `npm run test:ci-check` run them (`package.json:31`, `:37`).

**The hold: `scripts/check-ci-workflow.test.mjs`**

| Test | It fails when |
|---|---|
| `attach_completes_the_draft_and_publish_alone_takes_it_out_of_draft` | `gh release edit` sits in `attach`; `attach` loses its upload or its re-download check; a second step un-drafts; `publish` does not need exactly `gate, attach`. |
| `publish_enters_desktop_publish_and_no_other_job_does` | `publish` has no environment, enters `desktop-release`, or names its environment by an expression; any other job in any workflow enters `desktop-publish`. |
| `publish_rechecks_the_draft_after_the_wait_and_publishes_last` | The release-id and nine-files check, the `SHA256SUMS` digest check or `check-feed` is gone; the un-draft step is not last or lost its dry-run `if`; "First attempt only" is not the first step. |
| `feed_and_store_submit_still_need_publish_and_carry_no_status_check` | Either job's `needs` or `if` changes. Extends today's test at `check-ci-workflow.test.mjs:2883-2895`, which already refuses `!cancelled()` on `feed` (`:2887`). |
| `feed_checks_the_release_is_public_before_it_pushes` | The step is gone or comes after the push. |
| `the_signed_feed_outlives_a_hold` | The upload of `desktop-gpui-signed-feed` is not exactly 30 days with `if-no-files-found: error`. |

Three existing tests change with the job names: `:2713` (runs once), `:2728` (every pinned step), `:2883` (publishes
last).

**The declared intent**

| File | Test | It proves |
|---|---|---|
| `scripts/check-release-notes.test.mjs` | `a_desktop_release_that_changes_the_wire_names_its_server_release` | The newest desktop notes need `Server:` when their wire differs from the previous desktop notes'. |
| same | `the_server_line_is_one_line_naming_a_server_release_with_notes` | Two lines, a malformed version, a missing `docs/releases/server/<version>.md`, or the line in server notes is a problem. |
| `scripts/desktop-gpui-gate.test.mjs` | `a_release_that_names_a_server_release_needs_a_reviewer_on_desktop_publish` | With the line: a reviewer passes; no rule, no reviewers, or a 404 refuses, and the message names `RELEASING.md`. |
| same | `a_release_without_a_server_line_never_reads_the_environment` | The default gate makes no new API call. |
| same | `a_tag_without_notes_is_not_held` | The dry-run tag and old tags pass. |
| same | `a_run_waiting_for_its_go_blocks_every_other_sign_run` | `waiting` blocks. Today's test covers only `queued` and `in_progress` (`desktop-gpui-gate.test.mjs:147-151`). |
| `scripts/ci-rerun-starved.test.mjs` | `a_sign_run_whose_draft_is_complete_is_not_dispatched_again` | Once `attach` succeeded, a later job that never started (a rejected or starved `publish`) starts no fresh run, which the gate would only refuse. |

**The pin: `scripts/desktop-gpui-win-bridge.test.mjs`**

| Test | It proves |
|---|---|
| `the_committed_pin_is_a_published_bridge` | Replaces "the committed pin is the empty one" (`:35-38`). The file is exactly the reviewed tag and digest, and with the committed `store-identity.json` the mode is `carry`. |
| `a_pin_below_the_switch_release_is_refused` | `validatePin` refuses alpha.41 and accepts alpha.43. The file's fixture tag moves from alpha.40 to alpha.43 (`:15`). |
| `check_compares_the_pin_with_the_release_asset_digest` | A new `check` subcommand: the pinned tag's release is published, has exactly one `*-win-x64-setup.exe`, and its API digest equals the pin. Stubbed API; no download. |
| `scripts/check-ci-workflow.test.mjs`: `the_release_tag_job_checks_the_bridge_pin_before_anything_is_built` | "desktop release" runs `check` in its `tag` job. A wrong pin then fails minutes after the tag push, before the Linux build and long before a Mac job. The tag is still spent, but nothing else is. |

`carry_refuses_a_wrong_hash` (`:82`) and the checker's pin of the setup step (`check-ci-workflow.mjs:2284-2293`) stay.

## 5. Risks, and what to try first

**Risks**

1. **The new `publish` job's last steps run only on a real release.** The dry run never publishes, as today. A
   mistake in its wiring fails before the release is public, with the draft complete; the recovery is the known one
   (delete the draft, run "desktop release" from the tag, `RELEASING.md:286-289`), and it costs a Mac job.
2. **A lost hold is a lost Mac run**: rejected, expired, or `publish` failing after the wait. No new Mac job exists on
   the normal path.
3. **GitHub behaviour that is unconfirmed here:**
   - that a run whose job awaits review lists under `status=waiting` (the "one release at a time" guard depends on it);
   - the `conclusion`, `runner_name` and `steps` of a rejected job (`ci-rerun-starved.mjs:10-12`, `:22-26` decide from
     them whether it looks starved; the test in section 4 makes the answer harmless either way);
   - that the environment `PUT` leaves nothing behind when `reviewers` is `null`, and the rule's type string
     `required_reviewers`;
   - the 30-day limit on a pending review.
4. **The gate guards only declared holds.** A hold without a `Server:` line depends on the read-back after the `PUT`.
5. **Watches.** A CI watch must treat `waiting` with a pending review as the intended stop, not as a stall or a failure.
6. **A waiting run blocks every other desktop sign run**, a hotfix included. Reject it first.
7. **The `pages` group keeps one pending job** and cancels it when another queues (`desktop-sign.yml:673-676`).
   Approve after the "releases feed" run of the server release has finished, so the desktop's `feed` is not the one
   dropped. If it is, the recovery exists (`RELEASING.md:473-475`).
8. **Windows is not held together.** `store-submit` runs after `publish`, and certification takes hours to days. For
   a wire release, Store users stay on the old wire that long. Submitting before the go, with the Store's own
   manual publish, would need its own design. This is the owner's to weigh.
9. **A hold hides nothing.** Anyone signed in to GitHub can download the run's artifacts, the binaries included, for
   three days. The hold only decides when apps, `/download`, the Store and the releases feed are told.
10. **"Start all waiting jobs"** lets an admin start a waiting job without the review. With one admin that is the
    same person.
11. **A wrong pin spends a tag** (section 3). The floor, the `check` step and one local `carry` cover it.

**What to try, each on the owner's go. None of it was done.**

- **T1, a toy run (ten minutes, Ubuntu only, no secret).** No other workflow runs on a branch push (their `push`
  triggers name `main` or tags). A scratch branch with one small `on: push` workflow: job
  `a`, job `b` in a throwaway environment that has the owner as reviewer, job `c` needing `b`. Push once and approve
  through the API; push again and reject. Read the run's status while it waits, the rejected job's fields, that `c`
  is skipped, and the environment's JSON before and after the `PUT`s. Delete the branch and the environment. This
  settles risk 3 except the 30-day limit.
- **T2, the dry-run tag** `desktop-gpui-v0.0.0-alpha.0` with the reviewer on (`RELEASING.md:254-271`): gate, builds,
  sign, `attach`, `publish` waits, approve, `publish` re-checks and skips its last step, `feed` does not run. It also
  proves `carry` with the real pin. It costs a throwaway merge and a Mac job. Optional: T3 and T4 prove more.
- **T3, one ordinary release** through the new jobs with no reviewer. It proves the default path to the live feed.
- **T4, a rehearsal:** hold an ordinary release for ten minutes (reviewer on, no `Server:` line needed), then approve.
- Rely on the hold for a wire release only after T3 and T4.
- **The pin:** before committing it, run `carry` once locally into a temporary directory (it downloads 45 MB). That
  proves the tag, the pattern and the hash in half a minute.

## 6. Recommendation: build as follows

**Settings first (the owner or an admin token, once, before the merge):** create `desktop-publish`, main only, no
reviewer (commands in section 2). If it is missing, GitHub creates it bare at the first run, which also works; creating
it first sets the branch policy.

**Commit 1, the split** (after Task 1 of the current plan lands: both edit `check-ci-workflow.mjs`).

- `.github/workflows/desktop-sign.yml`
  - rename the job `publish` to `attach`; keep its steps `:502-583`; give the attach step an `id` and the job the
    output `sums_sha256` (the SHA-256 of `$RUNNER_TEMP/sums/SHA256SUMS`); move the step at `:585-589` out;
  - add the job `publish` as in section 2, before `store-submit`;
  - `retention-days: 30` on the signed feed upload (`:485-490`);
  - `feed`: the public check, after "Fetch the signed feed" (`:697-702`);
  - the header's job list (`:36-61`).
- `scripts/check-ci-workflow.mjs`
  - `GPUI_SIGN_JOBS` (`:2235`), `GPUI_SIGN_NEEDS` (`:2236-2240`), `GPUI_SIGN_ENVIRONMENTS` (`:2248`, add
    `publish: 'desktop-publish'`), `GPUI_SIGN_PERMISSIONS` (`:2261-2270`), the `TAG` loop (`:2508-2510`);
  - `GPUI_SIGN_STEPS.publish` (`:2431-2443`) split into `attach` and `publish`;
  - the order rule (`:2604-2611`) split: `attach` uploads, then re-downloads and checks, and never un-drafts;
    `publish` checks the draft, then un-drafts as its last step with `GPUI_SIGN_PUBLISH_IF`;
  - new, in `checkSecretsReach`'s loop (`:2835-2846`): only `desktop-sign.yml:publish` enters `desktop-publish`;
  - new: `feed`'s public check precedes the push; the signed feed upload's exact `with`.
- `scripts/check-ci-workflow.test.mjs`: the six tests of section 4 and the three renames.
- `RELEASING.md`: items 1, 2, 4 and 5 of "What `RELEASING.md` gains".

**Commit 2, the declared intent.**

- `scripts/check-release-notes.mjs`: desktop notes may hold one `Server: <version>` line; it must name a server
  version whose notes file exists; the newest desktop notes must hold it when their wire differs from the previous
  desktop notes'. Server notes never hold it.
- `scripts/desktop-gpui-gate.mjs`: after step 4 (`:170-173`), read `docs/releases/desktop/<version>.md` at the gated commit (a
  missing file means no hold). With a `Server:` line, `GET /repos/<repo>/environments/desktop-publish` must show a
  `required_reviewers` rule with at least one reviewer; else refuse, naming `RELEASING.md`. No new output.
- `scripts/ci-rerun-starved.mjs`: no fresh sign dispatch when the run's `attach` job succeeded.
- Their tests (section 4), and `RELEASING.md` item 3.

**Commit 3, the pin** (last, when the pull request is finalised, so it names the newest published release).

- `clients/desktop/packaging/windows/bridge.json`: the tag and the digest, read as in section 3.
- `scripts/desktop-gpui-win-bridge.mjs`: `validatePin` refuses a tag below `desktop-v0.2.0-alpha.43`; a `check`
  subcommand compares the pin with the release's asset digest.
- `.github/workflows/desktop-release.yml`, job `tag`: one step that runs `check` (the run's own token, read only), and
  its pin in the checker's `GPUI_RELEASE_STEPS` (`check-ci-workflow.mjs:1992`).
- `scripts/desktop-gpui-win-bridge.test.mjs` and the checker test (section 4).
- `RELEASING.md:198-210`: the bridge is pinned, to which release and why; how to re-pin.

**Then, on the owner's go:** T1, one ordinary release (T3), one rehearsal hold (T4), and only then a wire release.

**Size.** Commit 1 is the M of backlog R4. Commits 2 and 3 are S each. No Mac job and no signing step is added, no
sign run is rerun, no tag moves, and no feed address or asset name changes. A held release goes public only on the
owner's approval. An unheld one goes out as today.

**Left out on purpose.** A check in `publish` that the named server release is already public; a server-side guard
that refuses a server tag while the paired desktop draft is not waiting; holding the Store submission (risk 8).
The first two are small follow-ups once the hold has been used. The third needs its own design.
