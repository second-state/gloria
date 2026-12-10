// Dense arrays: write and read all elements in loops with an integer index.
function run() {
  var n = 20000;
  var a = new Array(n);
  for (var i = 0; i < n; i++) a[i] = i;
  var sum = 0;
  for (var round = 0; round < 40; round++) {
    for (var j = 0; j < n; j++) a[j] = (a[j] * 3 + round) & 0xffff;
    for (var k = 0; k < a.length; k++) sum = (sum + a[k]) | 0;
  }
  var b = [];
  for (var m = 0; m < 300; m++) {
    var row = [];
    for (var q = 0; q < 300; q++) row[q] = m ^ q;
    b[m] = row;
  }
  for (var m2 = 0; m2 < 300; m2++) for (var q2 = 0; q2 < 300; q2++) sum = (sum + b[q2][m2]) | 0;
  return sum;
}
run();
