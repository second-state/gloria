// Regular expressions: test, exec with groups, a global replace, a split, and matchAll.
function run() {
  var lines = [];
  for (var i = 0; i < 400; i++) {
    lines.push("2026-" + (10 + i % 3) + "-" + (10 + i % 19) + " user" + i + "@example.org GET /path/" + i + "?q=" + (i * 7) + " 200");
  }
  var text = lines.join("\n");
  var date = /(\d{4})-(\d{2})-(\d{2})/;
  var mail = /[a-z0-9]+@[a-z]+\.[a-z]{2,}/;
  var sum = 0;
  for (var round = 0; round < 24; round++) {
    for (var j = 0; j < lines.length; j++) {
      var m = date.exec(lines[j]);
      if (m) sum = (sum + (+m[2]) + (+m[3])) | 0;
      if (mail.test(lines[j])) sum++;
    }
    sum = (sum + text.replace(/\d+/g, "#").length) | 0;
    sum = (sum + text.split(/\s+/).length) | 0;
    for (var hit of text.matchAll(/user(\d+)/g)) sum = (sum + hit[1].length) | 0;
    sum = (sum + text.replace(/(\w+)@(\w+)/g, "$2 at $1").length) | 0;
  }
  return sum;
}
run();
