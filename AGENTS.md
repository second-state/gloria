# Gloria: handover for the next session

Gloria is a web browser engine in Rust. It is small, and it will have a JIT. It is a library.
The first user is QingOS. The first use is the login page of a Wi-Fi network on a device.

Read [docs/design.md](docs/design.md) first. Then read [docs/js-engine-design.md](docs/js-engine-design.md).
The terms are in [CONTEXT.md](CONTEXT.md).

## Language

- Everything in the repository is in English: documents, code comments, strings, commit messages, pull requests.
- Write ASD-STE100 Simplified Technical English. One sentence says one thing. Use the active voice. Do not use metaphors.
- Use one name for one concept. The names are in CONTEXT.md.
- A commit message says why.
- Talk to the owner (dragon) in Chinese.

## Hard rules

- **Third-party crates**: only html5ever, cssparser, selectors, wasmtime, zune-*, cosmic-text, tiny-skia.
  Only the reference backend uses cosmic-text and tiny-skia. The `gloria` and `gloria-js` crates do not depend on them.
  Crates that contain only data tables are an exception (`encoding_rs`, the Unicode tables).
  Do not use Boa, Stylo, taffy, blitz-dom, or regress. The test runner does not add third-party crates.
- **Gloria is a library.** It does not depend on the UI toolkit of a host.
  Text, paint, network, and clock are interfaces. The host implements them.
- **The engine does not depend on the browser.** The `Cargo.toml` of `gloria-js` does not contain `gloria`.
- **There is only one GC.** The nodes of the DOM tree will be in the same heap as the JavaScript objects.
- **The repository will be open source.** Do not commit keys, internal addresses, or content from private repositories.
  Read `git diff` before each commit.
  The repository is private now. Only the owner decides the date on which it becomes public. Do not change the visibility.
  A force push does not remove old commits from GitHub. Thus, to make it public, push one clean commit to a new repository.
- **Measure the numbers.** Copy Test262 numbers from the report. Do not estimate them.
- **"Not implemented" is not a JavaScript error.** Syntax that is not implemented returns `Unsupported`, not `SyntaxError`.
  If it returns `SyntaxError`, negative tests pass falsely.
- Do not change files outside this repository.
- Do not ask before you do the work. Do the work, then report the result.
  Stop and ask only for a decision that is not reversible and has two good answers.

## Checks after each change

```sh
cargo test --workspace && cargo clippy --workspace
scripts/get-test262.sh
cargo run --release -p test262 -- --save        # run all tests and compare with the last report
```

The number of tests that change from pass to fail must be zero. If it is not zero, give the reason in the commit message.

## Status

2026-12-10. The numbers are from `docs/test262-summary.md`.

- Test262: 21730 of 49083 tests pass (44.3 %). `intl402` and `staging` are not included.
- `language/expressions`: 6681 of 11240 pass. `language/statements`: 5077 of 9452 pass.
- Done: lexer, parser (ES2025 syntax), bytecode compiler, interpreter, GC, generators.
- Built-ins that are done: Object, Function, Array, String, Number, Math, Boolean, Symbol, Error, Reflect.
- Not implemented, largest number of failed tests first: Temporal, TypedArray and ArrayBuffer, private names,
  regular expressions, async and Promise, BigInt, Date, modules, Proxy, Map and Set, JSON, `with`.
- The parser returns `Unsupported` for modules and for proposals after ES2025 (`using`, decorators, `accessor`, `import.defer`).
  It does not validate regular expression patterns: 167 negative tests in `language/literals/regexp` fail for this reason.
- The parser does not record parentheses. `parse_eval` takes the outer context of a direct `eval`.
- Inline caches are not implemented. `GetNamed` has only one fast path: an own data property.
- The GC does not collect while a native function runs. Change this before the DOM is connected.
- `with`, direct `eval`, and mapped arguments objects are done. See section 5 of the engine design.
- The license is `MIT OR Apache-2.0`. The three choices in section 8 of the engine design are confirmed.
- The layout work, the DOM, and the host interfaces are not started.

Next steps: async functions and Promise (these need a job queue), then private names, then regular expressions.
