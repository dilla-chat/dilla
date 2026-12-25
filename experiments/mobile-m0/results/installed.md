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
| L11 | LiveKit's WebRTC library for Linux x64 | tag `webrtc-a545de4` | none checked: copied, unpacked by the release build | nothing downloaded, 692 MB unpacked |

**L4, measured on 2026-12-25.** `podman` gives the image 4.27 GB. Its `vfs` driver keeps a full copy for each of the five
layers, and `du` adds those up to 8.6 GiB. The disk is btrfs, where the copies share their blocks: `btrfs filesystem du`
counts 2.8 GiB for the top layer, and next to nothing that only one layer has. So the image takes about 2.8 GiB. The whole
store, most of it from other projects, is 149 GiB by `du`; `podman system df` says 36.59 GB for 93 images and 15.03 GB for
231 volumes.

**L5, L6, L11.** Each folder has a file `ORIGIN` with its name, tag, digest, date, and "fetched" or "copied, unchecked".
`m0calls` builds with no folder that lacks it.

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
