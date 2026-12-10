// Sort: an array of numbers with a comparison function, an array of objects by a key, and an array of strings.
function run() {
  var seed = 12345;
  function rnd() { seed = (seed * 16807 + 12345) % 2147483647; return seed; }
  var sum = 0;
  for (var round = 0; round < 6; round++) {
    var nums = [];
    for (var i = 0; i < 12000; i++) nums.push(rnd() % 100000);
    nums.sort(function (a, b) { return a - b; });
    sum = (sum + nums[0] + nums[6000] + nums[11999]) | 0;
    var objs = [];
    for (var j = 0; j < 5000; j++) objs.push({ key: rnd() % 1000, id: j });
    objs.sort(function (a, b) { return a.key - b.key || a.id - b.id; });
    sum = (sum + objs[2500].id) | 0;
    var strs = [];
    for (var k = 0; k < 3000; k++) strs.push("k" + (rnd() % 5000));
    strs.sort();
    sum = (sum + strs[1500].length + strs[0].charCodeAt(1)) | 0;
  }
  return sum;
}
run();
