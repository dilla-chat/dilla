# Where the emoji data comes from

These files are copies of upstream release files, unmodified. They are data: nothing in them is ever executed.
`node scripts/gen-emoji-data.mjs --check` verifies every file below against its SHA-256 (offline) and that
`src/table.rs` is exactly what `node scripts/gen-emoji-data.mjs` generates from them.

| File | Release | Upstream | SHA-256 |
|---|---|---|---|
| `emoji-test-15.1.txt` | Unicode Emoji 15.1 (file dated 2023-06-05) | https://unicode.org/Public/emoji/15.1/emoji-test.txt | `d876ee249aa28eaa76cfa6dfaa702847a8d13b062aa488d465d0395ee8137ed9` |
| `cldr-annotations-en.xml` | CLDR release-49 | https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/en.xml | `14d0e9bb5003c085250df4ac7bd7ba1e26d92e74174d7a3a2f42dc16e07fb155` |
| `cldr-annotations-derived-en.xml` | CLDR release-49 | https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotationsDerived/en.xml | `a4a6c1a4c341d94179cb116623c5f44c47400a5bc55da483423ef7430ecf622e` |
| `gemoji.json` | gemoji v4.1.0 | https://raw.githubusercontent.com/github/gemoji/v4.1.0/db/emoji.json | `b174ae2aeb321b52f64adb9ff412f966a7f338839d780784dd15dcad702c2dd6` |
| `LICENSE-Unicode.txt` | CLDR release-49 (Unicode License v3, `Unicode-3.0`) | https://raw.githubusercontent.com/unicode-org/cldr/release-49/LICENSE | `65eb33419e22a297550a811b5b535f5e532f9a7e0114b516c0ea18afd53c3804` |
| `LICENSE-gemoji.txt` | gemoji v4.1.0 (MIT) | https://raw.githubusercontent.com/github/gemoji/v4.1.0/LICENSE | `7ea1d1fd0602e6623b9a65e791499a0ea5a2f5f60f91bfad78cbaeee19da26e6` |

## Notes

- The table is pinned to Emoji 15.1 (the generator refuses any line newer than E15.1). The CLDR files are a newer
  release than 15.1 and carry names for newer emoji too; only emoji-test's 15.1 sequences are read.
- `emoji-test-15.1.txt` gives the order, the nine groups and the fully-qualified sequences with their skin-tone
  forms; the Component group is dropped. CLDR gives the names (`type="tts"`) and keywords. gemoji gives the
  shortcodes; the prototype's 32 reaction names are added where gemoji lacks them (see `OLD_32` in the generator).
- `LICENSE-Unicode.txt` and `LICENSE-gemoji.txt` ship in the desktop licence bundle as `Unicode-LICENSE.txt` and
  `gemoji-LICENSE.txt` (`scripts/desktop-third-party.mjs`).
- To move to a newer release: replace the files from the new upstream release, update this table, run
  `node scripts/gen-emoji-data.mjs`, and review the diff of `src/table.rs`.
