// Exceptions: a try block that does not throw, a throw through three calls, and finally blocks.
var count = 0;
function thrower(i) {
  if ((i & 7) === 0) throw new Error("e" + i);
  return i;
}
function mid(i) { return thrower(i) + 1; }
function outer(i) {
  try {
    return mid(i);
  } finally {
    count++;
  }
}
function run() {
  var sum = 0;
  for (var i = 0; i < 150000; i++) {
    try {
      sum = (sum + outer(i)) | 0;
    } catch (e) {
      sum = (sum + e.message.length) | 0;
    }
  }
  for (var j = 0; j < 300000; j++) {
    try { sum = (sum + j) | 0; } catch (e) { sum = 0; }
  }
  return sum + count;
}
run();
