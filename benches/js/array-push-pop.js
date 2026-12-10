// Arrays as stacks: push, pop, and the array methods with callbacks.
function run() {
  var sum = 0;
  for (var round = 0; round < 30; round++) {
    var s = [];
    for (var i = 0; i < 10000; i++) s.push(i ^ round);
    while (s.length > 5000) sum = (sum + s.pop()) | 0;
    var m = s.map(function (x) { return x + 1; }).filter(function (x) { return (x & 1) === 0; });
    sum = (sum + m.reduce(function (acc, x) { return (acc + x) | 0; }, 0)) | 0;
    m.forEach(function (x) { sum = (sum + x) | 0; });
    sum = (sum + s.indexOf(4999 ^ round) + s.slice(10, 20).length + s.concat(m).length) | 0;
  }
  return sum;
}
run();
