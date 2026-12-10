// A larger program: a ray tracer with spheres, a plane, one light, shadows, and reflections.
// It allocates many small vector objects and calls many short methods.
class Vec {
  constructor(x, y, z) { this.x = x; this.y = y; this.z = z; }
  add(o) { return new Vec(this.x + o.x, this.y + o.y, this.z + o.z); }
  sub(o) { return new Vec(this.x - o.x, this.y - o.y, this.z - o.z); }
  scale(k) { return new Vec(this.x * k, this.y * k, this.z * k); }
  dot(o) { return this.x * o.x + this.y * o.y + this.z * o.z; }
  norm() { var l = Math.sqrt(this.dot(this)); return new Vec(this.x / l, this.y / l, this.z / l); }
}

class Sphere {
  constructor(center, radius, color, mirror) {
    this.center = center; this.radius = radius; this.color = color; this.mirror = mirror;
  }
  hit(origin, dir) {
    var oc = origin.sub(this.center);
    var b = oc.dot(dir);
    var c = oc.dot(oc) - this.radius * this.radius;
    var disc = b * b - c;
    if (disc < 0) return -1;
    var t = -b - Math.sqrt(disc);
    return t > 1e-4 ? t : -1;
  }
  normalAt(p) { return p.sub(this.center).norm(); }
  colorAt(p) { return this.color; }
}

class Floor {
  constructor(y, mirror) { this.y = y; this.mirror = mirror; this.up = new Vec(0, 1, 0); }
  hit(origin, dir) {
    if (dir.y > -1e-6) return -1;
    var t = (this.y - origin.y) / dir.y;
    return t > 1e-4 ? t : -1;
  }
  normalAt(p) { return this.up; }
  colorAt(p) {
    var check = (Math.floor(p.x) + Math.floor(p.z)) & 1;
    return check ? new Vec(0.9, 0.9, 0.9) : new Vec(0.2, 0.2, 0.3);
  }
}

class Scene {
  constructor() {
    this.things = [
      new Sphere(new Vec(0, 1, 4), 1, new Vec(0.9, 0.2, 0.2), 0.3),
      new Sphere(new Vec(-2.2, 0.7, 5), 0.7, new Vec(0.2, 0.8, 0.3), 0.1),
      new Sphere(new Vec(1.9, 0.5, 3), 0.5, new Vec(0.2, 0.3, 0.9), 0.6),
      new Floor(0, 0.25)
    ];
    this.light = new Vec(-4, 6, -1);
    this.sky = new Vec(0.5, 0.7, 1.0);
  }
  nearest(origin, dir) {
    var best = null, bestT = 1e30;
    for (var i = 0; i < this.things.length; i++) {
      var t = this.things[i].hit(origin, dir);
      if (t > 0 && t < bestT) { bestT = t; best = this.things[i]; }
    }
    this.lastT = bestT;
    return best;
  }
  trace(origin, dir, depth) {
    var thing = this.nearest(origin, dir);
    if (thing === null) return this.sky;
    var p = origin.add(dir.scale(this.lastT));
    var n = thing.normalAt(p);
    var toLight = this.light.sub(p).norm();
    var lit = Math.max(0, n.dot(toLight));
    if (lit > 0 && this.nearest(p, toLight) !== null) lit *= 0.3;
    var color = thing.colorAt(p).scale(0.15 + 0.85 * lit);
    if (depth > 0 && thing.mirror > 0) {
      var r = dir.sub(n.scale(2 * dir.dot(n)));
      var reflected = this.trace(p, r, depth - 1);
      color = color.scale(1 - thing.mirror).add(reflected.scale(thing.mirror));
    }
    return color;
  }
}

function run() {
  var scene = new Scene();
  var w = 96, h = 72;
  var eye = new Vec(0, 1.2, -2);
  var sum = 0;
  for (var y = 0; y < h; y++) {
    for (var x = 0; x < w; x++) {
      var dir = new Vec((x - w / 2) / w, (h / 2 - y) / w, 1).norm();
      var c = scene.trace(eye, dir, 3);
      sum += Math.floor(c.x * 255) + Math.floor(c.y * 255) * 3 + Math.floor(c.z * 255) * 7;
    }
  }
  return sum;
}
run();
