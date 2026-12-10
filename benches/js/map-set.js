// Map and Set: integer keys, string keys, object keys, and iteration.
function run() {
  var sum = 0;
  for (var round = 0; round < 5; round++) {
    var m = new Map();
    for (var i = 0; i < 20000; i++) m.set(i, i * 2);
    for (var j = 0; j < 20000; j++) sum = (sum + m.get(j)) | 0;
    var s = new Set();
    for (var k = 0; k < 20000; k++) s.add("key" + (k % 5000));
    for (var q = 0; q < 20000; q++) if (s.has("key" + q)) sum++;
    var keys = [];
    for (var a = 0; a < 3000; a++) keys.push({ a: a });
    var om = new Map();
    for (var b = 0; b < keys.length; b++) om.set(keys[b], b);
    for (var c = 0; c < keys.length; c++) sum = (sum + om.get(keys[c])) | 0;
    for (var [key, value] of m) sum = (sum + key + value) | 0;
    s.forEach(function (v) { sum = (sum + v.length) | 0; });
    for (var d = 0; d < 20000; d += 2) m.delete(d);
    sum = (sum + m.size + s.size) | 0;
  }
  return sum;
}
run();
