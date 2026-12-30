# The speed of gloria-js

This page records the benchmark programs, how to run them, and the measured times.
Copy the numbers from the output of the runner. Do not estimate them.

The last three sections, "The update of a page after a small change", "The Brotli decompressor and the WOFF2
decoder", and "The WebP decoder", are about the browser half (`crates/gloria`).

## The benchmark programs

The programs are in `benches/js`. They are written for Gloria. They are not copies of other benchmark suites.
Each program is a script. Its last expression is a checksum.

| Program | What it measures |
|---|---|
| `prop-access` | Own data properties, and properties on a prototype chain |
| `method-calls` | Methods on a prototype; one call site with one shape and one with three shapes |
| `closures` | Variables in boxes, functions that return functions |
| `array-dense` | Loops over dense arrays with an integer index |
| `array-push-pop` | `push`, `pop`, `map`, `filter`, `reduce`, `forEach`, `indexOf`, `slice`, `concat` |
| `array-sort` | `sort` with and without a comparison function |
| `string-concat` | A long string that grows by `+=`, short strings, template literals |
| `string-charcode` | `charCodeAt`, `s[i]`, `length`, `String.fromCharCode` |
| `string-split-join` | `split`, `join`, and the common string methods |
| `num-int` | A sieve, Collatz sequences, bit operations |
| `num-double` | A Mandelbrot set, `Math.sqrt`, `Math.sin` |
| `alloc` | Object literals, a binary tree, a linked list |
| `classes` | Three levels of inheritance, `super`, getters, static methods, private fields |
| `try-catch` | A `try` that does not throw, a throw through three calls, `finally` |
| `generators` | Generators, `yield*`, `for`-`of`, spread, destructuring |
| `regexp` | `test`, `exec`, `replace`, `split`, `matchAll` |
| `json` | `JSON.stringify` and `JSON.parse` of a tree |
| `map-set` | `Map` and `Set` with integer, string, and object keys |
| `fib` | Recursive calls |
| `build-string` | The `buildString` helper of Test262 (`harness/regExpUtils.js`): 1.1 million code points |
| `mixed-nbody` | The motion of five bodies: double arithmetic on properties |
| `mixed-raytrace` | A ray tracer: many small objects and short methods |
| `mixed-scheduler` | A task scheduler in the style of the Richards benchmark |
| `mixed-constraints` | A constraint solver in the style of the DeltaBlue benchmark |
| `mixed-tokenizer` | A tokenizer, a parser, and an evaluator for expressions |

## How to run

```sh
cargo run --release -p gloria-js --example bench -- --runs 5 --node
```

- The runner is `crates/gloria-js/examples/bench.rs`. It uses no third-party crate.
- One run is one new engine. The time includes the parser and the compiler. The table shows the best run.
- `--node` also runs each program in Node.js, one process for each run (`benches/node-runner.js`).
  `node --jitless` is the Ignition interpreter of V8 without a JIT. It is the reference for an interpreter.
  The runner fails if a checksum is different from the checksum of Node.js.
- A name on the command line selects the programs whose file name contains it.
- Other work on the machine changes the times. Compare the best run with the worst run before you trust a number.

## Baseline: before the performance work

2026-12-11, commit `710936f`. Apple M2 Ultra, rustc 1.98.0, Node.js 24.13.0. Five runs.
Other agents used the machine at the same time. Between two sets of runs, the times of Node.js changed
by up to 50 % for some programs (`array-sort`, `json`). The times of Gloria changed by less than 10 %.

| Program | Gloria (ms) | Worst run (ms) | Node.js `--jitless` (ms) | Gloria / `--jitless` | Node.js with the JIT (ms) |
|---|---:|---:|---:|---:|---:|
| alloc | 170.5 | 172.3 | 58.1 | 2.94 | 7.7 |
| array-dense | 89.4 | 91.9 | 39.5 | 2.26 | 5.9 |
| array-push-pop | 94.4 | 97.5 | 19.6 | 4.81 | 11.7 |
| array-sort | 104.5 | 106.5 | 96.1 | 1.09 | 29.2 |
| build-string | 149.7 | 172.5 | 43.0 | 3.48 | 13.9 |
| classes | 81.5 | 85.8 | 34.6 | 2.36 | 5.4 |
| closures | 105.0 | 107.3 | 49.4 | 2.13 | 6.4 |
| fib | 60.1 | 61.4 | 21.8 | 2.75 | 2.8 |
| generators | 87.3 | 90.5 | 33.2 | 2.63 | 9.8 |
| json | 88.6 | 93.4 | 52.0 | 1.71 | 20.9 |
| map-set | 122.8 | 132.4 | 52.8 | 2.32 | 25.3 |
| method-calls | 101.5 | 104.8 | 43.8 | 2.32 | 2.4 |
| mixed-constraints | 325.5 | 339.5 | 85.3 | 3.82 | 9.4 |
| mixed-nbody | 196.9 | 205.8 | 91.4 | 2.16 | 4.5 |
| mixed-raytrace | 126.4 | 131.6 | 36.3 | 3.48 | 6.1 |
| mixed-scheduler | 848.4 | 1101.7 | 160.2 | 5.30 | 14.2 |
| mixed-tokenizer | 225.0 | 230.1 | 66.9 | 3.36 | 8.6 |
| num-double | 77.4 | 79.6 | 30.3 | 2.55 | 7.1 |
| num-int | 163.2 | 165.6 | 59.4 | 2.75 | 13.6 |
| prop-access | 127.5 | 129.5 | 26.8 | 4.76 | 2.0 |
| regexp | 425.0 | 500.7 | 24.5 | 17.31 | 14.6 |
| string-charcode | 104.9 | 129.3 | 25.6 | 4.09 | 9.6 |
| string-concat | 1075.8 | 1134.6 | 18.0 | 59.82 | 15.2 |
| string-split-join | 95.5 | 108.2 | 15.6 | 6.12 | 16.2 |
| try-catch | 74.2 | 86.0 | 48.7 | 1.52 | 68.6 |

Geometric mean of Gloria / `--jitless`: 3.45

The full Test262 run (49083 tests, 24 threads) takes 22.3 s.

## After the first performance work

2026-12-11, commit `eeb23fc`. The same machine, five runs.

| Program | Gloria (ms) | Worst run (ms) | Node.js `--jitless` (ms) | Gloria / `--jitless` | Node.js with the JIT (ms) |
|---|---:|---:|---:|---:|---:|
| alloc | 72.5 | 73.7 | 35.5 | 2.04 | 7.6 |
| array-dense | 43.8 | 44.1 | 33.0 | 1.33 | 5.9 |
| array-push-pop | 34.3 | 35.6 | 19.1 | 1.80 | 12.1 |
| array-sort | 75.5 | 76.4 | 62.6 | 1.21 | 29.2 |
| build-string | 35.3 | 36.2 | 36.0 | 0.98 | 13.6 |
| classes | 53.9 | 55.4 | 27.3 | 1.97 | 5.1 |
| closures | 78.6 | 81.4 | 48.5 | 1.62 | 6.3 |
| fib | 31.9 | 32.2 | 21.3 | 1.50 | 2.7 |
| generators | 66.5 | 66.8 | 27.6 | 2.41 | 9.5 |
| json | 74.5 | 75.2 | 22.5 | 3.31 | 20.3 |
| map-set | 71.0 | 72.9 | 41.2 | 1.72 | 25.9 |
| method-calls | 58.6 | 59.7 | 42.4 | 1.38 | 2.4 |
| mixed-constraints | 151.9 | 153.5 | 78.1 | 1.95 | 8.9 |
| mixed-nbody | 90.8 | 92.3 | 85.5 | 1.06 | 4.3 |
| mixed-raytrace | 51.9 | 52.7 | 31.4 | 1.65 | 6.0 |
| mixed-scheduler | 268.5 | 273.2 | 156.6 | 1.71 | 13.5 |
| mixed-tokenizer | 117.5 | 123.0 | 59.4 | 1.98 | 8.2 |
| num-double | 34.7 | 35.0 | 29.4 | 1.18 | 3.8 |
| num-int | 67.7 | 68.0 | 51.6 | 1.31 | 7.7 |
| prop-access | 41.4 | 42.1 | 26.2 | 1.58 | 1.5 |
| regexp | 139.4 | 143.3 | 25.0 | 5.58 | 9.3 |
| string-charcode | 48.8 | 52.1 | 25.5 | 1.92 | 6.4 |
| string-concat | 44.7 | 49.4 | 17.3 | 2.59 | 8.2 |
| string-split-join | 24.0 | 25.5 | 15.7 | 1.53 | 15.6 |
| try-catch | 28.1 | 28.8 | 47.9 | 0.59 | 59.7 |

Geometric mean of Gloria / `--jitless`: 1.67

The geometric mean was 3.45. The full Test262 run takes 13.5 s (before: 22.3 s).

### What changed, in the order of the commits

The times are the best run of a program before and after one change, in milliseconds.

| Change | Measured |
|---|---|
| Inline caches for `GetNamed`, `SetNamed`, `GetGlobal`, `SetGlobal`: four entries for each instruction, own properties, prototype chains, new properties. `GetLength` for `.length`. A fast hash for property keys. | prop-access 127 to 55, mixed-scheduler 848 to 350, alloc 170 to 89, mixed-raytrace 126 to 66 |
| A long concatenation gives a rope. | string-concat 1076 to 101, build-string 150 to 100 |
| A fast loop for the most frequent instructions. It holds the registers and the heap as two borrows. | mixed-nbody 143 to 103, mixed-scheduler 350 to 298, fib 44 to 37 |
| `i++` and `x += v` of a local variable write the register directly. The copy of an unused value is removed. | num-int 116 to 94, array-dense 70 to 57 |
| `a[i] = v` adds an element without the general [[Set]] (`Heap::array_add_elem`, `Shape::has_index`). | build-string 85 to 38 |
| A short string and a number that becomes a string allocate one time. | string-concat 95 to 57 |
| The strings of one ASCII character are shared. `s[i]` has a path in `GetIndexed`. A native call with four or fewer arguments does not allocate. `Heap::atom` and `Heap::key_from_str` do not allocate. | string-charcode 73 to 54, regexp 402 to 216 |
| The names that the RegExp built-ins use are fields of `Names`. The map of intrinsic objects uses the fast hash. | regexp 216 to 139 |
| `CmpJmpFalse`, `CmpJmpFalseI`, `BinI`: a comparison with its jump, and an int operand in the instruction. `===` with a value that is not a number needs no call. | num-int 90 to 69, num-double 42 to 35, mixed-scheduler 301 to 271 |
| Fast paths for contiguous arrays in `push`, `pop`, `get_i`, `has_i`, `define_data`. `push_frame` is inline. | array-push-pop 60 to 34, fib 35.7 to 32.3 |
| ASCII paths in the case conversion and the substring search. | string-split-join 54 to 25 |

### What was measured and not kept

- A step count in a local variable, alone: no change that is larger than the noise. It stays as a part of the fast loop.
- An instruction fetch without a bounds check (`unsafe`), in the fast loop: 10 % to 15 % faster in one form of
  the code (num-int 69 to 60, mixed-scheduler 272 to 239, prop-access 44 to 36). The form with a sound invariant
  (a `Cursor` type that checks each jump target, and a terminator at the end of the code) gave no gain.
  Thus the gain came from the code that the compiler made for one form of the loop, not from the check.
  This work adds no `unsafe` code.
- The same fetch with safe code (`get` with an exit, an index with `min`): no gain.
- Registers as an array of 1024 values with a masked index (no bounds check, safe): no gain.
- The fast loop as a function of its own: loops 3 % to 5 % faster, mixed-scheduler 8 % slower.

### The distance to `node --jitless`, and the next costs

Gloria is slower than the interpreter of V8 by a factor of 1.0 to 2.0 for most programs. The exceptions:

- `regexp` (5.6). `split` with a regular expression runs the matcher at each position, as the specification
  describes it. Each `exec` makes a match array, reads `exec` and `lastIndex` as properties, and makes a new
  `Matcher`. The matcher is a backtracking interpreter without a first-character filter.
- `json` (3.3). `JSON.parse` makes a tree of records for the source text of each value, then the values.
  `JSON.stringify` makes a `Vec` for each key.
- `string-concat` (2.6) and `generators` (2.4). Each string is one `malloc` for the code units and one arena
  entry. Each `yield` allocates a `SavedFrame` and a `Vec` for the registers, and each result object adds two
  properties through `Heap::add_prop`.
- `alloc`, `classes`, `mixed-constraints`, `mixed-tokenizer` (2.0). An object is an arena entry and a `Vec` for
  the slots. `DefineNamed` (object literals) has no cache: each property is a lookup in the transition map.
  `New` reads `prototype` with the general [[Get]] and looks up the root shape in a map.

The costs that all programs have:

- The dispatch. The registers are `stack[base + r]` with a bounds check, and
  an object is `objects[id]` with a bounds check and a check for an empty entry.
- A call. `push_frame` clones two `Rc`, fills the registers with `undefined`, and writes a frame of 112 bytes.
  The loop reads the frame again after each call and each return.
- An accessor property and a method of a primitive value with a getter are not in the inline caches.
  `in` and `instanceof` have no cache.
- While a native function runs, the GC does not run. If the heap is over its threshold in that time, each
  backward jump leaves the fast loop. This stops when the GC can run in a native function.


## The cost of a run that can suspend

A run of the engine can suspend and continue (docs/js-engine-design.md, section 5b). The step check of the
interpreter compares the step count with one number, as before. An async function now runs in the frame of its
caller. Before is commit `de3925f`, and after is commit `f9d68ac`. Each side ran 4 times with `--runs 5`, one
after the other in turns; the table shows the best run of each side in milliseconds. Other programs ran on the
machine in that time. Measured on 2026-12-12:

| Program | Before | After | Change |
|---|---:|---:|---:|
| `alloc` | 74.5 | 74.4 | -0.1 % |
| `array-dense` | 41.4 | 40.6 | -1.9 % |
| `array-push-pop` | 36.9 | 36.8 | -0.3 % |
| `array-sort` | 80.7 | 80.4 | -0.3 % |
| `build-string` | 34.6 | 34.2 | -1.0 % |
| `classes` | 56.1 | 56.7 | +1.1 % |
| `closures` | 82.6 | 84.3 | +2.0 % |
| `fib` | 33.7 | 33.8 | +0.4 % |
| `generators` | 70.9 | 71.5 | +0.8 % |
| `json` | 74.6 | 75.0 | +0.5 % |
| `map-set` | 70.5 | 70.4 | -0.1 % |
| `method-calls` | 60.3 | 60.9 | +0.9 % |
| `mixed-constraints` | 159.5 | 161.2 | +1.1 % |
| `mixed-nbody` | 90.5 | 91.8 | +1.5 % |
| `mixed-raytrace` | 53.3 | 54.1 | +1.4 % |
| `mixed-scheduler` | 279.9 | 284.0 | +1.4 % |
| `mixed-tokenizer` | 120.8 | 120.2 | -0.5 % |
| `num-double` | 34.1 | 33.5 | -1.6 % |
| `num-int` | 68.6 | 67.8 | -1.2 % |
| `prop-access` | 43.9 | 44.0 | +0.3 % |
| `regexp` | 137.7 | 137.8 | +0.1 % |
| `string-charcode` | 51.1 | 50.6 | -1.0 % |
| `string-concat` | 47.6 | 47.6 | +0.0 % |
| `string-split-join` | 25.2 | 25.1 | -0.3 % |
| `try-catch` | 31.0 | 30.9 | -0.2 % |
| Sum | 1859.9 | 1867.6 | +0.4 % |

No program changed by more than 2 %. The first version of the change made `fib` 5 % slower: the code for the
return of an async function was in the `Return` instruction. It is now in a function that is not inline
(`gen_frame_return`).

The update of a page (`update_time`, the next section) did not change with the slices of the tasks of a worker
(commit `de3925f` against the commit of the slices, 9 runs of each side in turns, the best run): 21 of the 25
numbers changed by less than 2.5 %, `login.html` `full` was 3.8 % faster, and `spinner.html` `class` was 3.9 %
slower (76 and 79 microseconds).

## The cost of the Unicode Line Breaking Algorithm

The inline layout gives its text to the algorithm of UAX 14 (docs/browser-design.md, section 6, "Inline layout").
Before is commit `71d955b`, and after is the work on the line breaker. `update_time` ran 6 times for each side, the
two binaries in turns; the table shows the best run of each side in microseconds. The machine had other work at
the time (a load average of 16), so a difference below 3 % is not a result. Measured on 2026-12-15:

| Page | `full` before | `full` after | Change | `class` before | `class` after | Change |
|---|---:|---:|---:|---:|---:|---:|
| `article.html` | 457 | 461 | +0.9 % | 282 | 291 | +3.2 % |
| `chinese.html` | 354 | 382 | +7.9 % | 226 | 238 | +5.3 % |
| `login.html` | 424 | 432 | +1.9 % | 233 | 243 | +4.3 % |
| `grid.html` | 429 | 431 | +0.5 % | 248 | 253 | +2.0 % |
| `features.html` | 404 | 421 | +4.2 % | 235 | 241 | +2.6 % |
| `paint.html` | 328 | 337 | +2.7 % | 139 | 139 | +0.0 % |
| `spinner.html` | 194 | 191 | -1.5 % | 94 | 93 | -1.1 % |
| The generated page | 37179 | 36862 | -0.9 % | 2934 | 2976 | +1.4 % |

A letter or a digit after a letter, a digit, or a space does not go through the rules (`find_breaks` has a short
path for them), and the lists of the line breaker stay from one inline formatting context to the next. Chinese text
is slower: each ideograph was one word before too, but each punctuation mark and each kana now goes through the
table and the rules.

## The cost of the count of the heap bytes and of the heap limit

The heap counts its bytes at each allocation and at each growth of a block, and a host can set a heap limit
(docs/js-engine-design.md, section 2b). Before is commit `a61ff74`, and after is the merge of the heap limit
into it. The runner has the option `--heap-limit <BYTES>`; the last two columns are the run with a limit of
512 MiB, compared with before. Each side ran 4 times with `--runs 5`, one after the other in turns; the table
shows the best run of each side in milliseconds. Measured on 2026-12-12:

| Program | Before | After, no limit | Change | After, limit 512 MiB | Change |
|---|---:|---:|---:|---:|---:|
| `alloc` | 71.5 | 74.6 | +4.3 % | 74.7 | +4.4 % |
| `array-dense` | 40.9 | 40.9 | -0.0 % | 40.7 | -0.4 % |
| `array-push-pop` | 35.8 | 36.5 | +2.0 % | 36.5 | +1.9 % |
| `array-sort` | 77.5 | 83.4 | +7.7 % | 79.8 | +3.0 % |
| `build-string` | 32.8 | 32.9 | +0.2 % | 34.1 | +4.2 % |
| `classes` | 54.8 | 58.5 | +6.8 % | 60.8 | +10.9 % |
| `closures` | 84.2 | 81.3 | -3.4 % | 81.4 | -3.4 % |
| `fib` | 33.3 | 33.3 | +0.1 % | 33.5 | +0.8 % |
| `generators` | 71.1 | 74.2 | +4.4 % | 71.7 | +0.8 % |
| `json` | 74.9 | 71.3 | -4.8 % | 69.2 | -7.6 % |
| `map-set` | 70.2 | 75.0 | +6.7 % | 75.2 | +7.0 % |
| `method-calls` | 60.6 | 59.7 | -1.5 % | 59.9 | -1.3 % |
| `mixed-constraints` | 161.4 | 163.8 | +1.5 % | 163.4 | +1.2 % |
| `mixed-nbody` | 91.6 | 89.9 | -1.9 % | 89.9 | -1.8 % |
| `mixed-raytrace` | 53.8 | 53.7 | -0.3 % | 53.8 | -0.1 % |
| `mixed-scheduler` | 285.9 | 277.1 | -3.1 % | 276.7 | -3.2 % |
| `mixed-tokenizer` | 116.8 | 118.3 | +1.3 % | 122.1 | +4.5 % |
| `num-double` | 32.6 | 32.5 | -0.3 % | 32.5 | -0.2 % |
| `num-int` | 65.2 | 63.1 | -3.3 % | 63.1 | -3.2 % |
| `prop-access` | 42.4 | 43.4 | +2.4 % | 41.7 | -1.7 % |
| `regexp` | 132.1 | 138.1 | +4.6 % | 136.8 | +3.6 % |
| `string-charcode` | 50.6 | 49.7 | -1.8 % | 49.9 | -1.4 % |
| `string-concat` | 47.7 | 50.3 | +5.3 % | 50.2 | +5.2 % |
| `string-split-join` | 24.3 | 24.1 | -0.7 % | 24.2 | -0.5 % |
| `try-catch` | 30.2 | 31.6 | +4.8 % | 30.6 | +1.5 % |
| Total | 1842.2 | 1857.1 | +0.8 % | 1852.1 | +0.5 % |

The sum is 0.8 % more without a limit and 0.5 % more with a limit. The programs that allocate many objects
(`classes`, `map-set`, `alloc`) are 4 % to 7 % slower without a limit, and `classes` is 11 % slower with a
limit: each object adds its size to the count, and the areas of the heap keep their slots in blocks of 1024.
Two runs of the same binary differ by 3 % to 4 % on this machine, so a change below that is not a result.

A page with a large heap pays in its collections. The saved page `ustc-login` at a width of 480 (a heap of
250 MiB, 700 collections) loaded in 39.7 s before and in 41.7 s to 42.6 s after (`gloria-ref --replay`, one
process, `--settle 2000`). The time in the collections was 12.7 s before and 14.1 s after: the mark phase adds
the size of each live item. In the acceptance run, the sum of the load times of the 80 loads was 62.6 s before
and 63.9 s after (2.0 % more); the pages with the largest heaps were 5 % to 8 % slower (`mdn-article`,
`sina-news`). `ustc-login` at a width of 480 needs the 60 s of the run with 6 loads at the same time: it
ended at the time limit after the change and not before it.

The memory of a process changed too. A script that keeps 2 000 000 small objects had a resident size of
301 MiB before the count (commit `b1723a3`) and 315 MiB after it.

## The cost of trusted code and guarded objects

The engine knows trusted code and guarded objects (docs/js-engine-design.md, section 2c). Before is commit
`14fa539`, and after is commit `ce233d4`. The benchmark programs have no trusted code and no guarded object, so
the table shows the cost of the tests in the interpreter: the mode of the innermost function at each change of
the frame, and the marks of the object at each write through an inline cache. Each side ran 3 times with
`--runs 5`, one after the other in turns; the table shows the best run of each side in milliseconds.
Measured on 2026-12-12:

| Program | Before | After | Change |
|---|---:|---:|---:|
| `alloc` | 80.2 | 81.8 | +2.0 % |
| `array-dense` | 43.1 | 41.3 | -4.0 % |
| `array-push-pop` | 38.9 | 39.0 | +0.3 % |
| `array-sort` | 86.0 | 85.9 | -0.1 % |
| `build-string` | 34.7 | 34.1 | -1.7 % |
| `classes` | 62.8 | 64.4 | +2.6 % |
| `closures` | 85.8 | 92.8 | +8.2 % |
| `fib` | 35.4 | 35.6 | +0.7 % |
| `generators` | 76.5 | 75.9 | -0.8 % |
| `json` | 73.8 | 75.5 | +2.3 % |
| `map-set` | 77.7 | 77.3 | -0.5 % |
| `method-calls` | 61.5 | 66.2 | +7.7 % |
| `mixed-constraints` | 168.7 | 182.2 | +8.0 % |
| `mixed-nbody` | 92.0 | 93.8 | +1.9 % |
| `mixed-raytrace` | 55.5 | 58.8 | +5.9 % |
| `mixed-scheduler` | 282.6 | 303.1 | +7.3 % |
| `mixed-tokenizer` | 127.3 | 134.0 | +5.2 % |
| `num-double` | 34.1 | 34.4 | +0.7 % |
| `num-int` | 66.3 | 69.3 | +4.4 % |
| `prop-access` | 43.4 | 46.4 | +6.7 % |
| `regexp` | 145.2 | 145.6 | +0.2 % |
| `string-charcode` | 51.7 | 52.8 | +2.1 % |
| `string-concat` | 52.7 | 50.7 | -3.7 % |
| `string-split-join` | 25.7 | 26.0 | +1.1 % |
| `try-catch` | 31.8 | 33.7 | +6.2 % |
| Sum | 1933.4 | 2000.5 | +3.5 % |

The programs with many calls and many property writes lose the most. A build without the two tests at the change
of the frame gave 90.0 ms for `closures` and 63.6 ms for `method-calls`: approximately one half of the cost is there.

The page (`cargo run --release -p gloria-ref --example update_time`, and `--example worker_time`), before and after:

| Measurement | Before | After |
|---|---:|---:|
| `article.html`, full update | 385 µs and 361 µs (two runs) | 405 µs |
| `login.html`, full update | 361 µs and 352 µs | 348 µs |
| The generated page, full update | 36.5 ms and 38.4 ms | 31.9 ms |
| The generated page, hover | 3.99 ms and 4.03 ms | 3.82 ms |
| The start of a page (`worker_time`, "page") | 37.2 ms | 37.7 ms |
| The start of a worker | 8.9 ms | 8.9 ms |
| A long task of a worker, in one call | 687 ms | 691 ms |

The differences of the page are in the range of two runs of the same build. `guard_realm` reads each object of
the realm one time (23189 heap items for a page).

## The cost of the safety work, measured again

The work after the trusted code made the interpreter slower again: the review of the trusted code (`Heap::through`),
the guest part of the heap, the tables of the DOM tree, and the collection of the shapes. Before is commit `d567959`
(the commit before the trusted code, `95d2ae7`). `d377e82` is the commit before this work. Each binary ran each
program 9 times with `--runs 1`, the binaries in turns; the table shows the median in milliseconds. The cycles are
the median of 5 runs of one process for each program (`/usr/bin/time -l`, "cycles elapsed"). Measured on
2026-12-13, Apple M2 Ultra, rustc 1.98.0.

| Program | Before (ms) | `d377e82` (ms) | `d74381c` (ms) | `33a52da` (ms) | `33a52da` / before |
|---|---:|---:|---:|---:|---:|
| `alloc` | 80.8 | 86.0 | 82.8 | 81.0 | +0.2 % |
| `array-dense` | 42.8 | 41.9 | 41.7 | 41.4 | -3.3 % |
| `array-push-pop` | 39.0 | 40.0 | 39.6 | 40.2 | +3.1 % |
| `array-sort` | 86.4 | 88.0 | 85.5 | 86.7 | +0.3 % |
| `build-string` | 35.2 | 35.5 | 35.4 | 35.2 | +0.0 % |
| `classes` | 61.8 | 64.6 | 62.5 | 63.0 | +1.9 % |
| `closures` | 85.5 | 94.3 | 88.3 | 86.6 | +1.3 % |
| `fib` | 35.2 | 36.5 | 35.4 | 35.5 | +0.9 % |
| `generators` | 75.5 | 77.4 | 74.8 | 75.3 | -0.3 % |
| `json` | 73.5 | 74.8 | 73.6 | 73.4 | -0.1 % |
| `map-set` | 77.4 | 79.5 | 76.8 | 77.3 | -0.1 % |
| `method-calls` | 61.5 | 65.5 | 63.8 | 62.9 | +2.3 % |
| `mixed-constraints` | 169.8 | 181.3 | 173.4 | 168.9 | -0.5 % |
| `mixed-nbody` | 93.1 | 97.7 | 95.5 | 93.4 | +0.3 % |
| `mixed-raytrace` | 54.9 | 59.4 | 56.9 | 55.8 | +1.6 % |
| `mixed-scheduler` | 280.6 | 302.9 | 293.9 | 292.9 | +4.4 % |
| `mixed-tokenizer` | 126.4 | 134.4 | 129.1 | 128.4 | +1.6 % |
| `num-double` | 34.3 | 34.7 | 34.8 | 34.3 | +0.0 % |
| `num-int` | 66.5 | 69.3 | 70.2 | 68.5 | +3.0 % |
| `prop-access` | 43.7 | 45.8 | 46.8 | 45.0 | +3.0 % |
| `regexp` | 146.0 | 148.1 | 150.8 | 147.7 | +1.2 % |
| `string-charcode` | 53.0 | 54.1 | 53.3 | 52.5 | -0.9 % |
| `string-concat` | 55.3 | 53.1 | 52.6 | 52.4 | -5.2 % |
| `string-split-join` | 26.7 | 25.9 | 25.8 | 26.0 | -2.6 % |
| `try-catch` | 32.7 | 34.6 | 32.8 | 32.3 | -1.2 % |
| Total | 1937.6 | 2025.3 | 1976.1 | 1956.6 | +1.0 % |

| Measurement | Before | `d377e82` | `d74381c` | `33a52da` |
|---|---:|---:|---:|---:|
| Sum of the cycles (millions) | 6839.9 | 7120.6 | 6966.9 | 6941.8 |
| Change | | +4.1 % | +1.9 % | +1.5 % |

What the two commits changed:

- `d74381c`. A write through an inline cache read `Heap::trusted` at each hit. The compiler then kept fewer values
  in registers in the whole fast loop: the pointer to the code went to the stack, and each dispatch read it again.
  The write now tests only the marks of the object (`ic.rs`, `guarded_or_kept`). `Heap::view` was a call in each
  property read of the slow paths; the test of the mode is now inline.
- `33a52da`. The interpreter sets the mode at each change of the frame, and it can call the boundary hook there.
  After that call the compiler read the frame, the stack, and the code again on each call and each return. The
  mode now comes first, and the frame is read after it.

The cost that stays, measured with builds that remove one part (not correct code; 9 runs in turns, the sum of the
medians, before = 1942.8 ms, `33a52da` = 1962.9 ms, +1.0 %):

| Build | Sum (ms) | Change |
|---|---:|---:|
| Without the mode at the change of the frame | 1934.0 | -0.5 % |
| Without the test of the marks at a cached write | 1951.0 | +0.4 % |
| Without `through` and the boundary test in `call_native` | 1974.7 | +1.6 % |
| Without the three | 1946.8 | +0.2 % |

The mode at each call and each return is the largest part. It is two loads, two stores, and a test, and it cannot
go away: the mode must be correct before the first instruction of a frame. The build without the test in
`call_native` is slower than the build with it; the probable cause is a different position of the code of the
fast loop. A build of `d567959` with one extra instruction in a slow path differs from `d567959` by up to 0.3 % in
the sum. Thus a difference of less than 0.5 % in the sum is noise.

What was measured and not kept:

- `call_native` that changes `through` only when it is set: +1.3 % against before, and `33a52da` +1.4 % in the
  same run. The difference is in the noise.
- `call_native` as an inline function: 2 % more instructions in `num-int` and `array-dense`
  (`/usr/bin/time -l`, "instructions retired").

## The update of a page after a small change

2026-12-11. Apple M2 Ultra, rustc 1.98.0.

```sh
cargo run --release -p gloria-ref --example update_time
```

The program is `crates/gloria-ref/examples/update_time.rs`. It loads a page with `FixedText` and a viewport of
480 by 800, makes one small change, and calls `Page::pump`. The time is the mean of the change and the `pump`.

- `full`: the width of the viewport changes by one pixel. All styles, the layout, and the display list are new.
- `hover`: the pointer moves between two points that are in different elements.
- `class`: a script sets the `class` attribute of one element. On the pages of `crates/gloria-ref/pages` the first
  element with a class loses its class and gets it back. On the generated page a list item gets a class that sets
  `background` and `color`.
- `class (pad)`: on the generated page a list item gets a class that sets `padding`, so layout must run.

The generated page has 5156 elements and 500 rules: 50 sections, each with a list of 10 items, each item with
9 elements. The rules use ids, classes, element names, descendant and child combinators, `:hover`, and `:nth-child`.

Before is commit `52bd6b5`: each change computed all styles and the layout of the full document, and selector
matching tested each rule against each element. After is the work of the commits below. Times in microseconds.

| Page | full, before | full, after | hover, before | hover, after | class, before | class, after |
|---|---:|---:|---:|---:|---:|---:|
| `article.html` | 656 | 339 | 693 | 35 | 669 | 214 |
| `chinese.html` | 505 | 272 | 544 | 34 | 507 | 167 |
| `login.html` | 550 | 314 | 587 | 37 | 560 | 172 |
| `grid.html` | 531 | 322 | 561 | 34 | 499 | 189 |
| `features.html` | 631 | 313 | 698 | 42 | 646 | 171 |
| `paint.html` | 636 | 247 | 676 | 40 | 649 | 96 |
| `spinner.html` | 224 | 137 | 248 | 31 | 229 | 66 |
| generated | 140391 | 26394 | 143045 | 3001 | 142266 | 2048 |

`class (pad)` on the generated page: 142504 before, 10912 after.

### What changed, in the order of the commits

The numbers are the full update, the pointer move, and the class with colors on the generated page, in milliseconds.

1. A rule index, a shared initial style, declarations by reference, a fast `is_link`, and a Bloom filter for the
   ancestors: 140, 143, 142 to 28, 31, 30.
2. New styles only for the elements that a change can reach: 28, 31, 30 to 27, 12, 12.
3. No layout when only paint properties changed: 27, 12, 12 to 26, 3.0, 2.0.

### The next costs

- The full update of the generated page is 26 ms. Style sharing is not implemented.
- A change that needs layout runs layout for the full document: 10.9 ms on the generated page.
- A change that needs only paint builds the display list of the full document again (2.0 ms on the generated page).

### The size of a style, and the work for features that a page does not use

2026-12-16. Apple M2 Ultra. From `71d955b` to `1bad255` the engine got ruby, vertical writing, border images, balanced
lines, and other features, and each update of a page became slower. `71d955b` is the first commit, "before" is
`1bad255`, and "after" is this work. `update_time` ran 6 times for each build, the three binaries in turns; the table
shows the best run in microseconds. The machine had other work at the time (a load average of 25), so a difference
below 3 % is not a result.

| Page | `full`, `71d955b` | before | after | `class`, `71d955b` | before | after | `hover`, `71d955b` | before | after |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `article.html` | 445 | 519 | 341 | 286 | 320 | 260 | 37 | 38 | 30 |
| `chinese.html` | 358 | 420 | 277 | 225 | 270 | 227 | 34 | 34 | 28 |
| `login.html` | 417 | 483 | 338 | 238 | 267 | 226 | 40 | 40 | 32 |
| `grid.html` | 426 | 491 | 352 | 251 | 277 | 238 | 35 | 36 | 29 |
| `features.html` | 420 | 497 | 313 | 232 | 279 | 218 | 45 | 46 | 36 |
| `paint.html` | 337 | 389 | 195 | 137 | 156 | 102 | 42 | 44 | 34 |
| `spinner.html` | 195 | 240 | 146 | 92 | 106 | 86 | 31 | 33 | 26 |
| The generated page | 36265 | 41872 | 22695 | 2631 | 3508 | 1214 | 4743 | 5300 | 2232 |

`class (pad)` on the generated page: 14439 at `71d955b`, 17826 before, 10644 after.

The load of the machine changes a time, and it changes the number of instructions much less. Instructions for one
operation in thousands (`/usr/bin/time -l`, "instructions retired": a run with many operations minus a run with
none). `load` is a new page and the first update:

| Operation | `71d955b` | Before | After |
|---|---:|---:|---:|
| `article.html`, `full` | 6413 | 7188 | 4717 |
| `chinese.html`, `full` | 5300 | 6172 | 4139 |
| `spinner.html`, `full` | 2806 | 3245 | 2124 |
| The generated page, `full` | 494852 | 543384 | 344325 |
| The generated page, `class` | 29728 | 32499 | 13936 |
| The generated page, `class (pad)` | 167620 | 193905 | 137326 |
| The generated page, `hover` | 40720 | 43684 | 24479 |
| `article.html`, `load` | 730613 | 755556 | 748723 |
| The generated page, `load` | 1793136 | 1912814 | 1523113 |

The causes, in the order of the commits:

1. `ComputedStyle` had 2728 bytes. Each element, each text box, and each anonymous box makes one. The rare
   properties are in three shared groups now, and the style has 848 bytes.
2. The user agent sheet has more rules, and each element tried the rules without a name. They are in the lists of
   their attribute and of the alternatives of `:is()` now. The lists of the cascade hold references.
3. Each update read each node many times to look for frames and for form controls (58274 reads for 4000 nodes after
   the change of one class, and 16169 after this work). The paint did the work for layers that a box does not have.
4. A new size of the viewport made the rule set again. The page keeps the rules and the index if no media query has
   a new answer.

The `load` of `article.html` stays 2.5 % above `71d955b`. 94 % of it makes the engine of the page, which
compiles and runs the bindings (`js/*.js`), and their text grew from 542901 to 564109 bytes. The style and the
layout are not the cause.

### The count of the arguments without the arguments object

2026-12-13. Apple M2 Ultra, rustc 1.98.0. The constructors of the events check the count of their arguments
with `arguments.length`. Before, each call made an arguments object for this read. Now the call gives the
count in a register (`docs/js-engine-design.md`, section 4, "The count of the arguments").

`update_time`, five runs of each build in turns, the median of each page. The numbers are the sums of the
seven small pages in microseconds. `ec48e62` is the commit before the conversions of the bindings (`ae68516`),
`a779aed` is the commit before this change.

| Build | full | hover | class |
|---|---:|---:|---:|
| `ec48e62` | 2306 | 299 | 1295 |
| `a779aed` | 2298 | 329 | 1311 |
| This change | 2310 | 319 | 1298 |

The sums of hover in the five runs: `ec48e62` 299 to 306, `a779aed` 320 to 333, this change 317 to 321.
The change takes back 10 of the 30 microseconds that the conversions added to hover. The other 20
microseconds are the other work of the conversions in the constructors of the events (`eventType`,
`eventInit`, `fill` with `initMember`); they were not measured one by one.

The generated page in microseconds, `a779aed` and this change: full 33863 and 34126, hover 3990 and 3865,
class 2419 and 2320. These differences are in the noise of the runs.

The benchmark programs (`--runs 5`, three runs of each build in turns): the sum of the best times is 1930.6,
1933.4, and 1949.1 ms before, and 1932.5, 1939.5, and 1958.2 ms after. The medians differ by 0.3 %, which is
in the noise (see "The cost of the safety work, measured again"). The call has one more test
(`FunctionProto::argc_reg` in `push_frame`).

### The copy of the dictionary of an event that the page makes

2026-12-13. Apple M2 Ultra, rustc 1.98.0.

A pointer move makes a `PointerEvent` and a `MouseEvent`. Their constructors run in the interpreter.
The Time Profiler of Instruments, with a loop of pointer moves on `login.html` (47 microseconds for each move),
gave these parts: `fire_with` 40 %, the JavaScript code under it 36 %, and `Vm::construct` with its callees
18 %. The profiler does not separate the functions of the bindings, because the interpreter runs a call of a
JavaScript function in the same Rust frame. Thus the parts were measured with changes of the code. With a
plain `Event` in place of each event class, a move took 30 microseconds: the constructors of the subclasses
took 17 of the 47 microseconds. Most of this was `fill`: for each class of the chain (`UIEvent`,
`MouseEvent`, `PointerEvent`), it made a list of the members with `Object.keys`, read each member, and
converted it.

The dictionary of Rust (`events::event_init`) has values of the correct types, and no script has it. Now
`fill` makes one object for it: the defaults of the class are its prototype, and the members of Rust are its
own properties (`{ __proto__: defaults, ...init }`). A dictionary of a script goes through `member` and the
conversions as before. The loop on `login.html`: 47.0 microseconds before, 39.7 with a copy of the defaults
and of the members (`{ ...defaults, ...init }`), and 36.4 with the defaults as the prototype.

`update_time`, five runs of each build in turns, the median of each page. The numbers are the sums of the
seven small pages in microseconds. `3210676` is the commit before this change.

| Build | full | hover | class |
|---|---:|---:|---:|
| `ec48e62` | 2266 | 298 | 1282 |
| `3210676` | 2281 | 316 | 1283 |
| This change | 2275 | 243 | 1284 |

The sums of hover in the five runs: `ec48e62` 295 to 303, `3210676` 315 to 323, this change 240 to 248.
The change takes back the 18 microseconds that the conversions added, and 55 microseconds more.

The generated page in microseconds, `3210676` and this change: full 32261 and 33186, hover 3817 and 3751,
class 2316 and 2308. These differences are in the noise of the runs.

## The Brotli decompressor and the WOFF2 decoder

`crates/gloria/src/brotli.rs` and `crates/gloria/src/woff2.rs`. Measured on 2026-12-11 on an Apple M2 Ultra,
macOS, rustc 1.98.0, release build.

### The decode speed

```sh
brotli -q 11 -o file.br file
cargo run --release -p gloria --example brotli_time -- file.br file
```

The program decodes the stream 20 times and prints the best time. The speed is megabytes (10^6 bytes) of output
for each second.

| Input | Encoder options | Stream, bytes | Output, bytes | Time, ms | Speed, MB/s |
|---|---|---:|---:|---:|---:|
| `katex.min.js` of KaTeX (a minified script) | `-q 11` | 62797 | 276705 | 1.15 | 241 |
| the same | `-q 5` | 70452 | 276705 | 1.12 | 248 |
| The source files of `crates/gloria-js/src` in one file | `-q 11` | 453220 | 3198155 | 7.93 | 404 |
| the same | `-q 5` | 554544 | 3198155 | 8.77 | 365 |

The speed of the reference decoder on the same machine was not measured: only its command is there, and the time
of one process start is larger than the time of the decode.

### The code size

The modules are not connected to the page, so the linker removes them from `gloria-ref`. For this measurement,
`main` of `gloria-ref` got one call of `woff2::decode` and one call of `brotli::decompress`; that change is not
in the repository. The sizes are bytes of the release build of `gloria-ref` on macOS (arm64).

| | Without the calls | With the calls | Difference |
|---|---:|---:|---:|
| The file after `strip` | 16260896 | 16459592 | 198696 |
| The section `__TEXT,__text` (code) | 7539800 | 7610056 | 70256 |
| The section `__TEXT,__const` (the dictionary and the tables) | 4838768 | 4966896 | 128128 |
| The section `__DATA_CONST,__const` | 2279080 | 2285952 | 6872 |

The dictionary is 122784 bytes of the difference.

## DEFLATE

`crates/gloria/src/deflate.rs`: the compressor and the decompressor of `CompressionStream`,
`DecompressionStream`, and the PNG writer of a canvas. Measured on 2026-12-12 on an Apple M2 Ultra, macOS,
rustc 1.98.0, release build.

```sh
cargo run --release -p gloria --example deflate_tool -- time FILE
```

The program compresses the file to a gzip stream 20 times and decompresses the stream 20 times. The data goes in
parts of 64 KiB, as a stream of a page gives it. The speed is mebibytes of data for each second, from the mean
time. The numbers are the numbers of the Rust module: the streams of a page add the work of the script.
The speeds are the median of three runs. Other builds ran on the machine at the time, so an idle machine can be faster.

The input is 1 MiB (1048576 bytes) of text: the first bytes of the files `docs/*.md` and `crates/gloria/src/*.rs`
of this repository in one file.

| | Stream, bytes | Part of the input | Compress, MiB/s | Decompress, MiB/s |
|---|---:|---:|---:|---:|
| `deflate.rs` | 296338 | 28.26 % | 36.6 | 281.7 |
| `gzip -6` (Apple gzip 487.0.1) | 296532 | 28.28 % | not measured | not measured |
| `gzip -9` | 294534 | 28.09 % | not measured | not measured |
| zlib 1.2.12, level 6, in the memory of one Python process | 296511 (zlib container) | 28.28 % | 37.9 | 983.6 |

The stream of the compressor is 99.93 % of the stream of `gzip -6`. The compressor uses the search numbers of
level 6 of zlib, so the size is near; it ends a block at other places, so the size is not equal.
The decompressor decodes one symbol for each step with a table of 10 bits, and it can stop at each symbol; it has
no fast loop for the case that much input and much room are there. That is the difference to zlib.

For data that does not compress (1 MiB of random bytes), the stream is the data and 338 bytes, the same size as
the stream of zlib. For 3 000 000 zero bytes, the stream is 3091 bytes (zlib, level 6: 2941 bytes).

## The WebP decoder

`crates/gloria/src/webp.rs` and `crates/gloria/src/webp/`. Measured on 2026-12-12 on an Apple M2 Ultra, macOS,
rustc 1.98.0, release build.

```sh
python3 crates/gloria/tests/webp/make.py --large target/webp-large     # needs cwebp of libwebp
cargo run --release -p gloria --example image_time -- target/webp-large/large-lossy.webp
/usr/bin/time -l target/release/examples/image_time target/webp-large/large-lossy.webp 0    # the base
/usr/bin/time -l target/release/examples/image_time target/webp-large/large-lossy.webp 1
```

The script draws a picture of 1024 by 1024 pixels (1.05 megapixels): gradients, sharp edges, lines, and a region
of noise that is 1/6 of the picture. The program decodes the file 30 times and prints the best time. The memory
is the "peak memory footprint" that `/usr/bin/time -l` prints for a run that decodes one time, minus the number for
a run that only reads the file. It has the 4.19 MB of the result (4 bytes for each pixel). The time of the
reference decoder is the "Time to decode picture" of `dwebp -v -nodither` (libwebp 1.6.0, with NEON code).

| File | Encoder options | File, bytes | Time, ms | Reference, ms | Peak memory, MB | Bytes for each pixel |
|---|---|---:|---:|---:|---:|---:|
| `large-lossy.webp` | `-q 75` | 265768 | 22.96 | 14 | 5.87 | 5.59 |
| `large-lossy-alpha.webp` (alpha plane with lossless compression) | `-q 75` | 246098 | 27.18 | 17 | 5.87 | 5.59 |
| `large-lossless.webp` (with alpha values) | `-lossless -exact` | 713406 | 10.67 | 9 | 4.60 | 4.39 |

One half of the time of the lossy decoder is the boolean decoder of the coefficients (`read_coefficients`), one
fifth is the loop filter, and one eighth is the conversion to RGB (from `sample` on a loop of 400 decodes). The
decoder has no SIMD code.

## The collation

`Intl.Collator` and `localeCompare` (`crates/gloria-js/src/builtins/intl/collator/`). Measured on 2026-12-17 on an
Apple M2 Ultra, macOS, rustc 1.100.1, release build. The machine ran other programs.

```sh
cargo run --release -p gloria-locale-data --example collate_time
```

The program sorts 10000 strings with `Array.prototype.sort` and prints the best time of three. "Before" is the
calculated order (commit `7d6043c`), which makes two sort keys for each comparison, and a new collator for each
call of `localeCompare`. "After" is the Unicode Collation Algorithm with the tables of CLDR.

| List | Locale | `compare`, before | `compare`, after | `localeCompare`, before | `localeCompare`, after |
|---|---|---:|---:|---:|---:|
| ASCII, 8 letters | `en` | 70.6 ms | 13.9 ms | 1902.3 ms | 18.3 ms |
| 40 equal letters, then 6 | `en` | 186.5 ms | 14.1 ms | 1869.9 ms | 16.5 ms |
| 2 accented letters, then 6 | `en` | 143.4 ms | 17.4 ms | 1993.6 ms | 30.7 ms |
| the same | `de` | 163.8 ms | 18.2 ms | 2947.2 ms | 20.5 ms |
| 3 ideographs | `zh` | 418.8 ms | 15.9 ms | 2057.7 ms | 19.1 ms |
| 6 hiragana | `ja` | 820.7 ms | 71.8 ms | 2464.8 ms | 72.4 ms |
| Thai, a vowel before the consonant | `th` | 751.9 ms | 42.4 ms | 2439.4 ms | 47.4 ms |

The fast path compares the Latin and Cyrillic letters and the ideographs without the decomposition. Hiragana and Thai
go through the cursors. `localeCompare` with a string as the locale and without options uses a collator that the
engine keeps.

The size of the program (stripped) is the measure of the tables:

| | Before | After | Difference |
|---|---:|---:|---:|
| All locales | 9272920 | 9901848 | 628928 |
| `--no-default-features` (`en`, `zh`) | 4809736 | 4975512 | 165776 |

The tables of all locales are 602796 bytes: the root 72160, `emoji` 27958, `zh` (pinyin 51994, stroke 64508,
zhuyin 59360), `ja` 39898, `ko` 178418, and less than 12 KB for each other type. The small set has 130752 bytes.

A comparison of two strings of 1000000 equal units, with the difference at the start: 0.1 s to 0.5 s for most
characters, 3 s for U+0F71 (a mark that starts contractions). The step limit stops each of them.

## The start of a page and of a worker

```sh
cargo run --release -p gloria-ref --example worker_time
```

The program is `crates/gloria-ref/examples/worker_time.rs`. It makes a page with an empty document 40 times, and
it makes 40 workers from a `data:` URL, one after the other. Measured on 2026-12-12:

| What | Value |
|---|---|
| `Page::new` and an empty document (two engines) | 31 to 32 ms |
| From `new Worker(url)` to the first message of the worker | 6.1 ms |
| The heap of the engine of a worker after its script | 5501 items (the engine of the page: 22000) |
| The resident set for one worker that lives (32 workers) | 2.4 MB |

The interfaces of the SVG elements (`js/svg.js`, 2026-12-16) came after the table of "The size of a new document": with
them a page needs 4411 KB and each more frame needs 2129 KB (with the limits of `font-size-adjust` and the selectors,
commit `a367fb6`, as the base).

The page creation took 31.4 ms before the workers, so it did not change. Most of the start time of a worker is
the parse and the compilation of the bindings: each engine does them again. "The size of a new document" below
has newer numbers.

### A long task of a worker

The same program runs a proof of work in a worker: one `message` task that calculates 520 679 hashes of a short
text (146 000 000 steps). The page has an empty document. Measured on 2026-12-12:

| Slice (`Page::set_worker_budget`) | Time of the task | Calls of `pump` | Mean call | Longest call |
|---|---|---|---|---|
| No slices: the task runs in one call | 668 ms | 1 | 668 ms | 668 ms |
| 250 000 steps | 653 ms | 580 | 1.13 ms | 3.36 ms |
| 1 000 000 steps (the default) | 660 ms | 145 | 4.55 ms | 6.78 ms |
| 8 000 000 steps | 676 ms | 19 | 35.6 ms | 40.4 ms |

The interpreter runs 220 000 000 steps of this loop in one second. The slices have no cost that the measurement
shows: the differences of the time of the task are in the noise. The default slice is 1 000 000 steps, so that a
call of `pump` with one long worker stays shorter than one frame of 16 ms on a machine that is three times slower.
The default budget of a whole task is 10 000 000 000 steps: 45 s of this loop on this machine.

## The size of a new document

```sh
cargo run --release -p gloria-ref --example realm_size
```

The program is `crates/gloria-ref/examples/realm_size.rs`. It makes a page with an empty document and 10 frames
with an empty document, and it reads the bytes of the heap by part after a full collection (`Page::heap_parts`).
Before is commit `2b6627c`. The bindings have 688 KB of text. The numbers are KB (1024 bytes).

| Part | The page, before | The page, after | Each more frame, before | Each more frame, after |
|---|---:|---:|---:|---:|
| Source text | 688 | 0 | 688 | 0 |
| Instructions | 1526 | 381 | 1526 | 0 |
| Cells of the inline caches | 431 | 80 | 431 | 0 |
| Constants and lists | 118 | 197 | 118 | 0 |
| Position tables | 54 | 12 | 54 | 0 |
| Function records | 912 | 454 | 912 | 0 |
| Function objects | 853 | 683 | 854 | 683 |
| Other objects | 328 | 300 | 328 | 300 |
| Dictionary shapes | 133 | 133 | 135 | 135 |
| Other shapes | 1248 | 353 | 1221 | 343 |
| Strings, symbols, boxes | 871 | 646 | 431 | 293 |
| Interned names | 236 | 198 | 0 | 0 |
| Free slots and other memory | 469 | 426 | 52 | 84 |
| **Total** | **7866** | **3862** | **6750** | **1837** |

The guarded copies have no line: an empty document has none, because no script changed a guarded object.

| Time | Before | After |
|---|---:|---:|
| A page with an empty document (two engines) | 77.2 ms | 66.2 ms |
| A frame with an empty document | 38.1 ms | 3.6 ms |
| From `new Worker(url)` to the first message of the worker | 20.6 to 20.8 ms | 17.6 to 18.3 ms |
| The resident set for one worker that lives (32 workers) | 4.4 to 4.8 MB | 1.4 to 1.7 MB |

Measured on 2026-12-16, Apple M2 Ultra, rustc 1.100.1. The two builds ran in turns, and other programs used the
machine (the load was 15 to 30). The time of a page and of a frame is the median of 3 runs of the program. The
two ranges of the worker are from 2 runs of `worker_time`.

What changed, in the order of the commits (the page, and each more frame):

1. The realms of a heap share the compiled code of the bindings, and the text stays in the program of the host:
   7995 KB and 3113 KB. The page became larger, because the code that runs one time also stays.
2. The records of functions and shapes are smaller. Each eighth shape has a lookup table, not each shape. The
   realms share the strings of the function names: 5731 KB and 1965 KB.
3. A function of the bindings compiles at its first call: 1968 of the 2769 functions wait after the load of an
   empty document, and the functions in them do not exist. The list of the private elements of an object is one
   pointer: 3862 KB and 1837 KB.

The parse and the compilation of all functions at their first calls take 27 ms together for 3328 functions.
The code of all functions is the upper limit of the growth of the shared code.
The next cost of a page is the parse of the full text of the bindings (12 ms for each engine). The next cost of a
frame is the function objects and their shapes: they belong to one realm.

The bindings of the Fullscreen API came later: 4672 KB and 2252 KB before, 4762 KB and 2297 KB after. The live parts
grew by 6 KB in the page. The other 84 KB are free slots of the tables of the heap, which grow in steps.

Measured on 2026-12-17. Before is commit `1e783aa`. After has the functions that the engine makes at the first read
(js-engine-design.md, section 3, "Later functions"), one table for the reflected attributes (`js/reflect.rs`), a
collection between the files of the bindings, and 1000 new members:

| | Before | After |
|---|---:|---:|
| The page | 4763 KB | 3296 KB |
| Each more frame | 2298 KB | 1085 KB |
| A page with an empty document | 79 ms | 79.7 ms |
| A frame with an empty document | 4.9 ms | 3.2 ms |

The parts with the largest decrease are the function objects (373 KB for a frame, 683 KB in the table above) and the
other shapes (128 KB and 343 KB).

The interfaces for metrics, the Navigation API, Trusted Types, `URLPattern`, the Cookie Store, the sanitizer, and the reports came
later: 3461 KB and 1162 KB.

The media elements came later (`js/media.js`, 2026-12-17): 3480 KB and 1176 KB before, 3559 KB and 1200 KB after. The
classes of the text tracks make their methods when the file runs; the members of the elements are later functions.

The benchmark programs of the engine: each binary ran 5 times, the binaries in turns. The sum of the medians of the 25
programs was 1938.1 ms before and 1967.2 ms after (+1.5 %). The code of a cache hit did not change. The run loop must
stay small: with the code of the later functions in it, the sum was 4.1 % larger and `fib` 11 % slower. Thus
`Vm::closure`, `Vm::later_or_closure`, and `Vm::define_member` are functions of their own.

The benchmark programs did not change. Each binary ran each program 9 times with `--runs 1`, the binaries in
turns. The sum of the medians of the 25 programs was 1937.8 ms before and 1938.6 ms after (+0.0 %). The program
with the largest increase is `mixed-scheduler` (287.6 ms and 293.1 ms, +1.9 %), and the one with the largest
decrease is `string-split-join` (26.6 ms and 25.4 ms, -4.5 %).


## The DOM tree in a loop of a script

2026-12-12. Apple M2 Ultra, rustc 1.98.0. Other programs used the machine during the measurements, so the
times are the smallest of three runs.

A script reads and changes the tree in a loop. Each operation of the loop must have a time that does not grow
with the size of the document. The program for the measurement is a page with one script: the script makes the
nodes, then it runs the loop between two reads of `Date.now()`. `gloria-ref PAGE --eval "String(T)"` prints the
time. Each loop ran for `N`, `2 N`, and `4 N`; the exponent is `log4(time(4 N) / time(N))`: 1 is linear, 2 is
quadratic. Before is commit `f03db28`. The times are in milliseconds.

| The loop | N | Before: N, 2 N, 4 N | Exponent | After: N, 2 N, 4 N | Exponent |
|---|---:|---|---:|---|---:|
| `b.appendChild(document.createElement('div'))` | 8000 | 1083, 4341, 23305 | 2.2 | 6, 13, 27 | 1.1 |
| `b.appendChild(t.cloneNode(false))` | 8000 | 5, 10, 20 | 1.0 | 5, 10, 21 | 1.0 |
| `b.appendChild(fragment)` with N children | 8000 | 1, 2, 5 | 1.2 | 1, 2, 4 | 1.0 |
| `b.insertBefore(node, b.firstChild)` | 8000 | 6, 12, 25 | 1.0 | 6, 12, 24 | 1.0 |
| `while (b.lastChild) b.removeChild(b.lastChild)` | 8000 | 2, 5, 9 | 1.1 | 4, 8, 18 | 1.1 |
| `while (b.firstChild) b.removeChild(b.firstChild)` | 8000 | 2, 4, 9 | 1.1 | 3, 7, 15 | 1.2 |
| `node.remove()` for each child | 8000 | 3, 6, 13 | 1.1 | 4, 9, 19 | 1.1 |
| `b.replaceChildren()` with N children | 8000 | 1171, 4317, 19510 | 2.0 | 4, 7, 21 | 1.2 |
| `b.innerHTML = text` with N elements | 8000 | 8, 15, 32 | 1.0 | 8, 17, 36 | 1.1 |
| `b.textContent = 'x'` with N children | 8000 | 1, 1, 1 | | 1, 2, 6 | |
| `node.textContent = text` for each child | 8000 | 3, 7, 17 | 1.3 | 3, 7, 18 | 1.3 |
| `b.cloneNode(true)` with N children | 8000 | 2, 4, 12 | 1.3 | 2, 4, 13 | 1.4 |
| A change, then `b.querySelector('#x0')` (the first child) | 2000 | 59, 219, 887 | 2.0 | 1, 3, 7 | 1.4 |
| `b.children[i]` for each `i` below `b.children.length` | 2000 | 172, 696, 2959 | 2.1 | 0.6, 1.3, 2.7 | 1.1 |
| `b.childNodes[i]` for each `i` | 2000 | 75, 296, 1310 | 2.1 | 0.6, 1.2, 2.3 | 1.0 |
| A walk with `nextSibling`, then with `previousSibling` | 2000 | 1, 2, 2 | | 0.7, 1.5, 2.9 | 1.1 |
| A change, then `getElementById` of the last child | 2000 | 78, 311, 1228 | 2.0 | 1.6, 3.1, 6.4 | 1.0 |
| `appendChild` of an element with an id, then `getElementById` | 2000 | 37, 137, 531 | 1.9 | 3.3, 6.9, 15 | 1.1 |
| `cur = cur.appendChild(node)`: each node is one level deeper | 1000 | 7, 28, 113 | 2.0 | 0.6, 1.3, 2.8 | 1.1 |
| 2000 times `appendChild` at the depth N | 1000 | 29, 55, 106 | (1.0 in the depth) | below 1 | (0) |
| `setAttribute` for each child | 2000 | 1, 1, 3 | | 0.8, 1.8, 2.8 | 0.9 |
| `node.style.color = 'red'` for each child | 2000 | 2, 4, 7 | 0.9 | 1.8, 3.6, 6.5 | 0.9 |
| `b.contains(node)` for each child | 2000 | below 1 | | 0.1, 0.3, 0.5 | 1.0 |
| `appendChild` with a `MutationObserver` | 2000 | 8, 15, 32 | 1.0 | 9, 18, 45 | 1.2 |
| `appendChild`, then `b.children.length` and `list.length` | 2000 | 170, 685, 2678 | 2.0 | 48, 202, 785 | 2.0 |
| A change, then `b.querySelectorAll('div').length` (N / 50 times) | 2000 | 2, 11, 44 | 2.2 | 2, 11, 40 | 2.2 |

The values of the column "After" with a fraction are from a run with 16 times the nodes, divided by 16: the
clock of the script has a resolution of one millisecond.

The causes, and what changed (`docs/browser-design.md`, section 3, "The tables of the tree"):

1. A read of a property of the document (`document.createElement`, `document.body`) asks first for an element
   with that name. The list of the names was made again after each change of the tree: one walk of the document
   for each read. The list now has its own version.
2. `list[i]` and `list.length` of a live collection walked the tree for each read, and a read of `length`
   searched all nodes for an element with the id `length`. A collection now keeps its nodes for one version of
   the tree. `replaceChildren` was quadratic because the bindings read `childNodes` with an iterator.
3. `getElementById` walked the document to the element. A document now has a table of its ids.
   `querySelector` made the list of all descendants before it tested the first one.
4. `appendChild` walked from the parent to the root two times: for the check that the new child does not
   contain the parent, and for the question "is the parent in a document". A child without children needs no
   check, and each node has a flag for the answer to the question.

A removal is slower than before (0.25 us to 0.5 us for one node with an id): it takes the id out of the table.

Two loops stay quadratic, as in a usual browser. A read of `length` of a live collection after each change of
the tree walks the collection again (it is 3.4 times faster than before, because the walk does not search a
name). `querySelectorAll` makes a list of all matches for each call.

A script that makes a deep tree and puts a tree with children into the deepest element again and again reads
the ancestors of the parent for each insertion. The walk counts as steps of the task: 3 steps for one
ancestor, because the read of one ancestor needs 14 ns and one step of the interpreter needs 4.5 ns. With a
step budget of 20 000 000 steps, the task of
`the_step_budget_ends_a_script_that_moves_a_tree_into_a_deep_tree` ends after 0.13 s, and with the default
budget of 200 000 000 steps the same script ends after 0.95 s. On the commit before, the task of the test ran
more than 15 minutes, and the measurement stopped it.

The script `for (;;) { d = document.createElement('div'); cur.appendChild(d); cur = d; }` appends a node
without children, so it has no walk now: it ends at the heap limit of the page (512 MiB) after 2.8 s. On the
commit before, it did not end in 300 s (`gloria-ref --time-limit 60`: the limit of real time applies only
between two tasks).

The tests are `crates/gloria/tests/dom_time.rs`: each one compares the work of `N` operations with the work of
`4 N` operations. The work is a count, not a time, so the load of the machine does not change a result: it is the
number of the steps of the engine plus the number of the reads of a node of the tree (`gloria::work::nodes`).
The five tests fail on the commit before.

### The controls of a form

2026-12-14. Apple M2 Ultra, rustc 1.98.0. The times are from the test
`a_form_with_many_controls_keeps_the_insertions_linear` of `crates/gloria/tests/dom_time.rs` (`cargo test
--release`): the smallest of three runs, in milliseconds. Before is commit `eb1894e`.

| The loop | Before: 2000, 8000 | After: 2000, 8000 |
|---|---|---|
| `f.appendChild(input)`, each input with a name | 92, 1408 | 3.5, 13.0 |
| `f.appendChild(input)`, each input with an id | 96, 1394 | 3.4, 13.6 |
| `f.appendChild(input)` with a name, then `f[name]` | 186, 2889 | 4.0, 16.0 |
| `f.appendChild(input)` with an id, then `f[id]` | 188, 2931 | 4.1, 16.7 |
| `f.appendChild(input)`, `f.elements.length`, `f.length`, `f.elements[0]`, `input.remove()`, in a document with N other elements | 548, 8722 | 5.9, 23.9 |

The cause: each read of a property of a form (`f.appendChild` too) asked for a control with that name, and
the search walked the document (`collections::node_get_own`). `form.elements` also walked the document after
each change. The search now reads the tables of the names and of the ids of the document, and `form.elements`
walks only the form (`docs/browser-design.md`, section 3, "The tables of the tree"). The tables keep a set
for each value: the removal of 4000 and of 16000 radio buttons with one name, one at a time, needs 3.3 ms and
13.2 ms (with a list for each value, it needed 6.0 ms and 59.3 ms). A read of
`form.elements.length` after each change still walks the form, as in a usual browser.

## The collections of a large heap

2026-12-12. Apple M2 Ultra, rustc 1.98.0. The page is the saved page `ustc-login` of the acceptance run
(`docs/acceptance.md`) at a width of 480: `gloria-ref --replay DIR --width 480 --height 800 --settle 3000
--time-limit 60 --events`. Other programs used the machine during the measurements.

The saved page has no answers for its POST requests, so its configuration does not load. Its framework then
reports the same `TypeError` again in each change detection: about 100 errors for each call of `Page::pump`,
and about 3000 calls for the settle time of 3 s. The load is thus a loop of a script that allocates. It does not use the
operations of the section above.

The profile of 10 s of the load (`sample`, the commit `f03db28`):

| Part | Samples |
|---|---:|
| The collector (`Heap::collect_from`) | 38.9 % |
| The network of the page (the requests and the URLs of the script) | 6.4 % |
| Style, layout, and paint | below 0.1 % |
| The interpreter and the native functions of the script (the rest) | 54 % |

The heap of the page holds 241 MB after a collection: 136 MB are the compiled code of the scripts, 51 MB are
the slots of the items, and 31 MB are the blocks of the live objects. A collection was due after a constant
amount of allocation, so the page collected each 14 MB of garbage and marked the full heap each time.
The amount is now not less than one half of the bytes of the heap (`docs/js-engine-design.md`, "When a
collection is due"). A temporary counter in `Heap::collect_from` gave these numbers for one load:

| | Before | After |
|---|---:|---:|
| Collections | 929 | 219 |
| Time in the collector | 21.1 s | 7.2 s |
| Mean time of one collection | 23 ms | 33 ms |
| Peak of the heap | 259 MB | 349 MB |
| Calls of `Page::pump` | 2574 (the limit of 60 s ended the load) | 2990 (the full settle time), after 54 s |

The garbage between two collections is larger, so the peak of the heap is larger. A host with a heap limit
keeps the old rule: the amount is not more than one half of the free part of the limit.

The load of five saved pages with the same command, three runs each, before (commit `f03db28`) and after the
changes of this section and of the section above. The runs of the two programs alternate. Times are the real
time of the process in seconds; the peak is the peak of the heap of the page.

| Page, width | Before | After | Peak before | Peak after |
|---|---|---|---:|---:|
| `ustc-login`, 480 | 60.2, 60.2, 60.2 (the limit of 60 s; 2292, 2287, 2431 calls of `pump`) | 57.1, 56.7, 54.2 (2990 calls) | 257 MB | 349 MB |
| `ustc-login`, 1280 | 33.4, 33.4, 33.6 | 24.1, 24.6, 24.7 | 250 MB | 340 MB |
| `mdn-article`, 480 | 9.0, 8.2, 8.7 | 5.7, 5.3, 5.6 | 349 MB | 437 MB |
| `zhihu-login`, 480 | 4.1, 4.0, 3.9 | 3.6, 3.7, 3.7 | 323 MB | 411 MB |
| `sina-news`, 480 | 5.0, 5.0, 4.9 | 3.8, 3.9, 3.8 | 178 MB | 211 MB |

The load of `ustc-login` at 480 was at the limit of real time before. Its time for one call of `pump` went from
26 ms to 19 ms. The machine ran other programs: a load of this page that had the machine for itself was
reported as about 40 s before, and that number was not measured again.

The next costs of this page: the collector marks the full heap in each collection (the engine has no young
generation), and the page formats and prints 100 errors with their stacks in each call of `pump`.

## WebAssembly

2026-12-17. Apple M2 Ultra, rustc 1.100.1. The programs are in `benches/wasm`: each algorithm is there as a module and, with the
name `-js`, in JavaScript. The checksums of the two are equal, and Node.js gives the same ones.

```sh
cargo run --release -p gloria-js --example bench -- --dir benches/wasm --runs 10
```

Other programs used the machine (a load average of 19 to 29). The table has the best of 30 runs.

| Program | JavaScript in Gloria (ms) | WebAssembly in Gloria (ms) | Ratio |
|---|---:|---:|---:|
| `fib`: `fib(30)`, recursive calls | 117.0 | 45.3 | 2.6 |
| `memory-loop`: loads and stores of 32 bits over 64 KiB | 204.3 | 23.2 | 8.8 |
| `sha256`: the compression function over 1 MiB | 1286.1 | 106.3 | 12.1 |

- The time of a run includes the parser and the compiler.
- A module with 10 000 copies of the function of `sha256` has 4.73 MB. The decoder and the validator need 25 ms for it, which is
  about 190 MB/s. A function compiles at its first call, so a large module does not wait for the compiler.
- The program `gloria-ref` (release) grew from 36 418 680 to 36 862 632 bytes: 444 KB, or 1.2 %.
- A document that does not use `WebAssembly` has 24 bytes more in its heap: the property of the global object and its name.

## The functions of a page that compile at the first call

2026-12-30. A cloud container with 4 cores (x86-64), rustc stable, release build. The functions of a script compile at their
first call (`docs/js-engine-design.md`, "Functions that compile at the first call"). Before is commit `6ba3203`: its engine is
the engine of `25dfa28`. The table has the published minified files of some libraries. One engine runs the files of a row, with
a small stand-in for the document. The time is the best of 9 runs of parse, compile, and run. The heap is after a collection.

| Files | Time before | Time after | Heap before | Heap after | Code before | Code after |
|---|---:|---:|---:|---:|---:|---:|
| jquery 3.7.1 | 17.7 ms | 15.1 ms | 1.65 MB | 1.18 MB | 275 KB | 32 KB |
| lodash 4.17.21 | 20.4 ms | 21.7 ms | 1.57 MB | 1.39 MB | 300 KB | 89 KB |
| vue 3.4.21 | 33.1 ms | 25.6 ms | 2.09 MB | 1.16 MB | 592 KB | 27 KB |
| echarts 5.5.0 | 243.7 ms | 207.6 ms | 11.36 MB | 5.83 MB | 3167 KB | 124 KB |
| react 18.2.0, react-dom | 28.1 ms | 22.4 ms | 1.94 MB | 1.27 MB | 395 KB | 12 KB |
| react, react-dom, dayjs, antd 5.15.0 | 295.9 ms | 289.0 ms | 15.82 MB | 7.61 MB | 4853 KB | 521 KB |

The first version parsed the full text of a function again at its first call, with all functions in it: antd needed 490 ms.
The second parse now reads only the tokens of these functions. The 25 programs of `benches/js` have the same times as
before.
