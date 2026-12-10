# The speed of gloria-js

This page records the benchmark programs, how to run them, and the measured times.
Copy the numbers from the output of the runner. Do not estimate them.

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
