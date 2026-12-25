# What M0 installed

The numbers are those of Task 0 in the plan. A later task adds its own rows.

## Linux

| # | What | Version | Digest | Size on disk |
|---|---|---|---|---|
| L1 | Rust target `aarch64-linux-android` | 1.100.1 | none noted (rustup checks its own) | 146 MB |
| L2 | Rust target `x86_64-linux-android` | 1.100.1 | none noted (rustup checks its own) | 147 MB |
| L3 | Android NDK r28c, `~/Android/Sdk/ndk/28.2.13676358` | 28.2.13676358 | none noted at the installation | 2.2 GB |
| L4 | Container image `swift:6.4.4-resolute`, amd64 | 6.4.4 | `sha256:a7ccecd008cf59629610e994ab04f889d551b8ccc5a377284119f504fd56bbec` | 2.8 GiB, see below |
| L7 | Rust crate `uniffi` with its own tree, 24 crates | 0.33.0 | `sha256:555ca4a960ec148b0448352af0e06b41c11c553c544cf729d6309ce5fc31841b` (`uniffi`; the others are in `Cargo.lock`) | 1.2 MB downloaded, 8.9 MB unpacked |

**L4, measured on 2026-12-25.** `podman` gives the image 4.27 GB. Its `vfs` driver keeps a full copy for each of the five
layers, and `du` adds those up to 8.6 GiB. The disk is btrfs, where the copies share their blocks: `btrfs filesystem du`
counts 2.8 GiB for the top layer, and next to nothing that only one layer has. So the image takes about 2.8 GiB. The whole
store, most of it from other projects, is 149 GiB by `du`; `podman system df` says 36.59 GB for 93 images and 15.03 GB for
231 volumes.
