// Double arithmetic: a Mandelbrot set and a numeric integration with Math functions.
function mandel(size, maxIter) {
  var inside = 0;
  for (var py = 0; py < size; py++) {
    for (var px = 0; px < size; px++) {
      var cr = (px / size) * 3.0 - 2.0, ci = (py / size) * 2.0 - 1.0;
      var zr = 0.0, zi = 0.0, it = 0;
      while (it < maxIter && zr * zr + zi * zi < 4.0) {
        var t = zr * zr - zi * zi + cr;
        zi = 2.0 * zr * zi + ci;
        zr = t;
        it++;
      }
      if (it === maxIter) inside++;
    }
  }
  return inside;
}
function integrate(n) {
  var sum = 0.0, dx = 1.0 / n;
  for (var i = 0; i < n; i++) {
    var x = (i + 0.5) * dx;
    sum += Math.sqrt(1.0 - x * x) * dx + Math.sin(x) * 1e-9;
  }
  return sum * 4.0;
}
mandel(120, 60) + Math.floor(integrate(200000) * 1e6);
