# Third-party data

The code of Gloria has the license `MIT OR Apache-2.0`. Some data tables in this repository come from other sources.
Those tables keep the license of their source.

## Unicode data

These files are generated from data of the Unicode Consortium. The license of the data is the Unicode License V3:
<https://www.unicode.org/license.txt>. Copyright © Unicode, Inc.

| Files | Source |
|---|---|
| `crates/gloria-locale-data/src/tables/` | CLDR (the `cldr-json` release that `scripts/get-cldr.sh` gets) |
| `crates/gloria-js/src/builtins/intl/alias_tables.rs` | CLDR |
| `crates/gloria-js/src/builtins/intl/numberformat/digits.rs` | CLDR |
| `crates/gloria-js/src/builtins/intl/segment_tables.rs` | Unicode Character Database (`scripts/get-ucd.sh`) |
| `crates/gloria-js/src/normalize_tables.rs` | Unicode Character Database, through the `unicodedata` module of Python |
| `crates/gloria-js/src/regexp/tables.rs`, `strings_tables.rs` | Unicode property data, through the Test262 files |

Each generated file names its source and its version at the top.

## Image decoders

The `gloria` crate decodes images with these crates from crates.io. They are dependencies: their code is not in
this repository. Each one has the license `MIT OR Apache-2.0 OR Zlib`.

| Crate | Use |
|---|---|
| `zune-core` | Shared types of the zune decoders |
| `zune-png` | PNG (with `zune-inflate`) |
| `zune-jpeg` | JPEG |
| `zune-bmp` | BMP |

The `gloria` crate decodes the legacy text encodings (GBK, Big5, Shift_JIS, and the others) with the crate
`encoding_rs` from crates.io. It is a dependency: its code is not in this repository. Its license is
`(Apache-2.0 OR MIT) AND BSD-3-Clause`.

The image files in `crates/gloria/tests/images/`, `crates/gloria/tests/pages/`, and `crates/gloria-ref/pages/` were
made for this repository. They have the license of the code.

## Brotli

`crates/gloria/src/brotli/dictionary.bin` is the static dictionary of the Brotli format (RFC 7932, Appendix A):
122784 bytes with the CRC-32 `0x5136cb04`. The bytes are the dictionary of the reference implementation
(<https://github.com/google/brotli>, version 1.2.1): they were copied from its library `libbrotlicommon`, where
they are the array `kBrotliDictionaryData` of `c/common/dictionary.c`. Copyright (c) 2009, 2010, 2013-2016 by the
Brotli Authors. The license is the MIT license.

The table of the transforms and the tables of the literal contexts in `crates/gloria/src/brotli.rs` are the
tables of RFC 7932 (sections 7.1 and 8, Appendix B).

The files `crates/gloria/tests/brotli/*.br` are the output of the `brotli` command of the reference implementation
(version 1.2.1) for inputs that `crates/gloria/tests/brotli.rs` makes. `transforms.txt` is the output of
`brotli -d` for a stream that the same test builds. The Brotli stream in `crates/gloria/tests/fonts/test.woff2` is
the output of the same command; the font in that file was made for this repository
(`crates/gloria/tests/woff2.rs`). These files have the license of the code.

## Test262

The Test262 test suite is not in this repository. `scripts/get-test262.sh` gets it. It has its own license.

## Before the repository becomes public

- Put the full text of the Unicode License V3 into the repository. This file has only the link.
- Check that each generated file names its source.
- Put the text of the MIT license of the Brotli Authors into the repository, for the dictionary.
