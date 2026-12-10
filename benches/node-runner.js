// Run one benchmark program in Node.js as a reference. The Gloria runner starts this file.
// Usage: node [--jitless] benches/node-runner.js <file.js>
// Output: one line: the time in milliseconds, a tab, and the result.
// The program runs as a script in the main context. Thus its top-level variables are properties of the
// global object, as in Gloria. One process runs the program one time, as each run of Gloria gets a new engine.
"use strict";
const fs = require("fs");
const vm = require("vm");

const file = process.argv[2];
const source = fs.readFileSync(file, "utf8");
const start = process.hrtime.bigint();
const result = new vm.Script(source, { filename: file }).runInThisContext();
const ms = Number(process.hrtime.bigint() - start) / 1e6;
console.log(ms.toFixed(3) + "\t" + String(result));
