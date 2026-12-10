// String concatenation: a long string that grows by `+=`, short strings from parts, and template literals.
function run() {
  var sum = 0;
  for (var round = 0; round < 6; round++) {
    var s = "";
    for (var i = 0; i < 20000; i++) s += "ab" + (i & 7);
    sum = (sum + s.length) | 0;
    var t = "";
    for (var j = 0; j < 20000; j++) {
      var part = "id-" + j + "-" + round;
      t = `${part}:${j & 3}`;
      sum = (sum + t.length) | 0;
    }
  }
  return sum;
}
run();
