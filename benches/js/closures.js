// Closures: counters that keep state in a box, and functions that take and return functions.
function makeCounter(step) {
  var n = 0;
  return function () { n += step; return n; };
}
function compose(f, g) {
  return function (x) { return f(g(x)); };
}
function run() {
  var a = makeCounter(1), b = makeCounter(3);
  var inc = function (x) { return x + 1; };
  var dbl = function (x) { return (x * 2) & 0xffff; };
  var f = compose(inc, compose(dbl, inc));
  var sum = 0;
  for (var i = 0; i < 300000; i++) {
    sum = (sum + a() + b() + f(i)) | 0;
  }
  var fs = [];
  for (let j = 0; j < 2000; j++) fs.push(() => j * 2);
  for (var k = 0; k < 50; k++) {
    for (var m = 0; m < fs.length; m++) sum = (sum + fs[m]()) | 0;
  }
  return sum;
}
run();
