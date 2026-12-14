# Windows through the Microsoft Store (MSIX; desktop alpha.39, server 0.3.1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Windows ships only through the Microsoft Store as an MSIX. CI builds, smoke-tests and submits it. Old
installer copies are bridged to the Store, and the Inno installer and the Windows self-updater are retired.

**Architecture:**
- **One identity file.** `clients/desktop/packaging/windows/store-identity.json` feeds the manifest, the app (through
  `include_str!`) and CI. Its `listed` flag gates every pointer to the Store page.
- **One binary.** The same release binary is the MSIX payload and, after the switch, the bridge installer's payload.
  At run time it picks its behaviour: packaged, unpackaged per-user install, or a dev copy.
- **Release workflow.** `desktop-sign.yml` `build-win` packages the MSIX as an artifact, and a new `store-submit` job
  after `publish` sends it to the Store. The signed feed keeps exactly one Windows asset, the setup installer (the
  bridge after the switch), and gains an optional `windowsStore` field. Server 0.3.1 turns that field into a
  `/download/win-x64` redirect.

**Tech Stack:** Rust (`dilla-desktop` on GPUI, `windows-sys` 0.61, plus the `windows` crate for WinRT), PowerShell
(MakeAppx, MakePri and SignTool from the Windows 10 SDK on `windows-latest`), Node 24 scripts with `node --test`, Go
(`internal/desktopdownload`), GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-14-windows-store-design.md`. Executors read both documents. Evidence:
`/home/thim/.cache/dg/msix-recon.md`.

Abbreviations: `D/` = `clients/desktop/`, `dd` = `D/dilla-desktop/src`, `W/` = `D/packaging/windows/`.

## Global Constraints

- **Identity (exact, from Partner Center 2026-12-14).**
  - Values: Name `JonasThim.Dilla`; Publisher `CN=EC839A6F-2365-4091-828C-63A539583F7E`; PublisherDisplayName
    `Jonas Thim`; family `JonasThim.Dilla_xzwwtnqghrg0p`; Application Id `Dilla`; AUMID
    `JonasThim.Dilla_xzwwtnqghrg0p!Dilla`; Store ID `9MVL8G660SP7`.
  - Links: `ms-windows-store://pdp/?productid=9MVL8G660SP7` and `https://apps.microsoft.com/detail/9MVL8G660SP7`.
  - These live only in `W/store-identity.json`. Every other copy reads that file or is pinned to it by a test.
- **`listed` is `false` in this plan.** Nothing in this plan flips it. Jonas flips it after the first certification
  (spec, "The one gate"). Every task must behave correctly in both states, and each state is tested.
- **Store version:** `A.B.C.0` with A = MAJOR*100 + MINOR, B = PATCH and C = S, where S is alpha N, beta 300+N, rc 600+N,
  or final 999. N is at most 299. Refused: A = 0 (the first part cannot be 0), A or PATCH above 65535, MINOR above 99,
  an unknown pre-release tag. Rule: Microsoft's MSIX package requirements: each part is an integer from 0 to 65535, except that the first part cannot be 0, and the fourth part must be 0. `0.2.0-alpha.39` → `2.0.39.0`.
- **The MSIX** is named `dilla-<v>-win-x64.msix`. It is a workflow artifact (`desktop-gpui-win-msix`) and the Store
  upload. It is never a release asset, never in `SHA256SUMS`, never in the feed. `SHA256SUMS` keeps exactly 8 lines,
  and its one Windows line stays `dilla-<v>-win-x64-setup.exe`.
- **Mac and Linux behaviour and assets are unchanged.**
- **Logging and output.** Never log or print ids, names, paths, URLs, the package family or the AUMID. `--self-check`
  prints booleans only. CI notices name no secret value.
- **Untrusted downloads.** Every downloaded file is untrusted: the carried bridge installer, Store API responses.
  Check sizes, hashes and shapes before use. Put each download in its own new directory.
- **Store auth: OIDC first.**
  - **Vars** in environment `desktop-release` (not secrets): `MS_STORE_TENANT_ID`, `MS_STORE_CLIENT_ID`,
    `MS_STORE_PRODUCT_ID` (must equal `store-identity.json` `productId`), and `MS_STORE_SELLER_ID` (optional, never
    blocks).
  - **The fallback secret** `MS_STORE_CLIENT_SECRET` is used only when the federated exchange is refused.
  - **Scope:** `id-token: write` and `MS_STORE_*` appear only in the jobs `store-submit` (`desktop-sign.yml`) and
    `check` (`store-auth-check.yml`). The secret is named only in their single Store step. Both jobs run in
    `environment: desktop-release`. `scripts/check-ci-workflow.mjs` enforces all of this.
  - **Exchange:** a GitHub OIDC token with audience `api://AzureADTokenExchange` is exchanged at
    `https://login.microsoftonline.com/<tenant>/oauth2/v2.0/token` (`jwt-bearer` client assertion, scope
    `https://manage.devcenter.microsoft.com/.default`).
  - **No echo:** never log a token, an id, or a URL that carries an id. `::add-mask::` every token as soon as it is
    received. Errors print the HTTP status and the AADSTS or Store error code only.
- **Submission tool:** direct REST through `fetch`, never the `msstore` CLI. The CLI cannot take a bearer token or a
  federated assertion (spec).
- **Build and test commands.**
  - Rust: `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo … --locked`, one cargo command at a time.
  - Go: `TMPDIR=/home/thim/.cache/dg GOTMPDIR=/home/thim/.cache/dg go test ./internal/desktopdownload/...`.
  - Node: `node --test scripts/<name>.test.mjs`.
  - Windows-only code gets its logic in pure functions that the Linux tests cover. The Windows glue is proven by the
    CI smoke (Task 4).
- **Before every push:** `npm run ci:local`. Prune build outputs afterwards (`npm run target:cap`).
- **Releases:** desktop `0.2.0-alpha.39` (`D/dilla-desktop/Cargo.toml` and the `Cargo.lock` line) with
  `docs/releases/desktop/0.2.0-alpha.39.md`, and server `0.3.1` with `docs/releases/server/0.3.1.md`. Both end with
  `Wire: 8`. Check `git tag -l 'desktop-v*' 'server-v*'` first and take the next free versions if a release landed
  meanwhile.
- **Docs:** user docs, README "What works today" and screenshots are updated in the closing task (Task 8).
- **Strings:** new copy goes in `D/strings/desktopUpdate.ts`, marked "New copy (for Jonas's approval)", and its
  generator regenerates `dd/strings.rs`.

## Review Focus

1. **An alpha.38 installer copy reading the post-switch feed.** It must find `dilla-<v>-win-x64-setup.exe`, install
   the bridge and show the moved notice. It must never report "up to date" silently, and the new `windowsStore`
   field must never make it refuse the feed. Pinned in Task 6: `feed_with_windows_store_still_verifies_and_selects`
   (Rust, the shipped parser) and `listed_release_keeps_the_setup_asset` (feed script).
2. **An installer copy and the Store copy on one PC at once.** They must have separate roots, install ids, keychain
   entries and single-instance pipes, and a link handover must reach only the copy it went to. Pinned in Task 2:
   `packaged_root_never_equals_the_unpackaged_root`.
3. **Autostart turned off in Windows Settings › Apps › Startup.** The toggle shows off, turning it on explains where
   to change it, and nothing crashes or loops. Pinned in Task 2: `startup_disabled_by_user_cannot_be_enabled_here`.
4. **Submission without working auth, or while the last submission is still in certification.** This covers missing
   vars, a refused federated exchange with no secret, an app not yet linked in Partner Center (401/403), and pending
   certification. In each case the job succeeds with a visible notice or warning, names no token or id, and the
   release stays published. Pinned in Tasks 5 and 6: `missing_var_skips_with_notice`, `refused_federation_without_secret_skips`,
   `unlinked_app_skips_with_notice`, `pending_certification_skips_with_warning`.
5. **A version past the mapping's range** (`alpha.300`, a first part of 0, PATCH 65536, an unknown pre-release tag). It is refused with a
   message and never wrapped into a lower Store version. Pinned in Task 1: `store_version_refuses_out_of_range`.

---

### Task 1: Identity file, Store version, logos, manifest and the MSIX build script (sonnet)

**Files:**
- Create: `W/store-identity.json`, `W/AppxManifest.xml.in`, `W/Assets/*.png`, `W/priconfig.xml`
- Create: `scripts/store-identity.mjs`, `scripts/store-identity.test.mjs`, `scripts/msix-logos.mjs`,
  `scripts/msix-logos.test.mjs`, `scripts/desktop-gpui-package-msix.ps1`
- Create: `scripts/desktop-gpui-win-checks.ps1`, holding the pre-checks moved out of
  `scripts/desktop-gpui-package-win.ps1:76-120`, which then dot-sources it
- Modify: `package.json` (scripts `check:msix-logos`, `test:store-identity`), and the CI job and ci:local step that
  run `check:release-notes`, which also run both

**Interfaces:**
- Produces: `W/store-identity.json`:
  `{"name":"JonasThim.Dilla","publisher":"CN=EC839A6F-2365-4091-828C-63A539583F7E","publisherDisplayName":"Jonas Thim","familyName":"JonasThim.Dilla_xzwwtnqghrg0p","appId":"Dilla","productId":"9MVL8G660SP7","listed":false}`.
- Produces: `scripts/store-identity.mjs`:
  - `readIdentity(path = default) -> object`, which throws on any `validateIdentity` error;
  - `validateIdentity(o) -> string[]`, with these rules:
    - `publisher` matches `^CN=[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}$`;
    - `productId` matches `^[0-9A-Z]{12}$`;
    - `familyName` starts with `name + "_"`;
    - `appId` matches `^[A-Za-z][A-Za-z0-9]{0,63}$`;
    - `listed` is a boolean;
    - there are no other keys;
  - `storeVersion(v: string) -> string`;
  - `storePage(o)` and `webPage(o)` return the two links.
  - CLI forms: `node scripts/store-identity.mjs version <semver>`, `node scripts/store-identity.mjs field <key>`
    (prints the value), and `node scripts/store-identity.mjs github-output`. The last writes `listed`, `product_id`
    and `web_page` to `$GITHUB_OUTPUT`.
- Produces: `scripts/desktop-gpui-package-msix.ps1 -Version <x.y.z-alpha.N> -Binary <exe> -OutDir <dir>`. It writes
  exactly one `dilla-<v>-win-x64.msix`, unsigned.

- [ ] **Step 1: Write the failing tests** in `scripts/store-identity.test.mjs`:
  - `store_version_maps_every_stage`:
    - `0.2.0-alpha.39` → `2.0.39.0`;
    - `0.2.0-beta.1` → `2.0.301.0`;
    - `0.2.0-rc.2` → `2.0.602.0`;
    - `0.2.0` → `2.0.999.0`;
    - `0.3.0` → `3.0.999.0`;
    - `1.0.0` → `100.0.999.0`;
    - `0.2.1-alpha.1` → `2.1.1.0`;
    - `0.3.0-alpha.1` → `3.0.1.0`.
  - `store_version_is_monotonic`: the list `0.2.0-alpha.38, 0.2.0-alpha.299, 0.2.0-beta.1, 0.2.0-rc.1, 0.2.0,
    0.2.1-alpha.1, 0.2.1, 0.3.0-alpha.1, 0.3.0, 1.0.0` maps to strictly increasing tuples.
  - `store_version_refuses_out_of_range`: throws for `0.2.0-alpha.300`, `0.0.5`, `0.2.65536`, `0.2.0-dev.1`, `0.2`,
    `656.0.0` and `0.2.0-alpha.01`.
  - `the_committed_identity_is_valid_and_exact`: `readIdentity()` deep-equals the object above.
  - `validate_rejects`: a lowercase publisher GUID, an 11-character product id, a family that is not `name_…`, an
    extra key, and `listed: "false"`.

  In `scripts/msix-logos.test.mjs`, `every_logo_exists_at_its_size` runs `check()` over the committed `W/Assets`.
  `check_reports_a_wrong_size` runs it over a temporary directory holding one 10×10 PNG.
- [ ] **Step 2: Run** `node --test scripts/store-identity.test.mjs scripts/msix-logos.test.mjs`. Expected: FAIL (the
  modules are missing).
- [ ] **Step 3: Implement `scripts/store-identity.mjs` and the identity file.**
- [ ] **Step 4: Implement `scripts/msix-logos.mjs`.**
  - `generate()` renders `D/assets/brand/windows.svg` with `rsvg-convert` (the developer's machine, never CI) into
    `W/Assets`.
  - `check(dir = W/Assets) -> string[]` reads each PNG's IHDR in pure Node and compares it to `LOGOS`, which is
    exported:

  | base name | files (size in px) |
  |---|---|
  | `StoreLogo` | `scale-100` 50, `scale-200` 100, `scale-400` 200 |
  | `Square44x44Logo` | `scale-100` 44, `scale-200` 88, `scale-400` 176; `targetsize-16/24/32/48/256` and the same with `_altform-unplated` |
  | `Square150x150Logo` | `scale-100` 150, `scale-200` 300, `scale-400` 600 |
  | `Wide310x150Logo` | `scale-100` 310×150, `scale-200` 620×300 (logo centred at the height of `Square150x150`, transparent sides) |
  | `SmallTile` (71×71) | `scale-100` 71, `scale-200` 142 |
  | `LargeTile` (310×310) | `scale-100` 310, `scale-200` 620 |

  Run `node scripts/msix-logos.mjs generate` and commit the PNGs.
- [ ] **Step 5: Write `W/AppxManifest.xml.in`.**
  - Tokens: `@NAME@`, `@PUBLISHER@`, `@PUBLISHER_DISPLAY_NAME@`, `@APP_ID@` and `@VERSION@`. The ps1 fills them from
    `readIdentity` and `storeVersion` through `node scripts/store-identity.mjs`.
  - Namespaces: `uap`, `uap3`, `desktop`, `rescap`.
  - `TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"`.
  - `Application Id="@APP_ID@" Executable="dilla-desktop.exe" EntryPoint="Windows.FullTrustApplication"`.
  - `uap:VisualElements`: DisplayName `Dilla`, Description `Self-hosted, end-to-end encrypted chat and calls`,
    BackgroundColor `transparent`, the logos above, `uap:DefaultTile` with the wide, small and large tiles.
  - Extensions:
    - `uap:Extension Category="windows.protocol"` with `uap:Protocol Name="dilla"`;
    - `desktop:Extension Category="windows.startupTask" Executable="dilla-desktop.exe"
      EntryPoint="Windows.FullTrustApplication"` with
      `desktop:StartupTask TaskId="DillaStartup" Enabled="false" DisplayName="Dilla"`;
    - `uap3:Extension Category="windows.appExecutionAlias"` with `uap3:ExecutionAlias Alias="dilla.exe"`.
  - Capabilities: `rescap:Capability Name="runFullTrust"`, `DeviceCapability Name="microphone"`,
    `DeviceCapability Name="webcam"`.
  - `Properties/DisplayName` is `Dilla`, and `Logo` is `Assets\StoreLogo.png`.
- [ ] **Step 6: Implement `scripts/desktop-gpui-package-msix.ps1`.**
  1. Dot-source `desktop-gpui-win-checks.ps1`: the release binary, the icon, static CRT, GUI subsystem, and
     `--version` equal to the release. Use the same version regex as `desktop-gpui-package-win.ps1:36`.
  2. Stage the exe, `Assets\`, the licence bundle (`scripts/desktop-third-party.mjs`) and the filled
     `AppxManifest.xml` in a new directory.
  3. `makepri createconfig /cf priconfig.xml /dq en-US /o`, then `makepri new /pr <stage> /cf priconfig.xml /of
     <stage>\resources.pri`.
  4. `makeappx pack /d <stage> /p <OutDir>\dilla-<v>-win-x64.msix /o`.
  5. Assert that exactly one `.msix` exists.

  SDK tools come from the newest `${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\` that has all three. Add
  the script and `W/` to the `paths:` filters of `desktop-gpui.yml`.
- [ ] **Step 7: Run** `node --test scripts/store-identity.test.mjs scripts/msix-logos.test.mjs` and
  `node scripts/msix-logos.mjs check`. Expected: PASS and no output. (The ps1 runs in Task 4's CI job.)
- [ ] **Step 8: Commit** (`git add` of the files above).

### Task 2: The packaged runtime in the app (opus)

**Files:**
- Create: `dd/native/packaging.rs`
- Modify:
  - `dd/native/mod.rs`;
  - `D/dilla-desktop/Cargo.toml:135`: add `Win32_Storage_Packaging_Appx`, and add `windows` with
    `ApplicationModel`, `ApplicationModel_Activation` and `Foundation`. Use the `windows` release that pairs with
    `windows-sys` 0.61 (0.62.x), and confirm with `cargo tree -i windows-sys` that only one `windows-sys` 0.61 is
    used;
  - `dd/app.rs:79` and `dd/native/single_instance.rs:95`: call `packaging::data_root()`;
  - `dd/logging.rs:127-150`;
  - `dd/lib.rs:46-56` (`window_app_id`);
  - `dd/native/permissions.rs:160-195`;
  - `dd/native/autostart.rs:30,171-330`;
  - the argv handling in `dd/main.rs` (`--self-check`).
- Test: unit tests beside each function. They are pure and run on Linux.

**Interfaces:**
- Consumes: `W/store-identity.json` (Task 1), through `include_str!("../../../packaging/windows/store-identity.json")`.
- Produces in `dd/native/packaging.rs`:
  - `pub struct StoreIdentity { pub name, publisher, publisher_display_name, family_name, app_id, product_id: String, pub listed: bool }`;
  - `pub fn identity() -> &'static StoreIdentity`, a `OnceLock` that `expect`s, because a bad file is a build defect;
  - `StoreIdentity::aumid(&self) -> String`, `store_page(&self) -> String` (the `ms-windows-store:` link) and
    `web_page(&self) -> String`;
  - `pub fn packaged() -> bool`: `GetCurrentPackageFullName` returns something other than `APPMODEL_ERROR_NO_PACKAGE`;
    always false off Windows; cached;
  - `pub fn packaged_data_dir(local_app_data: &Path, family: &str) -> PathBuf`, which is
    `<lad>\Packages\<family>\LocalState`;
  - `pub fn data_root() -> Result<PathBuf, StoreError>`, which is
    `dilla_client::instances::root_from(env DILLA_DATA_DIR, packaged ? Some(packaged_data_dir(..)) : dirs::data_dir())`;
  - `pub fn startup_activated() -> bool`: on Windows and packaged, `AppInstance::GetActivatedEventArgs()` has
    `Kind() == ActivationKind::StartupTask`; otherwise false;
  - `pub struct SelfCheck { packaged, aumid, root_in_package, startup_api, consent_packaged: bool }` with
    `fn line(&self) -> String` = `"packaged=<b> aumid=<b> root=<b> startup=<b> consent=<b>"`.
- Produces elsewhere:
  - `logging::log_dir(os, var, package_family: Option<&str>)`. Packaged Windows uses
    `<LOCALAPPDATA>\Packages\<family>\LocalState\logs`.
  - `permissions` gets `enum Hive { Machine, User }` and `fn consent_keys(capability: &str, family: Option<&str>) -> [(Hive, String); 3]`.
  - `autostart::hidden_start(argv: &[String], startup_activated: bool) -> bool`.
  - `autostart` gets `enum StartupState { Enabled, Disabled, DisabledByUser, DisabledByPolicy, EnabledByPolicy }`
    and `fn startup_toggle(s: StartupState) -> (bool /*on*/, bool /*changeable*/)`.

- [ ] **Step 1: Write the failing tests.**
  - `identity_matches_the_store_reservation`: every field equals the Global Constraints values, `aumid()` is
    `JonasThim.Dilla_xzwwtnqghrg0p!Dilla`, and both links match exactly.
  - `packaged_root_never_equals_the_unpackaged_root`:
    - `root_from(None, Some(packaged_data_dir(lad, fam)))` differs from `root_from(None, Some(roaming))` for
      `lad = C:\Users\a\AppData\Local` and `roaming = C:\Users\a\AppData\Roaming`;
    - the packaged one starts with `lad\Packages\JonasThim.Dilla_xzwwtnqghrg0p\LocalState`;
    - `root_from(Some("D:\\x"), …)` is still `D:\x`.
  - `packaged_logs_live_in_local_state`: `log_dir(Os::Windows, var, Some(fam))` is
    `…\Packages\<fam>\LocalState\logs`, and with `None` it is unchanged.
  - `consent_keys_read_the_package_key_when_packaged`: with `Some(fam)` the third key ends in `\microphone\<fam>`, and
    with `None` it ends in `\microphone\NonPackaged`.
  - `startup_activation_starts_hidden`: `hidden_start(&["x"], true)` is true, `hidden_start(&["x"], false)` is false,
    and `hidden_start(&["x","--hidden"], false)` is true.
  - `startup_disabled_by_user_cannot_be_enabled_here`: `startup_toggle(DisabledByUser)` is `(false, false)`,
    `DisabledByPolicy` is `(false, false)`, `EnabledByPolicy` is `(true, false)`, `Enabled` is `(true, true)` and
    `Disabled` is `(false, true)`.
  - `self_check_line_names_no_values`: the line matches `^packaged=(true|false) aumid=(true|false) root=(true|false)
    startup=(true|false) consent=(true|false)$`.
- [ ] **Step 2: Run** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --locked --lib
  packaging logging permissions autostart`. Expected: FAIL (the items are missing).
- [ ] **Step 3: Implement `packaging.rs`** and wire `data_root()` into both call sites.
- [ ] **Step 4: Implement the packaged branches.**
  - **`window_app_id()`** returns the package AUMID (leaked once into a `&'static str` through `OnceLock`) when
    packaged, and `APP_ID` otherwise. `set_app_identity` then gets the package's own AUMID.
  - **`permissions::imp::status`** uses `consent_keys(cap, packaged.then(family))`. The packaged key's value
    `Value` = `Deny`/`Allow` is read like the others.
  - **Autostart on Windows, packaged:**
    - `enabled()` and `set_enabled()` use `StartupTask::GetAsync("DillaStartup")`. `RequestEnableAsync` turns it on
      and `Disable` turns it off.
    - Run the blocking `.get()` on the background executor, never on the UI thread.
    - When the state is not changeable, `set_enabled` returns `Err` with new copy
      `desktop.autostart.windowsSettings` = "Turn this on in Windows Settings › Apps › Startup."
    - Unpackaged copies keep the Run-key code (`autostart.rs:234-310`). The bridge and dev builds need it.
  - **`--self-check`** in `main.rs`: before any window, print `SelfCheck::line()` to stdout and exit 0. It attaches
    the console the same way `--version` does. It never logs.
- [ ] **Step 5: Run** the Step 2 command, then
  `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo check -p dilla-desktop --locked --target x86_64-pc-windows-gnu`
  if that target is installed, otherwise `cargo clippy -p dilla-desktop --locked`. Expected: PASS. The Windows
  build is proven in Task 4.
- [ ] **Step 6: Commit.**

### Task 3: The updater's Store and moved-to-Store states (opus)

**Files:**
- Modify: `dd/updater/mod.rs:135-147,399-405,560-600` and its tray and menu rows; `dd/updater/apply_win.rs:1-45`;
  `D/strings/desktopUpdate.ts`; `dd/strings.rs` (generated)
- Test: the `#[cfg(test)]` modules in `apply_win.rs` and `mod.rs`

**Interfaces:**
- Consumes: `packaging::{packaged, identity}` (Task 2).
- Produces:
  - `Installed::{SelfUpdating{staging}, PackageManager, Store, MovedToStore, Manual}`;
  - `apply_win::decide(packaged: bool, per_user: bool, listed: bool, debug: bool, staging: PathBuf) -> Installed`;
  - `updater::checks_feed(&Installed) -> bool`, which is false for `Store` and `MovedToStore`;
  - new string keys: `desktop.update.store` = "Updates come from the Microsoft Store",
    `desktop.update.moved.title` = "Dilla for Windows moved to the Microsoft Store",
    `desktop.update.moved.body` = "This copy no longer updates. Get Dilla from the Microsoft Store to keep getting
    updates. The Store app signs in as a new device.", `desktop.update.moved.row` = "Get Dilla from the Microsoft
    Store".

- [ ] **Step 1: Write the failing tests.**
  - `decide_table`:
    - `(true, *, *, *)` → `Store`;
    - `(false, true, true, false)` → `MovedToStore`;
    - `(false, true, false, false)` → `SelfUpdating`;
    - `(false, true, true, true)` → `Manual`;
    - `(false, false, true, false)` → `Manual`.
  - `store_copies_never_check_the_feed`: `checks_feed` is false for `Store` and `MovedToStore` and true for the other
    three.
  - `moved_copy_rows`: the tray rows for `MovedToStore` hold exactly one update row, labelled
    `desktop.update.moved.row`. For `Store` they hold exactly one row, labelled `desktop.update.store`. Neither has
    "Check for updates".
- [ ] **Step 2: Run** `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --locked --lib
  updater`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `apply_win::installed()` calls `decide(packaged(), per_user_install(..), identity().listed,
    cfg!(debug_assertions), temp_dir())`.
  - `start_check` and the periodic check return early when `!checks_feed`.
  - Both rows open `identity().store_page()` through `cx.open_url`.
  - For `MovedToStore`, once per launch, 10 s after start, show a `SystemNotification` with the moved title and body.
    Its response opens the Store page.
  - Update `apply_win.rs`'s module comment and `mod.rs`'s module comment to describe the two new states. Add the
    strings, marked "New copy (for Jonas's approval)", and regenerate.
- [ ] **Step 4: Run** the Step 2 command, plus the strings generator's check. Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 4: The MSIX smoke in PR and nightly CI (opus · CI signing)

**Files:**
- Create: `scripts/desktop-gpui-msix-smoke.ps1`
- Modify: `.github/workflows/desktop-gpui.yml:766-921` (`gpui-win-package`), `scripts/check-ci-workflow.mjs`
  (beside the `gpui-win-package` pins), `scripts/check-ci-workflow.test.mjs`

**Interfaces:**
- Consumes: `scripts/desktop-gpui-package-msix.ps1` (Task 1) and `--self-check` (Task 2).
- Produces: `scripts/desktop-gpui-msix-smoke.ps1 -Msix <path> -Version <v>`, which exits non-zero on the first
  failed check.

- [ ] **Step 1: Write the failing pin tests** in `check-ci-workflow.test.mjs`:
  - `gpui_win_package_builds_and_smokes_the_msix`: the job has the steps "Package the MSIX" (runs
    `desktop-gpui-package-msix.ps1`) and "MSIX smoke" (runs `desktop-gpui-msix-smoke.ps1`), in that order, after the
    existing Inno smoke.
  - `msix_smoke_names_no_secret`: neither step references `secrets.`.
- [ ] **Step 2: Run** `node --test scripts/check-ci-workflow.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement the smoke script.** Each step either asserts or throws, and a `finally` always runs the
   cleanup.
  1. Create the throwaway certificate:
     `New-SelfSignedCertificate -Type Custom -Subject <publisher from store-identity.json> -KeyUsage DigitalSignature
     -FriendlyName "dilla msix smoke" -CertStoreLocation Cert:\CurrentUser\My
     -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3","2.5.29.19={text}")`.
  2. Export it as a PFX under `$env:RUNNER_TEMP\msix-smoke\`, with a password from 32 random bytes. Never print the
     password.
  3. Import the public certificate into `Cert:\LocalMachine\TrustedPeople`.
  4. Sign a copy of the MSIX: `signtool sign /fd SHA256 /f <pfx> /p <pw> <copy>`.
  5. `Add-AppxPackage <copy>`. Assert that `Get-AppxPackage JonasThim.Dilla` has the Store version of `-Version`.
  6. Run `dilla.exe --version` through the alias and compare it to `Dilla <v> (`.
  7. Run `dilla.exe --self-check` and require exactly
     `packaged=true aumid=true root=true startup=true consent=true`.
  8. Read `Get-AppxPackageManifest`. It must have a `windows.protocol` named `dilla` and a `windows.startupTask`
     with TaskId `DillaStartup`. `Get-StartApps` must contain AppID `JonasThim.Dilla_xzwwtnqghrg0p!Dilla`.
     `HKCU:\Software\Classes\dilla` must not exist, because only the package registered it.
  9. Start `explorer.exe shell:AppsFolder\JonasThim.Dilla_xzwwtnqghrg0p!Dilla`. Within 30 s a `dilla-desktop`
     process must start from the package's InstallLocation, and it must still be alive after 10 more seconds. Then
     stop it.
  10. In `finally`: `Remove-AppxPackage`, remove both certificates, delete the PFX directory.

  Push-to-talk, process loopback and toasts are not CI checks. They are on Jonas's checklist (Task 8).
- [ ] **Step 4: Add the two steps** to `gpui-win-package`. "Package the MSIX" takes the job's release binary and
  version (`:849`), with `-OutDir "$env:RUNNER_TEMP\msix"`. Add the pins to `check-ci-workflow.mjs`.
- [ ] **Step 5: Run** `node --test scripts/check-ci-workflow.test.mjs && node scripts/check-ci-workflow.mjs`.
  Expected: PASS. The real proof is the `gpui-win-package` job on the pull request. Act on its first failure
  immediately.
- [ ] **Step 6: Commit.**

### Task 5: Store auth, federated first, and the read-only proof (opus · auth)

**Files:**
- Create: `scripts/msstore-auth.mjs`, `scripts/msstore-auth.test.mjs`, `.github/workflows/store-auth-check.yml`
- Modify: `scripts/check-ci-workflow.mjs` and its test

**Interfaces:**
- Produces in `scripts/msstore-auth.mjs`:
  - `storeToken({env, fetch}) -> {token: string, via: "federated"|"secret"} | {skip: string}`.
    1. It refuses (skip) when a var is missing.
    2. Federated: `GET ${ACTIONS_ID_TOKEN_REQUEST_URL}&audience=api://AzureADTokenExchange` with
       `Authorization: bearer ${ACTIONS_ID_TOKEN_REQUEST_TOKEN}`, then the v2.0 token POST with `client_id`, `scope`,
       `grant_type=client_credentials`, `client_assertion_type=urn:ietf:params:oauth:client-assertion-type:jwt-bearer`
       and `client_assertion`.
    3. On an `invalid_client`/AADSTS refusal it retries with `client_secret` when `MS_STORE_CLIENT_SECRET` is
       non-empty, else returns skip `"federated exchange refused and no fallback secret"`.
    4. Network or 5xx errors throw.
  - `storeGet(token, path, fetch) -> {status, json}` against `https://manage.devcenter.microsoft.com`.
  - `appReadable(token, productId, fetch) -> "readable" | "unlinked"`. A 401 or 403 is `"unlinked"`. Any other
    non-200 throws with the status only.
  - The CLI `node scripts/msstore-auth.mjs check` prints exactly `token: federated|secret` and
    `app: readable|unlinked` (or one `::notice` skip line) and exits 0. It exits 1 on a thrown error.

- [ ] **Step 1: Write the failing tests** in `scripts/msstore-auth.test.mjs`, with a mocked `fetch`:
  - `missing_var_skips_with_notice`: an empty `MS_STORE_TENANT_ID` makes no request.
  - `federated_exchange_shape`: the OIDC request carries the audience. The token POST goes to
    `/<tenant>/oauth2/v2.0/token` with exactly the five form fields above, and no `client_secret`.
  - `refused_federation_falls_back_to_secret`: an AADSTS700213 refusal plus a secret gives a second POST with
    `client_secret` and `via: "secret"`.
  - `refused_federation_without_secret_skips`.
  - `unlinked_app_skips_with_notice`: a 403 on `GET /v1.0/my/applications/9MVL8G660SP7` gives `"unlinked"`.
  - `product_id_must_match_identity`: `MS_STORE_PRODUCT_ID` other than `store-identity.json` `productId` throws.
  - `output_names_no_secret`: captured stdout and stderr for every case contain none of the mocked token, tenant,
    client id or product id.
- [ ] **Step 2: Run** `node --test scripts/msstore-auth.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement `msstore-auth.mjs`.** Emit `::add-mask::<token>` before anything else touches the token.
- [ ] **Step 4: Write `store-auth-check.yml`** and its pins:
  - `on: workflow_dispatch`, one job `check` (`ubuntu-latest`, `environment: desktop-release`,
    `permissions: {contents: read, id-token: write}`);
  - checkout pinned like the other workflows, `setup-node` 24;
  - one step, "Check Store auth", with `env:` `MS_STORE_TENANT_ID`, `MS_STORE_CLIENT_ID` and `MS_STORE_PRODUCT_ID`
    from `vars`, `MS_STORE_CLIENT_SECRET` from `secrets`, running `node scripts/msstore-auth.mjs check`.
  - Pin tests: `id-token: write` only in this job and `store-submit`; the secret only in this step.
- [ ] **Step 5: Run** `node --test scripts/msstore-auth.test.mjs scripts/check-ci-workflow.test.mjs && node
  scripts/check-ci-workflow.mjs`. Expected: PASS.
- [ ] **Step 6: The live proof.** It is a release-time step, not a gate on this PR. The environment admits only
  `main`, so it runs after the merge.
  1. Once Jonas confirms that the Entra app is added in Partner Center, run
     `gh workflow run store-auth-check.yml --ref main`, then `gh run watch`.
  2. Expected: `token: federated` and `app: readable`.
  3. With `token: secret`, federation is refused. Record it in the PR or follow-up and keep the secret.
  4. With `app: unlinked`, the Partner Center link is missing. Tell Jonas.
- [ ] **Step 7: Commit.**

### Task 6: Release workflow: MSIX artifact, bridge, feed field and Store submission (opus · release/CI-signing)

**Files:**
- Create: `W/bridge.json` (`{"tag":null,"sha256":null}`), `scripts/desktop-gpui-win-bridge.mjs` with its test,
  `scripts/msstore-submit.mjs` with its test
- Modify:
  - `.github/workflows/desktop-sign.yml`: `build-win` `:243-322`, `sign` `:324…`, and a new job `store-submit` after
    `publish`;
  - `scripts/desktop-gpui-feed.mjs` (`--windows-store`; `verify` accepts the optional field) and its test;
  - `dd/updater/feed.rs` (test only);
  - `scripts/check-ci-workflow.mjs` `checkDesktopGpuiSignWorkflow` (`:2322`, job lists `:2177-2201`, steps
    `:2271-2282`, attest paths `:2450`) and its tests.

**Interfaces:**
- Consumes: `store-identity.mjs github-output` (Task 1), `desktop-gpui-package-msix.ps1` (Task 1), and
  `storeToken`, `storeGet` and `appReadable` (Task 5).
- Produces:
  - `desktop-gpui-win-bridge.mjs`:
    - `bridgeMode({listed, pin}) -> "installer" | "build-bridge" | "carry"`;
    - the CLI `carry --pin W/bridge.json --version <v> --out <dir>`. It runs `gh release download <pin.tag> -p
      '*-win-x64-setup.exe'` into a new empty directory, requires exactly one file of at most 200 MiB whose SHA-256
      equals `pin.sha256`, and copies it to `<dir>/dilla-<v>-win-x64-setup.exe`.
  - `msstore-submit.mjs`:
    - `submit({env, msix, fetch, sleep}) -> {status: "submitted"|"skipped", reason}`. It gets its token from
      Task 5's `storeToken` (and passes a skip through), and checks `appReadable` first (`"unlinked"` is a skip);
    - the CLI reads the vars and the fallback secret named in Global Constraints, plus the `ACTIONS_ID_TOKEN_*`
      variables;
    - it exits 0 on submitted or skipped (printing `::notice`/`::warning`) and 1 on failure.
  - The feed document gets the optional `windowsStore` string, which must match
    `^https://apps\.microsoft\.com/detail/[0-9A-Z]{12}$`.

- [ ] **Step 1: Write the failing tests.**
  - **`desktop-gpui-win-bridge.test.mjs`:**
    - `bridgeMode({listed:false})` is `installer`;
    - `{listed:true, pin:{tag:null}}` is `build-bridge`;
    - `{listed:true, pin:{tag:"desktop-v0.2.0-alpha.40", sha256:"<64 hex>"}}` is `carry`;
    - a pin with a tag but a malformed sha throws;
    - `carry_refuses_a_wrong_hash`: a stubbed download with other bytes throws, and nothing is written to `--out`.
  - **`msstore-submit.test.mjs`** (with a mocked `fetch`):
    - `auth_skip_passes_through`: every `storeToken` skip and `"unlinked"` give `skipped` with a notice and no
      submission request;
    - `submits_and_commits`: Bearer token from a mocked `storeToken`; `GET /v1.0/my/applications/<productId>`;
      `POST …/submissions`;
      the existing `applicationPackages` set to `PendingDelete` and one `{fileName:"dilla-<v>-win-x64.msix",
      fileStatus:"PendingUpload"}` added; `PUT …/submissions/<id>`; a zip with that one file PUT to the
      `fileUploadUrl` with `x-ms-blob-type: BlockBlob`; `POST …/commit`; status polled until it leaves
      `CommitStarted`;
    - `pending_certification_skips_with_warning`: `pendingApplicationSubmission` with status other than
      `PendingCommit` leads to skipped with a warning and no POST;
    - `stale_pending_commit_is_deleted_first`: `PendingCommit` leads to `DELETE` and then a submit;
    - `commit_failed_exits_1_with_status_details_but_no_ids`;
    - `responses_are_shape_checked`: a non-JSON response or a missing `fileUploadUrl` fails.
  - **`desktop-gpui-feed.test.mjs`:**
    - `listed_release_keeps_the_setup_asset`: `build` with `--windows-store` still lists the win setup asset, and the
      document has `windowsStore`;
    - `verify_refuses_a_foreign_store_url`: `http://…`, another host, or an 11-character id is refused.
  - **`feed.rs`:** `feed_with_windows_store_still_verifies_and_selects`. A signed test feed with `windowsStore`
    verifies, and `select(…, "win-x64-setup.exe")` returns the setup asset. This pins old-client tolerance.
  - **`check-ci-workflow.test.mjs`:**
    - build-win has "Store gate" (`store-identity.mjs github-output`) → "Package the MSIX" → "Upload the MSIX"
      (artifact `desktop-gpui-win-msix`, retention 30 days) → the setup step, which branches on
      `desktop-gpui-win-bridge.mjs` mode;
    - the setup step runs `desktop-gpui-package-win.ps1` for `installer`/`build-bridge` and `… carry` for `carry`;
    - the MSIX is never in `publish`'s upload list or in the `SHA256SUMS` 8-line check;
    - `store-submit` `needs: [build-win, publish]`, `environment: desktop-release`, runs only for `desktop-v` tags and
      not the dry-run tag, and has `permissions: {contents: read, actions: read, id-token: write}`;
    - `vars.MS_STORE_*` and `secrets.MS_STORE_CLIENT_SECRET` appear only in "Submit to the Microsoft Store";
    - `feed`'s needs do not include `store-submit`.
- [ ] **Step 2: Run** `node --test scripts/desktop-gpui-win-bridge.test.mjs scripts/msstore-submit.test.mjs
  scripts/desktop-gpui-feed.test.mjs scripts/check-ci-workflow.test.mjs` and `CARGO_BUILD_JOBS=2
  TMPDIR=/home/thim/.cache/dg cargo test -p dilla-desktop --locked --lib updater::feed`. Expected: FAIL.
- [ ] **Step 3: Implement the two scripts and the feed option.** `sign` passes
  `--windows-store ${{ needs.build-win.outputs.web_page }}` only when `needs.build-win.outputs.listed == 'true'`.
  The values come from the gated commit's `store-identity.json`, so main's workflow copy never decides them.
- [ ] **Step 4: Edit `desktop-sign.yml`.**
  - **`build-win`:**
    1. After the `--version` check, run "Store gate", then "Package the MSIX" from the same verified binary, then
       "Upload the MSIX" with `actions/upload-artifact` (the same pinned SHA the file already uses).
    2. Attest the MSIX like the setup.
    3. Then the setup step by mode. Expose `listed` and `web_page` as job outputs.
  - **`store-submit`** (`runs-on: ubuntu-latest`):
    Job settings: `environment: desktop-release` and
    `permissions: {contents: read, actions: read, id-token: write}`.
    1. "Store listed?": when `needs.build-win.outputs.listed != 'true'`, skip the remaining steps with
       `::notice title=Microsoft Store::Store submission skipped: not listed yet` and a step summary line.
    2. Download the `desktop-gpui-win-msix` artifact into a new directory.
    3. "Submit to the Microsoft Store": `node scripts/msstore-submit.mjs`.
       - `env:` gets `MS_STORE_TENANT_ID`, `MS_STORE_CLIENT_ID`, `MS_STORE_PRODUCT_ID` and `MS_STORE_SELLER_ID` from
         `vars`, and `MS_STORE_CLIENT_SECRET` from `secrets`.
       - The script itself skips with a notice for every missing piece (vars, a refused federation without the
         secret, the app unlinked). An absent seller id is a summary line only.
  - Add every pin to `check-ci-workflow.mjs`.
- [ ] **Step 5: Run** the Step 2 commands and `node scripts/check-ci-workflow.mjs`. Expected: PASS. The dry-run tag
  `desktop-gpui-v0.0.0-alpha.0` must show the MSIX artifact and a skipped `store-submit` before the release.
- [ ] **Step 6: Commit.**

### Task 7: Server 0.3.1: `/download/win-x64` follows the feed's Store link (sonnet)

**Files:**
- Modify: `internal/desktopdownload/download.go:81-103,217` (and the handler that serves `/download/<platform>`),
  `internal/desktopdownload/gpui_feed_fixture_test.go:94`, `internal/web/downloads/index.html:23`
- Test: `internal/desktopdownload/download_test.go`

**Interfaces:**
- Consumes: the feed field `windowsStore` (Task 6).
- Produces: `func validStoreURL(s string) bool` and the verified document's `WindowsStore string`.

- [ ] **Step 1: Write the failing tests.**
  - `TestWinX64RedirectsToStoreWhenFeedNamesIt`: a GPUIAlpha feed with
    `windowsStore: "https://apps.microsoft.com/detail/9MVL8G660SP7"` gives `/download/win-x64` a 302 to exactly that
    URL. `/download/linux-appimage` is unchanged.
  - `TestWinX64ServesAssetWithoutStoreField`: today's behaviour.
  - `TestForeignStoreURLIsIgnored`: an `http`, another host, a path suffix or a lowercase id gives the asset redirect,
    as if the field were absent. The log names the reason only, never the URL.
  - Update the `DisallowUnknownFields` fixture test so it knows the field.
- [ ] **Step 2: Run** `TMPDIR=/home/thim/.cache/dg GOTMPDIR=/home/thim/.cache/dg go test ./internal/desktopdownload/...`.
  Expected: FAIL.
- [ ] **Step 3: Implement.** The `Beta` channel ignores the field. In `index.html` the Windows row's span becomes
  `x64`. Check that the embedded-asset tests still pass.
- [ ] **Step 4: Run** the Step 2 command and `go vet ./internal/desktopdownload/...`. Expected: PASS.
- [ ] **Step 5: Commit.**

### Task 8: Privacy policy, docs, release notes, shots and Jonas's first-submission checklist (haiku for docs, sonnet for shots and versions)

**Files:**
- Create: `docs/privacy.md`, `docs/releases/desktop/0.2.0-alpha.39.md`, `docs/releases/server/0.3.1.md`
- Modify:
  - `docs/user/desktop.md` (`:4-6`, `:169-186`, `:268`, `:322`);
  - `RELEASING.md` (`:103`, `:133-144`, `:158-165`, `:173-174`, and a new section "Microsoft Store");
  - `README.md` (`:68-72`, `:155`) and `clients/desktop/README.md:22`;
  - `D/dilla-desktop/Cargo.toml:3` and `Cargo.lock`.

- [ ] **Step 1: `docs/privacy.md`.** Jonas reviews this wording; do not shorten it into legalese.

  ```markdown
  # Dilla privacy policy

  Last updated: 2026-12-14

  Dilla is self-hosted, end-to-end encrypted chat and calls. This policy covers the Dilla apps, including the
  Microsoft Store app, published by Jonas Thim.

  **The developer runs no servers and collects nothing.** The apps send no analytics, telemetry, crash reports or
  advertising identifiers to the developer, and the developer has no way to see who uses Dilla.

  **You choose the server.** The app connects only to the Dilla servers you add. Each server is run by its own
  administrator, not by the developer.

  **What a server's administrator can see.** Messages, files, call audio and video, and sounds are end-to-end
  encrypted on your device. The server stores and relays them without being able to read them. The server does hold
  metadata it needs to work, such as your account name, the devices you sign in with, which servers and channels you
  belong to, when you are online, and the sizes and times of messages. That server's administrator controls that
  data and its retention. Ask them about their own policy.

  **What stays on your device.** Your keys, your message history and your settings are stored on your device and in
  the operating system's credential store. Uninstalling the Microsoft Store app deletes its data folder. Remove saved
  credentials in Windows Credential Manager if you want them gone too.

  **Updates.** The Microsoft Store delivers updates for the Store app under Microsoft's own privacy terms. Other
  copies check a signed update file on GitHub, which sees the request as for any web page.

  **Children.** Dilla is not directed at children under 13.

  **Contact.** Questions about this policy: open an issue at https://github.com/dilla-chat/dilla/issues.
  ```
- [ ] **Step 2: Update the user docs.**
  - **`docs/user/desktop.md`:**
    - Windows installs from the Microsoft Store (`https://apps.microsoft.com/detail/9MVL8G660SP7`), with no
      SmartScreen step, and updates come from the Store.
    - "Until the Store listing is live (the release notes say when), install the setup file from the release page."
      This sentence goes away with the `listed` flip.
    - The Store copy is a new device: sign in and approve it, and history arrives through history sharing.
    - Moving from the installer: keep the old copy until the Store copy has your history, then uninstall the old
      copy in Settings › Apps. Both may start at sign-in until then.
    - The Store copy's log is at `%LOCALAPPDATA%\Packages\JonasThim.Dilla_xzwwtnqghrg0p\LocalState\logs`.
    - Autostart in the Store copy can be turned off in Settings › Apps › Startup.
  - **README and `clients/desktop/README.md`:** the Store link and the same "until live" sentence.
- [ ] **Step 3: `RELEASING.md`.**
  - Where the MSIX comes from: a workflow artifact, never a release asset.
  - The `listed` gate and the bridge, including the pin step after the switch release.
  - The `store-submit` job and `store-auth-check.yml`: OIDC federation first, the `MS_STORE_*` vars, and the
    fallback secret `MS_STORE_CLIENT_SECRET`. Add all of them to the keys table, with "vars" or "secret" in the Where
    column.
  - **Certification takes hours to a few days.** Watch it in Partner Center › Apps and games › Dilla ›
    Submissions, or in the job's status line.
  - **If certification fails:**
    1. Read the certification report in Partner Center.
    2. Fix it in the next desktop release, or resubmit the same MSIX by re-running `store-submit`.
    3. A failed submission never blocks the GitHub release or the feed.
  - **A skipped submission** (the previous one is still in certification) catches up with the next release.
- [ ] **Step 4: Write the versions and release notes.**
  - Bump to `0.2.0-alpha.39` (Cargo and lock).
  - `docs/releases/desktop/0.2.0-alpha.39.md`: Windows Store packaging is built and tested, the Store listing comes
    with its first certification, and the Windows installer still updates as before. End with `Wire: 8`.
  - `docs/releases/server/0.3.1.md`: `/download/win-x64` goes to the Microsoft Store once the release feed names it.
    No database or wire change. End with `Wire: 8`.
  - Run `npm run check:release-notes`.
- [ ] **Step 5: Shots.** Run `npm run docs:shots:desktop` and `npm run check:docs-shots`. Re-shoot any page whose
  pictures changed. No Windows-only state is shot, because the harness renders on Linux. Say so in the PR body.
- [ ] **Step 6: Verify.** Run `npm run ci:local`. Expected: green. Then prune.
- [ ] **Step 7: Commit**, then add **Jonas's checklist** to the PR body:
  1. **First submission, by hand, in Partner Center** (the API cannot do the first one):
     - upload `dilla-0.2.0-alpha.39-win-x64.msix` from the `desktop-gpui-win-msix` artifact of alpha.39's
       "desktop sign" run;
     - listing: description, the word "Preview" in the description and the first screenshot caption, screenshots
       from `docs/user/` shots;
     - privacy URL `https://github.com/dilla-chat/dilla/blob/main/docs/privacy.md`;
     - age rating questionnaire, category Social, markets, pricing Free;
     - visibility Public.
  2. Restricted capability `runFullTrust`: give the justification "Desktop app (Win32) packaged as MSIX: tray,
     global push-to-talk hotkey, process audio capture."
  3. After certification passes, flip `"listed": true` in `W/store-identity.json` in the next release PR, and drop
     the "until live" sentences.
  4. Entra ID app `dilla-store-submission` (federated credential done):
     - link it in Partner Center under Account settings › User management › Microsoft Entra applications, with role
       **Manager**;
     - then run `store-auth-check.yml` on `main` (Task 5, Step 6);
     - only if it prints `token: secret` or a "federated exchange refused" notice: create a client secret, put it in
       the `desktop-release` environment secret `MS_STORE_CLIENT_SECRET`, and write down its expiry;
     - add `MS_STORE_SELLER_ID` when convenient; nothing waits on it.
  5. After the switch release publishes, commit `W/bridge.json` with its tag and the setup's SHA-256 from
     `SHA256SUMS`, and delete the Inno build in that commit (follow-up below).
  6. Hands-on checks with the sideloaded or Store MSIX on a real PC:
     - push-to-talk works while another app has focus;
     - "share audio" captures an app's audio through WASAPI process loopback and never the call's own playback;
     - a message toast appears, and clicking it opens the chat;
     - tray menu;
     - `dilla://` links from a browser;
     - autostart starts hidden;
     - the microphone denied in Settings shows Dilla's denied state.

## Follow-ups (not in this plan)

- **After the switch release:**
  - pin `W/bridge.json`;
  - delete `W/dilla.iss`, the Inno parts of `scripts/desktop-gpui-package-win.ps1` and the Inno smoke in
    `gpui-win-package`;
  - drop `apply_win`'s installer path, which becomes unreachable once no release builds a self-updating installer.
- **Retiring the bridge asset:** decide when stragglers no longer matter, for example at 0.2.0 final. Until then the
  feed keeps the setup asset.
- **Code-signing** the bridge installer outside the Store. It is not planned; it is unsigned for the alpha, as today.
