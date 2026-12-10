// Generators and iterators: a range generator, a generator that delegates, for-of on arrays, and spread.
function* range(n) { for (var i = 0; i < n; i++) yield i; }
function* pairs(n) { yield* range(n); yield* range(n); }
function* fibs() { var a = 0, b = 1; for (;;) { yield a; var t = (a + b) | 0; a = b; b = t; } }
function run() {
  var sum = 0;
  for (var round = 0; round < 20; round++) {
    for (var v of range(8000)) sum = (sum + v) | 0;
    for (var w of pairs(2000)) sum = (sum + w) | 0;
    var n = 0;
    for (var f of fibs()) { sum = (sum + f) | 0; if (++n === 3000) break; }
    var arr = [...range(2000)];
    for (var x of arr) sum = (sum + x) | 0;
    var [a, b, ...rest] = arr;
    sum = (sum + a + b + rest.length) | 0;
  }
  return sum;
}
run();
