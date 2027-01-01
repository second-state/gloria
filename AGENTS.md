# Gloria: handover for the next session

Gloria is a web browser engine in Rust. It is small, and it will have a JIT. It is a library.
The first user is QingOS. The first use is the login page of a Wi-Fi network on a device.

Read [docs/design.md](docs/design.md) first. Then read [docs/js-engine-design.md](docs/js-engine-design.md)
and [docs/browser-design.md](docs/browser-design.md). The guide for the author of a host is [docs/embedding.md](docs/embedding.md).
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
  The crates that these crates need are accepted (owner decision, 2026-12-11). `Cargo.lock` pins the versions.
  Read the change of `Cargo.lock` when a version changes. Do not add a direct dependency that is not in the list.
  Do not use Boa, Stylo, taffy, blitz-dom, or regress. The test runner does not add third-party crates.
- **Gloria is a library.** It does not depend on the UI toolkit of a host.
  Text, paint, network, and clock are interfaces. The host implements them.
- **The engine does not depend on the browser.** The `Cargo.toml` of `gloria-js` does not contain `gloria`.
- **There is only one GC.** The nodes of the DOM tree will be in the same heap as the JavaScript objects.
- **The repository is open source.** Do not commit keys, internal addresses, or content from private repositories.
  Read `git diff` before each commit.
  The owner moved the repository to second-state/gloria and made it public on 2026-12-25, with its history.
  This replaces the plan of 2026-12-11 (one clean commit in a new repository).
  A force push does not remove old commits from GitHub. Thus a commit that is pushed is public and stays public.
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
cargo run --release -p test262 -- --save --intl-temporal   # the same, and intl402/Temporal in a separate report
scripts/stack-probe.sh                          # deep input on threads with small stacks; each run must end with "ok"
```

The number of tests that change from pass to fail must be zero. If it is not zero, give the reason in the commit message.

## Status

2026-12-11. The numbers are from `docs/test262-summary.md`.

- Test262: 49081 of 49083 tests pass (99.996 %; the summary rounds this to 100.0 %). `staging` is not included.
  The two tests that fail have a loop that is longer than the step limit of the runner.
- `intl402`: 3409 of 3421 tests pass. The 12 tests that fail need a Chinese or Dangi year that is not in the table. Git ignores `test262-results/`; the committed numbers are in the two summaries in `docs/`.
- Done in the language: ES2025 syntax, generators, async functions, async generators, `for await`, private names,
  `with`, direct `eval`, mapped arguments objects, modules, `import()`, `using`, `await using`,
  auto-accessors, decorators with decorator metadata (Test262 has only syntax tests for decorators).
- Built-ins that are done: Object, Function, Array, String, Number, Math, Boolean, Symbol, Error, Reflect, Promise,
  Map, Set, WeakMap, WeakSet, WeakRef, FinalizationRegistry, JSON, Date, Proxy, BigInt, RegExp, Iterator helpers,
  DisposableStack, ArrayBuffer, typed arrays, DataView, Atomics, Temporal.
- `Intl` is done (see `docs/js-engine-design.md`, section 6a, for the limits).
  `Intl.Collator` is the Unicode Collation Algorithm with the tables of CLDR 48.2 (`builtins/intl/collator/order.rs`;
  the script is `scripts/locale_data/collation_rules.py`). After a change of the order or of the tables, run
  `crates/gloria-locale-data/tests/collation_conformance.rs` and `collation_cases.rs`.
  The engine has no locale data: the host gives it through `LocaleData`. The crate `gloria-locale-data` has
  generated CLDR tables for the test runner. The Intl numbers are in `docs/test262-intl-summary.md`
  (`cargo run --release -p test262 -- --intl-only --summary docs/test262-intl-summary.md`).
- Temporal has the calendars of ECMA-402. The Chinese and Dangi calendars have a table for the years 1899 to 2100
  and 1899 to 2050; a date outside of the table gives `Unsupported`. `toLocaleString` of Temporal is `toString`.
- The host gives the clock and the time zone data (`Engine::set_clock`, `Engine::set_time_zone_data`).
  Without time zone data, a named time zone gives `Unsupported`. `gloria-tzif` reads the TZif files of the system.
- More than one realm in one engine is done (`Vm::create_realm`, `$262.createRealm`, ShadowRealm).
  A full collection frees a realm that has no live object (`docs/js-engine-design.md`, "Realms").
- Only the test host can start an agent (`$262.agent`). A host has no interface for this.
- `Array.fromAsync` is JavaScript source that the engine evaluates at start.
- The host loads module data with `Engine::set_module_loader`. The loader gives `ModuleData`: the bytes of the file,
  a module that the host compiled and that has only a module source object, or `Pending` (the host calls
  `Vm::continue_module_loads` when it has the file). `Engine::eval_module` needs a loader that does not answer
  `Pending`; `Vm::start_module` and `import()` wait. The page loads the files of modules through its event loop.
  The host fills `import.meta` in a hook (`Vm::set_import_meta_hook`). The page gives `url` and `resolve`, and it has
  import maps with `imports` and `scopes`; `import` and `import.meta.resolve` use one function (`ModuleFiles::resolve`
  in `page.rs`; tests: `crates/gloria/tests/dom_modules.rs`).
- Done for modules: `import defer`, `import.defer()`, `import source`, `import.source()`, `type: "json"`, `type: "text"`, `type: "bytes"`.
- Auto-accessors (`accessor x`) are done. Decorators are done for each kind of element and for classes: replacements,
  `context.access`, `context.addInitializer`, `context.metadata`, and `Symbol.metadata` (`builtins/decorators.rs`;
  `docs/js-engine-design.md`, section 5, "Decorators"; tests: `crates/gloria-js/tests/decorators.rs`). The source of
  the order is the spec text of ecma262 pull request 2417; the order of the initializers of a field is the order of
  TypeScript and Babel.
- A run of the engine can suspend and continue (`crates/gloria-js/src/slice.rs`; `docs/js-engine-design.md`,
  section 5b; tests: `tests/slice.rs`): `Vm::set_slice_budget`, `call_sliced`, `run_jobs_sliced`, `resume`,
  `cancel_suspended`. Only the outermost run suspends, and only while no native function is in it. An async
  function runs in the frame of its caller (`GenStart` and `Yield` in `interp.rs`), so it can suspend too.
  `cargo run --release -p test262 -- --slice 37` runs each test in slices; the results must be the same.
- Inline caches are implemented for named properties and global variables (`ic.rs`). The numbers are in `docs/performance.md`.
- The Unicode data of the engine and of the browser is Unicode 17.0.0, with each compiler. Do not use the Unicode
  functions of the standard library (`char::to_lowercase`, `is_alphabetic`, `is_whitespace`, and the others): their
  version is the version of the compiler. Use `gloria_js::unicode` (`lowercase`, `uppercase`, `lowercase_text`,
  `simple_fold`, `is_alphabetic`, `is_alphanumeric`, `is_white_space`). `clippy.toml` of `gloria-js` and `gloria`
  forbids the functions of the standard library. `scripts/gen-case-tables.py` writes `case_tables.rs` from the files
  of `scripts/get-ucd.sh` (`docs/js-engine-design.md`, section 5). The tables of the browser come from the same
  files: `scripts/gen-bidi-tables.py` (UAX 9) and `scripts/gen-linebreak-tables.py` (UAX 14). To change the Unicode
  version, change it in `scripts/get-ucd.sh` and run each generator.
- The browser removes only the white space that the standard names, never the Unicode White_Space
  (`crates/gloria/src/ascii.rs`; tests: `crates/gloria/tests/ascii_whitespace.rs`). HTML and CSS: ASCII white space
  (`str::trim_ascii`, `split_ascii_whitespace`). Fetch: `ascii::trim_http`, `trim_http_tab_space`. URL:
  `ascii::trim_c0_space`. An enumerated attribute and a target name are not stripped. `clippy.toml` of `gloria`
  forbids `str::trim` and `split_whitespace`. In `js/*.js`, use `S.trimAscii`, `S.trimHttp`, and `[\t\n\f\r ]`,
  not `trim()` and `\s`.
- An error has a position (`docs/js-engine-design.md`, section 4a; `stack.rs`; `tests/positions.rs`): each function has
  a position table, an Error object records the active calls, `error.stack` has the format of V8, and
  `EngineError` and `Vm::error_report` give the file, the line, the column, and the stack. The host names its scripts
  with `Engine::set_script_origin` or `Vm::eval_script_at`. `Error.stackTraceLimit` is not implemented.
- The GC collects while a native function runs: such a collection frees only the items that are younger than the
  innermost interpreter run that Rust code started (`docs/js-engine-design.md`, section 2). A native function
  without `Vm::safepoint` in its loop keeps the garbage of its callbacks until it returns (`sort`, for example).
- The heap counts its bytes and has a limit (`docs/js-engine-design.md`, section 2b; `heap.rs`; tests:
  `tests/heap_bytes.rs`, `tests/heap_limit.rs`). `Engine::set_heap_limit` is off by default. Each collection
  calculates the count again from the live items, so a new kind of object needs only its size in
  `heap::kind_bytes` and a `Heap::charge` where its block grows. An allocation whose size comes from the script
  calls `Vm::heap_room` or `Vm::check_str_len` (a RangeError); a long loop of a native function calls `Vm::tick`,
  which ends the call with `EngineError::OutOfMemory` above the limit. `OutOfMemory` is not a JavaScript error:
  no `catch` and no `finally` runs. The page sets the limits (`Page::set_heap_limit`, 512 MiB;
  `Page::set_worker_heap_limit`, 256 MiB), reports `PageEvent::OutOfMemory`, and counts the nodes of the DOM tree
  (`docs/browser-design.md`, section 9, "The heap limit"; `crates/gloria/tests/heap_limit.rs`). The Test262 runner has `--heap-limit BYTES` (off by default), and `gloria-ref` has
  `--heap-limit MIB`; the record of `--events` has the line `heap`.
- The styles and the layout of the documents of a page have a memory limit (`Page::set_layout_limit`, 256 MiB;
  `Page::layout_memory`; `crates/gloria/src/layout/meter.rs`; `docs/browser-design.md`, section 9, "The layout
  limit"; tests: `crates/gloria/tests/layout_memory.rs`). A pass of the cascade or of the layout counts the bytes
  that it makes in a meter of the thread; above the limit the pass stops (`meter::over()`), the document shows
  nothing, and the host gets `PageEvent::OutOfMemory`. The foreign documents get one half. A new structure
  that a pass makes for each element, box, word, or display item must add its bytes to the meter (`meter::add`;
  `meter::sub` when it goes away in the pass), and a new loop over such items must stop when `meter::over()`
  is true.
  The computed styles count themselves at the allocation (`crates/gloria/src/count.rs`; the design, "The styles count
  themselves"): a byte counts when the code makes it and goes back when it goes away, whoever owns it. A new field of
  `ComputedStyle` or of one of its groups must not be a `String`, a `Vec`, a `Box`, or an `Rc`: use `Text`, `List<T>`,
  or `Kept<T>`. A new type in a `List` or a `Kept` implements `count::Deep` with the bytes that it owns in plain
  `String`, `Vec`, and `Box` values. New code that makes a style for a document runs with the counter of that document
  as the current counter (`count::enter_document`); a value that the code makes with no current counter counts nothing,
  and only a table of the thread (`count::outside`, the style sheet of the engine) can be such a value. New code that
  parses CSS for a document and keeps the result (a sheet, a rule set) runs with the counter of the document too
  (`Core::styles_counter`, as `Core::install_sheet` does). A name or a text that a declaration and a style can share is
  a `Text`, never an `Rc<str>`: the style can live longer than the sheet. The rules and the selectors of a parsed sheet
  are in the count (`css/bytes.rs`; the design, "What a sheet counts"; test: `sheet_memory.rs`). A new field of a rule, of
  a sheet, or of a rule set that owns memory adds its bytes there, and a new kind of rule gets a line in `sheets` of that
  test. A new list or
  shared value of `ComputedStyle` goes into `ComputedStyle::keep_lists`, so that a new style of an element does not
  hold a second copy of an equal value. `Core::install_sheet` is the one way to a new parsed form of a sheet, and it
  frees the old form of the sheet and the results of the layout before the parser reads the text (`Core::make_room`; the
  design, "The room of a new sheet"; tests: `each_way_to_a_new_form_of_a_sheet_near_the_limit_gives_no_refusal` of
  `layout_count_review6.rs`). A new path that gives a sheet a new parsed form calls `install_sheet`, never `parse_sheet`;
  if it puts the form into another slot, it adds the old slot to `Core::stale` first, or `collect` finds it by its key.
  A new thing that keeps an `Rc<RuleSet>` or a parsed sheet goes away in `make_room`. The text of the
  file of a sheet is in the Blob budget, not in the count (`Core::sheet_file`; the design, "The text of a file is in the Blob
  budget"): a new place that keeps the text of a response for a sheet makes its `SheetFile` there, and a new kind of load
  whose bytes the page keeps counts them in `Load::copy` while they arrive. A node outside of the document has no style, and a refusal takes the styles
  away from each node and from the animator (`dom::forget_styles`, `Animator::forget_styles`): new code that keeps a
  computed style for an element outside of these places must drop it at a refusal.
  A refusal frees all that the document counts (`Core::free_document`; the design, "A refused document has no parsed
  sheet"; tests: `crates/gloria/tests/layout_sheets_refused.rs`): a refused document counts 0 bytes. The parsed sheets
  go away too (`Core::drop_sheets`), and the next pass after a change parses them again (`Core::restore_sheets`). A new
  kind of parsed data of a sheet, and a new place that keeps an `Rc<Stylesheet>` or an `Rc<RuleSet>`, must go away in
  `drop_sheets`. A new way for the text of a sheet into the page goes through `Core::install_sheet`, and its text must
  be in a place where `Core::waiting_sheets` finds it: the page keeps no second copy of the text. A new loop of a
  parser of CSS that makes counted values for each rule or declaration stops when `count::full()` is true. The code
  that called such a parser reads `count::take_cut` after it, or it runs in a meter: it never asks `count::full()`
  again, because the values of a block that the parser cut can be gone. Code that
  reads `SheetSlot::sheet` or `Core::rules` must work without them: a refused document has neither. The bindings of
  the CSSOM read the texts of the rules, never the parsed sheet. A document that leaves its frame
  loses its styles in the same way (`Page::unload_frame`): a new path that ends the document of a frame calls
  `dom::forget_styles` for it. Before the page tells the host a
  refusal, `pump` collects the heap one time if an animation without an effect lives (`Core::refuse_layout`,
  `Page::collect_for_layout`): a new thing of the layout budget that lives only while an object of a script lives must
  be in `Animator::has_garbage` or in a check like it.
  `gloria-ref` has `--layout-limit MIB`; the record of `--events` has the line `layout`.
- The images of a page have a memory limit (`Page::set_image_limit`, 256 MiB; `Page::image_memory`;
  `crates/gloria/src/pictures.rs`; `docs/browser-design.md`, section 6, "The memory of images"; tests:
  `crates/gloria/tests/image_memory.rs`). The page keeps the file, and `Pictures::show` decodes the pixels of what shows.
  New code that reads the size of an image calls `Pictures::size`, never the pixels. New code that reads pixels calls
  `Pictures::full` and has an answer for `None`. A new place that decodes an image reads `image::header` first and takes
  `Header::work` from the budget (`Pictures::reserve`) before the decoder allocates. A new id comes from `Pictures::new_id`: an id never
  names other pixels. A new element or style that shows an image must be in `Core::picture_source` or
  `ComputedStyle::image_urls`, or the page can forget its image. `gloria-ref` has `--image-limit MIB`; the record of
  `--events` has the line `images`.
- `GLORIA_GC_STRESS=1` makes each safepoint collect (in a heap of more than 8 MiB, less often). Test262, `intl402`, and `cargo test` pass with it
  (`tests/engine.rs` needs minutes; use `--release`).
- WeakMap and WeakSet are ephemeron tables. WeakRef and FinalizationRegistry are weak. Symbols are collected.
  Interned property names are not collected. A full collection frees the shapes that no live object uses.
- The interface for host objects is done (`docs/js-engine-design.md`, section 2a; `crates/gloria-js/src/host.rs`;
  the example is `crates/gloria-js/tests/host.rs`): host data in the heap with `trace`, host classes, host state,
  handles, and hooks for calculated properties. `Object.defineProperty` of a calculated property calls the `set` hook.
- The browser half has HTML, the DOM tree, CSS, layout, the display list, and the page (`crates/gloria`), and the reference
  backend (`crates/gloria-ref`). The design and the list of what is not implemented are in `docs/browser-design.md`.
- The engine is connected to the page. The nodes of the DOM tree are host objects in the heap of the engine
  (`dom.rs`; `Dom` is `gloria_js::Vm`, and the tree API is the trait `DomTree`). Each document has its own engine.
  The bindings are in `crates/gloria/src/js/` (native functions and `prelude.js`). The page runs scripts, timers, and
  DOM events as tasks (`Page::task` in `page.rs`); `page::Core` is the state that native functions reach.
  `gloria` has no locale data: the host gives it with `Page::set_engine_setup` (`gloria_ref::engine_setup`).
  The tests are `crates/gloria/tests/dom_*.rs`. `fetch`, `XMLHttpRequest`, `URL`, and the classes around them are in `js/net.js` (tests: `tests/net_*.rs`, `tests/dom_url.rs`). Storage, `history.pushState`, and the events of the life of a document are in `js/state.js` (tests: `tests/dom_state.rs`).
  `js/globals.js` has the observers of the layout, `TreeWalker`, `crypto`, and the other small globals.
  `structuredClone`, the state of a history entry, and `postMessage` use `serialize` and `deserialize` of `js/prelude.js`.
  `MessageChannel` is in `js/globals.js`.
  One heap has more than one document: the document of the page, the documents that a script makes (`DOMParser`,
  `document.implementation`, `responseXML`; `js/documents.js`, `xml.rs`), and the owner of the content of the
  `template` elements. Each node knows its owner document; `DomTree::is_connected` is true only in the document
  that the page shows. `Range` and `Selection` are in `js/documents.js`. `document.write` gives its text to the
  parser in the call (`html::DocumentParser`, `docs/browser-design.md`, section 4).
  `document.open`, `write`, and `close` after the load are in `js/open.rs` (the same section; tests: `tests/document_open.rs`,
  `tests/document_open_review.rs`). A script can open the document in each event: code that dispatches an event in the
  parse or at the end of the load compares `FrameCore::opens` after it. The binding must call the native function itself,
  not through a second function: `Vm::cross_realm_caller` sees only one.
  A new change of the tree in the sink of the parser needs a note for the observers (`ParserChange`).
  Autonomous custom elements and customized built-in elements are in `js/custom.js` (`docs/browser-design.md`,
  section 12; tests: `tests/dom_custom_elements.rs`, `tests/custom_builtin.rs`). An element
  keeps its "is value" in Rust (`dom::is_value`); the lookup of a definition reads it there, never from the `is`
  attribute. Each element interface has its own constructor function (`element_constructor` in `js/mod.rs`): a
  new interface of an HTML element needs no change if `ELEMENT_CONSTRUCTORS` has room. A new path of Rust that
  gives a node another document calls `node::adopted`.
  Shadow DOM is done (`docs/browser-design.md`, section 3, "Shadow trees", and section 5, "The style sheets of
  shadow trees"; `js/shadow.rs`, `js/shadow.js`; tests: `tests/shadow_*.rs`, `crates/gloria-ref/pages/shadow.html`).
  A shadow root has no parent, so `parent` and `descendants` stay in one tree. Code that must see the shadow trees
  uses the composed tree (`composed_descendants`); code that follows what the page shows uses the flat tree
  (`flat_children`, `flat_parent_element`). Select the tree on purpose in each new walker.
  `adoptedStyleSheets` is in `js/globals.js` (`tests/shadow_adopted.rs`).
  `attachInternals`, `ElementInternals`, `CustomStateSet`, and the form-associated custom elements are in `js/custom.js`
  and `js/internals.rs` (`docs/browser-design.md`, section 12; tests: `tests/form_associated.rs`). The state of the
  element is in `dom::CustomData`: `forms.rs` reads it for the entry list, validation, and `form.elements`, and
  `:state()` reads the custom states. The form reactions go into the queue of the custom element reactions.
  `formStateRestoreCallback` is not called.
  The properties that refer to elements (`ariaLabelledByElements` and the others, `popoverTargetElement`) use `js/refs.rs`
  (`docs/browser-design.md`, section 12, "The ARIA properties"; tests: `tests/aria.rs`): a getter gives no element out of the scope.
  An `iframe` shows a document of each origin. Each frame has its own realm and its own document in the heap of
  the page, and each document has an origin (`page::DocOrigin`). The rule: a script gets an object of another
  document only if the two have the same origin. `frames::frame_window` is the one function that gives a window:
  a document of another origin gets the cross-origin window (`js/cross.js`), an object of its own realm that
  knows only the id of the frame. `postMessage` across origins goes as text (`Page::deliver_messages`).
  `Core::frame_url_allowed` is the one check of the URL of a frame, and `Page::may_navigate` decides which
  document navigates which frame. The `sandbox` attribute is done. A new binding that gives a window, a node, or
  data of another frame must use `frame_window` or `frames::can_read`, and it needs an attack test in
  `tests/frames_cross_origin.rs`. A new path that installs a document in a frame gets its sandbox flags from `frames::frame_sandbox`.
  A frame shows `data:` and `blob:` documents too (tests: `tests/local_urls.rs`). Code that reads a `blob:` URL calls `Core::blob_of`
  with the origin of the document that asks, and a copy of the bytes for a request owns a `Charge` (`Load::copy`).
  Each `OpenUrlRequest` goes through `Page::hand_to_host`: it checks the sandbox of the document that asks.
  `docs/browser-design.md`, section 9 "Frames", has the rules, the reasons of
  `PageEvent::FrameBlocked`, and what is not implemented (tests: `tests/frames.rs`, `tests/frames_security.rs`).
  A thing that waits for a frame (a navigation in `Page::later`, for example) must name the document that asked
  (`page::Asker`), not only the id of the frame: the frame can show a document of another origin when the thing
  runs. The cookies and the requests of a document use its URL, so each new place that changes `Core.url` must
  keep the origin (`Core::url_has_own_origin`). `tests/frames_review.rs` has the attack tests of two independent
  reviews.
  The foreign documents hold at most one half of the heap limit (`docs/browser-design.md`, section 9, "The heap
  limit", "The part of the foreign documents"; tests `s18`, `s26` to `s35`). The realm of a foreign document is
  a guest realm of the engine (`docs/js-engine-design.md`, section 2b, "The guest part"; `tests/heap_guest.rs`):
  the heap counts the bytes that it grows by while a guest realm is current, and a full collection calculates
  the count again from the realm of each object. Rust code that makes values for a foreign document must run
  with the realm of that document as the current realm. Rust code that puts memory into nodes outside of a
  task asks `Vm::guest_heap_room` first (`Core::style_room`). A new root of the collector that is a string
  and that a script controls counts for the page: give it an object of its realm as its owner.
  The times that a script reads have a precision of 0.1 ms on one grid for the page, and the edges of its steps
  move by a secret amount (`script_time.rs`; `docs/browser-design.md`, section 9, "The precision of time").
  A new API that gives a script a time reads it from `Core::now`.
  `Hosts` has four interfaces: text, network, clock, and entropy. `Entropy` has no default in `gloria`: the host
  gives the random bytes of the operating system (`gloria_ref::OsEntropy`). `crypto.subtle` has the
  symmetric algorithms, the derivations, and the operations with a public key of RSA and P-256 (`js/crypto.js`, `js/crypto.rs`, `crates/gloria/src/crypto/`;
  `docs/browser-design.md`, section 12, "`crypto.subtle`"; tests: `tests/subtle.rs`, `tests/subtle_security.rs`).
  An operation with a private asymmetric key is `NotSupportedError`: `crypto/bignum.rs` is not constant time, so never give it a secret exponent or scalar.
  `tests/dom_globals.rs` lists each usual global: it is implemented, or it is not defined on purpose. Keep the list
  and the table in `docs/browser-design.md`, section 12, current when you add a global.
  The page decodes the legacy encodings (GBK, Big5, Shift_JIS, and the others) with `encoding_rs`; a form in such a
  document sends its entries in that encoding (`navigate::decode_bytes`, `net/encoding.rs`).
  Subresource Integrity is done for `script`, `link` with a style sheet, and `fetch` (`net/integrity.rs`; tests:
  `tests/net_integrity.rs`). The check is in Rust with the metadata that the page read at the start of the request.
  The `crossorigin` attribute of these two elements asks for CORS mode (`Load.cors`). A new kind of load that
  takes integrity metadata must fail for an opaque response (`Core::integrity_ok`).
  Referrer Policy is done (`navigate::ReferrerPolicy`; tests: `tests/net_referrer.rs`). Rust calculates each
  `Referer` header with `navigate::referrer_with` from the URL and the policy of the document in `Core`
  (`Core::policy`). A new kind of request must use it; a new element with `referrerpolicy` reads `page::element_policy`.
  Each request has the Fetch Metadata headers (`Sec-Fetch-*`; `navigate::add_fetch_metadata`; tests:
  `tests/net_fetch_metadata.rs`). Rust writes them. A new place that builds a `host::Request` must call it.
  `TextDecoder` and `TextDecoderStream` decode each encoding of the Encoding Standard with `encoding_rs`; the state
  of a decoder is host data (`js/net.rs`; tests: `tests/net_text_decoder.rs`).
  `URLPattern` is in `net/url_pattern.rs`: a new use of its match gives the steps of the task (`js/url_pattern.rs`, `run`).
  The sanitizer (`Sanitizer`, `setHTML`, `Document.parseHTML`) is in `crates/gloria/src/sanitizer.rs` (`docs/browser-design.md`, section 12;
  tests: `tests/sanitizer.rs`). A safe method must never keep code. A new element that runs code or loads a document goes into
  `unsafe_element`, a new attribute with the URL of a navigation goes into `navigates`, and a new event handler attribute goes into
  `js::trusted::HANDLERS`: only the names of that list are event handler attributes.
  A script error that no code handles is a `PageEvent::ScriptError` with the URL, the line, the column, and the stack;
  the line of an inline script is a line of the document (`tests/dom_errors.rs`). `gloria-ref/tests/portal.rs` runs two network
  logins with scripts from the first request to the last page.
  `cargo run -p gloria-ref -- page.html --width 480 --height 800 --out page.png` paints a page.
- The bindings are trusted code (`docs/browser-design.md`, section 9, "The bindings are trusted code";
  `docs/js-engine-design.md`, section 2c; tests: `crates/gloria/tests/bindings_hardening.rs`,
  `crates/gloria-js/tests/trusted.rs`). The page compiles the files of `js/*.js` with `Vm::eval_shared_trusted_script`
  and calls `Vm::guard_realm` after them: the bindings do not see what a script changes in the built-in objects,
  in the interfaces, and in the global names. The rules for the author of a binding:
  - The documents of a heap share the code of the bindings, and a function compiles at its first call
    (`docs/js-engine-design.md`, section 2c, "One compilation for all realms"; `FunctionProto::later`). A file is one function
    that the host calls: keep this form. `crates/gloria/tests/realm_size.rs` has limits for the bytes of a new document;
    `cargo run --release -p gloria-ref --example realm_size` shows the parts (`docs/performance.md`, "The size of a new document").
  - The build compiles the files of `js/*.js` (`crates/gloria/build.rs`, `gloria_js::snapshot`; `docs/js-engine-design.md`,
    section 2c, "The code from the build"), and the engines decode the code: no engine parses or compiles them. A new
    variant or field of `Instr`, `FunctionProto`, or `LaterCode` needs its place in `snapshot.rs` (the compiler shows
    where). A file of the bindings has no direct `eval`: `the_first_install_compiles_no_file` fails for a file without code.
  - The engine does not parse the bodies of the inner functions of a file at its load: it reads their tokens and collects
    their names (`parser/skip.rs`; `docs/js-engine-design.md`, section 2c, "The bodies of inner functions"). A syntax error
    in such a body fails the test `each_file_of_the_bindings_parses_in_full`, not the load. Do not write `/` after `)` or
    `}` as the start of a regular expression literal in `js/*.js`: the test reports it.
  - The engines of a thread compile each file one time: the next engine copies the code into its heap
    (`crates/gloria-js/src/thread_code.rs`; `docs/js-engine-design.md`, section 2c, "One compilation for each thread").
    A new field with an `Atom` in `FunctionProto`, `LaterCode`, or an `Instr` variant must change in the copy
    (`Instr::map_atoms`); the test `the_copy_of_each_file_is_its_compile` finds one that does not. The first install puts
    each file of `PARTS` and `WORKER_PARTS` into the table (`keep_all_files`), so that the start of a worker does not
    tell a page what an earlier page did.
  - The first empty document of a page gets its bindings at its first task (`Page::bindings`; tests:
    `tests/first_document.rs`, which count `work::installs`). A new part of `Page::pump` that runs a task in each
    document skips a document without bindings (`Page::bare`), or each load installs the bindings two times.
  - The engine makes a method, a getter, and a setter of the bindings at its first read (`crates/gloria-js/src/later.rs`;
    `docs/js-engine-design.md`, section 3, "Later functions"). A reflected attribute, also one of SVG, is a row of `TABLE` in
    `js/reflect.rs`, not a getter of JavaScript. The helpers `$.mix`, `$.replaceable`, `$.handlers`, `$.fields`, `$.constants`,
    `$.move`, and `$.copy` define many members without a function object for each one: use them, not a loop of `defineProperty`.
    A small interface that a message can copy calls `S.cloned`.
  - `crates/gloria/tests/interfaces.rs` compares each interface, each member, and each reflected attribute with Chrome. A
    difference that stays goes into `tests/interfaces/accepted.txt` with its reason. After you implement an interface of a
    `missing` line, remove the name and run `tests/interfaces/chrome.py`. The behavior of members is in the pages
    `members-*.html` of `crates/gloria-ref/tests/chrome/`.
  - Add the operations of a new binding to `OPERATIONS` of `tests/bindings_hardening.rs`. The first test of
    that file fails if a function of the bindings calls a function that a page can change.
  - An object that a script makes is not guarded. Read the internal state of an instance from a private name, from
    a `WeakMap` of the bindings, or from host data, never from a public property (`blobType` in `net.js`).
    A node too: use `$.kind`, `$.isHtml`, `$.attr`, `$.control`, `$.collection`, the getters of the start
    (`S.parentOf`, `S.firstOf`, `S.dataOf`, `S.textOf`, and the others in `prelude.js`), and the methods of the
    start (`S.tree`). A collection: `S.listLength`, `S.listItem`, `S.listArray`. A range, a signal, an
    `ImageData`, a rule: the functions of their classes that read the private names (`rangeState`,
    `S.reasonOf`, `imageParts`, `ruleText`). A typed array, a DataView, or a buffer: `S.viewParts`,
    `S.typedArrayName`, `S.isArrayBuffer`, `S.copyBuffer`. The first test of `tests/bindings_hardening.rs` gives the nodes
    and the other objects of its operations an own property for each member (`own`), and it fails if a binding
    reads or calls one of them.
    `instanceof` is not a brand check.
  - A native function does not trust an argument from the bindings for a decision of security: it reads the
    identity of the caller from `page::Core`, and it checks a method, a header, a URL, and a size itself.
  - The bindings dispatch an event with `S.dispatch`: the event is trusted. `dispatchEvent` is for scripts
    (tests: `crates/gloria/tests/event_trusted.rs`). A method that dispatches a trusted event must check the
    interface of `this` first, or a script selects the target (tests: `crates/gloria/tests/input_review.rs`).
  - A callback of a script must not run in an algorithm of the tree. A custom element reaction goes into the
    queue (`hooks.customReaction`, `Vm::request_boundary`); the engine calls `js::boundary` when control goes
    back to a script. A native function that called a script checks its nodes again.
  - A new list of Rust that holds text of a script needs a limit (the console log and the script errors have
    one: `page::LOG_BYTES`, `LOG_LINE_BYTES`).
  - A native function does not write to a kept copy, also when the bindings call it (`Heap::through`). The
    bindings change a guarded object with an assignment, not with `Object.defineProperty` or `Object.assign`.
  - A member that writes a public property of `this` or of an argument checks the object first (`node(this)`):
    a script can give it `Object.prototype`. The last test of `tests/trusted_review.rs` gives each function a
    guarded object.
  - The named properties of a window, a document, a form, and a collection do not show for the bindings. The names
    of a window are in the named properties object (`js/named.rs`; tests: `crates/gloria/tests/window_named.rs`).
    Do not define a name of an element or of a frame on the global object.
  - A conversion of a value of a script (ToString, ToNumber, a member of a dictionary, a sequence, a record, the
    method of a callback interface) uses the conversion operations (`str`, `num`, `member`, `seq`, `record`,
    `callOperation` of `S`; `js/convert.rs`; `docs/browser-design.md`, section 9, "The conversions of a value of a
    script"). Never give them a value of the bindings: an internal dictionary has no prototype. The attack tests
    are `tests/conversions.rs`.
  `tests/hardening_frames.rs`, `tests/hardening_net_dom.rs`, and `tests/hardening_workers.rs` have the attack
  tests of three independent reviews. `tests/trusted_review.rs` and `crates/gloria-js/tests/trusted_review.rs`
  have the attack tests of a review of the mechanism.
- The HTTP cache is done (`crates/gloria/src/net/cache.rs`; `docs/browser-design.md`, section 9, "The HTTP cache";
  tests: `crates/gloria/tests/net_cache.rs`). The host makes an `HttpCache` in memory and gives it to each page
  (`Page::set_http_cache`); a page without one sends each request to the host. The layer of the cache is in
  `page::SharedNetwork`, the one way to the Network interface: a stored response comes to the page as the events of
  a network response, so each check of a response runs for it too. The key is (the partition, the method, the URL);
  a key has one stored response for each set of values of the request headers that `Vary` names, and at most 8
  (`MAX_VARIANTS`). The cache stores only full responses: it answers one byte range from a fresh full response,
  and it never stores a 206 response. The partition is the origin of the document of the top frame, because Gloria has no public suffix list. Rust
  reads the partition from `Core` (`Core::cache_use`). A new place that starts a request gives
  `SharedNetwork::start` a `CacheUse` from `Core::cache_use` or `Page::resource_cache_use`, never a partition
  from a script. The cache reads `Clock::unix_time`. Its bytes are not in the budgets of a page; the responses of
  the foreign documents hold at most one half. `gloria-ref --cache` uses it (default: off).
- Dedicated workers are done (`docs/browser-design.md`, section 9, "Workers"; `crates/gloria/src/worker.rs`,
  `js/worker.rs`, `js/worker.js`, `js/scope.js`; tests: `tests/worker_*.rs`, `crates/gloria-ref/pages/worker.html`).
  A worker is an engine of its own on the thread of the page: `Page::pump` runs its tasks (`Page::run_workers`),
  and `Page::in_worker` puts the engine of the worker in the place of the engine of the page for a task.
  The classic script, the timer callbacks, the events of requests, and the `message` events of a worker run in
  slices (`crates/gloria/src/worker_task.rs`, `js::events::Steps`; tests: `tests/worker_long.rs`): `pump` runs
  one slice, the engine keeps the suspended run, and `Pump::next_timer` is the current time until the task is at
  its end. `Page::set_worker_budget` sets the steps of a slice and of a whole task; a task above its budget ends
  with an `error` event at the `Worker` object, and the worker lives. A module script, the events of the `Worker`
  objects of a worker, and the delivery of a port message from another heap have the step budget of the page.
  A new entry into the engine of a worker must wait while `WorkerVm::long` is active. A message is text and bytes; no value goes
  from one heap to another. A `MessagePort` that goes to another heap becomes an end of a pipe of the hub
  (`worker::End`; tests: `tests/worker_ports.rs`). The bindings of a worker are the parts that need no document (`prelude.js`, `net.js`,
  `common.js`; `S.dom` is false there) and the internal functions of the list `WORKER_INTERNAL` in `js/mod.rs`.
  The number of an end and the id of a worker that the bindings give to a native function are not facts: Rust
  checks them against the identity of the caller (`Hub::owned`, `Hub::accept`, `End::claim`).
  `tests/worker_review.rs` has the attack tests of an independent review.
  A new binding for a worker needs an attack test in `tests/worker_security.rs` and a name in the lists of
  `tests/worker_scope.rs`. `Page::set_worker_limit` sets the largest number of workers (default 8).
  `SharedWorker`, `ServiceWorker`, and `Worklet` are not defined. A worker has no `requestAnimationFrame`.
- `BroadcastChannel` is done for the documents of a page, of its frames, and of its workers (`crates/gloria/src/broadcast.rs`,
  `js/broadcast.rs`, `js/common.js`; `docs/browser-design.md`, section 9, "BroadcastChannel"; tests: `tests/broadcast_channel.rs`).
  Rust takes the origin of a channel from `page::Core`; a message goes only to the other channels with the same name and origin, and it is in the budget of the messages.
- IndexedDB is done for documents and workers (`crates/gloria/src/idb/`, `js/idb.rs`, `js/indexeddb.js`;
  `docs/browser-design.md`, section 9, "IndexedDB"; tests: `tests/indexed_db.rs`, `tests/indexed_db_security.rs`, `tests/indexed_db_review.rs`).
  A new loop over records, entries, or text counts its work in the `Fuel` that it gets (`idb/fuel.rs`).
  All state is in Rust, and the host has a handle (`Page::set_databases`, `Databases::snapshot`, `load`). The cases of
  `tests/idb/cases.js` run in Chrome too: after a change of a case, write `cases.txt` again with `tests/idb/chrome.py`.
  A value is the text of `S.packData`: a change of the format of the structured clone must still read the old texts
  (a host keeps them), and `idb/record.rs` reads that text. The microtasks of a task run through `js::run_jobs`,
  which ends the new transactions: do not call `promise::run_jobs` of the engine in a new place. An operation that holds
  bytes of a script must own a `store::Hold`.
- `navigator.locks`, `navigator.storage`, and `navigator.permissions` are done (`crates/gloria/src/locks.rs`, `js/platform.rs`,
  `js/platform.js`; `docs/browser-design.md`, section 9, "Web Locks, the storage manager, and the permissions"; tests:
  `tests/platform.rs`, `tests/platform_review.rs`). `locks` and `storage` are there only in a secure context. Rust takes the origin and the global
  scope of a lock from `page::Core`. A new permission of `navigator.permissions` must be one that Gloria has, with
  the answer that the feature gives.
- `cookieStore` is done for the documents of a secure context (`js/cookies.rs`, `js/platform.js`; `docs/browser-design.md`,
  section 9, "The Cookie Store"; tests: `tests/cookie_store.rs`). A new function that changes the cookie jar calls
  `Core::cookies_changed`, and a script sees only the cookies of `CookieJar::script_cookies` (no `HttpOnly`).
- `scheduler` (`postTask`, `yield`) and `PerformanceNavigationTiming` are done (`js/platform.js`, `js/common.js`;
  `docs/browser-design.md`, section 9, "The scheduler and the navigation entry"; tests: `tests/platform.rs`). A part of the
  bindings that needs a task of its own calls `S.soon`, not `S.setTimer`: it has no limit of 4 ms.
- `PerformanceResourceTiming` is done for documents and workers (`crates/gloria/src/resource_timing.rs`, `js/timing.rs`, `js/common.js`;
  `docs/browser-design.md`, section 9, "Resource timing"; tests: `tests/resource_timing.rs`). Rust decides which facts a script
  gets (`Record::entry`). A new kind of request gives its record each response, each redirect, and each refusal of a check;
  a new kind of URL in a style sheet goes into `Stylesheet::each_url`.
- The metrics of a page are done: the entries `paint`, `largest-contentful-paint`, `layout-shift`, `event`, and `first-input`
  (`crates/gloria/src/metrics.rs`, `js/timing.rs`, `js/common.js`; `docs/browser-design.md`, section 9, "The metrics of a page"; tests:
  `tests/page_metrics.rs`). The time of a paint is the call of `Page::display_list`: a test that waits for an entry must call it. A new kind of
  `BoxContent` that shows something goes into `Search::replaced`. An event of the user goes through `events::fire_with`, `events::fire_made`, or
  `Page::tell`, which record it. A new field of `Metrics` that holds a node must be in `Metrics::nodes` and `Metrics::forget`.
  After a new style without a layout, the walk runs again only if the style changed a fact that it reads: a new fact of a
  style that `Search` reads goes into `metrics::reads_change`.
- The Navigation API is done (`js/navigation.js`, `js/navigation.rs`, `navigate.rs`; `docs/browser-design.md`, section 9, "The Navigation
  API"; tests: `tests/navigation_api.rs`, `navigation.html` of `crates/gloria-ref/tests/chrome`). There is one session history: the page has it
  (`NavState`), and scripts read the copy `Core::history`. A script sees only the entries of `navigation::visible`. A new kind of
  navigation fills `NavRequest::start` (`NavStart`: the element, the user, `outside` for another origin) and goes through
  `Page::navigate_with` or `Page::traverse`, which dispatch the event `navigate`. A navigation that ends without a document calls
  `Page::aborted`. A change of the current entry calls `S.navigated` or `S.classicEntry` in the bindings.
  `tests/web_review.rs` has the attack tests of a review of this API, Trusted Types, the metrics, and the Cookie Store API.
- `WebSocket` and `EventSource` are done for documents and workers (`crates/gloria/src/sockets.rs`, `js/sockets.js`,
  `js/sockets.rs`, `net/websocket.rs`, `net/event_stream.rs`; `docs/browser-design.md`, section 9, "WebSocket and
  EventSource"; tests: `tests/websocket.rs`, `tests/event_source.rs`, `tests/sockets_security.rs`, `tests/sockets_review.rs`). The host gives a network
  stream (`Network::open_stream`, `write_stream`; the default refuses it), and the page does the WebSocket protocol. An
  `EventSource` is a request of `fetching` in `net.js` with `stream: true`: it does not count for `Page::is_loading`
  (`js::net::fetching`). The two share the limit of 64 connections (`Sockets::connect`). A new path that ends a global scope must call `Core::close_sockets`.
- WebAssembly is done (`crates/gloria-js/src/wasm/`, `builtins/webassembly.rs`; `docs/js-engine-design.md`, section 5c, has the rules, the limits,
  and the proposals that are not done; tests: `crates/gloria-js/tests/wasm.rs`, `wasm_spec.rs` after `scripts/get-wasm-tests.sh`). The bytes of
  a memory are the bytes of its ArrayBuffer (`BufferData::wasm`): new code that detaches a buffer or takes its bytes must refuse such a buffer. A new instruction
  needs its rule and its code in the one pass of `compile.rs`, an index check in `interp.rs`, and fuel if its work has no limit. A new place that can run a
  script or allocate leaves the loop with a `Step`. A module that uses a missing proposal is a `CompileError` that names it, not `Unsupported`. The web parts are in `js/wasm.rs`
  and `js/net.js` (`docs/browser-design.md`, section 9, "WebAssembly"; tests: `crates/gloria/tests/wasm_page.rs`).
  `crates/gloria-js/tests/wasm_review.rs` and `crates/gloria/tests/wasm_review.rs` have the attack tests of an independent review.
  Its model test compares the compiled code of random functions with a model (`tests/wasm_review/programs.rs`), and
  `tests/wasm_review/cases.js` has scripts with the results of V8 (`cases.txt`).
- The security policies are done: `Content-Security-Policy` (headers and `meta`), mixed content, the blocked ports,
  `X-Content-Type-Options: nosniff`, and `Cross-Origin-Resource-Policy` (`crates/gloria/src/csp.rs`, `policy.rs`;
  `docs/browser-design.md`, section 9, "The security policies"; tests: `tests/csp.rs`, `tests/csp_security.rs`,
  `tests/mixed_content.rs`, `tests/policy_review.rs`). Rust decides with the facts of `page::Core`. A new kind of request asks `Core::admit`
  before the request and before the request of each redirect (a load of the page: `Core::request_with`), and it has a `csp::Kind`. A new place that runs
  text of a page as code asks `policy::inline_ok`. The engine asks the page before a string becomes code
  (`Vm::set_compile_strings_hook`; the engine does not know the policies). Code that reads the `style` attribute for a style uses
  `policy::style_text`, and code that writes it for the CSSOM or for a command calls `policy::trust_style`. A document
  without a response gets the policies of the document that asked (`page::Creator`): a new path that installs a document
  must give it its list. Never give the value of a nonce to a selector or to a serializer. A new place needs a case in
  `tests/csp.rs` and an attack test in `tests/csp_security.rs`. The page sends no report over the network.
  `ReportingObserver` gets the facts of the `securitypolicyviolation` event (`hooks.violationReport` in `js/common.js`; tests: `tests/reporting.rs`):
  a new type of report must be a thing that Gloria does, and its facts come from Rust.
- Trusted Types are done (`js/trusted.rs`, `js/trusted.js`; `docs/browser-design.md`, section 9, "Trusted Types"; tests:
  `tests/trusted_types.rs`, `trusted-types.html` of `crates/gloria-ref/tests/chrome`). A new place that makes HTML, a script, or the URL of a
  script from a value of a script is a sink: it gets its text from `trusted::accept` (Rust) or `$.trusted` (bindings) with the node, never from
  `str`. The default policy runs in that call, so the sink checks its nodes after it. A new event handler attribute goes into `HANDLERS`.
- A page has five budgets for memory that its scripts control (`crates/gloria/src/budget.rs`; `docs/browser-design.md`,
  section 9, "The memory of messages and of Blob objects"; tests: `tests/memory_limits.rs`, `tests/memory_review.rs`):
  the images (above), the canvases, the messages that wait (`Page::set_message_limit`, default 128 MiB; it has also the request bodies
  that the host did not send), the Blob objects with the `blob:` URLs, the data of the `FontFace` objects, and the text of the files of the style sheets (`Page::set_blob_limit`, default 256 MiB),
  and the states of the session history (`Page::set_history_limit`, default 32 MiB; `history_memory`). The foreign
  documents and their workers get one half of each.
  A new queue of messages, and a new thing of Rust that holds bytes of a script, must own a `budget::Charge`.
  A `blob:` URL goes away with the global scope that made it (`Core::release`).
  The joint session history of a page keeps at most 50 steps, the session history of a frame has at most 2 MiB of
  URLs and referrers, and a state has at most 16 MiB (`navigate::MAX_HISTORY_ENTRIES`, `MAX_HISTORY_TEXT_BYTES`,
  `MAX_STATE_BYTES`); each new entry goes through `Page::add_entry` (it gets its step there), and each change of the
  URL of an entry calls `Page::limit_history_text`. The top frame and its frames share one list of steps
  (`crates/gloria/src/joint.rs`; `docs/browser-design.md`, section 9, "The joint session history"; tests:
  `tests/joint_history.rs`): a new traversal goes through `Page::apply_step`, code that removes the entries of a frame
  uses `navigate::remove_from`, and `history.length` is `Core::history_length`. A navigation to a fragment of the
  document is done in the call by the bindings (`toFragment` in `js/navigation.js`; tests: `tests/fragment_navigation.rs`):
  a new way to navigate to a fragment calls it, not `Action::Navigate`. The session
  history stays when the page navigates, so its states have their own budget: a push without room removes the
  oldest entries of other documents of its frame (`make_room` in `js/state.rs`, `Page::drop_discarded_entries`).
  The heap has its own limit ("The heap limit" in the same section).
- Deep input does not overflow the stack (`crates/gloria-js/src/guard.rs`; `docs/js-engine-design.md`, section 5a;
  `docs/browser-design.md`, section 2, "Input that nests deep"). Each recursive function compares the address of
  the stack with a limit of the thread. The host states its stack with `Page::set_stack_budget` or
  `Engine::set_stack_budget`; the default is 512 KB, and the reserve is 48 KB (debug build: 1.5 MB and 192 KB). A new recursive function needs
  `guard::stack_low()` at its entry (in a native function: `vm.check_stack()?`) and a case in
  `crates/gloria/examples/stack_probe.rs`. A recursive structure that stays (a tree) needs a `Drop` that does
  not recurse. A tree that layout copies needs a `Clone` that does not recurse (`layout::Fragment`).
  The script files of the bindings (`js/*.js`) must not nest deep: the parser reads them on the stack of the host, and
  each case of the probe at 128 KB shows it. A test of a count limit (2000 levels of syntax, 180 native calls) must state a large stack.
  `LayoutCx::layout_box` keeps its results for one layout pass, so the time for nested flex, grid, and table
  containers does not grow exponentially with the depth (`crates/gloria/tests/layout_time.rs`; `docs/browser-design.md`,
  section 6, "The fragment tree"). A new layout mode that changes the result of `layout_box` must be in the key (`BoxKey`).
  `Builder::element` keeps its frame small (`open_element`, `close_element`); keep large values out of the
  functions that recurse for each level of the tree.
- The DOM tree has tables for a script that reads and changes the tree in a loop (`docs/browser-design.md`,
  section 3, "The tables of the tree"; the times are in `docs/performance.md`; tests: `crates/gloria/tests/dom_time.rs`).
  Each node has the flags `in_doc` and `connected`, a document has the tables of its ids and of its `name` and
  `form` attributes (`dom::Table`; the named properties of a form and `form.elements` read them), the names of a document
  have a version, and a live collection keeps its nodes for one version of the tree.
  A new place that changes the parent of a node must call `dom::set_tree_flags`. A new kind of live collection
  that reads an attribute must use `version` in `collections::cache_version`. A new native function that walks
  from a node to its root must count the walk as steps (`node::count_ancestors`). A new operation of the tree
  must not walk the document for each call: add a case to `dom_time.rs`.
  The selectedness of the options is in `dom/options.rs`: change it only with the functions of that module
  (tests: `the_options_of_a_select` in `incremental.rs`, `select-state.html` of `crates/gloria-ref/tests/chrome`).
  The amount between two collections of the engine grows with the heap (`heap::GROWTH_PART`).
- User interaction without scripts is done: the focus, text editing with composition, the other form controls, validation,
  form submission, navigation with cookies and redirects, and the session history (`crates/gloria/src/input/`, `forms.rs`,
  `navigate.rs`; `docs/browser-design.md`, sections 8, 9, and 12). The default actions are functions of `Page`
  (`activate`, `default_key_action`, `submit_form`, `follow_link`): `handle_event` dispatches the DOM events first, and it
  calls them if no listener canceled the event.
  A submission of a script runs in its call (`forms::submit`), and only the navigation waits (`Action::Send`; tests:
  `tests/form_submit_call.rs`). Code that finds a frame by its name calls `frames::target_frame`.
  `Page::text_input_state` tells a host when to show its on-screen keyboard. `Page::take_events` gives the navigation events.
  `cargo run -p gloria-ref -- page.html --do "click 240,238; type hello; key Tab; shot out.png"` operates a page.
  `--log` prints the console log. `crates/gloria-ref/pages/script.html` is a page that a script builds.
- Touch input is done: `InputEvent::Touch`, the Touch Events, the capture of a pointer, `touch-action`, the tap, and
  the scroll of a drag (`crates/gloria/src/input/touch.rs`, `input/pointer.rs`, `js/touch.js`, `js/pointer.rs`;
  `docs/browser-design.md`, section 7, "Touch"; tests: `crates/gloria/tests/touch.rs`). A tap goes through
  `handle_local` as the events of a pointer (`TouchState::tap`), so a new default action of a press needs no code for
  touch. The fingers are the state of the page, and their nodes are in `dom::DocumentData::pointers`: do not keep a
  `NodeId` in `TouchState`. A pointer event goes through `Page::fire_pointer` (the capture and the events of the
  borders), and a mouse event goes through `Page::fire_mouse`. A document sees only its own fingers. A new way for the
  user to scroll reads `Page::user_range` or `Page::viewport_scroll_range` (`overflow: hidden` does not scroll).
  `Page::set_touch_points` decides if a document has `TouchEvent` and `ontouchstart`. The inertia is the work of the host.
  The page has a layout viewport (`Core::viewport`) and a visual viewport with a scale (`visual.rs`, `visual/tag.rs`;
  `docs/browser-design.md`, section 7, "The visual viewport"; tests: `tests/pinch_zoom.rs`, `tests/meta_viewport.rs`,
  `tests/visual_viewport.rs`). The viewport tag and the zoom of the fingers have an effect only if the number of
  `Page::set_touch_points` is not 0 (`Core::used_tag`). `Core::screen` is the size that the host set. The code of the page works in the layout
  viewport; a new function of `Page` that takes or gives a place converts it with `View` (`Page::on_screen`). A scroll
  of the user that can reach the viewport goes through `Page::pan_viewport`.
  The double tap and the long press are in `input/gesture.rs`, and `contextmenu` is in `input/menu.rs` (section 7, "The
  context menu"; tests: `tests/double_tap.rs`, `tests/context_menu.rs`). The facts of a menu go only to the host
  (`PageEvent::ContextMenu`). A default action after a listener checks that its element is still at the point.
  The ends of a selection for the handles of a host are in `input/handles.rs` (tests: `tests/selection_handles.rs`).
  A number of the host can be NaN or infinite: a new function that takes a place or a distance uses `visual::number`.
  A press gives the focus with `Page::focus_by_press`, which does not scroll. One tap is one user activation.
  `tests/gesture_review.rs` has the attack tests of an independent review.
  A change of a scroll offset goes only through `Core::scroll_node` (an element) or `Core::scroll_to` (the viewport):
  they record the container, and the next `pump` dispatches `scroll` and `scrollend` one time
  (`Page::scroll_events`; `docs/browser-design.md`, section 6; tests: `crates/gloria/tests/scroll_events.rs`).
  Scroll snapping, `scroll-behavior`, and `overscroll-behavior` are done (`scroll.rs`; `docs/browser-design.md`,
  section 6, "Scroll snapping and smooth scrolling"; tests: `tests/scroll_snap.rs`). A new scroll of a script or of
  the page calls `Core::move_scroll`, and a scroll that shows an element or a caret calls `Core::show_element` or
  `Core::show_rect` (tests: `tests/show_element.rs`); the documents around a frame follow in `Page::show_around`. A new scroll of the user calls `Core::user_scrolled` after its write. A gesture that holds the scroll (a finger, the
  thumb of a scroll bar) is in `Page::holds_scroll`.
  After them `Page::media_events` dispatches `change` at the `MediaQueryList` objects if `Core::device` changed: a new
  setting that a media query reads must be a field of `css::sheet::Device` (tests: `tests/media_query_list.rs`).
  `gloria-ref --touch --do "swipe 200,600 200,200; tap 50,50; shot a.png"` operates a page with a finger.
- The selection of a document by the user is done (`crates/gloria/src/editing/`, `input/select.rs`;
  `docs/browser-design.md`, section 7, "The selection of a document"; tests: `crates/gloria/tests/selection_user.rs`).
  The state is in Rust (`DomTree::doc_selection`, `set_doc_selection`); the `Selection` object of `js/documents.js`
  is a view of it. `editing::geom::Map` maps a point to a boundary point and a range to rectangles; it reads
  `TextFrag.src`, so a new place that makes a text fragment must give the bytes of its text node. The highlight
  is in `paint::build::SelectionPaint`. `user-select` and `::selection` are done. The `copy`, `cut`, and `paste`
  events come only from `Page::copy`, `cut`, and `paste` (`js/editing.js` has `ClipboardEvent`, and `js/transfer.js` has `DataTransfer`).
  Scripts have `navigator.clipboard` in a secure context (`docs/browser-design.md`, section 7, "The clipboard for
  scripts"; tests: `tests/clipboard_api.rs`). A new way for a script to the clipboard asks `clipboard_allowed` of
  `js/editing.rs`. `policy::potentially_trustworthy` is the one function that decides if a URL is trustworthy
  (HTTPS, or this device), and `frames::secure_context` uses it. A new name for secure contexts only goes into an `if ($.secureContext())`, and its operations go into
  the second test of `tests/bindings_hardening.rs`.
  A selection belongs to one document: a new path that reads a selection reads the one of the document of the caller.
  `Selection.modify` and the arrow keys move the focus with `Map::moved`; `left` and `right` are moves on the
  screen (`Map::visual_step`), also in bidirectional text. A boundary point at a change of the direction has its
  place in the fragment with the direction of the block (`Map::text_place`).
- Drag and drop is done in the page and from outside (`crates/gloria/src/input/drag.rs`, `js/drag.rs`, `js/transfer.js`;
  `docs/browser-design.md`, section 7, "Drag and drop"; `docs/embedding.md`, section 4.7; tests:
  `crates/gloria/tests/drag.rs`). The state and the data of the operation are in Rust (`Page::dnd`), as text and bytes:
  no object goes from one document to another. A drag of the page goes only to documents with the origin of its source
  (`Page::drag_hit`): a new path that gives the data to a document must keep this check. Only `drop` gives the data to a
  script; each other event after `dragstart` uses `Access::Protected`. A press that can start a drag is
  `InputState::press`: a new default action of a press must leave the selection alone if `Press::keeps_selection`.
  A listener can remove each node of the operation: a step that uses a node after an event puts it into
  `Operation::held` first (attack tests: `tests/drag_review.rs`).
- Editing hosts are done: `contenteditable`, `designMode`, the keys, the input events, undo and redo, the editing
  commands, and the paste (`docs/browser-design.md`, section 7, "Editing hosts", has the lists of the input types
  and of the commands; tests: `crates/gloria/tests/contenteditable.rs`, `crates/gloria-ref/pages/editable.html`).
  An edit is one task (`js::editing::edit`): `beforeinput`, the change of the tree, `input`. The changes of the
  tree are in `editing/commands.rs`; they call the functions of `js::node` and no script. A new kind of edit is a
  variant of `js::editing::Edit`, so it gets the events, the history, and the checks of the editing host.
  A new path that puts HTML of the clipboard or of another document into the tree calls `commands::sanitize`.
  A new command of `execCommand` must be in `COMMANDS` of `js/editing.rs` and in the table of the design.
  The commands for formats, links, lists, the indent, the alignment, and blocks are in `editing/format.rs`
  (`format::Command`). A value of a script goes into an attribute of a new element with the functions of the
  tree, never into HTML text. An element that a command made has no style in the same call: `format::blockish`
  knows it by its name. A command of a script gives no `beforeinput` event.
  The events of a composition (`CompositionEvent`) are done for text controls and editing hosts (`Page::compose`,
  `Page::finish_composition` in `input/editing.rs`; section 7, "The events of a composition"; tests:
  `crates/gloria/tests/composition_events.rs`). A `KeyDown` of the host ends a composition without text.
  The input events of a paste and of `Page::replace_text` in an editing host have a `dataTransfer`.
- The form controls (`docs/browser-design.md`, section 12, "Interaction, forms, and navigation"):
  - The default sizes, baselines, and computed styles are the ones of Chrome (`css/ua.rs`, `layout/controls.rs`), and
    `theme.rs` has the look (`docs/browser-design.md`, section 6, "Form controls"; tests: `tests/control_look.rs`,
    `controls.html` and `controls-author.html` of `crates/gloria-ref/tests/chrome`). The paint shows the look only if
    `ComputedStyle::authored` is 0: a new property of the background or of the border goes into `LOOK` of
    `css/cascade.rs`. Code that paints a control takes its colors from `theme::Theme`. The width of a text field comes from
    `TextHost::average_width`.
  - Constraint validation is in Rust (`forms::problems`; `forms/number.rs` has the numbers, the dates, and the steps
    of each input type). The validity selectors, the bindings, and the submission read that one result. A script
    cannot change the result of `pattern`: Rust runs the expression (`forms::pattern_mismatch`). A new attribute
    that changes the validity of a control must be in the list of `Invalidation` in `css/invalidate.rs`.
    The tests are `crates/gloria/tests/dom_input_numbers.rs`.
  - `input type=range` is a slider and `type=color` is a color well: the page paints them into a replaced box
    (`input/slider.rs`, `layout::Replaced::Control`; tests: `tests/interaction_range.rs`).
  - The page has no picker. The date and time types are text fields with value sanitization at the commit
    (`input/picker.rs`). A click of the user gives the host `PageEvent::PickerRequested`, and the host answers
    with `Page::set_picked_value` (`docs/embedding.md`, section 4.5; tests: `tests/interaction_pickers.rs`).
    A new kind of picker must need the user activation, as `request_picker` does, and one action of the user opens one
    picker (`Core::picker_spent`: each place that sets `Core::activated` clears it). `showPicker()` makes its checks in
    `js/window.rs` (tests: `tests/show_picker.rs`).
  - The entry list of `new FormData(form)` and of a submission goes through the event `formdata` (`constructList` in `js/net.js`,
    `js::net::construct_entries`; tests: `tests/form_data_event.rs`).
  - `input type=file` takes the files that the host gives (`Page::set_picked_files`; `docs/browser-design.md`,
    section 12, "The files of a file control"; `docs/embedding.md`, section 4.6; tests: `tests/file_control.rs`). A script
    must never read a path: a new way for a file into the page goes through `picker::host_files`, which keeps only the
    name. The bytes are one time in the heap, in a buffer that no script gets (`dom::ControlFile`), and in the Blob
    budget. `selected_bytes` of `forms.rs` reads the bytes of a file of an entry list. `S.setFiles` of `js/dom.js` changes
    the files of a control. `Page::file_requests` decides which control gets an answer (attack tests: `tests/file_review.rs`).
  - The button of a file control is a box with the style of `::file-selector-button` (`Pseudo::FileButton`,
    `Builder::file_control` in `layout/tree.rs`; tests: `tests/file_button.rs`).
  - A text control has undo and redo with limits (`input/history.rs`, `Page::undo`, `Page::redo`; tests:
    `tests/interaction_undo.rs`), and `text-align` moves its lines (`input/text.rs`).
  - `progress` and `meter` are replaced boxes that the page paints (`input/gauge.rs`; tests: `tests/gauges.rs`).
    `accent-color` gives the color of the marks (`theme::Theme::accent`), and `appearance: none` takes the look of a control
    away. A new control that the page paints reads both.
- The legend of a `fieldset` is in its border (`crates/gloria/src/layout/fieldset.rs`; `docs/browser-design.md`,
  section 6, "Fieldset and legend"). The other content is in an anonymous box with the properties of
  `ComputedStyle::fieldset_content`: a new property of a container that the layout reads must be in that list. The
  first child of such a box is the legend, and `overflow` does not clip it (`paint::build::is_fieldset`). The tests are
  `crates/gloria/tests/fieldset.rs` and `tests/pages/fieldset-legend.html`.
- The top layer is done: popovers, modal dialogs, `inert`, the light dismiss, the commands of the buttons, and
  `CloseWatcher` (`crates/gloria/src/toplayer.rs`, `js/popover.js`, `js/toplayer.rs`; `docs/browser-design.md`,
  section 12, "The top layer", has the rules and what is not done; tests: `tests/popover.rs`, `tests/dialog_modal.rs`).
  The list of the top layer is in `DocumentData.top`, and the states `MODAL` and `POPOVER_OPEN` of an element follow
  it: change both only with `toplayer::add` and `toplayer::take_out`. The boxes of the top layer are not in the box of
  their parent (`tree::Boxes::top`), so code that walks the boxes or the fragments of a document reads the children of
  the viewport too. New code that gives an element the focus or an event of the pointer asks `toplayer::is_inert`.
  A new thing that the Escape key closes is a watcher of `js/popover.js`. Code that asks `is_inert` for many nodes uses
  `toplayer::InertNodes`. An event with a `source` uses `S.exposeSource` (attack tests: `tests/toplayer_review.rs`).
- The events of a document that the page leaves go only through `Page::unload_events`. It keeps the older actions for
  later, and it forgets the actions that the listeners leave (`docs/browser-design.md`, section 12; tests:
  `tests/actions_review.rs`). A new kind of `page::Action` that holds a node must be in `held_nodes` and in
  `Page::forget_removed_nodes`.
- `details` and `summary` are done (`docs/browser-design.md`, section 12, "Interaction, forms, and navigation";
  tests: `crates/gloria/tests/dom_details.rs`). The box tree hides the content of a closed element
  (`Builder::details_children`); the cascade does not. `dom::details_after_open` records each change of `open`
  for the `toggle` event and keeps the name groups.
- Transitions and animations of CSS are done (`crates/gloria/src/animate.rs`; `docs/browser-design.md`, section 5,
  "Transitions and animations"). The cascade gives each element with an effect to `Animator::restyle`, and `Page::pump`
  calls `Animator::tick` for each frame. The tests are `crates/gloria/tests/animation.rs`.
  `crates/gloria-ref/pages/spinner.html` is a page with a spinner; `--do "wait 250; shot a.png"` shows a frame of it.
- Discrete transitions and `@starting-style` are done (CSS Transitions 2; `docs/browser-design.md`, section 5,
  "Transitions and animations", "Discrete transitions" and "The starting style"; tests:
  `crates/gloria/tests/starting_style.rs`). With `transition-behavior: allow-discrete`, a property without values
  between its two values has a transition that changes at the middle (`animate::Value::Discrete`, `Prop::same`).
  `display` keeps the box for the full time: the cascade gives an element with `display: none` to the animator
  only if `Animator::keeps_box` is true. A rule in `@starting-style` is a `StyleRule` with `starting: true`; the
  cascade reads it only for the starting style of an element that had no box (`Cx::starting`). A new property
  that must not have a transition goes into `animate::transitionable`.
- Counter styles are done (CSS Counter Styles 3; `crates/gloria/src/css/counter.rs`; `docs/browser-design.md`,
  section 5, "Counter styles", has the rules, the scope of a name in a shadow tree, and the limits; tests:
  `crates/gloria/tests/counter_style.rs`, `tests/pages/counter-styles.html`, `crates/gloria-ref/pages/counters.html`).
  `@counter-style`, `symbols()`, and `CSSCounterStyleRule` are there. A predefined style is a rule in the text
  `PREDEFINED` of the module: add a new one there. The box tree asks `Resources::counter_style` for the rule of a
  name, so code that makes the text of a counter outside of the box tree must give `counter_text` a function
  that finds the rules. A new descriptor with a list or a string needs a limit.
- The Web Animations API is done (`js/animations.js`, `js/animations.rs`, `animate/timing.rs`; `docs/browser-design.md`,
  section 5, "Transitions and animations", "The Web Animations API"; tests: `crates/gloria/tests/web_animations.rs`,
  `crates/gloria-ref/pages/animate.html`). A transition, an animation of CSS, and an animation of a script are one
  kind of thing in the `Animator` (`animate::Anim`), and only the `Animator` has their state: an `Animation` object
  holds a handle and reads each value from Rust. The `Animator` runs no script: it records the changes
  (`animate::Notes`), and `Page::pump` gives them to `hooks.animationsUpdate` after the style update (the promises
  first, then the events). A new operation that changes an animation must set `dirty` and `unscanned`, ask for a new
  style of the target (`dom::request_restyle`), and push the animation to `notes.changed`. A cascade pass that
  changes an animation whose effect is on another element records that element (`Animator::moved`). The keyframes of
  a script count in the Blob budget; the styles of the keyframes for a target count for the layout limit. The thing that has effects is an element or its `::before`, `::after`, or
  `::marker` (`animate::Who`): each has its own style slot and its own effect stack, and the cascade gives the
  style of the pseudo-element to `restyle` too. New code that reads or writes the style slot of a target uses
  `Who::style` and `Who::set_style`, not `dom.style`. `getComputedStyle` reads the slot of these three
  pseudo-elements. `ScrollTimeline`, `ViewTimeline`, and the group effects are not defined.
  `linear()` is a timing function (`Easing::LinearStops`), so `Easing` is not `Copy`.
- The style objects of CSSOM are done: `element.style`, the `style` of a `CSSStyleRule`, and `getComputedStyle`
  (`css/declarations.rs`, `css/serialize.rs`, `js/collections.rs`; `docs/browser-design.md`, section 5, "The style
  objects of the CSSOM"; tests: `crates/gloria/tests/cssom_style.rs`). A declaration block has only longhands. A new
  shorthand must be in `properties::SHORTHANDS` and in `serialize::shorthand_text`. A new longhand must have a text in
  `computed_text` or in `serialize::Computed`. A layout mode that gives space to `auto` margins writes the used
  margins into `BoxFrag::margin`, and it places a relative box with `LayoutCx::relative`, which writes `BoxFrag::inset`.
- The survey of CSS compares each property and value with Chrome (`crates/gloria-ref/tests/css_survey.rs`, `tests/chrome/survey/`;
  `docs/browser-design.md`, section 5, "Properties", "The survey"). A new property or value needs a sample in `survey/values.js`, and
  `chrome.py survey/*.html` writes the answers of Chrome. A difference that stays goes into `survey/accepted.txt` with its reason; a
  difference that is gone must leave that file.
- The shorthand `all` is one declaration (`Decl::All`): code that reads the declarations of a block must handle it. An important
  declaration wins over an animation (`cascade::important`, `animate::Important`; `docs/browser-design.md`, section 5, "The cascade").
- A geometry property of SVG (`cx`, `r`, `d`, and the others) can come from CSS. Code of the renderer that reads such an attribute calls
  `len()` of `svg/render.rs` or `Node::path_data`, never `attr` (`svg::inline::fill_geometry`).
- The motion path is done for `path()` (`style/motion.rs`; section 7, "The motion path"). Code that makes the matrix of a box uses
  `paint::build::transform_matrix`, not the list of `transform`.
- A media feature that the engine does not know has the answer "unknown" (`sheet::Feature::Unknown`), not false.
- `var()` has limits (`crates/gloria/src/css/vars.rs`, `css/custom.rs`; `docs/browser-design.md`, section 5, "The limits
  of `var()`"; tests: `crates/gloria/tests/css_var_limits.rs`). A sheet parses the references of a text one time
  (`VarText`), and an element finds the value of each custom property one time. A value has at most 2 MiB. The values of a map
  are `Text` values, which count themselves in the layout budget. New code that
  puts the values of `var()` into a text calls `vars::substitute_for_parser`, and new code that keeps such a text out
  of a style keeps the `Text`, or it adds the bytes of its copy to the meter.
- Colors: `crates/gloria/src/css/color.rs` has the colors of CSS Color 4 and 5 (`docs/browser-design.md`, section 5,
  "Colors", has the table of the forms): the color spaces, `color-mix()`, and the relative color syntax. A color keeps
  its color space in the computed value (`CssColor::Abs`); an expression with `currentColor` stays as a tree
  (`CssColor::Expr`) and each use calculates it, so `CssColor` is not `Copy`. The display list has sRGB colors with
  8 bits: `CssColor::resolve` maps a color into the gamut (CSS Color 4, section 13.2). The tests are the unit tests
  of the module and `crates/gloria/tests/css_color.rs`.
- The color scheme is done (`docs/browser-design.md`, section 5, "The color scheme"; tests:
  `crates/gloria/tests/color_scheme.rs`): `Page::set_color_scheme`, `Page::set_contrast`, `color-scheme`, `light-dark()`,
  `<meta name=color-scheme>`, and the dark look of the canvas, the controls, and the scroll bars. The used color scheme
  of an element is `style.inherited.dark`. A new color of the style sheet of the engine (`css/ua.rs`) uses
  `light-dark()`, and code that paints with a color of its own reads `inherited.dark`. A computed value that holds a
  color comes from `CssColor::in_scheme`. A new setting of the user is a field of `page::Prefs`: the frames get it too.
- XPath 1.0 is done (`crates/gloria/src/xpath/`, `js/xpath.js`; `docs/browser-design.md`, section 12, "XPath", has the
  rules, the limits, and the differences from Chrome; tests: `crates/gloria/tests/xpath.rs`, whose pages in
  `tests/xpath/` run in Chrome too). The evaluation calls no script. A new loop over nodes calls `Eval::work`, and a new
  list calls `Eval::grow`. A native function that finds an element by its ID calls `dom::id_element`, which counts its walk.
  `tests/dom_review.rs` has the attack tests of a review of XPath, the resource timing, the hit list, `showPicker`, and `formdata`.
- Rust code that reads a node after a task holds it (`Page::holding`): the actions of a listener run other tasks, and the collector
  can free a removed node. `Page::dispatch_event` holds its target.
- A new list of the page that keeps a node after a task must be in `held_nodes` of `page.rs`: `Core::held_nodes` (or
  `FrameCore::held_nodes`) for a list of `Core`, which is then a root while a task runs (`page::task_roots`), and `Page::held_nodes`
  for a list of the `Page`, whose code pins a node that it records in a task (`DocumentData::pinned`). A table of the styles that can have
  each element of a document is not a root: it asks `dom::is_live` before it reads a node (`css/container.rs`). `tests/removed_nodes.rs`
  removes a node of each kind and collects: add a case for a new feature that keeps a node, and a script to `SAME_TASK` if a script
  can make the page hold the node.
- The hit test is the paint builder with a `HitState` (`paint::build::hit_test`, `hit_list`; `docs/browser-design.md`,
  section 7; tests: `crates/gloria/tests/elements_from_point.rs`). `elementsFromPoint` reads each layer of the same walk
  (`Core::hit_list`), so a new thing that the pointer can hit needs no other code. The owner of a pseudo-element gets the point.
  The builder walks each box one time for each paint phase: code of a walk that reads `stacks`, the clip decision, or the
  scroll offset of a box calls `Builder::facts`, which reads them one time in a build (`BoxFrag::paint`).
- Bidirectional text is done (`crates/gloria/src/bidi/`, `direction.rs`, `layout/inline.rs`; `docs/browser-design.md`,
  section 6, "Inline layout", has the rules and what is not done for `direction: rtl`). `bidi` is UAX 9 of Unicode
  17.0.0; `scripts/gen-bidi-tables.py` writes `bidi/tables.rs`, and `tests/bidi_conformance.rs` runs the two test files
  of the UCD (it skips them when `scripts/get-ucd.sh` did not run). Inline layout runs the algorithm only when the
  text has a character from right to left or a box has `direction: rtl`. A text item with `rtl: true` is in logical
  order; the host draws it from right to left (`docs/embedding.md`). A new per-run structure of the inline layout adds
  its bytes to the meter (`BIDI_BYTES_PER_CHAR`). The caret of a text control moves in logical order. The tests are
  `tests/bidi_style.rs`, `tests/bidi_layout.rs`, and `crates/gloria-ref/pages/bidi.html`.
  `direction: rtl` is done for the scroll origin, the static position of an absolutely positioned box,
  `text-overflow`, and list markers (tests: `tests/rtl_scroll.rs`, `tests/pages/rtl-*.html`). A scroll offset
  is a value of CSSOM View: in a box or a document from right to left, the horizontal offset is zero at the
  start and negative to the left (`paint::build::ScrollRange`, `Page::scroll_range`). New code that limits a
  scroll offset uses the range, not `0..max`.
- Line breaking is done (`crates/gloria/src/linebreak/`, `layout/linebreak.rs`, `layout/inline.rs`;
  `docs/browser-design.md`, section 6, "Inline layout", has the rules and what is not done). `linebreak` is UAX 14
  of Unicode 17.0.0 with the default behavior of the tailorable rules; `scripts/gen-linebreak-tables.py` writes
  `linebreak/tables.rs`, and `tests/linebreak_conformance.rs` runs `LineBreakTest.txt` of the UCD (19338 of 19338
  tests pass; it skips the file when `scripts/get-ucd.sh` did not run). There is no dictionary: Thai, Lao, Khmer,
  and Myanmar text breaks only at spaces, and `hyphens: auto` is `manual`. The inline layout gives the text of an
  inline formatting context to `layout::linebreak::Finder` in one piece, so a break opportunity follows the text
  across the boundaries of inline boxes; `split_words` of `inline.rs` then makes the words. `word-break`,
  `line-break`, and `hyphens` change the class of a character before the algorithm runs (`Tailor`): a new
  tailoring goes there, not into the rules of `linebreak`. The line breaker (`layout/inline/breaker.rs`) has the
  decisions of the line breaks. Three loops use it: the loop of `layout_inline`, `count_lines` (for
  `text-wrap-style: balance` and `pretty`), and `intrinsic::lines` (the min-content and max-content widths). A new rule
  for a break opportunity or for the room of a unit goes into `Breaker::step`, not into a loop. Only the loop of
  `layout_inline` places the floats, moves a line below a float, and cuts a word for `overflow-wrap` (`Step::Over`).
  `intrinsic::line_width` adds the widths of a line as `build_line` does: a change of these widths changes both, and
  content that needs more rules there goes to the full layout (`plain_unit`). `pretty_widths` reads a paragraph in one
  line with its own rules and keeps the lines of `auto` for content that needs more. `pretty` and `balance` have the
  rules and the search of Chrome (`scored_widths`, `pretty_widths`, `balanced_widths`); the pages `text-wrap-pretty.html`,
  `text-wrap-balance.html`, `text-wrap-pretty-clone.html`, and `box-decoration-clone.html` of
  `crates/gloria-ref/tests/chrome` compare 400 paragraphs each with Chrome. The end edges of an inline box that closes after a word must fit on the line of the word
  (`closing_edges`). A new kind of item of the inline content that is not
  text must tell the finder what it is (`Finder::boundary`, `Finder::atom`). The finder adds its bytes to the meter
  (`FINDER_BYTES_PER_CHAR`). A text control breaks its lines with the same algorithm and the same tailoring
  (`plain_breaks`, `input/text.rs`). The tests
  are `tests/linebreak_layout.rs`, the unit tests of the two modules, and `crates/gloria-ref/pages/linebreak.html`.
- The sizes of flex and grid items follow Chrome (`layout/flex.rs`, `layout/grid.rs`; `docs/browser-design.md`,
  section 6, "Flex layout" and "Grid layout", has the rules and the differences that stay). `layout_box` gets a
  `BoxHeight`: `Fixed` is a base for the percentages in the content, `Loose` is not. New code that gives a box a
  height must select one of the two on purpose. New code that finds the width or the height of a replaced element or
  of a box with `aspect-ratio` uses `LayoutCx::ratio`. `0%` is a percentage, not the length 0: in a container
  with an indefinite size it is `auto` or `content`. An absolutely positioned child of a flex container or of a grid
  has its static position from the alignment (`AbsPending::anchor`). After a change of this code, run
  `crates/gloria-ref/tests/flex_grid.rs`: it compares 297 cases with the rectangles of Chrome.
  To add a case, use `flex_grid.py` of that directory.
- Tables follow Chrome (`layout/table.rs`, `layout/table/`; `docs/browser-design.md`, section 6, "Table layout", has the rules
  and the differences that stay; tests: `table-*.html` of `crates/gloria-ref/tests/chrome`). A table and its captions are
  one box: code that needs the box with the border reads `TableBox::grid`. New code that reads the border of a cell or of a
  table reads the fragment, not the style, because a collapsed border is a half of another one. The bindings read it with
  `border` of `js/dom.js`. A row, a row group, and a column are parts (`BoxFrag::is_part`): the paint shows their
  backgrounds behind the cells, and the pointer does not hit them. A new paint property that a collapsed border reads must be
  in `ComputedStyle::same_layout`.
- `crates/gloria-ref/tests/chrome/` has small pages whose scripts write rectangles and computed values as text.
  `chrome_pages.rs` compares the text with the text of Chrome (`NAME.txt`, written by `chrome.py`). A new CSS feature
  gets a page there.
- The text properties are done: tab stops, `text-align-last`, `text-justify`, `hanging` and `each-line` of
  `text-indent`, `hyphenate-character`, `full-width`, `line-clamp` (`layout/clamp.rs`), and the thickness, the offset,
  the style, and the gaps of the decorations (`paint/decoration.rs`; `docs/browser-design.md`, section 6, "Inline
  layout", and section 7, "Text decorations"; tests: `crates/gloria/tests/text_props.rs`). The rare inherited properties
  are in the group `inherited.text` (`style/text.rs`). A tab is a unit of its own (`linebreak::TAB`), and its width
  comes from its place in the line: a new loop that adds the widths of units calls `tab_width`. The place of a
  character in a text fragment has `TextFrag::justify` and `TextFrag::spread`. `text-box-trim` is in `layout/trim.rs`:
  a new layout mode that stacks blocks gives its first and its last child the trim (`LayoutCx::trim_child`).
  `hanging-punctuation` is in `layout/inline/hanging.rs`: a new loop that breaks lines asks `hanging::end`.
- The font properties of CSS Fonts 4 are done (`style/font.rs`, `docs/browser-design.md`, section 6, "Font properties"; tests:
  `crates/gloria/tests/font_props.rs`, `crates/gloria-ref/pages/text.html`). They go to the host as `FontSettings`
  (`TextHost::font_with`), and only if one is not initial. `TextHost::font_abilities` says what the host reads, and
  `CSS.supports` follows it. Code that needs the font of a style calls `font::font_of`, never `TextHost::font`. The page applies
  `font-size-adjust` itself (`PageText::adjusted`): a new display list item with a font must be in `PageText::finish`.
- The viewport takes the `overflow` of the root element or of the body (`docs/browser-design.md`, section 6, "Overflow and
  scrolling"; tests: `viewport-overflow.html` of `crates/gloria-ref/tests/chrome`). `overflow_x` and `overflow_y` of a style are
  the computed values: code that asks what a box does reads `used_overflow`, `scrolls`, or `clips_overflow`.
- The scroll bars and the resize handle are parts of a box that the user drags (`paint/build/parts.rs`,
  `input/parts.rs`; `docs/browser-design.md`, section 6, "Overflow and scrolling"; tests: `crates/gloria/tests/ui_props.rs`).
  `find_parts` finds them in the paint order, also under a transform. `caret-color`, `scrollbar-color`, `scrollbar-gutter` (no
  effect: the bars take no space), `resize`, and `field-sizing` are done (`style/ui.rs`). The text of a text control scrolls
  with the scroll offset of its element: new code that reads the range of a fragment uses `paint::build::range_of`, and a
  native function that reads the offset of an element calls `Core::measure_text` first. A new place that paints a caret uses
  `ComputedStyle::caret_color`.
- The scroll bars with a style of the page (`::-webkit-scrollbar` and its parts with their states) are done
  (`crates/gloria/src/bars.rs`; `docs/browser-design.md`, section 6, "Overflow and scrolling"; tests:
  `crates/gloria/tests/scrollbar_parts.rs`). They take space: `BoxFrag::border` has it, so code that paints a border or a
  background reads `BoxFrag::own_border`. The styles of the parts have no slot (`bars::Look`). A new property that moves the scrollable overflow
  without a layout must set `bars_stale` in `Core::patch_styles`, as a transform does. `::details-content` has a slot and a
  box: code that needs the style that a node inherits asks `DomTree::details_content` first.
- Quirks mode is done as in Chrome (`crates/gloria/src/layout/quirks.rs`, `layout/inline/quirk.rs`, `css/quirks.rs`;
  `docs/browser-design.md`, section 6, "Quirks mode"; tests: `crates/gloria/tests/quirks.rs`, `quirks-*.html` of
  `crates/gloria-ref/tests/chrome`). A test whose subject is not the mode starts with `<!doctype html>`. A new vertical
  margin of a block in `css/ua.rs` uses the unit `__qem` if Chrome drops it at the start of the body. A new property that
  accepts a length without a unit goes into the lists of `css/quirks.rs`, not into its parser. New code of the layout
  that gives a percentage height a base asks `LayoutCx::base_through`, and code that must not read a base from an outer
  box asks `LayoutCx::real_base`. Code that runs before the first style update asks `js::has_quirks`, not `Core::has_quirks`.
- Subgrid is done for columns and rows (`crates/gloria/src/layout/grid.rs`; `docs/browser-design.md`, section 6,
  "Grid layout", has the rules and the limits). The grid that owns the tracks collects the contributions of the
  items of its subgrids (`column_spans`, `row_spans`), and it gives each subgrid its tracks before the layout
  (`LayoutCx::set_subgrid`). A new use of the tracks of a grid must read `AxisGeom`: `pos` has the areas of the items,
  and `raw` has the tracks for a subgrid. The tests are `tests/pages/grid-subgrid*.html` and
  `crates/gloria-ref/pages/subgrid.html`.
- `Range` is live (`crates/gloria/src/dom/ranges.rs`): the boundary points are host data, and the tree moves them. New code
  that changes the text of a node calls `DomTree::edit_text` with the `TextEdit`, and code that splits or joins text
  nodes calls `ranges::after_split` or `ranges::before_join`. Each document has its own list of ranges, and an adoption moves
  the ranges (`ranges::after_adopt`). Code that reads all ranges of a document uses `ranges::for_each`, which counts steps; a
  native function that changes the tree in a loop calls `ranges::count` first. `tests/ranges_review.rs` compares the ranges with
  a model of the DOM Standard: add a new operation that moves a boundary point to its `MODEL`.
- The Custom Highlight API is done (`crates/gloria/src/highlight.rs`, `js/highlight.js`; `docs/browser-design.md`, section 7,
  "The highlights of scripts"; tests: `crates/gloria/tests/highlights.rs`). A highlight has no style slot:
  `RuleSet::highlight` computes its style for the paint. New code that changes a style, a layout, or a range without
  a restyle or a layout calls `Core::highlights_changed`.
- Downloads are done: the `download` attribute, `Content-Disposition`, and the types that the page cannot show
  (`crates/gloria/src/download.rs`; `docs/browser-design.md`, section 12, "Downloads"; tests: `crates/gloria/tests/downloads.rs`).
  Each file goes through `Page::give_download`: it checks the sandbox and the limit. A name for the host comes only
  from `download::name_for`. A new field of the document that asks for a navigation goes into `page::Initiator`.
- `window.print()`, `beforeprint`, and `afterprint` are done (`Page::ask_print`, `begin_print`, `end_print`; `docs/browser-design.md`,
  section 12, "Printing"; tests: `crates/gloria/tests/print.rs`). A new thing that one action of the user permits a limited
  number of times has its count in `Page`, and each place that clears `Page::downloads` clears it.
- The Fullscreen API is done (`crates/gloria/src/fullscreen.rs`; `docs/browser-design.md`, section 12, "The Fullscreen API"; tests:
  `crates/gloria/tests/fullscreen.rs`). The host must support it (`Page::set_fullscreen_supported`). The state of a node
  is `TopKind::Fullscreen`: a new kind of the top layer must be in `ElementState::IN_TOP`. A new path that ends a document
  sets `Fullscreen::leave`. `fullscreen::enabled` is the one check of the `allow` attribute.
- The icons, the theme color, and the manifest URL of a page are done for the host (`Page::page_info`, `request_icon`;
  `crates/gloria/src/icons.rs`; `docs/browser-design.md`, section 12, "The icons and the theme color"; tests:
  `crates/gloria/tests/icons.rs`). Code that asks if a document has all its resources calls `Core::loads_done`.
- The text search of the host is done (`Page::find`; `crates/gloria/src/find.rs`; `docs/browser-design.md`, section 12, "The
  text search"; tests: `crates/gloria/tests/find.rs`). A new element that is one piece, or a new control that shows text, must
  be in `FrameFind::node`. A change of a text that a control shows without a layout must count in `DocumentData::shown_values`.
  `Page::reveal` shows the content of `hidden=until-found` and of a closed `details` element.
- The content of a page for a program that reads is done (`Page::shown_html`; `crates/gloria/src/shown.rs`;
  `docs/browser-design.md`, section 12, "The shown HTML"; tests: `crates/gloria/tests/shown.rs`). A new element that holds no
  text of the page must be in `SKIPPED`. The result never has the value of a control.
- `tests/host_review.rs` has the attack tests of an independent review of the search, the icons, the downloads, the full
  screen, and the print. Its random test mixes them with the touch input and the zoom: add a new function of the host to
  `take_step`, and a new feature of a page to the scripts of `step`.
- `::first-line` is done (`cascade::first_line`, `Builder::mark_first_line`, `layout/inline/first.rs`; `docs/browser-design.md`,
  sections 5 and 6, "The first line"; tests: `crates/gloria/tests/first_line.rs`, `first-line*.html` of
  `crates/gloria-ref/tests/chrome`). A paragraph with it has two sets of units. A new kind of unit that is not text must be
  the same in the two sets, because `first::resume` counts them, and a new unit that keeps the result of a layout goes into `first::Rest`.
  A new property that applies to the line goes into `first_line_takes`.
- Anchor positioning is done (`crates/gloria/src/style/anchor.rs`, `layout/anchor.rs`; `docs/browser-design.md`, section 6,
  "Anchor positioning"; tests: `crates/gloria/tests/anchor.rs`, `anchor*.html` of `crates/gloria-ref/tests/chrome`). A
  length of a style can have an `anchor()` function until the layout (`LP::has_anchor`): a new longhand that accepts one
  goes into `ComputedStyle::place_anchors`. Each positioned box goes through `LayoutCx::layout_abs_in`. A box moves with
  its anchor in `layout::sticky::update`, so a scroll makes no layout. The children of a box can have two parents
  (`tree::Kids`): change them only while the box tree is made.
- Multi-column layout is done (`crates/gloria/src/layout/multicol.rs`; `docs/browser-design.md`, section 6,
  "Multi-column layout", has the rules and the limits). The container lays out its content one time as a strip with
  the width of a column, finds the places where the strip can break (`collect`: atoms, slices, margins), puts the
  breaks (`Strip::fill`, `Strip::balance`), and cuts the fragment tree into the columns (`Cutter::cut`). The block
  layout and the inline layout do not know about columns. A new kind of box fragment is an atom until `breakable`
  names it. A place that a property does not want for a break is in a list of `Strip` (`avoid`, `nested`, `blocks`),
  and `Strip::judge` says how bad a break is. A block that breaks has more than one fragment for one node: the first has the role `block`, the others
  `block-part`. A box with `column-span: all` records its place in `LayoutCx::spanners`; a new path into a formatting
  context that does not go through `layout_box` must take that list away. The columns wrap into rows with
  `Wrapping`. A flex container, a grid, a table, a
  multi-column container, and a box with a transform or a filter do not break between columns. The first column
  is at the right for `direction: rtl`. The tests are `crates/gloria/tests/multicol.rs`,
  `tests/pages/multicol-*.html`, and `crates/gloria-ref/pages/multicol.html`.
- The gap decorations, `margin-trim`, `-webkit-mask-box-image`, and `-webkit-box-reflect` are done (`layout/gaps.rs`, `paint/build/gaps.rs`,
  `paint/build/reflect.rs`; `docs/browser-design.md`, section 6, "Gap decorations"; tests: `crates/gloria/tests/box_decorations.rs`). A
  layout mode with gaps gives its gaps and their pieces to the paint as one `Gaps`, and only if `GapRules::shows` is true. New code
  that paints a thing two times counts its items, as `MAX_REFLECTED` does.
- `initial-letter`, `text-autospace`, `baseline-source`, `ruby-overhang`, `text-decoration-inset`, and `@font-feature-values` are done
  (`InitialBox` in `style/text.rs`, `layout/inline/autospace.rs`, `insets.rs`, `css/feature_values.rs`; `docs/browser-design.md`, section 6; tests:
  `crates/gloria/tests/text_lines.rs`, `tests/font_props.rs`). A layout mode writes the last baseline of its box into `BoxFrag::end_baseline`.
- `caret-shape`, `caret-animation`, `reading-flow`, `overlay`, `color-interpolation`, and `-webkit-user-modify` are done (`docs/browser-design.md`,
  section 5, "Small properties"; tests: `crates/gloria/tests/small_props.rs`). A dialog or a popover that closes can stay in the top layer with the
  state `LEAVING`: code that closes one calls `toplayer::leave`, and code that reads `MODAL` or `POPOVER_OPEN` decides what this state means.
- The math functions of CSS Values 4 are done (`crates/gloria/src/css/math.rs`; `docs/browser-design.md`, section 5,
  "The math functions", has the rules and the limits; tests: `crates/gloria/tests/css_math.rs`). A new value parser
  reads a number, an integer, a percentage, a time, or an angle with the functions of `values.rs` (`parse_number_in`,
  `parse_integer`, `parse_percentage`, `parse_time`, `parse_angle`), never with `expect_number` of cssparser: these
  functions take a math function and move its result into the range. A new unit goes into `math::UNITS`. A `Ctx` is
  made with `Ctx::new`. `LP` can have limits, a step, or a formula: code that reads `px` and `percent` asks `LP::is_linear`
  first. A length owns its formula, so `LP` and `Size` are not `Copy`: never put a formula, or another value of a page, into a
  table of the thread. A new type with an `LP` in it implements `Scale` with `bytes`, and a new field with a length goes
  into the lists of `zoom.rs`: the zoom and the layout meter read them. A property without negative lengths uses
  `LP::resolve_positive`. `ex` and `cap` read the metrics of the font (`values::FontUnit`): code that applies declarations to
  a style with a new `Ctx` asks `take_font_read` after it.
- `@scope` is done (`cascade::ScopeRoots`; `docs/browser-design.md`, section 5, "Scoped rules"; tests:
  `crates/gloria/tests/css_scope.rs`). A selector in an `@scope` rule is parsed with `select::parse_scoped_selectors`
  and matches with a scope element (`Matcher::set_scope`). New code that matches the selector of a `Rule` goes through
  `Cx::add_matches`, which examines the scope. `selector()` in a condition of `@supports` reads `select::has_effect`:
  a new pseudo-class or pseudo-element that parses and has no effect must be false there.
- CSS nesting is done (`css/nest.rs`; `docs/browser-design.md`, section 5, "Nested rules"; tests:
  `crates/gloria/tests/css_nesting.rs`). A nested rule is a rule of the sheet in which each `&` is the list of its parent.
  A large parent list is `PseudoClass::Nested`, whose answers the matcher keeps: new code that reads the lists of a
  selector (`Component::Is`) reads this pseudo-class too. The specificity of a rule is `StyleRule::weights`, if it has
  one, not `Selector::specificity`.
- The functions in values are done: typed `attr()`, `if()`, `@function`, `random()`, `progress()`, `sibling-index()`, and
  `sibling-count()` (`crates/gloria/src/css/functions.rs`, `css/vars.rs`, `css/math.rs`; `docs/browser-design.md`, section 5,
  "Functions in values"; tests: `crates/gloria/tests/css_functions.rs`, `functions*.html` of `crates/gloria-ref/tests/chrome`). The
  data of an attribute has a mark in the text of a value, and it must not go into a URL: new code that gives a text of
  `var()` to a parser, to a script, or to a comparison uses `vars::substitute_for_parser` or `functions::without_marks`, and a new
  function with a URL in a string goes into `tainted_urls`. Code that parses a value for an element does it in `math::with_element`.
- Registered custom properties are done: `@property`, `CSS.registerProperty`, and their transitions and animations
  (`crates/gloria/src/css/registered.rs`, `css/custom.rs`; `docs/browser-design.md`, section 5, "Registered custom
  properties", has the rules and the limits; tests: `crates/gloria/tests/css_property.rs`). `ComputedStyle::custom` has the
  computed value as text. New code that resolves a custom property uses `custom::Customs`. The animator calculates the
  custom properties before the other properties: an effect on a custom property makes the style of the cascade again
  (`again` of `Animator::restyle`), and the property of a transition is an `animate::Name`.
- `tests/css_review2.rs` has the attack tests of a review of the formulas, the highlights, the anchors, `::first-line`, and the
  column breaks. `Core::update_layout` counts the new styles and the fragments as steps of the task: a new loop of the
  layout that does not make fragments needs its own count or a limit. A new value of the paint that belongs to one
  document goes into `frame_core!` of `page.rs`, not only into `Core`.
- `tests/css_review.rs` has the attack tests of an independent review of the container queries, the registered
  properties, the scopes, the math functions, and the rule objects. Its random test combines them with shadow trees,
  popovers, and dialogs: add a new feature of the cascade to its `RULES`. A native function that gives a text of a
  script to a parser of CSS calls `js::count_css`. A new length that the layout reads goes through `values::limit_px`.
- Container queries are done (`crates/gloria/src/css/container.rs`; `docs/browser-design.md`, section 5, "Container
  queries", has the loop of the styles and the layout, its limit, and the rules; tests:
  `crates/gloria/tests/container_queries.rs`). The cascade reads the sizes of the last layout, and `Core::update_pass`
  gives new styles to the elements that read a size that changed. New code of the cascade that reads the size of a
  container calls `container::note_read`, or the element keeps an old style. The size containment and the style
  containment of a container come from `ComputedStyle::containment`.
- The sizes with a keyword are done: `min-content`, `max-content`, `fit-content`, and `fit-content()` for the widths
  and `flex-basis`, `stretch` and `calc-size()` for each size property, and `interpolate-size` (`docs/browser-design.md`,
  section 6, "The content keywords of a size", and section 5, "The sizes with a keyword"; tests:
  `crates/gloria/tests/sizing_keywords.rs`, `tests/animation.rs`). `style::Size` has a variant for each form.
  New code that finds a width from `style.width` uses `LayoutCx::auto_or_specified_width` or
  `LayoutCx::keyword_width`; it does not read only `Size::Lp` and take each other value as `auto`. `Size::resolve`
  gives `None` for `stretch`: new code that reads a size with a containing block uses `LayoutCx::width_of` or
  `height_of`, and `Size::needs_base` says if a size reads the containing block. New code that
  gives a box the height of its content calls `LayoutCx::auto_height` one time: it applies `calc-size()` and the
  limits. `clamp_height` is for a height that is definite or that a container forced. New code that stretches a
  box with an `auto` size reads `Size::of_auto`. A calculation of `calc-size()` is `size * a + b`, so that two
  values interpolate; a new form must keep this or state how it interpolates.
- Vertical writing is done: `writing-mode` (with `sideways-rl` and `sideways-lr`), `text-orientation`, and
  `text-combine-upright: all` (`crates/gloria/src/writing/`, `layout/flip.rs`; `docs/browser-design.md`, section 6,
  "Vertical writing", has the rules and the limits). The layout of a formatting context works in the logical
  space of its writing mode: x is the inline axis and y is the block axis. `tree::modes` gives each box of a
  vertical formatting context a copy of its style with the physical properties in the places of the logical sides
  (`writing::logical_style`), and `flip::reframe` puts the fragments into the physical space after the layout.
  Thus the layout code has no case for a writing mode, and the code after the layout reads physical fragments
  with the styles of the cascade. A new property of `ComputedStyle` that names a physical side or a physical
  axis, and that the layout reads, must be in `logical_style`. A box with another writing mode than its
  formatting context is `BoxKind::Orthogonal` around the box (`LayoutCx::layout_orthogonal`). A new place that
  makes a text fragment gives it `flow` (`writing::text_flow`), and the host draws a text item by its `flow`
  (`docs/embedding.md`, section 3.2). Code that reads the places of lines (`editing::geom::Map`) works in the
  plane of the writing mode of the line (`Mode::plane_in`). The flow-relative properties map to physical
  longhands in the cascade (`Prop::physical`). The form controls are horizontal. `scripts/gen-vertical-tables.py`
  writes `writing/tables.rs` (Vertical_Orientation of Unicode 17.0.0) from the files of `scripts/get-ucd.sh`.
  The tests are `crates/gloria/tests/vertical.rs`, `tests/pages/vertical-*.html`, and
  `crates/gloria-ref/pages/vertical.html`.
- Ruby, emphasis marks, and `text-underline-position` are done (`docs/browser-design.md`, section 6, "Ruby and
  emphasis marks", has the rules and the limits). `layout/ruby.rs` puts each base and its annotations into a
  `BoxKind::RubyPair` when the box tree is made. The base is inline content of the line between the units `PairOpen`
  and `PairClose`, and an annotation is a block container with one line (`layout/inline/ruby.rs`). A new unit of the
  inline layout that has a width must be in `ruby::unit_width`, and a new loop over the units must not break in a
  pair. An emphasis mark is a text fragment without a node, a child of the fragment of its text
  (`layout/inline/emphasis.rs`): a new place that cuts or moves a text fragment must keep its children in place.
  Code that compares the places of lines (`editing::geom::Map`) reads `Line::base`, because the line of an annotation
  is in the line of its base. `unicode::in_category` of `gloria-js` gives the general category of a character.
  The tests are `crates/gloria/tests/ruby.rs`, `tests/pages/ruby-*.html`, `tests/pages/emphasis.html`, and
  `crates/gloria-ref/pages/ruby.html`.
- 3D transforms are done: `perspective`, `transform-style: preserve-3d`, `backface-visibility`, the functions of
  three dimensions, and their interpolation (`docs/browser-design.md`, section 7, "3D transforms"; `matrix.rs`,
  `paint/space.rs`; tests: `crates/gloria/tests/transforms_3d.rs`, `crates/gloria-ref/pages/transforms.html`). Only a
  matrix with a perspective makes the item `PushProjection`; each other transform is `PushTransform`. Planes that
  intersect are not cut. New code that follows the transforms of the ancestors uses `paint::build::Map`, and new code
  that reads a transform function matches the variants of three dimensions of `TransformOp` too.
- Masks, basic shapes, and `image-set()` are done (`docs/browser-design.md`, section 6, "Masks and shapes", has the
  rules and the limits; tests: `crates/gloria/tests/masks.rs`, `tests/shapes.rs`). A mask is the field `mask` of the
  group `PushEffect` (`Builder::group_mask`); the usual icon (`build::tints`) stays an image in the background color
  and needs no group. `shape.rs` has the shapes of `clip-path` and `shape-outside`, and `css/shape.rs` is their parser.
  New code that reads the image of a property matches `BgImage::used()` (the option of an `image-set()`), and
  `BgImage::url()` for a file. A new loop over the lines next to a float uses `FloatCtx::line_band`.
- `corner-shape`, `border-shape`, images in `shape-outside`, `object-view-box`, and each form of `offset-path` but `url()` are
  done (`paint/edge.rs`, `style/motion.rs`; `docs/browser-design.md`, section 6, "Masks and shapes", and section 7, "The
  motion path"; tests: `crates/gloria/tests/box_shapes.rs`). New code that paints or clips with `border_radii` asks `Edge::of`
  first. New code that calculates the transform of a box gives `transform_matrix` the boxes of `BoxFrag::around` or `Core::around`.
- Containment is done: `contain`, `content-visibility`, `contain-intrinsic-size`, `will-change`, and `overflow-clip-margin`
  (`docs/browser-design.md`, section 6, "Containment"; tests: `crates/gloria/tests/containment.rs`).
  `ComputedStyle::containment` is the one function that gives the containment of a box, and `LayoutCx::contained` gives
  the size in place of the content. New code that finds a size from the content reads `contained`, and it uses
  `LayoutBox::empty` if the box has one (a grid and a multi-column container). New code that asks
  for a scroll container uses `ComputedStyle::scrolls`; `clips_overflow` is true for `overflow: clip` too.
  `content-visibility: auto` never skips the content.
- `zoom` is done (`crates/gloria/src/zoom.rs`; `docs/browser-design.md`, section 5, "Zoom"; tests:
  `crates/gloria/tests/zoom.rs`). The lengths of a computed style have the zoom, so the layout and the paint do not
  know it. A new property with a length must be in `scale_lengths`. New code that gives a length of a style or of a
  box to a script divides it by `ComputedStyle::used_zoom`, and new code that uses a natural size multiplies it.
- Filters and blend modes: `filter`, `backdrop-filter`, `mix-blend-mode`, and `isolation` are done
  (`docs/browser-design.md`, section 6, "Filters and blend modes", has the rules and the limits). A stacking
  context with effects is one `DisplayItem::PushEffect` group with the filters, the backdrop, the blend mode, and the
  opacity; a stacking context that has a box with a blend mode is a group too (it isolates the blend mode).
  `crates/gloria/src/filter.rs` has the pixel operations in sRGB; the canvas and the reference backend use them.
  `url(#id)` is an SVG `filter` element (`paint::Filter::Svg`, `svg/filter.rs`). A box with a filter is the containing block of
  its `absolute` and `fixed` boxes (`LayoutCx::abs_container`). The tests are `crates/gloria/tests/filters.rs`
  and `crates/gloria-ref/pages/filters.html`.
- The rule objects of the CSSOM are done (`css/rule_text.rs`, `js/globals.js`; `docs/browser-design.md`, section 5, "The
  rule objects", has the rules and the limits; tests: `crates/gloria/tests/rule_objects.rs`). The state of a rule object
  is the text of its rule. A new kind of rule needs a case in the `AtRuleParser` of `rule_text.rs` and a class in
  `ruleClasses`; a member of it reads its parts with `asRule` and `rulePart`, and it changes them with `setRulePart`
  or `spliceRules`. The parser of the sheets (`css/sheet.rs`) and `rule_text.rs` must accept the same rules. A new
  pseudo-class of `select::PseudoClass` gets its text from its name in Rust (`select::kebab`).
- The sheet objects: `sheet` of a `style` element and of a `link` element, and `document.styleSheets` with both
  (`docs/browser-design.md`, section 5, "The sheet objects"; tests: `crates/gloria/tests/link_sheets.rs`). Rust decides
  if a document reads the rules of a file (`page::SheetFile`): a file of another origin needs a CORS check. A new
  member that gives a script something of a rule must go through `#open` of `CSSStyleSheet` in `js/globals.js`.
  The text of each rule of a changed sheet is in a list of Rust (`js/sheets.rs`) at the index of its rule object: a
  new operation that changes the rules goes through `#splice` or `ruleChanged` of `js/globals.js`. The slots of the
  sheets are used again (`Core::free_unused_slots`): a new place that keeps the number of a slot must be a root of that
  function (tests: `crates/gloria/tests/sheet_rules.rs`, the unit tests of `page.rs`). A `style` element has
  a number for its sheet (`dom::sheet_number`): `note` of `dom.rs` makes a new one for each change of the content. The
  changes of a script in a sheet, in its media queries, and in the sheets that it imports are one `dom::SheetEdit`.
- Border images are done (`crates/gloria/src/paint/border_image.rs`; `docs/browser-design.md`, section 7, "Border
  images"). The paint makes `Image` and `Gradient` items, with a limit for the number of tiles. The shorthand `border`
  resets `border-image`. The tests are `crates/gloria/tests/border_image.rs`.
- `background-clip: text` and `-webkit-text-fill-color` are done (`crates/gloria/src/paint/text_clip.rs`;
  `docs/browser-design.md`, section 7, "Text as a clip"). The clip is a `PushClipPolygon` item with the outlines of
  `TextHost::outline`; a host without outlines gets the text in one color. `Builder::text_shape` collects the text and has
  a limit for its work. The color of the glyphs is `ComputedStyle::glyph_color`, not `color`: a new place that draws
  text must use it. The tests are `crates/gloria/tests/text_clip.rs`.
- Style is incremental (`crates/gloria/src/css/invalidate.rs`; `docs/browser-design.md`, section 5, "The incremental
  update"). The DOM tree records its changes (`dom::Change`), and the cascade runs for the elements that a change can
  reach. Layout does not run when only paint properties changed (`ComputedStyle::same_layout`,
  `tree::patch_styles`). Layout is full when it runs, and the dirty region is the full viewport. Layout keeps the
  intrinsic widths of the boxes that did not change (`layout/kept.rs`; `docs/browser-design.md`, section 6, "The intrinsic
  widths between passes"): a new input of an intrinsic width that is not in the boxes below the element must be in
  `LayoutCx::context`, clear the table (`Core::clear_kept`), or set `LayoutBox::outside` or `LayoutCx::unkept`.
  The page keeps the box tree and builds again only the boxes of the changed elements (`tree::update`;
  `docs/browser-design.md`, section 6, "The box tree between passes"). A new input of the builder that is not the
  element, its style, or its subtree must give `tree::targets` the element that reads it (as for `::first-letter`), make
  `Boxes::can_update` false, or call `Core::clear_kept`. A box that the builder makes for an element and that has no node
  of that element must make `same_place` false (as for the parts of an inline box). An element whose box reads or
  changes the boxes of its children goes into `reuses_children`. New styles without a layout pass go into the fragment tree only
  through `Core::patch_styles`. `Animator::tick` runs in a meter and stops when `meter::over()` is true: a new place
  of the animator that writes a style slot outside of a pass of the cascade must run in a meter too.
  A new property of `ComputedStyle` counts as a layout property until it is in the list of `same_layout`.
  A new value of a text control without `field-sizing: content` lays out only the content of the control
  (`Core::relayout_controls`), so the size and the baselines of such a control must not come from its value.
  A pass for all elements after known changes (`:has()`, for example) is a partial pass from the root element, so it
  keeps the fragment tree if no style changed in a layout property (`keep` in `Core::update_pass`).
  A new property that most elements do not set goes into a group of the style (`InheritedStyle`, `RareStyle`,
  `RarerStyle` in `style.rs`; `docs/browser-design.md`, section 5, "The groups of a style"), not into `ComputedStyle`:
  each element, text box, and anonymous box makes a style, and the test `a_style_is_small` has a limit for the size.
  A new place that changes the tree calls `note` in `dom.rs` with a `Change`; `touch` asks for all styles.
  A child that comes or goes gives new styles only to the siblings that a run of sibling combinators or the key of a
  structural pseudo-class reaches, and only to the controls and forms whose form owner can change
  (`docs/browser-design.md`, section 5, "The runs of sibling combinators", "The form owners"; tests:
  `crates/gloria/tests/tree_invalidation.rs`). A new value of the cascade that reads the place of an element among its
  siblings (as the first `body` of the root element does) must give new styles in `Invalidation::children`.
  The descendants of an element with `display: none` have no style: a new reader of a style must handle an element
  without a style (a reader for a script calls `Core::style_of`; `docs/browser-design.md`, section 5).
  A change that an argument of `:has()` reads gives new styles only to the anchors that it reaches: the matcher marks
  each element on which it evaluates `:has()` (`ElementData::has_anchor`), and `HasFeatures` walks from the change
  to the marked ancestors and siblings (tests: `crates/gloria/tests/has_invalidation.rs`).
  `Page::check_incremental` compares the state of the page with an update from nothing, and
  `crates/gloria/tests/incremental.rs` calls it after random changes. The page keeps the map of the boxes of
  `Page::boxes` for one layout, one set of scroll offsets, and the transforms (`Core::boxes_key`; `Core::patch_styles`
  forgets it), and the lists of controls and of `iframe` elements for one structure of the tree (`page::ElementList`).
  New code that changes the fragments without a layout forgets `boxes_memo`. A new property of paint that the layout
  reads in one place only (as the columns read a transform) needs a check like `layout::transform_in_columns`. New code
  of the paint that finds an element by its id goes through `svg::inline::Store::ids`: a new id asks for a paint only then
  (`Core::paint_ids`). The times are in `docs/performance.md`
  (`cargo run --release -p gloria-ref --example update_time`).
- Web fonts: the page loads the font file of an `@font-face` rule when text uses the face, and it gives the bytes to
  the host (`crates/gloria/src/font.rs`, `css/font_face.rs`; `TextHost::font_formats`, `add_font`, `remove_font`;
  `docs/browser-design.md`, section 6, "Web fonts", has the rules and the limits). The engine reads no font file.
  A font belongs to one document: `PageText` puts its id only into the queries of that document. The reference
  backend reads TrueType, OpenType, and WOFF 1 (`crates/gloria-ref/src/woff.rs`). The page decodes WOFF 2 itself
  (`woff2.rs`, with the Brotli decompressor `brotli.rs`; both are code of this repository) and gives the host the
  font file. `gloria::brotli::decompress` is public: a host can decode `Content-Encoding: br` with it. `local()` is
  not implemented. The CSS Font Loading API (`FontFace`, `document.fonts`, `FontFaceSetLoadEvent`) is in `js/fonts.js`
  and `js/fonts.rs`: a face of a script is a face of `font::FontSet` with a number (`FaceId`), and a face that a
  script adds to `document.fonts` takes part in the font matching as the face of a rule does. Rust calls
  `hooks.fontsUpdate` at the next `pump` after a change of a face (`Core::fonts_changed`). The data of a face of a
  script counts in the Blob budget. A worker has the API too (`self.fonts`): its font set has the faces of its
  scripts for the text of its canvases, and `Page::worker_fonts` calls `hooks.fontsUpdate` in a task of the worker. `crates/gloria-ref/pages/blocks.ttf` is a font of this
  repository; `crates/gloria-ref/tests/web_fonts.rs` makes its bytes. The tests are that file, `crates/gloria/tests/fonts.rs`, and `crates/gloria/tests/font_loading.rs`.
- Images: `crates/gloria/src/image.rs` decodes PNG, JPEG, and BMP with `zune-png`, `zune-jpeg`, and `zune-bmp`, and
  GIF with its own decoder. AVIF is not decoded: no `zune-*` crate does it.
  ICO has a decoder of this repository (`ico.rs`).
  Animated GIF, WebP, and APNG images show their frames: `Pictures` keeps the file and the frame that shows, and
  `Pictures::tick` decodes the next frame (`animated.rs`; `docs/browser-design.md`, section 6, "Animated images"; tests:
  `crates/gloria/tests/animated_images.rs`).
  WebP has a decoder of this repository (`webp.rs` and `webp/`: lossy, lossless, the alpha plane, and the frames
  of an animation; `docs/browser-design.md`, section 6, "Images", has the limits for input that is not
  trusted). A lossy picture has the same pixels as `dwebp -nodither` gives. The test files of
  `crates/gloria/tests/webp/` come from `make.py` of that directory (it needs `cwebp`, `dwebp`, and `webpmux`);
  the tests are `crates/gloria/tests/webp.rs`. The requests of the page name `image/webp` in `Accept`.
  `srcset.rs` selects the source of an `img` (`srcset`, `sizes`, `picture`); the page loads only that source
  (`Core::element_source`). An `img` or an `iframe` with `loading="lazy"` loads when its box is within 1250 px of the
  viewport (`lazy.rs`; `docs/browser-design.md`, section 6, "Images"; tests: `tests/lazy_loading.rs`): a new place that
  loads the source of an `img` asks `Core::lazy_waits` first. `docs/browser-design.md`, section 6, "Images", has the rules for the box of an image that
  failed. The tests are `crates/gloria/tests/images.rs` and `crates/gloria-ref/pages/images.html`.
  A `video` shows its `poster` with `object-fit` until the first play (`crates/gloria/tests/poster.rs`).
  `crates/gloria-ref/pages/widgets.html` has the gauges, the legends, the border images, the text clips, and the posters.
- The media elements are done (`crates/gloria/src/media.rs`, `media/`, `input/media.rs`, `js/media.js`, `js/media.rs`; `docs/browser-design.md`,
  section 6, "Media elements", has the rules, the limits, and what is not implemented; `docs/embedding.md`, section 3.9; tests:
  `crates/gloria/tests/media.rs`, `media_tracks.rs`, `media_controls.rs`). `gloria` decodes nothing: the host gives `MediaHost`
  (`Page::set_media_host`), and the page makes the requests. The state of an element is in its node. The tree leaves a note
  (`media::noted`), and `media::flush` does its work: a new native function that reads the state calls `flush` first. An event goes
  into the queue of the element (`media::Task`), never directly to a listener. An element must be in `DocMedia.active` while
  something can happen to it, and it must not be there while it rests. A number of the host goes through the checks of
  `media/stage.rs`. `tests/media_review.rs` has the attack tests: each event with each change of the document.
  `tests/media_review2.rs` has the attack tests of a second review; its random test has a host that gives random values: add a new
  action of a script to `STEPS`. The loop that makes room for new bytes must not forget the part that it puts (`spare`). The test host is
  `tests/media_host/mod.rs`, and `gloria-ref` has `media::RawMedia`.
- Streams and compression: `js/streams.js` has the Streams Standard (`ReadableStream`, `WritableStream`,
  `TransformStream`, pipes, tee, the queuing strategies, `TextEncoderStream`, `TextDecoderStream`) and the readable
  byte streams (`type: 'bytes'`, `ReadableByteStreamController`, `ReadableStreamBYOBReader`,
  `ReadableStreamBYOBRequest`, `autoAllocateChunkSize`, the tee of a byte stream; tests: `tests/byte_streams.rs`).
  A byte stream takes the buffer of each view that it gets (TransferArrayBuffer); a binding reads a view of a script
  with `viewArg` (`S.viewParts`). `Blob.stream()` and the `body` of a response are byte streams of `Uint8Array`
  chunks, and `new Response(stream)` reads a stream; the body of a `fetch`
  response is a byte stream that gives the parts that the network sends, when a reader wants one (`$.netPull`,
  `fromParts`; tests: `tests/net_body_parts.rs`), and an asynchronous `XMLHttpRequest` gives a `progress` event for
  each part. `S.streams` has the functions that `net.js` and
  `compression.js` use. `crates/gloria/src/deflate.rs` is DEFLATE with the containers of zlib and gzip (a
  compressor and a decompressor for data in parts; code of this repository); `CompressionStream`,
  `DecompressionStream` (`js/compression.js`, `js/compression.rs`), and the PNG writer of a canvas use it.
  The formats are `deflate`, `deflate-raw`, and `gzip`. The decompressor makes at most 64 KiB in one call, and the
  stream makes a part only when its readable side wants a chunk; the work counts as steps of the task, and the
  states of the streams of a page hold at most 64 MiB. `docs/browser-design.md`, section 6, "DEFLATE and the
  compression streams", has the rules; the table of the Streams Standard is in section 12. The tests are
  `crates/gloria/tests/streams.rs`, `tests/compression.rs`, and the unit tests of `deflate.rs`. A change of the
  compressor changes the fixtures of `tests/compression.rs`: check the new streams with a reference tool
  (`cargo run --release -p gloria --example deflate_tool`).
- SVG: the engine draws SVG itself into an RGBA image (`crates/gloria/src/svg/`; `docs/browser-design.md`, section 6,
  "SVG"). An SVG file is an image in each place for an image, and an `svg` element of a document is a replaced box
  whose children get their styles from the cascade of the page. An `svg` element with only a `viewBox` has the sizes of
  Chrome, not the sizes of CSS Sizing 3, section 5.1 (`LayoutCx::ratio_only`). The display list has no item for SVG.
  The cascade of the page gives the styles of a file too, in a document of its own without scripts (`svg/sheet.rs`;
  the design, "The styles of a file"; tests: `tests/svg_css.rs`). Its work has a limit: a new loop of the cascade over
  rules, declarations, or text calls `select::use_steps`. A file with `@keyframes` has an `Animator` of its own in its
  look (`sheet::Styler`), and only a paint that shows the file moves it.
  The outlines of the elements are in `svg/outline.rs`. The copy of a `use` element has no nodes: the hit test and
  `svg::inline::Copies` find its links, and the page gives the link to its own `click` event (`DocumentData::copied_link`).
  `svg::inline::Store` keeps the drawings of a page by source and size, and it frees the ones that the display list
  does not show. The text of SVG (`svg/text.rs`) has the outlines of `TextHost::outline`; an SVG file gets the fonts
  of the host only (`PageText::plain`). Patterns, markers, and `image` are in `svg/server.rs` and `svg/marker.rs`; a
  file has pictures only from `data:` URLs (`Document::read_pictures`), and an `svg` element has the loaded images of
  the page. A new reference by id goes through `Renderer::enter`, a new buffer through `Renderer::new_layer`, and a
  new loop over pixels takes its work from `Renderer::work`. The `filter` element is in `svg/filter.rs`: a new
  primitive needs a variant of `Op` with its cost and, if it reads other pixels, its reach. `mask`, `clip-path`, and
  `filter` of an HTML box that name an element go through `Store::cover` and `Store::filter`. The interfaces of the
  SVG elements are in `js/svg.js`: the attribute is the state, and each object reads it. The geometry for scripts and
  the hit test of the shapes are in `svg/geometry.rs` (tests: `crates/gloria/tests/svg_dom.rs`): a new function there
  counts its work in `Geometry::steps`. `Core::hit_path` gives the shape after the boxes. The animations of SVG (SMIL) are in
  `svg/smil/` (tests: `crates/gloria/tests/svg_animation.rs`): a `Timeline` gives a copy of the document for each paint, and
  `Store::wake` tells the page when the next picture is there. The
  transform properties of CSS go through `Renderer::transform_of`. An SVG image
  starts no request and runs no script. The limits for input that is not trusted are in the design, and
  `stack_probe.rs` has the cases `svg-*`. The tests are `crates/gloria/tests/svg.rs` and `crates/gloria-ref/pages/svg.html`.
  New code of the renderer that reads an element calls `Renderer::visit` or `Renderer::read`, and a new kind of drawing
  adds its work to `Store::load` (the design, "The work of a page"): above the limit a drawing waits. A document that the
  store keeps owns a `Charge` of the layout limit. An `a` element of SVG is a link: `navigate::link_href` is the one
  function that decides if an element is a link (tests: `tests/svg_links.rs`). An element of a drawing has no box: code
  that asks if an element shows or where it is uses `svg::inline::rendered` and `Core::svg_rect`. `tests/svg_review.rs`
  has the attack tests of an independent review: add a new element or attribute to the lists of its random test.
- Canvas: `HTMLCanvasElement` and `CanvasRenderingContext2D` are done (`crates/gloria/src/canvas/`, `js/canvas.rs`,
  `js/canvas.js`; `docs/browser-design.md`, section 6, "Canvas"). The context draws into an RGBA bitmap with the
  rasterizer of SVG. The bitmap is an `Image` item of the display list whose id changes with each draw; a draw asks
  for paint only. A context makes its bitmap at the first draw. The text of a canvas needs `TextHost::outline`
  (default: `None`, and the text does not show); a wrapper of a `TextHost` must forward it.
  `js::canvas::picture` is the one function that gives the pixels of an image source, with the origin-clean flag:
  a new image source must go through it, and it needs an attack test in `tests/canvas_security.rs`.
  `canvas::FileFormat` writes the file of a canvas: PNG (`canvas/png.rs`) and JPEG (`canvas/jpeg.rs`, code of this repository).
  A new function that draws must call `done` (it tells the page that the bitmap changed, writes the warnings, and
  gives the work of the draw to the task as steps). A new loop over pixels counts its work in `Context::work`
  (`canvas::paint::Work`; the costs are in the design, "The work of a draw").
  The canvases of the documents whose origin is not the origin of the page hold at most one half of the memory
  limit (`budget::Budget`, `frames::foreign_document`; tests: `tests/canvas_frames.rs`).
  The limits are in the design (`tests/canvas_limits.rs`). A new value of a script that a drawing state keeps needs a limit
  for its text, an `Rc` (`save()` copies the state), and a `Charge` of the canvas budget, as the font has (`Context::set_font`). WebGL is not implemented. `ctx.filter` draws the shape into a buffer and applies `filter::apply` (the design, "Canvas",
  "The filter"). The tests are `crates/gloria/tests/canvas_*.rs` and `crates/gloria-ref/pages/canvas.html`.
  `tests/canvas_review.rs` has the attack tests of an independent review.
  `OffscreenCanvas`, `OffscreenCanvasRenderingContext2D`, `ImageBitmap`, `createImageBitmap`,
  `ImageBitmapRenderingContext`, and `transferControlToOffscreen` are done in documents and in workers
  (`canvas/bitmap.rs`, `js/offscreen.rs`, `js/canvas.js`; the design, "Canvas", "`OffscreenCanvas` and
  `ImageBitmap`", "The placeholder", "Messages"; tests: `tests/canvas_bitmap.rs`, `tests/canvas_offscreen.rs`,
  `tests/worker_canvas.rs`, `crates/gloria-ref/pages/offscreen.html`). The two interfaces of the 2D context have
  one list of native functions and one list of functions of `canvas.js`: add a member to both lists, never to
  one interface. A context of an `OffscreenCanvas` has no element: a function that reads the style of the
  canvas must work without a node (`length_context`). Each bitmap, each output bitmap, and each frame of a
  placeholder owns a `Charge` of the canvas budget. A placeholder gets its frame at the end of a whole task
  (`Core::commit_surfaces`): a new place that changes the pixels of a canvas with a placeholder must offer them
  (`Surface::offer`) and put the surface into `Core::surface_offers`. A bitmap that is not origin-clean does not
  go into a message: a new path that gives the pixels of a bitmap to a message, to another heap, or to a text
  must call `sendable` of `offscreen.rs`. An `OffscreenCanvas` goes to another heap as a record of the page
  (`worker::Hub::surfaces`); its number in a message is not a fact (`Hub::accept`, `Hub::surface_arrive`).
- The acceptance run uses saved web pages (`docs/acceptance.md`). `scripts/save-page.py` saves a page and its files into
  `acceptance-pages/` (git ignores it; do not commit a downloaded file). `gloria-ref --replay DIR` loads a saved page
  under its URL without the network (`ReplayNetwork`). `scripts/acceptance.py run` loads each page of
  `scripts/acceptance-pages.tsv` at two widths and writes the results. The saver sends only GET requests; the replay
  answers a POST request only if the manifest has its URL.
  `gloria-ref --eval SCRIPT` prints the result of a script after the load: use it to read rectangles and styles of a
  saved page. A regression page for a layout defect is a small page in `crates/gloria/tests/pages/` with its dump;
  never copy content of a saved page.
- `docs/embedding.md` is the embedding guide. It quotes `crates/gloria-ref/examples/minimal_host.rs`, and the test
  `crates/gloria-ref/tests/embedding_doc.rs` compares the two. Change them together.

How the work is organized: a new built-in is one new file in `crates/gloria-js/src/builtins/`. It keeps its
prototypes in `vm.realm.intrinsics`. It adds `ObjectKind` variants in `heap.rs`. An exotic object adds one dispatch
line at the top of each object operation in `ops.rs`.
