// Property access: own data properties, and properties on a prototype chain of three objects.
function Point(x, y, z) {
  this.x = x;
  this.y = y;
  this.z = z;
}
var base = { scale: 3, offset: 7 };
var middle = Object.create(base);
middle.bias = 11;
var leaf = Object.create(middle);
leaf.own = 1;

function run() {
  var p = new Point(1, 2, 3);
  var sum = 0;
  for (var i = 0; i < 400000; i++) {
    p.x = p.y + 1;
    p.y = p.z + 2;
    p.z = (p.x + i) & 1023;
    sum = (sum + p.x + p.y + p.z) | 0;
    sum = (sum + leaf.own + leaf.bias + leaf.scale + leaf.offset) | 0;
  }
  return sum;
}
run();
