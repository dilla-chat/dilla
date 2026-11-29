# Security policy

> **Not audited. Not for production.** dilla has had no independent security review, and the project
> makes no end-to-end encryption claim until one is published. Run it only to develop it.

## Supported versions

Security fixes go into the latest server release (`dillad`) and the latest desktop alpha. Older
releases are not patched: upgrade first.

## Report a vulnerability

Report it privately through **Report a vulnerability** on the repository's Security tab:
<https://github.com/dilla-chat/dilla/security/advisories/new>

Please do not open a public issue or pull request for a vulnerability, and do not post details in
discussions or chat before a fix is released.

Include what you found, the version (`dillad version`, or the desktop app's About page), how to
reproduce it, and what an attacker gains.

## In scope

- `dillad`, the server: the HTTP API, the WebSocket gateway, the MLS delivery service, sign-in and
  second factors, permissions, attachments, backups.
- `dilla-core`: the end-to-end encryption and MLS group handling, the envelope and franking, media
  frame encryption.
- The desktop client.
- The Bot, and incoming webhooks.
- The install scripts and the systemd unit under `deploy/`.

Out of scope: third-party code carried under `core/vendor` or `third_party` (report it upstream, and
tell us so we can update), experiments under `experiments/`, and attacks that need a compromised
device or an operator who is already hostile, except where the protocol documents claim to defend
against them (`protocol/08-threat-model.md`).

## What to expect

- We acknowledge a report within a few days.
- We confirm the problem, work on a fix with you, and ship it in a release.
- We publish an advisory with the release and credit you by name if you want it.

dilla is maintained by volunteers, so these are intentions, not guarantees.
