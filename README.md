# Gloria

Gloria is a web browser engine. It is written in Rust. It is small, and it will have a JIT.
Gloria is a library. The first user is QingOS.

- `crates/gloria-js`: the JavaScript engine. It is an independent library. It does not depend on the browser.
- `crates/gloria`: the browser. It is an empty shell now.
- `crates/test262`: the test runner for Test262.

The decisions are in [docs/design.md](docs/design.md).
The design of the JavaScript engine is in [docs/js-engine-design.md](docs/js-engine-design.md).
The rules and the status are in [AGENTS.md](AGENTS.md). The terms are in [CONTEXT.md](CONTEXT.md).
The Test262 numbers are in [docs/test262-summary.md](docs/test262-summary.md).

## How to run

```sh
cargo test --workspace
scripts/get-test262.sh                                # get Test262 into vendor/test262
cargo run --release -p test262 -- --help              # run the test suite and make a report
```

## License

Gloria has two licenses. You can use one of them:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

A contribution that you send to this repository has the two licenses, with no other conditions.
