# Windows through the Microsoft Store only (MSIX) — design

Date: 2026-12-14. Status: decisions by Jonas (binding), controller rulings (overridable), and the planner's own
decisions, each marked. Evidence: `/home/thim/.cache/dg/msix-recon.md` (file:line map at `4b503b96e`).
Plan: `docs/superpowers/plans/2026-12-14-windows-store.md`.

## Decisions (Jonas, 2026-12-14, binding)

1. Windows ships **only** through the Microsoft Store as an MSIX. The Inno Setup installer and dilla's Windows
   self-updater are retired.
2. The Store listing is public during the alpha and marked Preview.
3. CI submits to the Store automatically on every desktop release, through the Store submission API (Entra ID app in
   Partner Center). Until the credentials work, the job is skipped with a visible notice and the release still
   publishes. Auth is OIDC first, with a client secret as fallback (see "Store submission auth").
4. A privacy policy at `docs/privacy.md` is what the listing links to. The software is self-hosted and E2EE. The
   developer runs no servers and collects nothing. The server admin holds the metadata.
5. The package identity is Jonas's Partner Center reservation (received 2026-12-14). It lives in one file,
   `clients/desktop/packaging/windows/store-identity.json`:

   | field | value |
   |---|---|
   | `Identity/Name` | `JonasThim.Dilla` |
   | `Identity/Publisher` | `CN=EC839A6F-2365-4091-828C-63A539583F7E` |
   | `PublisherDisplayName` | `Jonas Thim` |
   | Package Family Name | `JonasThim.Dilla_xzwwtnqghrg0p` |
   | Application Id (planner) | `Dilla`, so the AUMID is `JonasThim.Dilla_xzwwtnqghrg0p!Dilla` |
   | Store ID | `9MVL8G660SP7` |
   | Store links | `ms-windows-store://pdp/?productid=9MVL8G660SP7`, `https://apps.microsoft.com/detail/9MVL8G660SP7` |

   The product is a draft. Jonas makes the **first submission by hand** (listing, privacy URL, age rating,
   screenshots). The submission API can only update a product that already has a submission. The web link works
   only after the first certification.

## The one gate: `listed`

`store-identity.json` carries `"listed": false` until the first manual submission has passed certification. Jonas
then flips it to `true` in a one-line commit (planner's decision). The flag decides everything that would point a
person at a Store page that does not exist yet:

| | `listed: false` (alpha.39 onward) | `listed: true` (the switch release onward) |
|---|---|---|
| MSIX | built, smoke-tested, kept as a workflow artifact (Jonas uploads it for the first submission) | built and submitted by CI |
| Win asset in the release and feed | today's installer, self-updating as today | the **bridge** installer (below) |
| Unpackaged copy in `%LOCALAPPDATA%\Programs\Dilla` | `SelfUpdating`, as today | `MovedToStore` |
| Feed field `windowsStore` | absent | `https://apps.microsoft.com/detail/9MVL8G660SP7` |
| Server `/download/win-x64` (0.3.1) | the feed's installer | 302 to the Store page |

So alpha.39 can ship now without stranding anyone. The switch happens in the first release after the flip.

## How each piece works

**Build (ruling).** `desktop-sign.yml` `build-win` packages the verified release binary into
`dilla-<v>-win-x64.msix` (unsigned, because the Store signs it). The MSIX is a workflow artifact and the Store
submission. It is never a release asset, never in `SHA256SUMS` and never in the signed feed. Mac and Linux are
unchanged. A new job, `store-submit`, runs after `publish`, so a failed submission never holds back a release.

**Store version (ruling + controller's mapping, revised).** Microsoft's MSIX package requirements: each part is an integer from 0 to 65535, except that the first part cannot be 0, and the fourth part must be 0. Every submission must be higher than the one
before. The mapping is `A.B.C.0` with A = MAJOR*100 + MINOR, B = PATCH and C = S, where S is:

| pre-release | S | range |
|---|---|---|
| `alpha.N` | N | N ≤ 299 |
| `beta.N` | 300 + N | N ≤ 299 |
| `rc.N` | 600 + N | N ≤ 299 |
| final | 999 | |

Examples: `0.2.0-alpha.39` → `2.0.39.0`, `0.2.0-beta.1` → `2.0.301.0`, `0.2.0` → `2.0.999.0`, `0.3.0` →
`3.0.999.0`, `1.0.0` → `100.0.999.0`, `0.2.1-alpha.1` → `2.1.1.0`. The order holds through every future version. It is
refused, never wrapped, when A is 0 (`0.0.x`), A or PATCH is above 65535, MINOR is above 99 (it would collide with the
next MAJOR), N is above 299, or the pre-release tag is unknown.

**Bridge for installer copies (ruling: one mechanism, chosen from the code).** An alpha.38 (or older) client reads the
feed, and `feed::select` looks for exactly `dilla-<feed version>-win-x64-setup.exe`. With no such asset it reports
"up to date" **silently**, and the person is stranded forever. Old parsers ignore unknown feed fields (no
`deny_unknown_fields` in Rust, plain `json.Unmarshal` in Go), so adding `windowsStore` is safe.

The chosen mechanism is that **the feed keeps a win-x64 setup asset, and from the switch release on it installs the
bridge.**

- The bridge is the same binary as the MSIX. Run unpackaged from `Programs\Dilla` with `listed: true`, it is
  `Installed::MovedToStore`. It never checks the feed or updates itself again.
- The switch release builds the bridge installer from source one last time.
- After that release publishes, a follow-up commit pins it in `clients/desktop/packaging/windows/bridge.json` (tag
  and SHA-256). Later releases download that exact file, check its SHA-256 against the pin, and attach it renamed to
  `dilla-<v>-win-x64-setup.exe`. Inno Setup is then deleted from the build.
- Any straggler on any older version still lands on the bridge. This overrides the ruling's "SHA256SUMS/feed/gate
  drop the Windows asset": they keep exactly one Windows line, the bridge.

**What an alpha.38 Windows user sees** (after the switch release):

1. "Restart to update", as for any update.
2. After the restart, a notification: "Dilla for Windows moved to the Microsoft Store". Clicking it opens the Store
   page.
3. In the tray and the app menu, "Get Dilla from the Microsoft Store" replaces "Check for updates".
4. The copy keeps working: chats, calls and history.
5. The notification comes back at each launch until they uninstall the old copy.

**Packaged runtime (rulings + planner's decisions).**

- **Detection:** `GetCurrentPackageFullName` (windows-sys `Win32_Storage_Packaging_Appx`) decides whether the app is
  packaged.
- **Updates:** a packaged copy is `Installed::Store`, a new variant rather than `PackageManager`. Linux's
  `PackageManager` checks the feed and announces versions the Store may not have certified yet. The Store copy never
  checks the feed. Its one row, "Updates come from the Microsoft Store", opens the Store page.
- **Data:** the packaged root is `%LOCALAPPDATA%\Packages\JonasThim.Dilla_xzwwtnqghrg0p\LocalState\Dilla Preview`,
  and logs go to `…\LocalState\logs`. These are explicit paths, so the app never reads the unpackaged Roaming data
  through the AppData merge. The install id, the keychain entries and the single-instance pipe all derive from the
  root, so the Store copy is a **new device** that shares nothing with an installer copy on the same PC.
  `DILLA_DATA_DIR` still wins.
- **Autostart:** `desktop:StartupTask TaskId="DillaStartup" Enabled="false"`, driven through the WinRT `StartupTask`
  API (the `windows` crate). The manifest's StartupTask has no Arguments attribute, which deviates from the ruling's
  `--hidden`. The app reads `AppInstance::GetActivatedEventArgs()` and starts hidden when the kind is `StartupTask`.
  The Run-key code stays for unpackaged copies: the bridge must be able to turn its own Run entry off, and dev builds
  use it.
- **Links:** `uap:Protocol Name="dilla"`. The URL arrives as argv[1], as today.
- **App identity:** a packaged process sets its window and notification identity to the package AUMID, never
  `dev.dilla.desktop`.
- **Microphone and camera consent:** `permissions.rs` reads `ConsentStore\<cap>\<PackageFamilyName>` instead of
  `NonPackaged`.
- **Capabilities:** `runFullTrust`, `microphone`, `webcam`. `internetClient` is left out, since full-trust apps are
  not network-gated.
- **Alias:** an `AppExecutionAlias` `dilla.exe`, so CI and support can run the packaged binary with its identity.
- **Data stays per-package:** no `unvirtualizedResources`. Uninstalling the Store app deletes its data. Keychain
  entries stay behind, as with the installer today.

**Smoke without the automation build (planner).** Release binaries have no automation feature. A release-safe
`--self-check` flag prints only booleans (packaged, AUMID equals the package's, root inside the package,
`StartupTask` reachable, consent key packaged) and exits. CI runs it through the alias.

**Logos (ruling).** The logos are generated from `clients/desktop/assets/brand/windows.svg` (1024², vector) by a
committed script, and the PNGs are committed. `resources.pri` is built by `makepri` at package time. A check
verifies every file and its pixel size.

**Store submission auth (controller, 2026-12-14: OIDC first).**

- **The Entra app.** `dilla-store-submission` has a federated credential:
  - issuer `https://token.actions.githubusercontent.com`;
  - subject `repo:dilla-chat@269003311/dilla@1383013214:environment:desktop-release` (credential `github-dilla-desktop-release-immutable`; the immutable subject format);
  - audience `api://AzureADTokenExchange`.
- **Environment variables**, which are vars, not secrets, in `desktop-release`: `MS_STORE_TENANT_ID`,
  `MS_STORE_CLIENT_ID`, `MS_STORE_PRODUCT_ID` (`9MVL8G660SP7`, which must equal `store-identity.json`), and
  `MS_STORE_SELLER_ID`, which is still to come.
- **The token exchange.** The job runs in `environment: desktop-release` with `permissions: id-token: write`.
  1. It asks GitHub for an OIDC token with audience `api://AzureADTokenExchange`.
  2. It exchanges that token at `https://login.microsoftonline.com/<tenant>/oauth2/v2.0/token`: `client_credentials`,
     `client_assertion_type=urn:ietf:params:oauth:client-assertion-type:jwt-bearer`, scope
     `https://manage.devcenter.microsoft.com/.default`.
- **Fallback.** Microsoft documents only a client secret for this API, so federation is unproven. If the exchange is
  refused, the fallback is the environment **secret** `MS_STORE_CLIENT_SECRET`, used with the same scope, and only
  then.
- **Proof before use.** A `workflow_dispatch` workflow, `store-auth-check.yml`, makes one read-only call,
  `GET /v1.0/my/applications/<id>`. It prints only which path worked (`federated` or `secret`) and whether the app is
  readable. It is run once Jonas has linked the Entra app in Partner Center. The environment admits only `main`, so it
  runs after the merge.

**Submission tool (planner): direct REST, not the `msstore` CLI.** `msstore reconfigure` takes a client secret or a
certificate and offers no way to pass a bearer token or a federated assertion. So with the CLI, OIDC would be
impossible. The REST flow lets the job get the token itself (federated, else the secret) and keeps third-party
binaries out of a job that can mint Store credentials. `scripts/msstore-submit.mjs` uses only `fetch`.

**Seller id.** The REST submission API does not use a seller id; it would only be needed for `msstore`. The planner
therefore does not wait for it: an absent `MS_STORE_SELLER_ID` is noted in the summary but never blocks submission.
Jonas can overrule this.

**When the job skips.** It always succeeds with a visible `::notice`/`::warning` and a summary line, and never
names a token, id or id-bearing URL, in these cases:

- `listed` is false;
- a var is missing;
- the federated exchange is refused and no secret exists;
- the Store API answers 401/403 (the app is not linked in Partner Center yet);
- a previous submission is still in certification. The next release catches up, because each MSIX replaces the
  last.

**Download page (ruling: decide).** Server **0.3.1** reads `windowsStore` from the signed feed and accepts it only
as `https://apps.microsoft.com/detail/` plus 12 characters from `[0-9A-Z]`. With it, `/download/win-x64` sends a 302
to the Store page. Without it, the server serves the asset as today. The page's Windows row reads "x64". Older
servers keep serving the feed's win asset: the installer, and after the switch the bridge, which points people to
the Store.

**CI tests (ruling).** `desktop-gpui.yml` `gpui-win-package` gains these steps:

1. Build the MSIX.
2. Self-sign it with a throwaway certificate whose subject is the publisher, trusted only on the runner.
3. `Add-AppxPackage`.
4. Run `dilla.exe --version` and `--self-check`.
5. Launch through `shell:AppsFolder\…!Dilla` and check that it is alive after 10 s.
6. Check the manifest's protocol and startup task and the Start entry.
7. `Remove-AppxPackage`, then delete the certificate.

Every workflow change is pinned in `scripts/check-ci-workflow.mjs` and its tests. The Inno smoke stays while the
Inno build exists.

**Releases.** Desktop `0.2.0-alpha.39` (`Wire: 8`) and server `0.3.1` (`Wire: 8`; no wire change) ship together.
Push-to-talk (`WH_KEYBOARD_LL`), WASAPI process loopback, toasts and their activation, and the tray need a person's
hands on a real Windows PC. They are on Jonas's checklist, because CI runners have no audio or interactive desktop
session.

## Out of scope

Code signing outside the Store, winget, ARM64, a separate Windows beta channel, migrating data from the installer copy
into the Store copy (the Store copy is a new device; history comes through history sharing).
