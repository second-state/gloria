// The parts of the canvas bindings that need no native state: `ImageData`, `TextMetrics`, `DOMMatrix`,
// `DOMPoint`, the methods of the 2D context that take a dictionary or give an object, `createImageBitmap`, and
// `OffscreenCanvas.convertToBlob`. A document and a worker evaluate the file; a worker has no `canvas` element
// (`S.dom` is false there).
//
// The members of the standard that are not here, not in `canvas.rs`, and not in `offscreen.rs` are not defined
// on purpose: `drawFocusIfNeeded`, `fontKerning`, `fontStretch`, `fontVariantCaps`, `textRendering`,
// `captureStream`, and the `contextlost` and `contextrestored` events.
//
// The value of the file is a function. `$` has the internal functions of Rust (`canvas.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, mix, fail, setTimer, str, num, member, trimAscii } = S;
  const P = (name) => win[name].prototype;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  // The largest number of pixels of one ImageData object: the limit of the bitmap of a canvas.
  const MAX_PIXELS = 16 * 1024 * 1024;

  // ---- DOMPoint ----

  // The members of a `DOMPointInit` dictionary of a script, in the order of Web IDL (w, x, y, z): [x, y, z, w].
  const pointInit = (init) => {
    const read = (name, dflt) => { const v = member(init, name); return v === undefined ? dflt : num(v); };
    const w = read('w', 1), x = read('x', 0), y = read('y', 0), z = read('z', 0);
    return [x, y, z, w];
  };
  let setPoint, pointPart, pointParts, applyMatrix;
  class DOMPointReadOnly {
    #p;
    constructor(x = 0, y = 0, z = 0, w = 1) { this.#p = [num(x), num(y), num(z), num(w)]; }
    get x() { return this.#p[0]; }
    get y() { return this.#p[1]; }
    get z() { return this.#p[2]; }
    get w() { return this.#p[3]; }
    matrixTransform(matrix = undefined) { const m = DOMMatrixReadOnly.fromMatrix(matrix); return applyMatrix(m, this.#p.slice()); }
    toJSON() { const p = this.#p; return { x: p[0], y: p[1], z: p[2], w: p[3] }; }
    static fromPoint(p = undefined) { const [x, y, z, w] = pointInit(p); return new DOMPointReadOnly(x, y, z, w); }
    static { setPoint = (o, i, v) => { o.#p[i] = num(v); }; pointPart = (o, i) => o.#p[i]; pointParts = (o) => (#p in o ? o.#p : null); }
  }
  class DOMPoint extends DOMPointReadOnly {
    get x() { return super.x; }
    set x(v) { setPoint(this, 0, v); }
    get y() { return super.y; }
    set y(v) { setPoint(this, 1, v); }
    get z() { return super.z; }
    set z(v) { setPoint(this, 2, v); }
    get w() { return super.w; }
    set w(v) { setPoint(this, 3, v); }
    static fromPoint(p = undefined) { const [x, y, z, w] = pointInit(p); return new DOMPoint(x, y, z, w); }
  }
  tag(DOMPointReadOnly, 'DOMPointReadOnly');
  tag(DOMPoint, 'DOMPoint');
  expose('DOMPointReadOnly', DOMPointReadOnly);
  expose('DOMPoint', DOMPoint);
  S.cloned(DOMPoint, pointParts, (...p) => new DOMPoint(...p));
  S.cloned(DOMPointReadOnly, pointParts, (...p) => new DOMPointReadOnly(...p));

  // ---- DOMMatrix ----

  // A matrix is 16 numbers in column-major order: m11, m12, m13, m14, m21, ...
  const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const NAMES = ['m11', 'm12', 'm13', 'm14', 'm21', 'm22', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm41', 'm42', 'm43', 'm44'];
  const ALIASES = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13 };
  // The indexes that are 0 or 1 in a 2D matrix.
  const FLAT = [2, 3, 6, 7, 8, 9, 11, 14];
  const from2d = (v) => [v[0], v[1], 0, 0, v[2], v[3], 0, 0, 0, 0, 1, 0, v[4], v[5], 0, 1];
  // The product A B: the transform that applies B first.
  const product = (a, b) => {
    const out = new Array(16);
    for (let col = 0; col < 4; col++) {
      for (let row = 0; row < 4; row++) {
        let sum = 0;
        for (let k = 0; k < 4; k++) sum += a[k * 4 + row] * b[col * 4 + k];
        out[col * 4 + row] = sum;
      }
    }
    return out;
  };
  const inverse = (m, flat) => {
    if (flat) {
      // The closed form for a 2D matrix is exact for the usual values.
      const det = m[0] * m[5] - m[1] * m[4];
      if (det === 0 || !Number.isFinite(det)) return null;
      const [a, b, c, d] = [m[5] / det, -m[1] / det, -m[4] / det, m[0] / det];
      return from2d([a, b, c, d, -(a * m[12] + c * m[13]), -(b * m[12] + d * m[13])]);
    }
    // Gauss-Jordan elimination with a pivot for each column. `a[row][col]`.
    const a = [0, 1, 2, 3].map((row) => [0, 1, 2, 3].map((col) => m[col * 4 + row]).concat([0, 1, 2, 3].map((col) => (col === row ? 1 : 0))));
    for (let col = 0; col < 4; col++) {
      let pivot = col;
      for (let row = col + 1; row < 4; row++) if (Math.abs(a[row][col]) > Math.abs(a[pivot][col])) pivot = row;
      if (!(Math.abs(a[pivot][col]) > 0) || !Number.isFinite(a[pivot][col])) return null;
      [a[col], a[pivot]] = [a[pivot], a[col]];
      const scale = a[col][col];
      for (let k = 0; k < 8; k++) a[col][k] /= scale;
      for (let row = 0; row < 4; row++) {
        if (row === col) continue;
        const factor = a[row][col];
        if (factor !== 0) for (let k = 0; k < 8; k++) a[row][k] -= factor * a[col][k];
      }
    }
    const out = new Array(16);
    for (let col = 0; col < 4; col++) for (let row = 0; row < 4; row++) out[col * 4 + row] = a[row][col + 4];
    return out;
  };
  const same = (a, b) => a === b || (Number.isNaN(a) && Number.isNaN(b));
  // The members of `DOMMatrix2DInit` and of `DOMMatrixInit`, in the order of Web IDL.
  const MEMBERS_2D = ['a', 'b', 'c', 'd', 'e', 'f', 'm11', 'm12', 'm21', 'm22', 'm41', 'm42'];
  const MEMBERS_3D = ['m13', 'm14', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm43', 'm44'];
  // The values of a `DOMMatrixInit` dictionary of a script: [the 16 numbers, is2D].
  const fromInit = (init) => {
    if (init === undefined || init === null) return [IDENTITY.slice(), true];
    // The conversion of the dictionary: each member that is present, as a number.
    const v = { __proto__: null };
    for (const name of MEMBERS_2D) { const x = member(init, name); if (x !== undefined) v[name] = num(x); }
    const is2D = member(init, 'is2D');
    for (const name of MEMBERS_3D) { const x = member(init, name); if (x !== undefined) v[name] = num(x); }
    const m = IDENTITY.slice();
    for (const [alias, index] of Object.entries(ALIASES)) {
      const short = v[alias], long = v[NAMES[index]];
      if (short !== undefined && long !== undefined && !same(short, long)) throw new TypeError(`The matrix has two values for ${alias}`);
      const value = short !== undefined ? short : long;
      if (value !== undefined) m[index] = value;
    }
    let flat = true;
    for (const index of FLAT) {
      const value = v[NAMES[index]];
      if (value === undefined) continue;
      m[index] = value;
      if (m[index] !== 0) flat = false;
    }
    if (v.m33 !== undefined) { m[10] = v.m33; if (m[10] !== 1) flat = false; }
    if (v.m44 !== undefined) { m[15] = v.m44; if (m[15] !== 1) flat = false; }
    if (is2D !== undefined) {
      if (is2D && !flat) throw new TypeError('The matrix says that it is 2D, and it has a 3D value');
      flat = Boolean(is2D);
    }
    return [m, flat];
  };
  // The values of a matrix argument: a matrix of the bindings gives its own state, and each other value is a
  // `DOMMatrixInit` dictionary.
  const matrixOf = (v) => (isMatrix(v) ? state(v) : fromInit(v));
  // The six numbers of a 2D matrix of a `DOMMatrix2DInit` dictionary.
  const init2d = (init) => {
    const [m, flat] = matrixOf(init);
    if (!flat) throw new TypeError('The matrix is not a 2D matrix');
    return [m[0], m[1], m[4], m[5], m[12], m[13]];
  };
  // The matrix of a transform list of CSS with absolute lengths: `matrix()`, `translate()`, `scale()`, `rotate()`, ...
  const parseTransform = (text) => {
    let m = IDENTITY.slice(), flat = true;
    const source = trimAscii(text);
    if (source === '' || source === 'none') return [m, true];
    const pattern = /[\t\n\f\r ]*([a-zA-Z0-9]+)\(([^()]*)\)[\t\n\f\r ]*/y;
    let at = 0;
    const angle = (v) => {
      const match = /^(-?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(deg|rad|grad|turn)?$/i.exec(trimAscii(v));
      if (!match || (!match[2] && Number(match[1]) !== 0)) throw new DOMException('The transform has an angle that does not parse', 'SyntaxError');
      const n = Number(match[1]);
      return { deg: n, rad: n * 180 / Math.PI, grad: n * 0.9, turn: n * 360 }[(match[2] || 'deg').toLowerCase()];
    };
    const length = (v) => {
      const match = /^(-?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(px)?$/i.exec(trimAscii(v));
      if (!match || (!match[2] && Number(match[1]) !== 0)) throw new DOMException('The transform has a length that is not absolute', 'SyntaxError');
      return Number(match[1]);
    };
    const number = (v) => {
      // `Number` would accept more: white space of JavaScript, `0x10`, and `Infinity`.
      const match = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?$/i.exec(trimAscii(v));
      if (!match) throw new DOMException('The transform has a number that does not parse', 'SyntaxError');
      return Number(match[0]);
    };
    while (at < source.length) {
      pattern.lastIndex = at;
      const match = pattern.exec(source);
      if (!match) throw new DOMException('The transform does not parse', 'SyntaxError');
      at = pattern.lastIndex;
      const args = match[2].split(',');
      const name = match[1].toLowerCase();
      // A `switch`: a chain of `else if` nests one level for each branch, and the parser has a limit of the stack.
      const n = args.length, tan = (v) => Math.tan(angle(v) * Math.PI / 180);
      let step = null;
      switch (name) {
      case 'matrix': if (n === 6) step = from2d(args.map(number)); break;
      case 'matrix3d': if (n === 16) { step = args.map(number); flat = false; } break;
      case 'translate': if (n <= 2) step = from2d([1, 0, 0, 1, length(args[0]), n > 1 ? length(args[1]) : 0]); break;
      case 'translatex': if (n === 1) step = from2d([1, 0, 0, 1, length(args[0]), 0]); break;
      case 'translatey': if (n === 1) step = from2d([1, 0, 0, 1, 0, length(args[0])]); break;
      case 'scale': if (n <= 2) step = from2d([number(args[0]), 0, 0, number(args[n - 1]), 0, 0]); break;
      case 'scalex': if (n === 1) step = from2d([number(args[0]), 0, 0, 1, 0, 0]); break;
      case 'scaley': if (n === 1) step = from2d([1, 0, 0, number(args[0]), 0, 0]); break;
      case 'rotate': if (n === 1) step = rotation(0, 0, 1, angle(args[0])); break;
      case 'skewx': if (n === 1) step = from2d([1, 0, tan(args[0]), 1, 0, 0]); break;
      case 'skewy': if (n === 1) step = from2d([1, tan(args[0]), 0, 1, 0, 0]); break;
      case 'skew': if (n <= 2) step = from2d([1, n > 1 ? tan(args[1]) : 0, tan(args[0]), 1, 0, 0]); break;
      }
      if (!step) throw new DOMException(`The transform function ${match[1]} is not supported in a matrix`, 'SyntaxError');
      m = product(m, step);
    }
    return [m, flat];
  };
  // The matrix of a rotation around an axis. The angle is in degrees.
  const rotation = (x, y, z, degrees) => {
    const size = Math.hypot(x, y, z);
    if (size === 0) return IDENTITY.slice();
    x /= size; y /= size; z /= size;
    const half = degrees * Math.PI / 360;
    const sc = Math.sin(half) * Math.cos(half), sq = Math.sin(half) ** 2;
    return [
      1 - 2 * (y * y + z * z) * sq, 2 * (x * y * sq + z * sc), 2 * (x * z * sq - y * sc), 0,
      2 * (x * y * sq - z * sc), 1 - 2 * (x * x + z * z) * sq, 2 * (y * z * sq + x * sc), 0,
      2 * (x * z * sq + y * sc), 2 * (y * z * sq - x * sc), 1 - 2 * (x * x + y * y) * sq, 0,
      0, 0, 0, 1,
    ];
  };
  let state, setState, make, isMatrix;
  // The numbers of a `Float32Array` or a `Float64Array` (Web IDL checks the type of the argument).
  // The getter of `Symbol.toStringTag` of the typed arrays is a brand check: it gives the name of the type.
  const typedName = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag).get;
  const floats = (array, type) => {
    if (typedName.call(array) !== type + 'Array') throw new TypeError(`The argument is not a ${type}Array`);
    return Array.from(array);
  };
  // The matrix of a list of 6 or 16 numbers of the bindings.
  const fromValues = (values) => {
    if (values.length === 6) return [from2d(values), true];
    if (values.length === 16) return [values, false];
    throw new TypeError('A matrix needs 6 or 16 numbers');
  };
  class DOMMatrixReadOnly {
    #m;
    #flat;
    constructor(init = undefined) {
      if (init === undefined) { this.#m = IDENTITY.slice(); this.#flat = true; return; }
      // `(DOMString or sequence<unrestricted double>)`: an object with an iterator is a sequence.
      const list = init !== null && (typeof init === 'object' || typeof init === 'function') ? $.sequence(init, num) : null;
      if (list === null) { [this.#m, this.#flat] = parseTransform(str(init)); return; }
      [this.#m, this.#flat] = fromValues(list);
    }
    static {
      state = (o) => [o.#m, o.#flat];
      setState = (o, m, flat) => { o.#m = m; o.#flat = flat; return o; };
      make = (C, m, flat) => setState(new C(), m, flat);
      isMatrix = (o) => o !== null && typeof o === 'object' && #m in o;
    }
    static fromMatrix(other = undefined) { const [m, flat] = matrixOf(other); return make(DOMMatrixReadOnly, m.slice(), flat); }
    static fromFloat32Array(array) { const [m, flat] = fromValues(floats(array, 'Float32')); return make(DOMMatrixReadOnly, m, flat); }
    static fromFloat64Array(array) { const [m, flat] = fromValues(floats(array, 'Float64')); return make(DOMMatrixReadOnly, m, flat); }
    get is2D() { return this.#flat; }
    get isIdentity() { return this.#m.every((v, i) => v === IDENTITY[i]); }
    translate(tx = 0, ty = 0, tz = 0) { return DOMMatrix.fromMatrix(this).translateSelf(tx, ty, tz); }
    scale(sx = undefined, sy, sz, ox, oy, oz) { return DOMMatrix.fromMatrix(this).scaleSelf(sx, sy, sz, ox, oy, oz); }
    scaleNonUniform(sx = 1, sy = 1) { return DOMMatrix.fromMatrix(this).scaleSelf(sx, sy, 1, 0, 0, 0); }
    scale3d(scale = undefined, ox, oy, oz) { return DOMMatrix.fromMatrix(this).scale3dSelf(scale, ox, oy, oz); }
    rotate(rx = undefined, ry, rz) { return DOMMatrix.fromMatrix(this).rotateSelf(rx, ry, rz); }
    rotateFromVector(x = undefined, y) { return DOMMatrix.fromMatrix(this).rotateFromVectorSelf(x, y); }
    rotateAxisAngle(x = undefined, y, z, angle) { return DOMMatrix.fromMatrix(this).rotateAxisAngleSelf(x, y, z, angle); }
    skewX(sx = undefined) { return DOMMatrix.fromMatrix(this).skewXSelf(sx); }
    skewY(sy = undefined) { return DOMMatrix.fromMatrix(this).skewYSelf(sy); }
    multiply(other = undefined) { return DOMMatrix.fromMatrix(this).multiplySelf(other); }
    flipX() { return make(DOMMatrix, product(this.#m, from2d([-1, 0, 0, 1, 0, 0])), this.#flat); }
    flipY() { return make(DOMMatrix, product(this.#m, from2d([1, 0, 0, -1, 0, 0])), this.#flat); }
    inverse() { return DOMMatrix.fromMatrix(this).invertSelf(); }
    transformPoint(point = undefined) {
      if (!isMatrix(this)) throw new TypeError('Illegal invocation');
      return applyMatrix(this, pointInit(point));
    }
    static {
      // The point `p` ([x, y, z, w]) with the transform of the matrix `o`.
      applyMatrix = (o, p) => {
        const m = o.#m;
        const out = [0, 1, 2, 3].map((row) => m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row] * p[3]);
        return new DOMPoint(out[0], out[1], out[2], out[3]);
      };
    }
    toFloat32Array() { return new Float32Array(this.#m); }
    toFloat64Array() { return new Float64Array(this.#m); }
    toString() {
      if (this.#m.some((v) => !Number.isFinite(v))) fail('InvalidStateError', 'The matrix has a value that is not finite');
      const m = this.#m;
      return this.#flat ? `matrix(${[m[0], m[1], m[4], m[5], m[12], m[13]].join(', ')})` : `matrix3d(${m.join(', ')})`;
    }
    toJSON() {
      const out = {};
      // Web IDL, the default `toJSON`: the getters of the interface, also if the object has own properties.
      const get = (k) => Reflect.get(DOMMatrixReadOnly.prototype, k, this);
      for (const alias of Object.keys(ALIASES)) out[alias] = get(alias);
      for (const name of NAMES) out[name] = get(name);
      out.is2D = get('is2D');
      out.isIdentity = get('isIdentity');
      return out;
    }
  }
  class DOMMatrix extends DOMMatrixReadOnly {
    static fromMatrix(other = undefined) { const [m, flat] = matrixOf(other); return make(DOMMatrix, m.slice(), flat); }
    static fromFloat32Array(array) { const [m, flat] = fromValues(floats(array, 'Float32')); return make(DOMMatrix, m, flat); }
    static fromFloat64Array(array) { const [m, flat] = fromValues(floats(array, 'Float64')); return make(DOMMatrix, m, flat); }
    multiplySelf(other = undefined) {
      const [o, otherFlat] = matrixOf(other), [m, flat] = state(this);
      setState(this, product(m, o), flat && otherFlat);
      return this;
    }
    preMultiplySelf(other = undefined) {
      const [o, otherFlat] = matrixOf(other), [m, flat] = state(this);
      setState(this, product(o, m), flat && otherFlat);
      return this;
    }
    #apply(step, flat) { const [m, was] = state(this); setState(this, product(m, step), was && flat); return this; }
    translateSelf(tx = 0, ty = 0, tz = 0) {
      [tx, ty, tz] = [num(tx), num(ty), num(tz)];
      return this.#apply([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, tx, ty, tz, 1], tz === 0);
    }
    scaleSelf(sx = 1, sy, sz = 1, ox = 0, oy = 0, oz = 0) {
      sx = num(sx);
      sy = sy === undefined ? sx : num(sy);
      [sz, ox, oy, oz] = [num(sz), num(ox), num(oy), num(oz)];
      DOMMatrix.prototype.translateSelf.call(this, ox, oy, oz);
      this.#apply([sx, 0, 0, 0, 0, sy, 0, 0, 0, 0, sz, 0, 0, 0, 0, 1], sz === 1);
      return DOMMatrix.prototype.translateSelf.call(this, -ox, -oy, -oz);
    }
    scale3dSelf(scale = 1, ox = 0, oy = 0, oz = 0) { return DOMMatrix.prototype.scaleSelf.call(this, scale, scale, scale, ox, oy, oz); }
    rotateSelf(rx = 0, ry, rz) {
      // One argument is a rotation around the z axis.
      if (ry === undefined && rz === undefined) { rz = rx; rx = 0; ry = 0; }
      [rx, ry, rz] = [num(rx), num(ry ?? 0), num(rz ?? 0)];
      this.#apply(rotation(0, 0, 1, rz), true);
      if (ry !== 0) this.#apply(rotation(0, 1, 0, ry), false);
      if (rx !== 0) this.#apply(rotation(1, 0, 0, rx), false);
      return this;
    }
    rotateFromVectorSelf(x = 0, y = 0) {
      [x, y] = [num(x), num(y)];
      return x === 0 && y === 0 ? this : this.#apply(rotation(0, 0, 1, Math.atan2(y, x) * 180 / Math.PI), true);
    }
    rotateAxisAngleSelf(x = 0, y = 0, z = 0, angle = 0) {
      [x, y, z, angle] = [num(x), num(y), num(z), num(angle)];
      return this.#apply(rotation(x, y, z, angle), x === 0 && y === 0);
    }
    skewXSelf(sx = 0) { return this.#apply(from2d([1, 0, Math.tan(num(sx) * Math.PI / 180), 1, 0, 0]), true); }
    skewYSelf(sy = 0) { return this.#apply(from2d([1, Math.tan(num(sy) * Math.PI / 180), 0, 1, 0, 0]), true); }
    invertSelf() {
      const [m, flat] = state(this);
      const out = inverse(m, flat);
      // A matrix without an inverse becomes a matrix of NaN that is not 2D.
      setState(this, out ?? new Array(16).fill(NaN), out ? flat : false);
      return this;
    }
    setMatrixValue(text) { const [m, flat] = parseTransform(str(text)); setState(this, m, flat); return this; }
  }
  NAMES.forEach((name, index) => {
    Object.defineProperty(DOMMatrixReadOnly.prototype, name, { get() { return state(this)[0][index]; }, enumerable: true, configurable: true });
    Object.defineProperty(DOMMatrix.prototype, name, {
      get() { return state(this)[0][index]; },
      set(v) { const n = num(v); const [m, flat] = state(this); m[index] = n; if (FLAT.includes(index) || index === 10 || index === 15) setState(this, m, flat && m[index] === IDENTITY[index]); },
      enumerable: true, configurable: true,
    });
  });
  for (const [alias, index] of Object.entries(ALIASES)) {
    Object.defineProperty(DOMMatrixReadOnly.prototype, alias, { get() { return state(this)[0][index]; }, enumerable: true, configurable: true });
    Object.defineProperty(DOMMatrix.prototype, alias, { get() { return state(this)[0][index]; }, set(v) { const n = num(v); const [m] = state(this); m[index] = n; }, enumerable: true, configurable: true });
  }
  tag(DOMMatrixReadOnly, 'DOMMatrixReadOnly');
  tag(DOMMatrix, 'DOMMatrix');
  expose('DOMMatrixReadOnly', DOMMatrixReadOnly);
  expose('DOMMatrix', DOMMatrix);
  if (S.dom) expose('WebKitCSSMatrix', DOMMatrix);
  const matrixParts = (o) => { if (!isMatrix(o)) return null; const [m, flat] = state(o); return [...m, flat]; };
  S.cloned(DOMMatrix, matrixParts, (...v) => make(DOMMatrix, v, v.pop()));
  S.cloned(DOMMatrixReadOnly, matrixParts, (...v) => make(DOMMatrixReadOnly, v, v.pop()));
  // For `svg.js`: the six numbers of a `DOMMatrix2DInit` of a script, and a matrix of six numbers.
  S.matrix2d = init2d;
  S.matrixFrom = (v) => make(DOMMatrix, from2d(v), true);

  // ---- DOMQuad (Geometry Interfaces, section 5) ----

  let quadPoints;
  class DOMQuad {
    #p;
    constructor(p1 = undefined, p2 = undefined, p3 = undefined, p4 = undefined) { this.#p = [p1, p2, p3, p4].map((p) => new DOMPoint(...pointInit(p))); }
    static fromRect(other = undefined) {
      const [h, w, x, y] = ['height', 'width', 'x', 'y'].map((name) => num(member(other, name) ?? 0));
      return quadOf([x, y], [x + w, y], [x + w, y + h], [x, y + h]);
    }
    static fromQuad(other = undefined) { return new DOMQuad(...['p1', 'p2', 'p3', 'p4'].map((name) => member(other, name))); }
    get p1() { return this.#p[0]; }
    get p2() { return this.#p[1]; }
    get p3() { return this.#p[2]; }
    get p4() { return this.#p[3]; }
    getBounds() {
      const ends = (i) => { const v = this.#p.map((p) => pointPart(p, i)); return v.some(Number.isNaN) ? [NaN, NaN] : [Math.min(...v), Math.max(...v)]; };
      const [left, right] = ends(0), [top, bottom] = ends(1);
      return S.rectList([left, top, right - left, bottom - top])[0];
    }
    toJSON() { const [p1, p2, p3, p4] = this.#p; return { p1, p2, p3, p4 }; }
    static { quadPoints = (o) => (#p in o ? o.#p.map(pointParts) : null); }
  }
  const quadOf = (...p) => new DOMQuad(...p.map(([x, y, z, w]) => ({ __proto__: null, x, y, z, w })));
  tag(DOMQuad, 'DOMQuad');
  expose('DOMQuad', DOMQuad);
  S.cloned(DOMQuad, quadPoints, quadOf);

  // ---- ImageData ----

  // `unsigned long`. A size of zero is an IndexSizeError of the steps, after the conversion of each argument.
  const toSize = (v) => num(v) >>> 0;
  const notZero = (n, what) => {
    if (n === 0) fail('IndexSizeError', `The ${what} of an ImageData is zero`);
    return n;
  };
  const colorSpace = (settings) => {
    let space = member(settings, 'colorSpace');
    if (space !== undefined) space = str(space);
    // The engine has the color space sRGB only.
    if (space !== undefined && space !== 'srgb') throw new TypeError(`The color space '${space}' is not supported`);
  };
  // The parts of an ImageData, and the brand check. A script can give an ImageData its own `data`, `width`, or
  // `height`, and a typed array its own `buffer` or `byteOffset`.
  let imageParts;
  const typedArrayProto = Object.getPrototypeOf(Uint8Array.prototype);
  const bufferOf = Object.getOwnPropertyDescriptor(typedArrayProto, 'buffer').get, offsetOf = Object.getOwnPropertyDescriptor(typedArrayProto, 'byteOffset').get;
  class ImageData {
    #data;
    #width;
    #height;
    static { imageParts = (v) => (v !== null && typeof v === 'object' && #data in v ? [v.#data, v.#width, v.#height] : null); }
    constructor(first, second, third = undefined, fourth) {
      if (arguments.length < 2) throw new TypeError('ImageData needs 2 arguments');
      if (ArrayBuffer.isView(first) && S.typedArrayName(first) === 'Uint8ClampedArray') {
        // Web IDL converts each argument before the steps read the data.
        const width = toSize(second);
        const given = third === undefined ? undefined : toSize(third);
        colorSpace(fourth);
        const length = S.viewParts(first)[4];
        if (length === 0 || length % 4 !== 0) fail('InvalidStateError', 'The length of the data is not a multiple of 4 that is more than zero');
        notZero(width, 'width');
        if ((length / 4) % width !== 0) fail('IndexSizeError', 'The length of the data is not a multiple of the width');
        const height = length / 4 / width;
        if (given !== undefined && notZero(given, 'height') !== height) fail('IndexSizeError', 'The height does not agree with the length of the data');
        [this.#data, this.#width, this.#height] = [first, width, height];
      } else {
        const width = toSize(first), height = toSize(second);
        colorSpace(third);
        notZero(width, 'width');
        notZero(height, 'height');
        if (width * height > MAX_PIXELS) throw new RangeError('The ImageData has too many pixels');
        [this.#data, this.#width, this.#height] = [new Uint8ClampedArray(width * height * 4), width, height];
      }
    }
    get data() { return this.#data; }
    get width() { return this.#width; }
    get height() { return this.#height; }
    get colorSpace() { return 'srgb'; }
  }
  tag(ImageData, 'ImageData');
  expose('ImageData', ImageData);
  S.cloned(ImageData, imageParts, (data, width) => new ImageData(data, width));

  // ---- TextMetrics ----

  const METRICS = ['width', 'actualBoundingBoxLeft', 'actualBoundingBoxRight', 'fontBoundingBoxAscent', 'fontBoundingBoxDescent', 'actualBoundingBoxAscent',
    'actualBoundingBoxDescent', 'emHeightAscent', 'emHeightDescent', 'hangingBaseline', 'alphabeticBaseline', 'ideographicBaseline'];
  let makeMetrics;
  class TextMetrics {
    #values;
    constructor(key, values) {
      if (key !== METRICS) throw new TypeError('Illegal constructor');
      this.#values = values;
    }
    static { makeMetrics = (values) => new TextMetrics(METRICS, values); }
    static value(o, i) { return o.#values[i]; }
  }
  const metric = TextMetrics.value;
  delete TextMetrics.value;
  METRICS.forEach((name, i) => Object.defineProperty(TextMetrics.prototype, name, { get() { return metric(this, i); }, enumerable: true, configurable: true }));
  tag(TextMetrics, 'TextMetrics');
  expose('TextMetrics', TextMetrics);

  // ---- The 2D context ----

  // The 8 radii of `roundRect`, or `null` if a value is not finite: upper left, upper right, lower right, lower left.
  // `radii` is `(unrestricted double or DOMPointInit or sequence<(unrestricted double or DOMPointInit)>)`.
  const cornerRadii = (radii) => {
    const object = (v) => v !== null && (typeof v === 'object' || typeof v === 'function');
    // A radius is a number, or a `DOMPointInit` dictionary (also `null`).
    const radius = (r) => (r === null || object(r) ? pointInit(r).slice(0, 2) : [num(r), num(r)]);
    let list = object(radii) ? $.sequence(radii, radius) : null;
    if (list === null) list = [radius(radii === undefined ? 0 : radii)];
    if (list.length < 1 || list.length > 4) throw new RangeError('roundRect needs 1 to 4 radii');
    const pairs = [];
    let finite = true;
    for (const pair of list) {
      if (!Number.isFinite(pair[0]) || !Number.isFinite(pair[1])) { finite = false; continue; }
      if (pair[0] < 0 || pair[1] < 0) throw new RangeError('A radius of roundRect is negative');
      pairs.push(pair);
    }
    if (!finite) return null;
    const [a, b = a, c = a, d = b] = pairs;
    return [...a, ...b, ...c, ...d];
  };
  const roundRect = function (x, y, w, h, radii = undefined) {
    if (arguments.length < 4) throw new TypeError('roundRect needs 4 arguments');
    [x, y, w, h] = [num(x), num(y), num(w), num(h)];
    const corners = cornerRadii(radii);
    if (corners !== null) $.pathRoundRect(this, x, y, w, h, ...corners);
  };
  // The two interfaces of the 2D context have the same members. A worker has only the second one.
  const contextMembers = {
    roundRect,
    setTransform(a = undefined, b, c, d, e, f) {
      if (arguments.length <= 1) {
        const m = init2d(a);
        $.c2dSetTransform(this, ...m);
      } else if (arguments.length < 6) {
        throw new TypeError('setTransform needs 0, 1, or 6 arguments');
      } else {
        $.c2dSetTransform(this, num(a), num(b), num(c), num(d), num(e), num(f));
      }
    },
    getTransform() { return make(DOMMatrix, from2d($.c2dTransform(this)), true); },
    measureText(text) {
      if (arguments.length < 1) throw new TypeError('measureText needs 1 argument');
      return makeMetrics($.c2dMeasure(this, str(text)));
    },
    createImageData(first, second = undefined, settings) {
      if (arguments.length < 1) throw new TypeError('createImageData needs 1 argument');
      if (arguments.length === 1) {
        const parts = imageParts(first);
        if (parts === null) throw new TypeError('The argument is not an ImageData');
        return new ImageData(parts[1], parts[2]);
      }
      const width = Math.abs(num(first) | 0), height = Math.abs(num(second) | 0);
      if (width === 0 || height === 0) fail('IndexSizeError', 'A side of the ImageData is zero');
      return new ImageData(width, height, settings);
    },
    getImageData(sx, sy, sw, sh, settings = undefined) {
      if (arguments.length < 4) throw new TypeError('getImageData needs 4 arguments');
      [sx, sy, sw, sh] = [num(sx) | 0, num(sy) | 0, num(sw) | 0, num(sh) | 0];
      colorSpace(settings);
      if (sw === 0 || sh === 0) fail('IndexSizeError', 'A side of the rectangle is zero');
      if (sw < 0) { sx += sw; sw = -sw; }
      if (sh < 0) { sy += sh; sh = -sh; }
      const buffer = $.c2dGetImageData(this, sx, sy, sw, sh);
      return new ImageData(new Uint8ClampedArray(buffer), sw, sh);
    },
    putImageData(image, dx, dy, dirtyX = undefined, dirtyY, dirtyWidth, dirtyHeight) {
      if (arguments.length < 3) throw new TypeError('putImageData needs 3 arguments');
      const parts = imageParts(image);
      if (parts === null) throw new TypeError('The first argument is not an ImageData');
      if (arguments.length > 3 && arguments.length < 7) throw new TypeError('putImageData needs 3 or 7 arguments');
      [dx, dy] = [num(dx) | 0, num(dy) | 0];
      const [data, width, height] = parts;
      let [x, y, w, h] = arguments.length >= 7 ? [num(dirtyX) | 0, num(dirtyY) | 0, num(dirtyWidth) | 0, num(dirtyHeight) | 0] : [0, 0, width, height];
      if (w < 0) { x += w; w = -w; }
      if (h < 0) { y += h; h = -h; }
      $.c2dPutImageData(this, bufferOf.call(data), offsetOf.call(data), width, height, dx, dy, x, y, w, h);
    },
  };
  if (S.dom) mix(P('CanvasRenderingContext2D'), contextMembers);
  mix(P('OffscreenCanvasRenderingContext2D'), contextMembers);
  mix(P('Path2D'), {
    roundRect,
    addPath(path, transform = undefined) {
      if (!$.isPath(path)) throw new TypeError('The argument of addPath is not a Path2D');
      $.pathAdd(this, path, ...init2d(transform));
    },
  });
  mix(P('CanvasPattern'), {
    setTransform(transform = undefined) { $.patternTransform(this, ...init2d(transform)); },
  });
  // A sequence with one value of the bindings, for a constructor that converts its argument (`new Blob(parts)`):
  // the conversion of the sequence reads no object that a script can change.
  const one = (value) => ({
    __proto__: null,
    [Symbol.iterator]() {
      let done = false;
      return { __proto__: null, next() { const r = { __proto__: null, done, value }; done = true; return r; } };
    },
  });
  // ---- ImageBitmap and OffscreenCanvas ----

  // The members of `ImageBitmapOptions` of a script, in the order of Web IDL.
  const bitmapOptions = (options) => {
    const word = (name, words, dflt) => {
      const v = member(options, name);
      if (v === undefined) return dflt;
      const text = str(v);
      if (!words.includes(text)) throw new TypeError(`'${text}' is not a value of ${name}`);
      return text;
    };
    // `[EnforceRange] unsigned long`.
    const size = (name) => {
      const v = member(options, name);
      if (v === undefined) return undefined;
      const n = Math.trunc(num(v));
      if (!(n >= 0 && n <= 4294967295)) throw new TypeError(`The value of ${name} is not in the range of its type`);
      return n;
    };
    // The engine has the color space sRGB only, and a bitmap keeps its pixels without premultiplied alpha: the
    // two options change nothing that a script can read.
    word('colorSpaceConversion', ['none', 'default'], 'default');
    const orientation = word('imageOrientation', ['from-image', 'flipY', 'none'], 'from-image');
    word('premultiplyAlpha', ['none', 'premultiply', 'default'], 'default');
    const height = size('resizeHeight');
    const quality = word('resizeQuality', ['pixelated', 'low', 'medium', 'high'], 'low');
    const width = size('resizeWidth');
    return { flip: orientation === 'flipY', width, height, pixelated: quality === 'pixelated' };
  };
  // `createImageBitmap(image, options)` and `createImageBitmap(image, sx, sy, sw, sh, options)`. Each error is
  // a rejected promise. The image file of a Blob decodes in a later task.
  expose('createImageBitmap', function (image) {
    const count = arguments.length, a = arguments[1], b = arguments[2], c = arguments[3], d = arguments[4], e = arguments[5];
    try {
      if (count < 1) throw new TypeError('createImageBitmap needs an image');
      if (count === 3 || count === 4) throw new TypeError('createImageBitmap needs 1, 2, 5, or 6 arguments');
      // `long`: the four numbers of the rectangle.
      const rect = count >= 5 ? [num(a) | 0, num(b) | 0, num(c) | 0, num(d) | 0] : null;
      const o = bitmapOptions(count >= 5 ? e : a);
      if (rect !== null && (rect[2] === 0 || rect[3] === 0)) throw new RangeError('The rectangle of createImageBitmap has no width or no height');
      if (o.width === 0 || o.height === 0) fail('InvalidStateError', 'A resize value of createImageBitmap is zero');
      const cut = [rect === null ? 0 : 1, ...(rect || [0, 0, 0, 0]), o.flip ? 1 : 0, o.width || 0, o.height || 0, o.pixelated ? 1 : 0];
      const data = imageParts(image);
      if (data !== null) return Promise.resolve($.bitmapFromData(bufferOf.call(data[0]), offsetOf.call(data[0]), data[1], data[2], ...cut));
      const blob = S.blobs.parts(image);
      if (blob === null) return Promise.resolve($.bitmapCreate(image, ...cut));
      return new Promise((resolve, reject) => {
        setTimer(false, () => {
          try {
            resolve($.bitmapDecode(S.blobBuffer(blob[0]), ...cut));
          } catch (error) {
            reject(error);
          }
        }, 0, []);
      });
    } catch (error) {
      return Promise.reject(error);
    }
  });
  mix(P('OffscreenCanvas'), {
    // The engine encodes PNG only, and it does not use the quality.
    convertToBlob(options = undefined) {
      try {
        if (!$.isOffscreen(this)) throw new TypeError('Illegal invocation');
        const quality = member(options, 'quality');
        if (quality !== undefined) num(quality);
        const type = member(options, 'type');
        if (type !== undefined) str(type);
        // A canvas that is detached or not origin-clean throws here.
        const png = $.canvasPng(this);
        if (png === null) fail('IndexSizeError', 'The OffscreenCanvas has no pixels');
        return new Promise((resolve, reject) => {
          setTimer(false, () => {
            try {
              resolve(new win.Blob(one(png), { __proto__: null, type: 'image/png' }));
            } catch {
              reject(new win.DOMException('The page has no memory for the Blob object', 'EncodingError'));
            }
          }, 0, []);
        });
      } catch (error) {
        return Promise.reject(error);
      }
    },
  });
  if (!S.dom) return;

  // ---- The canvas element ----

  // The size of the bitmap: the attributes as non-negative integers. A placeholder does not take a new size.
  const dimension = (name, index, dflt) => ({
    get() { return $.canvasSize(this)[index]; },
    set(v) { const n = num(v) >>> 0; $.canvasFixed(this); $.setAttr(this, name, String(n > 0x7fffffff ? dflt : n)); },
    enumerable: true, configurable: true,
  });
  Object.defineProperty(P('HTMLCanvasElement'), 'width', dimension('width', 0, 300));
  Object.defineProperty(P('HTMLCanvasElement'), 'height', dimension('height', 1, 150));
  mix(P('HTMLCanvasElement'), {
    toBlob(callback, type = undefined, quality) {
      if (typeof callback !== 'function') throw new TypeError('The callback of toBlob is not a function');
      // The engine encodes PNG only, and it does not use the quality: it converts the type, as Web IDL says.
      if (type !== undefined) str(type);
      // A canvas that is not origin-clean throws here, before the task.
      const png = $.canvasPng(this);
      setTimer(false, () => {
        let blob = null;
        // The callback gets `null` if the page has no memory for the Blob object.
        try {
          if (png !== null) blob = new win.Blob(one(png), { __proto__: null, type: 'image/png' });
        } catch {
          blob = null;
        }
        Reflect.apply(callback, win, [blob]);
      }, 0, []);
    },
  });
})
