# Gloria

Gloria is a web browser engine. It is written in Rust, and it is small.
Gloria is a library: a host program links it, gives it text, paint, network and a clock, and shows the picture.

The first user is [QingOS](https://github.com/second-state/qingos), an operating system for small devices.
The first use is the login page of a Wi-Fi network on a device.

## What it has

- **Its own JavaScript engine**, `gloria-js`. It is an interpreter. It is an independent library, and it does not depend on the browser.
  It passes 49081 of the 49083 tests of Test262 that the runner selects (`intl402` and `staging` are counted separately).
  It has `Intl`, Temporal and WebAssembly. The numbers are in [docs/test262-summary.md](docs/test262-summary.md)
  and [docs/test262-intl-summary.md](docs/test262-intl-summary.md).
- **Its own DOM, style, layout and display list**, in the `gloria` crate. The parsers for HTML, CSS and selectors are
  third-party crates (html5ever, cssparser, selectors). The list of permitted crates is short, and it is in [AGENTS.md](AGENTS.md).
- **Host interfaces.** Gloria does not open a window or a socket. The host implements text, paint, network and clock.
  Thus a host can run Gloria in a process that has no network.
- **Limits that the host sets**, for example: the heap of the scripts, the memory of the layout, the memory of the images, and the time of a script.
- **No `unsafe` code** in the crates of this repository.

## Status

Gloria is in development. The interfaces can change.

- We load 40 real web pages from saved copies and give each one a class: correct, usable with defects, or broken.
  The method and the results are in [docs/acceptance.md](docs/acceptance.md). Many real pages have defects.
- There is no JIT. The design keeps room for a baseline JIT, but the work has no date ([docs/design.md](docs/design.md), section 4).
- The crates are not on crates.io. A host uses a git dependency or a path dependency.

## The crates

| Crate | Contents |
|---|---|
| `crates/gloria-js` | The JavaScript engine |
| `crates/gloria` | The browser engine: HTML, CSS, layout and the display list |
| `crates/gloria-ref` | The reference backend. It paints a page to a PNG file with cosmic-text and tiny-skia |
| `crates/gloria-locale-data` | Tables from Unicode CLDR for `Intl` |
| `crates/gloria-tzif` | A reader for the time zone files of the operating system |
| `crates/test262` | The test runner for Test262 |

## How to run

You need Rust 1.89 or later. We checked the workspace with Rust 1.91 and 1.98.

```sh
cargo test --workspace
cargo run -p gloria-ref -- PAGE.html --out page.png   # paint a page to a PNG file
cargo run -p gloria-ref --example minimal_host         # the smallest host program
scripts/get-test262.sh                                 # get Test262 into vendor/test262
cargo run --release -p test262 -- --help               # run the test suite and make a report
```

## Use Gloria in your program

Read [docs/embedding.md](docs/embedding.md). It shows what a host links, the life of a page, and each host interface.
Its example is `crates/gloria-ref/examples/minimal_host.rs`.

## More to read

- [docs/design.md](docs/design.md): the decisions.
- [docs/js-engine-design.md](docs/js-engine-design.md): the design of the JavaScript engine.
- [docs/browser-design.md](docs/browser-design.md): the design of the browser engine.
- [docs/net-design.md](docs/net-design.md): the network interface.
- [docs/performance.md](docs/performance.md): the benchmark programs and the measured times.
- [CONTEXT.md](CONTEXT.md): the terms.
- [AGENTS.md](AGENTS.md): the rules and the full status.

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first.
To report a security problem, see [SECURITY.md](SECURITY.md).
All who take part follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Gloria has two licenses. You can use one of them:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

A contribution that you send to this repository has the two licenses, with no other conditions.

Some data tables come from other sources and keep the license of their source. The list is in [NOTICE.md](NOTICE.md).
