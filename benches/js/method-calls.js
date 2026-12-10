// Method calls: methods on a prototype, one call site with one shape and one call site with three shapes.
function Circle(r) { this.r = r; }
Circle.prototype.area = function () { return 3 * this.r * this.r; };
Circle.prototype.grow = function (n) { this.r = (this.r + n) & 15; return this; };
function Square(s) { this.s = s; }
Square.prototype.area = function () { return this.s * this.s; };
function Rect(w, h) { this.w = w; this.h = h; }
Rect.prototype.area = function () { return this.w * this.h; };

function run() {
  var c = new Circle(2);
  var shapes = [new Circle(1), new Square(2), new Rect(3, 4), new Square(5), new Circle(6), new Rect(1, 7)];
  var sum = 0;
  for (var i = 0; i < 300000; i++) {
    sum = (sum + c.grow(i & 3).area()) | 0;
    sum = (sum + shapes[i % 6].area()) | 0;
  }
  return sum;
}
run();
