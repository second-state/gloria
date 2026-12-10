// A larger program: a tokenizer, a parser, and an evaluator for arithmetic expressions with variables.
// It mixes string scanning, object allocation, switch statements, recursion, a Map, and arrays.
function tokenize(src) {
  var tokens = [];
  var i = 0, n = src.length;
  while (i < n) {
    var c = src.charCodeAt(i);
    if (c === 32) { i++; continue; }
    if (c >= 48 && c <= 57) {
      var start = i;
      while (i < n && ((c = src.charCodeAt(i)) >= 48 && c <= 57 || c === 46)) i++;
      tokens.push({ type: "num", value: parseFloat(src.slice(start, i)) });
    } else if (c >= 97 && c <= 122) {
      var s = i;
      while (i < n && (c = src.charCodeAt(i)) >= 97 && c <= 122) i++;
      tokens.push({ type: "name", value: src.slice(s, i) });
    } else {
      tokens.push({ type: src[i], value: null });
      i++;
    }
  }
  tokens.push({ type: "end", value: null });
  return tokens;
}

function Parser(tokens) { this.tokens = tokens; this.pos = 0; }
Parser.prototype.peek = function () { return this.tokens[this.pos].type; };
Parser.prototype.next = function () { return this.tokens[this.pos++]; };
Parser.prototype.expr = function () {
  var left = this.term();
  for (;;) {
    var t = this.peek();
    if (t !== "+" && t !== "-") return left;
    this.pos++;
    left = { op: t, left: left, right: this.term() };
  }
};
Parser.prototype.term = function () {
  var left = this.unary();
  for (;;) {
    var t = this.peek();
    if (t !== "*" && t !== "/" && t !== "%") return left;
    this.pos++;
    left = { op: t, left: left, right: this.unary() };
  }
};
Parser.prototype.unary = function () {
  if (this.peek() === "-") { this.pos++; return { op: "neg", left: this.unary(), right: null }; }
  return this.atom();
};
Parser.prototype.atom = function () {
  var t = this.next();
  switch (t.type) {
    case "num": return { op: "num", left: t.value, right: null };
    case "name": return { op: "var", left: t.value, right: null };
    case "(": {
      var e = this.expr();
      this.pos++;
      return e;
    }
    default: throw new Error("unexpected " + t.type);
  }
};

function evaluate(node, env) {
  switch (node.op) {
    case "num": return node.left;
    case "var": return env.get(node.left);
    case "neg": return -evaluate(node.left, env);
    case "+": return evaluate(node.left, env) + evaluate(node.right, env);
    case "-": return evaluate(node.left, env) - evaluate(node.right, env);
    case "*": return evaluate(node.left, env) * evaluate(node.right, env);
    case "/": return evaluate(node.left, env) / evaluate(node.right, env);
    case "%": return evaluate(node.left, env) % evaluate(node.right, env);
  }
  throw new Error("unknown node");
}

function run() {
  var sources = [
    "a * (b + 3) - c / 2 + 17 % 5",
    "(a + b) * (a - b) / (c + 1.5) - -a",
    "x * x * x - 3 * x * y + y * y - 42",
    "((a + 1) * (b + 2) * (c + 3)) % 1000 + x / (y + 0.25)",
    "-(a - b - c - x - y) * 2.5 + (a * b * c) / (x + y + 1)"
  ];
  var env = new Map();
  var sum = 0;
  for (var round = 0; round < 1200; round++) {
    env.set("a", round); env.set("b", round % 7); env.set("c", round % 13);
    env.set("x", round * 0.5); env.set("y", (round % 5) + 1);
    for (var i = 0; i < sources.length; i++) {
      var tree = new Parser(tokenize(sources[i])).expr();
      for (var k = 0; k < 4; k++) sum += evaluate(tree, env);
    }
  }
  return Math.round(sum);
}
run();
