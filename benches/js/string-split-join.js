// split, join, and the common string methods.
function run() {
  var words = [];
  for (var i = 0; i < 2000; i++) words.push("word" + (i * 7 % 311));
  var line = words.join(" ");
  var sum = 0;
  for (var round = 0; round < 200; round++) {
    var parts = line.split(" ");
    sum = (sum + parts.length) | 0;
    var joined = parts.join(",");
    sum = (sum + joined.length + joined.indexOf("word310") + joined.lastIndexOf("word7")) | 0;
    var up = joined.toUpperCase().slice(100, 400).trim().replace("WORD", "x");
    sum = (sum + up.length + (up.startsWith("x") ? 1 : 0)) | 0;
    var chars = line.substring(0, 3000).split("");
    sum = (sum + chars.length) | 0;
  }
  return sum;
}
run();
