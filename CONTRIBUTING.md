# Contributing to Gloria

Thank you for your interest in Gloria. This page tells you how to report a problem and how to send a change.

## Before you start

- Read [docs/design.md](docs/design.md). It has the decisions.
- The design of the JavaScript engine is in [docs/js-engine-design.md](docs/js-engine-design.md).
  The design of the browser engine is in [docs/browser-design.md](docs/browser-design.md).
- The terms are in [CONTEXT.md](CONTEXT.md). One concept has one name.
- The rules and the full status are in [AGENTS.md](AGENTS.md).

## Report a problem

Open an issue on GitHub. Tell us:

- the commit,
- the smallest script or page that shows the problem,
- what you expected and what you saw.

For a page of a real site, give the URL. Do not attach the files of the site: they belong to the site.
For a security problem, do not open an issue. See [SECURITY.md](SECURITY.md).

## Send a change

1. For a large change, open an issue first. Then we can agree on the design before you write the code.
2. Make the change on a branch. Keep one pull request to one subject.
3. Run the checks:

   ```sh
   cargo test --workspace && cargo clippy --workspace
   scripts/get-test262.sh
   cargo run --release -p test262 -- --save   # run all tests and compare with the last report
   scripts/stack-probe.sh                     # each run must end with "ok"
   ```

   The number of Test262 tests that change from pass to fail must be zero. If it is not zero, give the reason.
4. Open the pull request. Say why the change is necessary and what you tested.

## Rules of the code

- **Everything is in English**: documents, code comments, strings and commit messages. A commit message says why.
- **The list of third-party crates is short.** It is in [AGENTS.md](AGENTS.md), section "Hard rules".
  Do not add a direct dependency that is not in the list. Ask in an issue first.
- **Gloria is a library.** It does not depend on the UI toolkit of a host. Text, paint, network and clock are interfaces.
- **The engine does not depend on the browser.** `gloria-js` does not use `gloria`.
- **No `unsafe` code.**
- **Measure the numbers.** Copy numbers from a report. Do not estimate them.
- **"Not implemented" is not a JavaScript error.** Syntax that is not implemented returns `Unsupported`, not `SyntaxError`.
- Do not commit keys, internal addresses, or files that you downloaded from a site.

## License of your contribution

Gloria has two licenses: Apache License 2.0 and MIT. A contribution that you send to this repository has the two
licenses, with no other conditions. We do not ask for a separate agreement.
