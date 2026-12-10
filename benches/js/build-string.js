// The pattern of the Test262 helper for RegExp property escapes: fill an array with code points,
// convert it with String.fromCodePoint.apply in chunks, and add each chunk to one long string.
function buildString(ranges) {
  var CHUNK = 10000;
  var result = "";
  for (var i = 0; i < ranges.length; i++) {
    var start = ranges[i][0], end = ranges[i][1];
    var codePoints = [];
    for (var length = 0, cp = start; cp <= end; cp++) {
      codePoints[length++] = cp;
      if (length === CHUNK) {
        result += String.fromCodePoint.apply(null, codePoints);
        codePoints.length = length = 0;
      }
    }
    result += String.fromCodePoint.apply(null, codePoints);
  }
  return result;
}
function run() {
  var s = buildString([[0x20, 0xD7FF], [0xE000, 0x10FFFF]]);
  var hits = /\p{Lu}/u.test(s) ? 1 : 0;
  return s.length + hits;
}
run();
