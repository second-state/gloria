// The interfaces of the SVG elements: the attributes that they reflect, the lists, the matrices, and the geometry
// (docs/browser-design.md, section 6, "The SVG DOM").
//
// An attribute of an element is the state: an object of `baseVal` reads the attribute at each access, and a change
// writes the attribute. `animVal` is the same object as `baseVal`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`svg.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { P, expose, mix, fail, str, num, member, secret, trimAscii, DOMException } = S;
  const float = (v) => {
    v = num(v);
    if (!Number.isFinite(v)) throw new TypeError('The value is not a finite number');
    return v;
  };
  // The numbers of a list attribute. A part that is not a number ends the list.
  const numbers = (text) => {
    const out = [];
    const pattern = /[\t\n\f\r ,]*([-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)/y;
    for (let m; (m = pattern.exec(text)) !== null;) out.push(Number(m[1]));
    return out;
  };
  // The numbers of a `DOMPointInit` of a script.
  const at = (p) => [num(member(p, 'x') ?? 0), num(member(p, 'y') ?? 0)];
  // The axis of a length: its percentages use the width, the height, or the diagonal of the viewport.
  const X = 0, Y = 1, OTHER = 2;
  const illegal = (key) => { if (key !== secret) throw new TypeError('Illegal constructor'); };
  // Defines a class with the name of an interface.
  const define = (name, C) => { Object.defineProperty(C, 'name', { value: name, configurable: true }); Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true }); expose(name, C); return C; };
  const constants = (C, names, from = 0) => names.forEach((name, i) => { for (const o of [C, C.prototype]) Object.defineProperty(o, name, { value: from + i, enumerable: true }); });

  // ---- The values ----

  // `SVGNumber`, `SVGLength`, `SVGAngle`, and `SVGTransform`. The text of a value is the attribute of an element, or a
  // text of its own: `read` and `write` are functions.
  const UNITS = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'];
  const PIXELS = { '': 1, px: 1, cm: 96 / 2.54, mm: 96 / 25.4, in: 96, pt: 96 / 72, pc: 16 };
  const measure = (text) => /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(%|[a-z]*)$/i.exec(trimAscii(text));
  // `changed` tells a list that one of its items changed.
  let attach, changed;
  class Value {
    #read;
    #write;
    #list = null;
    // The class of the value: `instanceof` is not a brand check.
    #kind;
    constructor(key, read, write) { illegal(key); this.#read = read; this.#write = write; this.#kind = new.target; }
    static {
      attach = {
        is: (o, C) => #read in o && o.#kind === C,
        read: (o) => o.#read(),
        write: (o, text) => { o.#write(text); if (o.#list !== null) changed(o.#list, o); },
        list: (o) => o.#list,
        set: (o, list) => { o.#list = list; },
      };
    }
  }
  // A value that no element has.
  const free = (C, text, ...more) => new C(secret, () => text, (t) => { text = t; }, ...more);
  const SVGNumber = define('SVGNumber', class extends Value {
    get value() { return numbers(attach.read(this))[0] ?? 0; }
    set value(v) { attach.write(this, String(float(v))); }
  });
  const SVGLength = define('SVGLength', class extends Value {
    #el;
    #axis;
    constructor(key, read, write, el, axis) { super(key, read, write); this.#el = el; this.#axis = axis; }
    // The number, the unit, and the pixels of one unit.
    #parts() {
      const m = measure(attach.read(this));
      const unit = m === null ? '' : m[2].toLowerCase();
      return m !== null && UNITS.includes(unit) ? [Number(m[1]), unit] : [0, ''];
    }
    #scale(unit) { return PIXELS[unit] ?? $.svgLength(this.#el, this.#axis, '1' + unit) ?? 0; }
    get unitType() { return UNITS.lastIndexOf(this.#parts()[1]); }
    get value() { const [v, unit] = this.#parts(); return Math.fround(v * this.#scale(unit)); }
    // The length keeps its unit (as in Chrome), if the unit has a size here.
    set value(v) {
      v = float(v);
      const unit = this.#parts()[1], scale = this.#scale(unit);
      attach.write(this, scale > 0 ? Number((v / scale).toPrecision(6)) + unit : String(v));
    }
    get valueInSpecifiedUnits() { return this.#parts()[0]; }
    set valueInSpecifiedUnits(v) { attach.write(this, float(v) + this.#parts()[1]); }
    get valueAsString() { return this.#parts().join(''); }
    set valueAsString(v) {
      v = str(v);
      if ($.svgLength(this.#el, this.#axis, v) === null) fail('SyntaxError', 'The text is not a length');
      attach.write(this, v);
    }
    newValueSpecifiedUnits(type, v) { attach.write(this, float(v) + unitOf(type)); }
    convertToSpecifiedUnits(type) {
      const unit = unitOf(type), scale = this.#scale(unit), [v, old] = this.#parts();
      if (!(scale > 0)) fail('NotSupportedError', 'The unit has no size here');
      attach.write(this, Number((v * this.#scale(old) / scale).toPrecision(6)) + unit);
    }
  });
  const unitOf = (type) => {
    type = num(type) & 0xFFFF;
    if (type < 1 || type > 10) fail('NotSupportedError', 'The unit is not known');
    return UNITS[type];
  };
  constants(SVGLength, ['UNKNOWN', 'NUMBER', 'PERCENTAGE', 'EMS', 'EXS', 'PX', 'CM', 'MM', 'IN', 'PT', 'PC'].map((n) => 'SVG_LENGTHTYPE_' + n));
  const DEGREES = { __proto__: null, '': 1, deg: 1, rad: 180 / Math.PI, grad: 0.9, turn: 360 };
  const ANGLES = ['', '', 'deg', 'rad', 'grad'];
  const SVGAngle = define('SVGAngle', class extends Value {
    #parts() { const m = measure(attach.read(this)); return m !== null && m[2].toLowerCase() in DEGREES ? [Number(m[1]), m[2].toLowerCase()] : [0, '']; }
    get unitType() { const i = ANGLES.lastIndexOf(this.#parts()[1]); return i < 0 ? 0 : i; }
    get value() { const [v, unit] = this.#parts(); return v * DEGREES[unit]; }
    set value(v) { attach.write(this, String(float(v))); }
    get valueInSpecifiedUnits() { return this.#parts()[0]; }
    set valueInSpecifiedUnits(v) { attach.write(this, float(v) + this.#parts()[1]); }
    get valueAsString() { return this.#parts().join(''); }
    set valueAsString(v) { v = str(v); if (measure(v) === null) fail('SyntaxError', 'The text is not an angle'); attach.write(this, v); }
    newValueSpecifiedUnits(type, v) { attach.write(this, float(v) + angleUnit(type)); }
    convertToSpecifiedUnits(type) { const unit = angleUnit(type), [v, old] = this.#parts(); attach.write(this, v * DEGREES[old] / DEGREES[unit] + unit); }
  });
  const angleUnit = (type) => {
    type = num(type) & 0xFFFF;
    if (type < 1 || type > 4) fail('NotSupportedError', 'The unit is not known');
    return ANGLES[type];
  };
  constants(SVGAngle, ['UNKNOWN', 'UNSPECIFIED', 'DEG', 'RAD', 'GRAD'].map((n) => 'SVG_ANGLETYPE_' + n));

  const TRANSFORMS = ['', 'matrix', 'translate', 'scale', 'rotate', 'skewX', 'skewY'];
  const times = (a, b) => [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]];
  // The six numbers of the matrix of a transform.
  let six;
  const SVGTransform = define('SVGTransform', class extends Value {
    // The type and the arguments. The text has one function, or it is empty.
    #parts() {
      const m = /^([a-zA-Z]+)[\t\n\f\r ]*\(([^()]*)\)$/.exec(trimAscii(attach.read(this)));
      return m === null ? [1, [1, 0, 0, 1, 0, 0]] : [TRANSFORMS.indexOf(m[1]), numbers(m[2])];
    }
    #set(type, values) { attach.write(this, `${TRANSFORMS[type]}(${values.join(' ')})`); }
    get type() { return this.#parts()[0]; }
    get angle() { const [type, v] = this.#parts(); return type > 3 ? v[0] : 0; }
    get matrix() { return S.matrixFrom(six(this)); }
    static {
      six = (o) => {
        const [type, v] = o.#parts();
        switch (type) {
        case 2: return [1, 0, 0, 1, v[0], v[1] ?? 0];
        case 3: return [v[0], 0, 0, v[1] ?? v[0], 0, 0];
        case 4: {
          const a = v[0] * Math.PI / 180, c = Math.cos(a), s = Math.sin(a), [, x = 0, y = 0] = v;
          return [c, s, -s, c, x - c * x + s * y, y - s * x - c * y];
        }
        case 5: return [1, 0, Math.tan(v[0] * Math.PI / 180), 1, 0, 0];
        case 6: return [1, Math.tan(v[0] * Math.PI / 180), 0, 1, 0, 0];
        }
        return v;
      };
    }
    setMatrix(matrix) { this.#set(1, S.matrix2d(matrix)); }
    setTranslate(x, y) { this.#set(2, [float(x), float(y)]); }
    setScale(x, y) { this.#set(3, [float(x), float(y)]); }
    setRotate(angle, x, y) { x = float(x); y = float(y); this.#set(4, x === 0 && y === 0 ? [float(angle)] : [float(angle), x, y]); }
    setSkewX(angle) { this.#set(5, [float(angle)]); }
    setSkewY(angle) { this.#set(6, [float(angle)]); }
  });
  constants(SVGTransform, ['UNKNOWN', 'MATRIX', 'TRANSLATE', 'SCALE', 'ROTATE', 'SKEWX', 'SKEWY'].map((n) => 'SVG_TRANSFORM_' + n));

  // A point of a list, and the point of `createSVGPoint`: a `DOMPoint` that tells its list about a change.
  const points = new WeakMap();
  let isPoint;
  class Point extends win.DOMPoint {
    #own;
    static {
      isPoint = (o) => o !== null && typeof o === 'object' && #own in o;
      for (const key of ['x', 'y']) {
        const { get, set } = Object.getOwnPropertyDescriptor(win.DOMPoint.prototype, key);
        Object.defineProperty(this.prototype, key, { get, set(v) { set.call(this, v); if (points.has(this)) changed(points.get(this), this); }, enumerable: true, configurable: true });
      }
    }
  }
  Object.defineProperty(Point.prototype, 'constructor', { value: win.DOMPoint, writable: true, configurable: true });
  const pointX = Object.getOwnPropertyDescriptor(Point.prototype, 'x').get, pointY = Object.getOwnPropertyDescriptor(Point.prototype, 'y').get;
  // The `viewBox`: a `DOMRect` whose numbers are in the attribute.
  const boxes = new WeakMap();
  class Box extends win.DOMRect {
    static { ['x', 'y', 'width', 'height'].forEach((key, i) => {
      Object.defineProperty(this.prototype, key, {
        get() { return boxOf(boxes.get(this))[i]; },
        set(v) { v = num(v); const el = boxes.get(this), box = boxOf(el); box[i] = v; $.setAttr(el, 'viewBox', box.join(' ')); },
        enumerable: true, configurable: true,
      });
    }); }
    get left() { const b = boxOf(boxes.get(this)); return Math.min(b[0], b[0] + b[2]); }
    get right() { const b = boxOf(boxes.get(this)); return Math.max(b[0], b[0] + b[2]); }
    get top() { const b = boxOf(boxes.get(this)); return Math.min(b[1], b[1] + b[3]); }
    get bottom() { const b = boxOf(boxes.get(this)); return Math.max(b[1], b[1] + b[3]); }
  }
  Object.defineProperty(Box.prototype, 'constructor', { value: win.DOMRect, writable: true, configurable: true });
  const boxOf = (el) => { const v = numbers($.attr(el, 'viewBox') ?? ''); return v.length === 4 ? v : [0, 0, 0, 0]; };

  // ---- The lists ----

  // A list of items whose text is an attribute. The list parses the attribute again only when the text changed, so an
  // item stays the same object. The indexes are properties of the list: they are current after each access to a member.
  // `kind` has the functions for the items:
  // - `parse(text, el, attr)` gives the items of a text, and `text(item)` gives the text of an item.
  // - `own(item, list)` sets the list of an item, and `owner(item)` gives it.
  // - `take(item)` converts an argument of a script. With `true`, it gives a new item.
  let itemsOf;
  class List {
    #el;
    #attr;
    #kind;
    #text = null;
    // The version of the tree at the last look at the attribute. A read of a long attribute in a loop would copy it.
    #version = -1;
    #items = [];
    // The texts of the items, if an item changed.
    #texts = null;
    #shown = 0;
    constructor(key, el, attr, kind) { illegal(key); this.#el = el; this.#attr = attr; this.#kind = kind; }
    static {
      itemsOf = (o) => { o.#sync(); return o.#items; };
      changed = (o, item) => {
        if (o.#texts === null) o.#texts = o.#items.map((item) => o.#kind.text(item));
        else if (item !== undefined) o.#texts[o.#items.indexOf(item)] = o.#kind.text(item);
        o.#text = o.#texts.join(' ');
        $.setAttr(o.#el, o.#attr, o.#text);
      };
    }
    #sync() {
      const version = $.svgVersion();
      if (version === this.#version) return;
      this.#version = version;
      const text = $.attr(this.#el, this.#attr) ?? '';
      if (text === this.#text) return;
      this.#text = text;
      this.#empty();
      this.#items = this.#kind.parse(text, this.#el, this.#attr);
      for (const item of this.#items) this.#kind.own(item, this);
      this.#index();
    }
    #empty() {
      for (const item of this.#items) this.#kind.own(item, null);
      this.#items = [];
      this.#texts = null;
    }
    // Writes the index properties from `first`.
    #index(first = 0) {
      const n = this.#items.length;
      for (let i = first; i < n; i++) Object.defineProperty(this, i, { value: this.#items[i], writable: true, enumerable: true, configurable: true });
      for (let i = n; i < this.#shown; i++) delete this[i];
      this.#shown = n;
    }
    // The index of an item. The attribute is current after it.
    #at(index) {
      this.#sync();
      index = num(index) >>> 0;
      if (index >= this.#items.length) fail('IndexSizeError', 'The index is not in the range of the list');
      return index;
    }
    // Replaces `count` items with one item. An item of a list does not go into a second list: its copy does.
    #put(index, count, item) {
      const kind = this.#kind;
      if (kind.owner(item) !== null) item = kind.take(item, true);
      for (const old of this.#items.splice(index, count, item)) kind.own(old, null);
      kind.own(item, this);
      if (this.#texts !== null) this.#texts.splice(index, count, kind.text(item));
      this.#index(index);
      changed(this);
      return item;
    }
    get numberOfItems() { return itemsOf(this).length; }
    get length() { return itemsOf(this).length; }
    clear() { this.#empty(); this.#index(); changed(this); }
    initialize(item) { item = this.#kind.take(item); this.#empty(); return this.#put(0, 0, item); }
    getItem(index) { index = this.#at(index); return this.#items[index]; }
    insertItemBefore(item, index) { item = this.#kind.take(item); index = num(index) >>> 0; this.#sync(); return this.#put(Math.min(index, this.#items.length), 0, item); }
    replaceItem(item, index) { item = this.#kind.take(item); return this.#put(this.#at(index), 1, item); }
    removeItem(index) {
      index = this.#at(index);
      const [item] = this.#items.splice(index, 1);
      this.#kind.own(item, null);
      if (this.#texts !== null) this.#texts.splice(index, 1);
      this.#index(index);
      changed(this);
      return item;
    }
    appendItem(item) { item = this.#kind.take(item); this.#sync(); return this.#put(this.#items.length, 0, item); }
    [Symbol.iterator]() { return itemsOf(this).slice().values(); }
  }
  // A list of values of the class `C`. `split` gives the texts of the items.
  const listOf = (name, C, split) => {
    const make = (text, el = null, axis = X) => free(C, text, el, axis);
    const kind = {
      parse: (text, el, attr) => split(text).map((part) => make(part, el, attr.endsWith('y') ? Y : X)),
      text: attach.read,
      own: attach.set,
      owner: attach.list,
      take: (item, copy = false) => {
        if (item === null || typeof item !== 'object' || !attach.is(item, C)) throw new TypeError(`The item is not an ${C.name}`);
        return copy ? make(attach.read(item)) : item;
      },
    };
    return define(name, class extends List { constructor(key, el, attr) { super(key, el, attr, kind); } });
  };
  const words = (text) => text.split(/[\t\n\f\r ,]+/).filter((w) => w !== '');
  // The numbers of arguments that each function of a transform can have. A function with another number is an error: the
  // list is empty.
  const ARGUMENTS = [[], [6], [1, 2], [1, 2], [1, 3], [1], [1]];
  const functions = (text) => {
    const out = [];
    const pattern = /[\t\n\f\r ,]*([a-zA-Z]+)[\t\n\f\r ]*\(([^()]*)\)/y;
    for (let m; (m = pattern.exec(text)) !== null && TRANSFORMS.indexOf(m[1]) > 0;) {
      const v = numbers(m[2]);
      if (!ARGUMENTS[TRANSFORMS.indexOf(m[1])].includes(v.length)) return [];
      out.push(`${m[1]}(${v.join(' ')})`);
    }
    return out;
  };
  const SVGNumberList = listOf('SVGNumberList', SVGNumber, words);
  const SVGLengthList = listOf('SVGLengthList', SVGLength, words);
  const SVGTransformList = listOf('SVGTransformList', SVGTransform, functions);
  const fromMatrix = (matrix) => free(SVGTransform, `matrix(${S.matrix2d(matrix).join(' ')})`);
  mix(SVGTransformList.prototype, {
    createSVGTransformFromMatrix(matrix) { return fromMatrix(matrix); },
    consolidate() {
      const items = itemsOf(this);
      return items.length === 0 ? null : List.prototype.initialize.call(this, free(SVGTransform, `matrix(${items.map(six).reduce(times).join(' ')})`));
    },
  });
  const pointKind = {
    parse: (text) => {
      const v = numbers(text), out = [];
      for (let i = 0; i + 1 < v.length; i += 2) out.push(new Point(v[i], v[i + 1]));
      return out;
    },
    text: (item) => `${pointX.call(item)} ${pointY.call(item)}`,
    own: (item, list) => { if (list === null) points.delete(item); else points.set(item, list); },
    owner: (item) => points.get(item) ?? null,
    take: (item, copy = false) => (!copy && isPoint(item) ? item : new Point(...at(item))),
  };
  const SVGPointList = define('SVGPointList', class extends List { constructor(key, el, attr) { super(key, el, attr, pointKind); } });

  const SVGPreserveAspectRatio = define('SVGPreserveAspectRatio', class {
    #el;
    constructor(key, el) { illegal(key); this.#el = el; }
    #words() {
      const [align = '', how] = words($.attr(this.#el, 'preserveAspectRatio') ?? '').filter((w) => w !== 'defer');
      return [ALIGN.includes(align) ? align : 'xMidYMid', how === 'slice' ? 'slice' : 'meet'];
    }
    #set(i, v) { const w = this.#words(); w[i] = v; $.setAttr(this.#el, 'preserveAspectRatio', w.join(' ')); }
    get align() { return ALIGN.indexOf(this.#words()[0]) + 1; }
    set align(v) { v = num(v) & 0xFFFF; if (v < 1 || v > 10) throw new TypeError('The alignment is not known'); this.#set(0, ALIGN[v - 1]); }
    get meetOrSlice() { return this.#words()[1] === 'slice' ? 2 : 1; }
    set meetOrSlice(v) { v = num(v) & 0xFFFF; if (v < 1 || v > 2) throw new TypeError('The value is not known'); this.#set(1, v === 2 ? 'slice' : 'meet'); }
  });
  const ALIGN = ['none', 'xMinYMin', 'xMidYMin', 'xMaxYMin', 'xMinYMid', 'xMidYMid', 'xMaxYMid', 'xMinYMax', 'xMidYMax', 'xMaxYMax'];
  constants(SVGPreserveAspectRatio, ['UNKNOWN', ...ALIGN].map((n) => 'SVG_PRESERVEASPECTRATIO_' + n.toUpperCase()));
  constants(SVGPreserveAspectRatio, ['UNKNOWN', 'MEET', 'SLICE'].map((n) => 'SVG_MEETORSLICE_' + n));

  // ---- The animated values ----

  // `SVGAnimatedLength` and the others: `baseVal` comes from `get`, and a simple value has `set`.
  const animated = (name, simple) => define('SVGAnimated' + name, class {
    #get;
    #set;
    constructor(key, get, set) { illegal(key); this.#get = get; this.#set = set; }
    get baseVal() { return this.#get(); }
    get animVal() { return this.#get(); }
    static { if (simple) {
      const set = function (v) { this.#set(v); };
      Object.defineProperty(this.prototype, 'baseVal', { ...Object.getOwnPropertyDescriptor(this.prototype, 'baseVal'), set, enumerable: true });
    } }
  });
  const A = {};
  for (const name of ['Length', 'Angle', 'LengthList', 'NumberList', 'TransformList', 'Rect', 'PreserveAspectRatio']) A[name] = animated(name, false);
  for (const name of ['Number', 'String', 'Enumeration']) A[name] = animated(name, true);
  // Each kind of attribute: a function that gives the object for an element.
  const attr = (el, name, dflt) => $.attr(el, name) ?? dflt;
  const held = (C, value) => new C(secret, () => value);
  const heldList = (C, list) => new C(secret, () => { itemsOf(list); return list; });
  const kinds = {
    length: (name, axis, dflt = '0') => (el) => held(A.Length, new SVGLength(secret, () => attr(el, name, dflt), (t) => $.setAttr(el, name, t), el, axis)),
    lengths: (name) => (el) => heldList(A.LengthList, new SVGLengthList(secret, el, name)),
    numbers: (name) => (el) => heldList(A.NumberList, new SVGNumberList(secret, el, name)),
    transforms: (name) => (el) => heldList(A.TransformList, new SVGTransformList(secret, el, name)),
    box: () => (el) => { const box = new Box(); boxes.set(box, el); return held(A.Rect, box); },
    aspect: () => (el) => held(A.PreserveAspectRatio, new SVGPreserveAspectRatio(secret, el)),
    angle: (name) => (el) => held(A.Angle, new SVGAngle(secret, () => attr(el, name, '0'), (t) => $.setAttr(el, name, t))),
    number: (name, dflt = 0) => (el) => new A.Number(secret, () => numbers(attr(el, name, ''))[0] ?? dflt, (v) => $.setAttr(el, name, String(float(v)))),
    string: (name) => (el) => new A.String(secret, () => attr(el, name, ''), (v) => $.setAttr(el, name, str(v))),
    // The values from 1. A text that is not in the list is 0.
    choice: (name, values, dflt = values[0]) => (el) => new A.Enumeration(secret, () => { const v = attr(el, name, null); return (v === null ? values.indexOf(dflt) : values.indexOf(v)) + 1; }, (v) => {
      v = num(v) & 0xFFFF;
      if (v < 1 || v > values.length) throw new TypeError('The value is not known');
      $.setAttr(el, name, values[v - 1]);
    }),
    // `href`: the attribute without a namespace comes first.
    href: () => (el) => new A.String(secret, () => $.svgHref(el) ?? '', (v) => $.setSvgHref(el, str(v))),
  };
  // The object of an attribute is the same at each read.
  const made = new WeakMap();
  const cached = (el, name, make) => {
    let all = made.get(el);
    if (all === undefined) made.set(el, all = new Map());
    let value = all.get(name);
    if (value === undefined) all.set(name, value = make(el));
    return value;
  };
  // `$.attr` checks that `this` is an element.
  const reflect = (names, members) => {
    for (const [name, make] of Object.entries(members)) {
      const get = { get [name]() { $.attr(this, 'id'); return cached(this, name, make); } };
      for (const i of names) mix(P(`SVG${i}Element`), get);
    }
  };
  const { length, lengths, transforms, box, aspect, number, string, choice, href } = kinds;
  const area = { x: length('x', X), y: length('y', Y), width: length('width', X, 'auto'), height: length('height', Y, 'auto') };
  const region = { x: length('x', X, '-10%'), y: length('y', Y, '-10%'), width: length('width', X, '120%'), height: length('height', Y, '120%') };
  const units = (name, first = false) => choice(name, ['userSpaceOnUse', 'objectBoundingBox'], first ? 'userSpaceOnUse' : 'objectBoundingBox');
  reflect([''], { className: string('class') });
  reflect(['Graphics', 'ClipPath'], { transform: transforms('transform') });
  reflect(['Gradient'], { gradientTransform: transforms('gradientTransform'), gradientUnits: units('gradientUnits'), spreadMethod: choice('spreadMethod', ['pad', 'reflect', 'repeat']) });
  reflect(['Pattern'], { patternTransform: transforms('patternTransform'), patternUnits: units('patternUnits'), patternContentUnits: units('patternContentUnits', true) });
  reflect(['SVG', 'Symbol', 'Marker', 'Pattern', 'View'], { viewBox: box() });
  reflect(['SVG', 'Symbol', 'Marker', 'Pattern', 'View', 'Image'], { preserveAspectRatio: aspect() });
  reflect(['SVG', 'Use', 'Image', 'Rect', 'Pattern', 'ForeignObject'], { ...area });
  reflect(['SVG'], { width: length('width', X, '100%'), height: length('height', Y, '100%') });
  reflect(['Mask', 'Filter'], { ...region });
  reflect(['Mask'], { maskUnits: units('maskUnits'), maskContentUnits: units('maskContentUnits', true) });
  reflect(['Filter'], { filterUnits: units('filterUnits'), primitiveUnits: units('primitiveUnits', true) });
  reflect(['ClipPath'], { clipPathUnits: units('clipPathUnits', true) });
  reflect(['Rect'], { rx: length('rx', X, 'auto'), ry: length('ry', Y, 'auto') });
  reflect(['Circle', 'Ellipse', 'RadialGradient'], { cx: length('cx', X), cy: length('cy', Y) });
  reflect(['Circle'], { r: length('r', OTHER) });
  reflect(['Ellipse'], { rx: length('rx', X, 'auto'), ry: length('ry', Y, 'auto') });
  reflect(['RadialGradient'], { cx: length('cx', X, '50%'), cy: length('cy', Y, '50%'), r: length('r', OTHER, '50%'), fx: length('fx', X, '50%'), fy: length('fy', Y, '50%'), fr: length('fr', OTHER, '0%') });
  reflect(['Line', 'LinearGradient'], { x1: length('x1', X), y1: length('y1', Y), x2: length('x2', X), y2: length('y2', Y) });
  reflect(['LinearGradient'], { x2: length('x2', X, '100%') });
  reflect(['Stop'], { offset: (el) => new A.Number(secret, () => { const t = trimAscii(attr(el, 'offset', '0')); return (numbers(t)[0] ?? 0) / (t.endsWith('%') ? 100 : 1); }, (v) => $.setAttr(el, 'offset', String(float(v)))) });
  reflect(['Marker'], {
    refX: length('refX', X), refY: length('refY', Y), markerWidth: length('markerWidth', X, '3'), markerHeight: length('markerHeight', Y, '3'),
    markerUnits: choice('markerUnits', ['userSpaceOnUse', 'strokeWidth'], 'strokeWidth'), orientAngle: kinds.angle('orient'),
    orientType: (el) => new A.Enumeration(secret, () => (trimAscii(attr(el, 'orient', '0')) === 'auto' ? 1 : 2), (v) => $.setAttr(el, 'orient', num(v) === 1 ? 'auto' : '0')),
  });
  reflect(['A', 'Use', 'Image', 'Gradient', 'Pattern', 'TextPath', 'Script', 'MPath'], { href: href() });
  reflect(['A'], { target: string('target') });
  reflect(['TextContent'], { textLength: (el) => held(A.Length, new SVGLength(secret, () => $.attr(el, 'textLength') ?? String(sum($.svgText(el), 1)), (t) => $.setAttr(el, 'textLength', t), el, X)), lengthAdjust: choice('lengthAdjust', ['spacing', 'spacingAndGlyphs']) });
  reflect(['TextPositioning'], { x: lengths('x'), y: lengths('y'), dx: lengths('dx'), dy: lengths('dy'), rotate: kinds.numbers('rotate') });
  reflect(['TextPath'], { startOffset: length('startOffset', OTHER), method: choice('method', ['align', 'stretch']), spacing: choice('spacing', ['auto', 'exact'], 'exact') });
  reflect(['Geometry'], { pathLength: number('pathLength') });
  for (const [name, prefix, names] of [
    ['Gradient', 'SVG_SPREADMETHOD_', 'PAD REFLECT REPEAT'], ['Marker', 'SVG_MARKERUNITS_', 'USERSPACEONUSE STROKEWIDTH'], ['Marker', 'SVG_MARKER_ORIENT_', 'AUTO ANGLE'],
    ['TextContent', 'LENGTHADJUST_', 'SPACING SPACINGANDGLYPHS'], ['TextPath', 'TEXTPATH_METHODTYPE_', 'ALIGN STRETCH'], ['TextPath', 'TEXTPATH_SPACINGTYPE_', 'AUTO EXACT'],
  ]) constants(win[`SVG${name}Element`], ['UNKNOWN', ...names.split(' ')].map((n) => prefix + n));
  constants(define('SVGUnitTypes', class { constructor() { illegal(); } }), ['SVG_UNIT_TYPE_UNKNOWN', 'SVG_UNIT_TYPE_USERSPACEONUSE', 'SVG_UNIT_TYPE_OBJECTBOUNDINGBOX']);

  // ---- The elements ----

  const lists = new WeakMap();
  const pointsOf = (el) => {
    $.attr(el, 'id');
    let list = lists.get(el);
    if (list === undefined) lists.set(el, list = new SVGPointList(secret, el, 'points'));
    itemsOf(list);
    return list;
  };
  for (const name of ['SVGPolylineElement', 'SVGPolygonElement']) mix(P(name), { get points() { return pointsOf(this); }, get animatedPoints() { return pointsOf(this); } });
  // The nearest `svg` or `symbol` element around an element.
  mix(P('SVGElement'), { get viewportElement() { $.attr(this, 'id'); return $.svgViewport(this); } });
  const rect = (v) => new win.DOMRect(v[0], v[1], v[2], v[3]);
  mix(P('SVGGraphicsElement'), {
    getBBox() { return rect($.svgBox(this)); },
    getCTM() { return S.matrixFrom($.svgMatrix(this, false)); },
    getScreenCTM() { return S.matrixFrom($.svgMatrix(this, true)); },
    get nearestViewportElement() { $.attr(this, 'id'); return $.svgViewport(this); },
    get farthestViewportElement() { $.attr(this, 'id'); let found = null; for (let el = this; (el = $.svgViewport(el)) !== null;) found = el; return found; },
  });
  mix(P('SVGGeometryElement'), {
    getTotalLength() { return $.svgTotal(this); },
    getPointAtLength(distance) {
      distance = float(distance);
      const p = $.svgPoint(this, Math.max(distance, 0));
      if (p === null) fail('InvalidStateError', 'The element has no path');
      return new Point(p[0], p[1]);
    },
    isPointInFill(point = undefined) { return $.svgInside(this, ...at(point), false); },
    isPointInStroke(point = undefined) { return $.svgInside(this, ...at(point), true); },
  });
  mix(P('SVGMarkerElement'), {
    setOrientToAuto() { $.setAttr(this, 'orient', 'auto'); },
    setOrientToAngle(angle) {
      if (!attach.is(angle, SVGAngle)) throw new TypeError('The value is not an SVGAngle');
      $.setAttr(this, 'orient', attach.read(angle));
    },
  });
  const svgElement = P('SVGSVGElement'), query = P('Element').querySelector;
  mix(svgElement, {
    get currentScale() { $.attr(this, 'id'); return 1; },
    set currentScale(v) { $.attr(this, 'id'); float(v); },
    get currentTranslate() { $.attr(this, 'id'); return new win.DOMPointReadOnly(); },
    createSVGNumber() { return free(SVGNumber, '0'); },
    createSVGLength() { $.svgHref(this); return free(SVGLength, '0', this, X); },
    createSVGAngle() { return free(SVGAngle, '0'); },
    createSVGPoint() { return new Point(); },
    createSVGMatrix() { return S.matrixFrom([1, 0, 0, 1, 0, 0]); },
    createSVGRect() { return new win.DOMRect(); },
    createSVGTransform() { return free(SVGTransform, ''); },
    createSVGTransformFromMatrix(matrix) { return fromMatrix(matrix); },
    getElementById(id) { $.attr(this, 'id'); id = str(id); return id === '' ? null : query.call(this, '#' + win.CSS.escape(id)); },
    pauseAnimations() { $.svgClock(this, 2, 0); },
    unpauseAnimations() { $.svgClock(this, 3, 0); },
    animationsPaused() { return $.svgClock(this, 4, 0); },
    getCurrentTime() { return $.svgClock(this, 0, 0); },
    setCurrentTime(seconds) { $.attr(this, 'id'); $.svgClock(this, 1, float(seconds)); },
    suspendRedraw() { return 0; },
    unsuspendRedraw() {},
    unsuspendRedrawAll() {},
    forceRedraw() {},
  });
  mix(P('SVGAnimationElement'), {
    get targetElement() {
      const url = $.svgHref(this);
      return url === null ? S.parentOf(this) : url[0] === '#' ? $.elementById(this, url.slice(1)) : null;
    },
    beginElement() { $.svgClock(this, 5, 0); },
    beginElementAt(offset) { $.attr(this, 'id'); $.svgClock(this, 5, float(offset)); },
    endElement() { $.svgClock(this, 6, 0); },
    endElementAt(offset) { $.attr(this, 'id'); $.svgClock(this, 6, float(offset)); },
  });
  // The characters of a text: each one has eleven numbers (`$.svgText`). An index counts UTF-16 code units.
  const character = (el, index) => {
    index = num(index) >>> 0;
    const v = $.svgText(el);
    for (let i = 0, n = 0; i < v.length; i += 11) {
      n += v[i];
      if (index < n) return v.slice(i, i + 11);
    }
    return fail('IndexSizeError', 'The index is not in the range of the text');
  };
  const sum = (v, k, from = 0, to = Infinity) => {
    let total = 0;
    for (let i = 0, n = 0; i < v.length; n += v[i], i += 11) if (n >= from && n < to) total += v[i + k];
    return total;
  };
  mix(P('SVGTextContentElement'), {
    getNumberOfChars() { return sum($.svgText(this), 0); },
    getComputedTextLength() { return Math.fround(sum($.svgText(this), 1)); },
    getSubStringLength(from, count) {
      from = num(from) >>> 0; count = num(count) >>> 0;
      const v = $.svgText(this);
      if (from >= sum(v, 0)) fail('IndexSizeError', 'The index is not in the range of the text');
      return Math.fround(sum(v, 1, from, from + count));
    },
    getStartPositionOfChar(index) { const c = character(this, index); return new Point(c[2], c[3]); },
    getEndPositionOfChar(index) { const c = character(this, index); return new Point(c[4], c[5]); },
    getRotationOfChar(index) { return character(this, index)[6]; },
    getExtentOfChar(index) { return rect(character(this, index).slice(7)); },
    getCharNumAtPosition(point = undefined) {
      const [x, y] = at(point), v = $.svgText(this);
      let found = -1;
      for (let i = 0, n = 0; i < v.length; n += v[i], i += 11) if (x >= v[i + 7] && x < v[i + 7] + v[i + 9] && y >= v[i + 8] && y < v[i + 8] + v[i + 10]) found = n;
      return found;
    },
  });
  // The old names of the geometry interfaces (Geometry Interfaces Module 1).
  for (const [name, now] of [['SVGPoint', 'DOMPoint'], ['SVGMatrix', 'DOMMatrix'], ['SVGRect', 'DOMRect']]) expose(name, win[now]);
})
