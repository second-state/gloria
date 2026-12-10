// JSON: stringify a tree of objects and arrays, parse the text, and read the result.
function make(depth, i) {
  if (depth === 0) return { id: i, name: "item" + i, tags: ["a", "b", "c"], score: i * 1.5, ok: (i & 1) === 0, none: null };
  var kids = [];
  for (var k = 0; k < 4; k++) kids.push(make(depth - 1, i * 4 + k));
  return { depth: depth, label: "node \"" + i + "\"\n", kids: kids };
}
function count(o) {
  if (o.kids === undefined) return o.id & 7;
  var n = 0;
  for (var i = 0; i < o.kids.length; i++) n += count(o.kids[i]);
  return n + o.label.length;
}
function run() {
  var tree = make(5, 1);
  var sum = 0;
  for (var round = 0; round < 30; round++) {
    var text = JSON.stringify(tree);
    var back = JSON.parse(text);
    sum = (sum + text.length + count(back)) | 0;
  }
  sum = (sum + JSON.stringify(tree, null, 2).length) | 0;
  return sum;
}
run();
