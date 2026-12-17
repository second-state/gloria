# Gloria: the decisions

This page records the decisions that are final. Do not discuss them again without a new reason.
The design of the JavaScript engine is in [js-engine-design.md](js-engine-design.md).

## 1. What Gloria is

- Gloria is a web browser engine in Rust. It is small. It will have a JIT.
- Gloria is a library. It does not depend on the UI toolkit of a host.
- The first use is the login page of a Wi-Fi network (a captive portal) on a device.
- The repository will be open source. The license is `MIT OR Apache-2.0`, the same as most of the third-party crates below.

## 2. Third-party crates

Gloria uses only these third-party crates:

| Crate | Use |
|---|---|
| html5ever | HTML parser |
| cssparser | CSS tokenizer and parser |
| selectors | CSS selector matching |
| wasmtime | Not in use now. Its Cranelift is the code generator of the baseline JIT, if the JIT comes (section 4). |
| zune-* | Image decoders |
| cosmic-text | Text shaping and layout. Only the reference backend uses it. |
| tiny-skia | Rasterizer. Only the reference backend uses it. |

- The interpreter for WebAssembly is part of `gloria-js` (`docs/js-engine-design.md`, section 5c). wasmtime does not run WebAssembly
  here, because it keeps a linear memory in a store of its own: an `ArrayBuffer` with the same bytes needs `unsafe` code or a copy at
  each call. Also, the collector of Gloria does not see an `externref` in that store.
- Crates that contain only data tables are an exception, for example `encoding_rs` and the Unicode tables.
- The `gloria` and `gloria-js` crates do not depend on cosmic-text or tiny-skia.
- Gloria does not use Boa, Stylo, taffy, blitz-dom, or regress.
- The test runner does not add third-party crates.

## 3. The JavaScript engine

- The engine is written for Gloria. This includes the regular expression engine.
- The engine is an independent crate (`gloria-js`). It does not depend on the browser.
- The engine does not implement `Intl`.
- The target is 90 % of Test262. `intl402` is not included in this number.

## 4. The JIT

- The JIT is a baseline JIT. It uses Cranelift.
- The JIT is not in work. The owner decided on 2026-12-11: do it later, or not at all. The rules below stay for that time.
- The JIT is the last step. The interpreter comes first.
- The embedder runs Gloria in a program of its own. That program must bring its own copy of Cranelift for a JIT.
- The JIT has a switch. The default is off. The interpreter must be complete and correct without the JIT.
  - The switch is a Cargo feature. It is a compile-time switch. There is no run-time switch.
    Without the feature, the JIT and Cranelift are not in the build. A device that does not use the JIT does not pay for the code size.
    With the feature, the engine uses the JIT.
  - The Test262 runner runs the suite on two builds: without the feature and with the feature. The two results must be the same.
- Reason: the first use is a short page with little JavaScript. A baseline JIT helps only code that runs many times.
  It costs code size, memory for machine code, and compile time. Some devices do not permit memory that is writable and executable.
  Measure on the device before the default changes.
- The layout of the data in the interpreter must be correct for the JIT: values, shapes, inline caches, registers.

## 5. One GC

- There is only one GC.
- The nodes of the DOM tree and the JavaScript objects are in the same heap.
- The host puts its objects into the heap through an interface. The GC scans them through this interface.
- Thus a cycle between a node and an event handler needs no reference counts and no second heap.

## 6. Host interfaces

Gloria defines five interfaces. The host implements them.

| Interface | What the host supplies |
|---|---|
| Text | Font selection, text measurement, glyphs |
| Paint | A target that Gloria draws to |
| Network | Requests and responses |
| Clock | Time and timers |
| Locale data | The data for `Intl` and for named time zones: number and date patterns, plural rules, calendars, time zone rules |

- Gloria comes with a reference backend. The reference backend implements the text and paint interfaces with cosmic-text and tiny-skia.
- The reference backend paints a page to an image. Use it to look at pages and to compare images on a development machine.
- The interfaces are not written yet. They belong to the layout work, not to the JavaScript engine.
- Locale data is an interface of the JavaScript engine. The engine has the algorithms of ECMA-402. It has no locale data.
  The engine asks the host for the data of a locale or of a time zone. A device gives only the locales that it needs
  (the first device: English and Chinese). The Test262 runner gives the data for all locales that the tests use.
  Without data for a locale, the engine uses the next locale of the fallback chain. It does not give a wrong result.

## 7. Open items

- The date on which the repository becomes public. The owner decides it, after the development work is done.
