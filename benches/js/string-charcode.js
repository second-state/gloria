// Strings by index: charCodeAt, s[i], length, and String.fromCharCode in loops.
function run() {
  var text = "";
  for (var i = 0; i < 200; i++) text += "The quick brown fox jumps over the lazy dog. ";
  var h = 0, vowels = 0;
  for (var round = 0; round < 40; round++) {
    for (var j = 0; j < text.length; j++) {
      h = ((h << 5) - h + text.charCodeAt(j)) | 0;
      var c = text[j];
      if (c === "a" || c === "e" || c === "i" || c === "o" || c === "u") vowels++;
    }
  }
  var out = "";
  for (var k = 0; k < 20000; k++) out = String.fromCharCode(65 + (k % 26)) + out.substring(0, 20);
  return h + vowels + out.length + out.indexOf("Q");
}
run();
