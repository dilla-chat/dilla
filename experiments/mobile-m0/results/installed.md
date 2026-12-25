# What M0 installed

The numbers are those of Task 0 in the plan. A later task adds its own rows.

## Linux

| # | What | Version | Digest | Size on disk |
|---|---|---|---|---|
| L1 | Rust target `aarch64-linux-android` | 1.100.1 | none noted (rustup checks its own) | 146 MB |
| L2 | Rust target `x86_64-linux-android` | 1.100.1 | none noted (rustup checks its own) | 147 MB |
| L3 | Android NDK r28c, `~/Android/Sdk/ndk/28.2.13676358` | 28.2.13676358 | none noted at the installation | 2.2 GB |
| L4 | Container image `swift:6.4.4-resolute`, amd64 | 6.4.4 | `sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec` | 2.8 GiB, see below |
| L5 | LiveKit's WebRTC library for Android arm64, `webrtc-android-arm64-release.zip` | tag `webrtc-a545de4` | `sha256:1e481a9bf70bf885464844e9ff53a5e62ca84619fe5ddf48531ddf3f5b5b68f3`, checked before unpacking | 161,575,485 bytes downloaded, 701 MB unpacked |
| L6 | The same for Android x86_64, `webrtc-android-x64-release.zip` | tag `webrtc-a545de4` | `sha256:1f6ef7fbcf2613411d2bab973ffe0ec2b7df67c40c41abed6cafef8cb079c783`, checked before unpacking | 163,272,802 bytes downloaded, 709 MB unpacked |
| L7 | Rust crate `uniffi` with its own tree, 24 crates | 0.33.0 | `sha256:555ca4a960ec148b0448352af0e06b41c11c553c544cf729d6309ce5fc31841b` (`uniffi`; the others are in `Cargo.lock`) | 1.2 MB downloaded, 8.9 MB unpacked |
| L8 | `net.java.dev.jna:jna`, jar | 5.19.1 | `sha256:4fb141dd8ef6b0585ffceea4bc49602fbc6312fa977e2c488794ea3e6aafecae` | 1,950,853 bytes |
| L8 | The same, aar | 5.19.1 | `sha256:b57125cb7d16253f0d65a80f7d3a4c3664effa711b8bdbb7f87fb572ce1624ed` | 525,093 bytes |
| L8 | `com.squareup.okhttp3:okhttp` | 4.12.0 | `sha256:b1050081b14bb7a3a7e55a4d3ef01b5dcfabc453b4573a4fc019767191d5f4e0` | 789,531 bytes |
| L8 | `com.squareup.okio:okio-jvm` | 3.6.0 | `sha256:67543f0736fc422ae927ed0e504b98bc5e269fda0d3500579337cb713da28412` | 359,580 bytes |
| L8 | `kotlin-stdlib-jdk7` and `kotlin-stdlib-jdk8`, empty jars that okhttp asks for | 1.9.10 | `sha256:ac6361bf9ad1ed382c2103d9712c47cdec166232b4903ed596e8876b0681c9b7`, `sha256:a4c74d94d64ce1abe53760fe0389dd941f6fc558d0dab35e47c085a11ec80f28` | 959 and 965 bytes |
| L9 | `org.unifiedpush.android:connector`, aar | 3.3.6 | `sha256:37bbdeb4516714b88d6109856dc9a17c70968457d861e8d28573addd25ab29ee` | 169,537 bytes |
| L9 | `org.unifiedpush.android:embedded-fcm-distributor`, aar | 3.1.0 | `sha256:a2e730e33c54a5d59141ac6657b6969375c91e27f64ae9299fab2275e4707291` | 64,069 bytes |
| L9 | `com.google.crypto.tink:tink` | 1.24.0 | `sha256:463bb0cddc8131379c4f87d8185a0314f651286c28e52a8dea5df206d8a3e175` | 2,976,935 bytes |
| L9 | `org.jetbrains.kotlin:kotlin-stdlib` | 2.3.0 | `sha256:887587c91713250ad52fe14ad9166d042c33835049890e9437f355ffc5a195b1` | 1,796,996 bytes |
| L9 | `org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm`, which the distributor asks for | 1.10.2 | `sha256:5ca175b38df331fd64155b35cd8cae1251fa9ee369709b36d42e0a288ccce3fd` | 1,479,317 bytes |
| L9 | `com.google.protobuf:protobuf-java`, which Tink asks for | 4.33.6 | `sha256:c24b2464ecfe9ac1d44e3a8fe281fca09e6ad2ca73dbd689dd7d6d719df987b5` | 1,886,534 bytes |
| L9 | `com.google.code.gson:gson`, which Tink asks for | 2.13.2 | `sha256:dd0ce1b55a3ed2080cb70f9c655850cda86c206862310009dcb5e5c95265a5e0` | 289,901 bytes |
| L9 | `com.google.errorprone:error_prone_annotations`, which Gson asks for | 2.41.0 | `sha256:a56e782b5b50811ac204073a355a21d915a2107fce13ec711331ad036f660fcc` | 20,389 bytes |
| L10 | `org.jetbrains.kotlin:kotlin-reflect`, all that the Android plugin 8.13.0 and Kotlin 2.0.21 still missed | 2.0.21 | `sha256:3ad2fcad0c09ddc0922debab4444d612144b7b465b75a8bb7587e20ddfafd799` | 3,064,567 bytes |
| L11 | LiveKit's WebRTC library for Linux x64 | tag `webrtc-a545de4` | none checked: copied, unpacked by the release build | nothing downloaded, 692 MB unpacked |

**L4, measured on 2026-12-25.** `podman` gives the image 4.27 GB. Its `vfs` driver keeps a full copy for each of the five
layers, and `du` adds those up to 8.6 GiB. The disk is btrfs, where the copies share their blocks: `btrfs filesystem du`
counts 2.8 GiB for the top layer, and next to nothing that only one layer has. So the image takes about 2.8 GiB. The whole
store, most of it from other projects, is 149 GiB by `du`; `podman system df` says 36.59 GB for 93 images and 15.03 GB for
231 volumes.

**L5, L6, L11.** Each folder has a file `ORIGIN` with its name, tag, digest, date, and "fetched" or "copied, unchecked".
`m0calls` builds with no folder that lacks it.

**L8, L10.** Fetched by Gradle on 2026-12-25 from Maven Central, into Gradle's folder, with the small
`.pom` and `.module` files beside them. The digests are of the files as they arrived: they were noted then, and compared
with nothing.

**L9.** Fetched by Gradle on 2026-12-25 from Maven Central for the push app of spike e: 22 files with the small `.pom` and `.module`
files, 8,805,291 bytes. The digests here and in `verification-metadata.xml` are of the files as they arrived, and were
compared with nothing. The plan named four of the eight libraries; the others are what those ask for.

**Every file Gradle resolves** has its SHA-256 in `android/gradle/verification-metadata.xml` since the same day, and a build
stops at one that differs. Those too are of the files as they arrived. To write the file, Gradle resolved whatever the
Android plugin 8.13.0 and Kotlin 2.0.21 could ask for, and fetched the rest of their own dependencies: 428 files, 36 MB, from Google's
Maven repository and Maven Central (row L10).

**Gradle's folder is `$M0_OUT/gradle-home`** (`GRADLE_USER_HOME` in `scripts/env.sh`), 1.5 GB. The distribution 8.14.3 and
`caches/modules-2` were copied into it from `~/.gradle`, which the spikes no longer use.

**Gradle.** Nothing downloaded: 8.14.3 was unpacked in `~/.gradle/wrapper/dists` already. The committed
`gradle-wrapper.jar` was made by it and has the digest that `services.gradle.org` gives for that version,
`sha256:7d3a4ac4de1c32b59bc6a4eb8ecb8e612ccd0cf1ae1e99f66902da64df296172`. `distributionSha256Sum` is also theirs
(`gradle-8.14.3-all.zip.sha256`), and is checked only when the wrapper downloads.

**The first run of Gradle, still on `~/.gradle`, deleted there what nobody had used for 30 days,** as it does by itself: the caches of
8.11.1 and its distribution, and 737 files in `modules-2`, among them the Android plugin 8.7.2. All of it can be fetched
again.

**The emulator** `m0` is in `$M0_OUT/avd`, made from the image `system-images;android-35;google_apis;x86_64` that was
installed already.

## Mac

Per user, without `sudo`, on 2026-12-25.

| # | What | Version | Digest | Size on disk |
|---|---|---|---|---|
| M1 | Rust with `clippy`, `rustfmt` and the targets `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `wasm32-wasip1`, `wasm32-unknown-unknown`, beside the 1.98.1 that was there | 1.100.1 | none noted (rustup checks its own) | 202 MB downloaded, 953 MB unpacked |
| M3 | XcodeGen, `xcodegen.zip`, in `$M0_OUT/tools/xcodegen` | 2.49.1 | `sha256:85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b`, the one GitHub gives for the file, checked before unpacking | 5,801,222 bytes downloaded, 19 MB unpacked |
| M4 | Go, `go1.27.5.darwin-arm64.tar.gz`, in `$M0_OUT/tools/go` | 1.27.5 | `sha256:fc3e42ad253316ca380b8c79650e5949a2070035240bcba14020400eef19d2b0`, the one go.dev gives, checked before unpacking | 68,324,942 bytes downloaded, 272 MB unpacked |
| M4 | Node, nothing downloaded: `$M0_OUT/tools/node` is a link to the one `nvm` had | 24.22.2 | none noted | – |
| M6 | The Rust crates of `Cargo.lock` that this Mac missed | as locked | those in `Cargo.lock` (cargo checks them) | 178 MB more in `~/.cargo/registry` |
| M6 | The Go modules of `go.mod`, in `$M0_OUT/go-mod`, from the Go module proxy | as locked | those in `go.sum`; `go mod verify` says all are as they came | 878 MB |

M2 and M5, the call libraries, are not there yet.

## The call library for Android

`libm0_calls_ffi.so` of Task 12a, release build, linked at API level 28 on 2026-12-25. Until Task 12c exports functions, one
static holds `Call::join` in the library, and with it the join path only: connect, microphone, playout, received video,
leave. `publish_video`, `link`, `set_mic` and the other functions nothing calls yet are not in it, so the sizes are a lower
bound.

| Processor | As built | Stripped (`llvm-strip --strip-unneeded`) | Stripped, `gzip -9` | `Java_livekit_org_webrtc_` symbols | `JNI_OnLoad` |
|---|---|---|---|---|---|
| arm64 | 68,569,000 bytes | 52,562,120 bytes | 26,239,205 bytes | 224 | 1 |
| x86_64 | 78,731,280 bytes | 65,237,248 bytes | 29,337,587 bytes | 224 | 1 |

`cmake` is not installed and was not missed: `aws-lc-sys` built for both without it.

## The app for the iPhone

`M0.app` of Task 5 on 2026-12-25: Release, iOS 18.0 and later, arm64, built with `CODE_SIGNING_ALLOWED=NO`, so not signed. It holds the
core with `selftest`, linked in statically, and three buttons.

| | Size |
|---|---|
| `libm0_core_ffi.a` for the device, before linking | 70,622,472 bytes |
| The linked program | 8,028,584 bytes |
| The same after `strip` | 6,648,304 bytes |
