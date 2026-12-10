// Object allocation: short-lived object literals, a binary tree, and a linked list.
function Node(left, right, v) { this.left = left; this.right = right; this.v = v; }
function build(depth, v) {
  if (depth === 0) return new Node(null, null, v);
  return new Node(build(depth - 1, v * 2), build(depth - 1, v * 2 + 1), v);
}
function check(n) {
  if (n.left === null) return n.v & 3;
  return (check(n.left) + check(n.right) + 1) | 0;
}
function run() {
  var sum = 0;
  for (var round = 0; round < 12; round++) sum = (sum + check(build(13, 1))) | 0;
  for (var i = 0; i < 150000; i++) {
    var o = { a: i, b: i + 1, c: [i, i] };
    sum = (sum + o.a + o.b + o.c.length) | 0;
  }
  var head = null;
  for (var j = 0; j < 100000; j++) head = { next: head, v: j };
  for (var n = head; n !== null; n = n.next) sum = (sum + n.v) | 0;
  return sum;
}
run();
