# Open source ready — short design

Jonas, 2026-11-28: "Make it open source ready". The repo is already public (AGPL-3.0-or-later, Apache-2.0 for
protocol/vectors/SDK, CONTRIBUTING.md, DCO). He asked for "the list on what to do": the usual open-source readiness
checklist (GitHub open source guides, OpenSSF Scorecard) applied to dilla.

## Goals
- A stranger finds what they expect: SECURITY.md, a code of conduct, issue and PR templates, licences declared in
  every manifest, a README that says what dilla is, its status and how to start.
- No private references to Jonas's own deployment (CT 144, Homelab, Casa Bonita, `dilla.thim.dev`) in code, tests,
  fixtures or public docs, and a check that keeps them out.
- The full history scanned for secrets, with findings reported, not silently fixed.
- Repo settings that match: private vulnerability reporting, secret scanning with push protection, Dependabot alerts.

## Non-goals
- No launch or announcement (Jonas: "We need to continue perfecting the app first").
- `docs/superpowers/`, `docs/spikes/` and `experiments/` stay in the tree, untouched, while the app is still being
  built; their removal is a launch-time decision.
- No history rewrite and no change of commit emails, unless the scan finds a real secret (then Jonas decides).

## Decisions (Jonas)
- Security reports go through GitHub private vulnerability reporting; no email address is published.
- The 13 parity fixtures whose chat says "I will tell the homelab session to upgrade CT 144" get neutral text, and
  their screens move from browser reference frames to native GPUI goldens (browser frames and sidecars deleted),
  as `native/dms-home` did in Task 42.
- Scope: the checklist as shown, one branch, one PR.

## Approaches
1. **Checklist pass in one PR (chosen).** Files, scrubs and a guard in the tree; settings via `gh api` after Jonas
   confirms each one.
2. A separate public mirror with a cleaned history: hides the working history but splits the project in two and
   rewrites every SHA that the release notes and memory cite. Rejected.
3. Settings and files only, no scrub: fastest, but leaves the private references in fixtures and frames. Rejected
   by Jonas's fixture answer.

## Calls I made
- Branch `chore/open-source-ready` stacked on PR #207 (both touch the same fixtures); rebased onto main after #207
  merges.
- Private references are reworded to "a production instance" / "the operator", not deleted, where the comment
  carries a lesson; `dilla.thim.dev` becomes `chat.example.org`.
- Code of conduct: Contributor Covenant 2.1; conduct reports go through GitHub (the repo's private reporting form or
  GitHub's "Report content"), so no address is published.
- A `check:private-refs` script in `npm test` and the always-on `docs` job fails on the patterns outside the three
  kept folders.
- Secret scan with gitleaks over the full history, triaged; known throwaway test keys are allow-listed by path.
