// The documents that a script makes, and the ranges of a document: `document.implementation`, `DOMParser`,
// `XMLSerializer`, `importNode`, `adoptNode`, `Range`, and `Selection`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`documents.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, mix, fail, isNode, str, num, member, parentOf, ownerOf, nodeNameOf, firstOf, nextOf, previousOf, childNodesOf, listLength, listItem, listArray, dataOf, setDataOf, tree } = S;
  const doc = win.document;
  const P = (name) => win[name].prototype;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const node = (v) => {
    if (!isNode(v)) throw new TypeError('The argument is not a Node');
    return v;
  };
  const document = (v) => {
    if (!isNode(v) || $.kind(v) !== 9) throw new TypeError('Illegal invocation');
    return v;
  };
  const HTML = 'http://www.w3.org/1999/xhtml';

  // ---- The documents of a script ----

  // The URL of a document that the page does not show: the URL of the document that made it.
  const urls = new WeakMap();
  // A copy of a document (`cloneNode`) has the URL of the document.
  S.copiedDocument = (copy, from) => urls.set(copy, from === doc ? urlOf.call(doc) : urls.get(from) ?? 'about:blank');
  S.documentURLs = urls;
  // A valid doctype name (DOM, section 1.4): no ASCII white space, NULL, and '>'. The empty string is valid.
  const doctypeName = (name) => {
    if (/[\t\n\f\r \0>]/.test(name)) fail('InvalidCharacterError', `'${name}' is not a valid doctype name`);
  };
  class DOMImplementation {
    #document;
    constructor(key, document) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#document = document;
    }
    createDocumentType(name, publicId, systemId) {
      if (arguments.length < 3) throw new TypeError('createDocumentType needs 3 arguments');
      [name, publicId, systemId] = [str(name), str(publicId), str(systemId)];
      doctypeName(name);
      return $.createDoctype(this.#document, name, publicId, systemId);
    }
    createDocument(namespace, qualifiedName, doctype = null) {
      if (arguments.length < 2) throw new TypeError('createDocument needs 2 arguments');
      const ns = namespace === null || namespace === undefined ? null : str(namespace) || null;
      const name = qualifiedName === null ? '' : str(qualifiedName);
      const type = ns === HTML ? 'application/xhtml+xml' : ns === 'http://www.w3.org/2000/svg' ? 'image/svg+xml' : 'application/xml';
      if (doctype !== null) node(doctype);
      const d = $.createDocument(false, type);
      urls.set(d, this.#document.URL);
      // `createElementNS` checks the name ("validate and extract") before the document takes the doctype.
      const root = name !== '' ? d.createElementNS(ns, name) : null;
      if (doctype !== null) d.appendChild(doctype);
      if (root !== null) d.appendChild(root);
      return d;
    }
    createHTMLDocument(title = undefined) {
      if (title !== undefined) title = str(title);
      const d = $.createDocument(true, 'text/html');
      urls.set(d, this.#document.URL);
      d.appendChild($.createDoctype(d, 'html', '', ''));
      const html = d.appendChild(d.createElement('html'));
      const head = html.appendChild(d.createElement('head'));
      if (title !== undefined) head.appendChild(d.createElement('title')).appendChild(d.createTextNode(title));
      html.appendChild(d.createElement('body'));
      return d;
    }
    hasFeature() { return true; }
  }
  tag(DOMImplementation, 'DOMImplementation');
  expose('DOMImplementation', DOMImplementation);
  const implementations = new WeakMap();

  // A document that the page does not show has no window and no location.
  const D = P('Document');
  const own = (name) => Object.getOwnPropertyDescriptor(D, name);
  const defaultView = own('defaultView').get, location = own('location'), url = own('URL').get, urlOf = url;
  mix(D, {
    get defaultView() { return document(this) === doc ? defaultView.call(this) : null; },
    get location() { return document(this) === doc ? location.get.call(this) : null; },
    set location(v) { if (document(this) === doc) location.set.call(this, v); },
    get URL() { return document(this) === doc ? url.call(this) : urls.get(this) || 'about:blank'; },
    get documentURI() { return Reflect.get(D, 'URL', this); },
    elementFromPoint(x, y) {
      const d = document(this);
      [x, y] = [S.finite(x), S.finite(y)];
      return d === doc ? $.hitTest(x, y) : null;
    },
    elementsFromPoint(x, y) {
      const d = document(this);
      [x, y] = [S.finite(x), S.finite(y)];
      return d === doc ? $.hitList(doc, x, y) : [];
    },
    get implementation() {
      const d = document(this);
      if (!implementations.has(d)) implementations.set(d, new DOMImplementation(secret, d));
      return implementations.get(d);
    },
    importNode(n, deep = false) { return $.importNode(document(this), node(n), Boolean(deep)); },
    adoptNode(n) { return $.adoptNode(document(this), node(n)); },
    createRange() {
      const r = new Range();
      r.selectNodeContents(document(this));
      r.collapse(true);
      return r;
    },
    getSelection() { return this === doc ? selection : null; },
    createCDATASection(data) {
      const d = document(this);
      data = str(data);
      if (Reflect.get(D, 'contentType', d) === 'text/html') fail('NotSupportedError', 'An HTML document has no CDATA sections');
      // A CDATA section is a text node here: the serializer writes its text with character references.
      return P('Document').createTextNode.call(d, data);
    },
  });
  mix(P('DocumentType'), {
    get name() { return nodeNameOf(this); },
    get publicId() { return $.doctypeIds(this)[0]; },
    get systemId() { return $.doctypeIds(this)[1]; },
  });
  mix(P('ProcessingInstruction'), { get target() { return $.piTarget(this); } });

  const types = ['text/html', 'text/xml', 'application/xml', 'application/xhtml+xml', 'image/svg+xml'];
  class DOMParser {
    parseFromString(text, type) {
      if (arguments.length < 2) throw new TypeError('parseFromString needs 2 arguments');
      [text, type] = [$.trustedKind(text) === 0 ? text : str(text), str(type)];
      if (!types.includes(type)) throw new TypeError(`'${type}' is not a type that DOMParser supports`);
      text = $.trusted(0, text, 'DOMParser parseFromString', null);
      const d = $.parseDocument(text, type)[0];
      urls.set(d, doc.URL);
      return d;
    }
  }
  tag(DOMParser, 'DOMParser');
  expose('DOMParser', DOMParser);
  const parsed = (text, sanitizer, safe) => {
    const d = $.parseDocument(text, 'text/html', true, sanitizer, safe)[0];
    urls.set(d, 'about:blank');
    return d;
  };
  const statics = {
    parseHTML(text, options = undefined) {
      S.needs(arguments, 1);
      text = str(text);
      return parsed(text, S.sanitizerOf(options, true), true);
    },
    parseHTMLUnsafe(text, options = undefined) {
      S.needs(arguments, 1);
      if ($.trustedKind(text) !== 0) text = str(text);
      const sanitizer = S.sanitizerOf(options, false);
      return parsed($.trusted(0, text, 'Document parseHTMLUnsafe', null), sanitizer, false);
    },
  };
  for (const name of ['parseHTML', 'parseHTMLUnsafe']) {
    Object.defineProperty(win.Document, name, { value: statics[name], writable: true, configurable: true, enumerable: true });
  }
  // `XMLHttpRequest` makes the document of a response with this function. XML text that is not well-formed gives `null`.
  S.parseDocument = (text, type, url) => {
    const [d, error] = $.parseDocument(text, type);
    if (error !== null) return null;
    urls.set(d, url);
    return d;
  };

  class XMLSerializer {
    // An `Attr` node gives the empty string (DOM Parsing, "XML serialization algorithm").
    serializeToString(root) { return $.kind(node(root)) === 2 ? '' : $.serializeXml(root); }
  }
  tag(XMLSerializer, 'XMLSerializer');
  expose('XMLSerializer', XMLSerializer);

  // ---- Range ----

  const isData = (n) => $.kind(n) === 3 || $.kind(n) === 8 || $.kind(n) === 7;
  // The child list of a node is an object that a script holds: it can have its own `length`.
  const childCount = (n) => listLength(childNodesOf(n)), childAt = (n, i) => listItem(childNodesOf(n), i);
  const length = (n) => ($.kind(n) === 10 ? 0 : isData(n) ? dataOf(n).length : childCount(n));
  const index = (n) => {
    let i = 0;
    while ((n = previousOf(n)) !== null) i++;
    return i;
  };
  const rootOf = (n) => tree.root(n);
  // The position of the boundary point (a, ao) relative to (b, bo): -1 is before, 0 is equal, 1 is after.
  const compare = (a, ao, b, bo) => {
    if (a === b) return ao === bo ? 0 : ao < bo ? -1 : 1;
    if (tree.position(b, a) & 4) return -compare(b, bo, a, ao);
    if (tree.contains(a, b)) {
      let child = b;
      while (parentOf(child) !== a) child = parentOf(child);
      if (index(child) < ao) return 1;
    }
    return -1;
  };
  const point = (n, offset) => {
    node(n);
    offset = num(offset) >>> 0;
    if ($.kind(n) === 10) fail('InvalidNodeTypeError', 'A doctype cannot be a boundary point');
    if (offset > length(n)) fail('IndexSizeError', 'The offset is larger than the length of the node');
    return offset;
  };
  const parentOrFail = (n) => {
    const p = parentOf(node(n));
    if (p === null) fail('InvalidNodeTypeError', 'The node has no parent');
    return p;
  };
  // The nodes after `n` in tree order. With `skip`, the children of `n` are not included.
  const next = (n, skip) => {
    if (!skip && firstOf(n) !== null) return firstOf(n);
    while (n !== null) {
      if (nextOf(n) !== null) return nextOf(n);
      n = parentOf(n);
    }
    return null;
  };

  // `AbstractRange` is the parent of `Range` and `StaticRange` (DOM Standard, section 5.3). Its getters read the
  // boundary points of the two kinds: `[start, start offset, end, end offset]`.
  let rangeState, staticState, setRange, rangeEdits, liveHandle, staticHandle;
  // `r` is the host object of a range (`dom/ranges.rs`).
  const stateOf = (r) => [$.rangeNode(r, 0), $.rangeOffset(r, 0), $.rangeNode(r, 1), $.rangeOffset(r, 1)];
  const points = (r) => {
    const p = rangeState(r) || staticState(r);
    if (p === null) throw new TypeError('Illegal invocation');
    return p;
  };
  class AbstractRange {
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get startContainer() { return points(this)[0]; }
    get startOffset() { return points(this)[1]; }
    get endContainer() { return points(this)[2]; }
    get endOffset() { return points(this)[3]; }
    get collapsed() { const p = points(this); return p[0] === p[2] && p[1] === p[3]; }
  }
  tag(AbstractRange, 'AbstractRange');
  expose('AbstractRange', AbstractRange);

  // A static range does not follow the changes of the tree, and its boundary points are not checked: an offset
  // can be larger than the length of its node (DOM Standard, section 5.4).
  class StaticRange extends AbstractRange {
    #r;
    static {
      staticHandle = (r) => (r !== null && typeof r === 'object' && #r in r ? r.#r : null);
      staticState = (r) => { const handle = staticHandle(r); return handle === null ? null : stateOf(handle); };
    }
    constructor(init) {
      if (arguments.length < 1) throw new TypeError('A StaticRange needs a StaticRangeInit');
      // The members of `StaticRangeInit`, in the order of Web IDL. Each member is required.
      const required = (name) => {
        const v = member(init, name);
        if (v === undefined) throw new TypeError(`The member '${name}' of StaticRangeInit is required`);
        return v;
      };
      const ec = node(required('endContainer')), eo = num(required('endOffset')) >>> 0;
      const sc = node(required('startContainer')), so = num(required('startOffset')) >>> 0;
      if ([sc, ec].some((n) => $.kind(n) === 2 || $.kind(n) === 10)) fail('InvalidNodeTypeError', 'A doctype or an attribute cannot be a boundary point');
      super(secret);
      this.#r = $.newRange(false, sc, so, ec, eo);
    }
  }
  // The host object of a `Range` or of a `StaticRange`, or null (`highlight.js`).
  S.rangeHandle = (r) => liveHandle(r) || staticHandle(r);
  tag(StaticRange, 'StaticRange');
  expose('StaticRange', StaticRange);
  // `InputEvent` (`dom.js`) checks the items of `targetRanges` with this function.
  S.staticRangeItem = (v) => {
    if (staticState(v) === null) throw new TypeError('A value of the list is not a StaticRange');
    return v;
  };

  // The state of a range for Selection, and the brand check. A script can give a range its own members, so the
  // bindings read the state from the private names and call the methods of `Range.prototype`. The boundary points
  // are in Rust, and they follow the changes of the tree (`dom/ranges.rs`).
  class Range extends AbstractRange {
    #r;
    static {
      liveHandle = (r) => (r !== null && typeof r === 'object' && #r in r ? r.#r : null);
      rangeState = (r) => { const handle = liveHandle(r); return handle === null ? null : stateOf(handle); };
      // Gives a range the boundary points of the selection of Rust.
      setRange = (r, s, so, e, eo) => { r.#set(s, so, e, eo); };
      rangeEdits = (r) => $.rangeEdits(r.#r);
    }
    get #s() { return $.rangeNode(this.#r, 0); }
    get #so() { return $.rangeOffset(this.#r, 0); }
    get #e() { return $.rangeNode(this.#r, 1); }
    get #eo() { return $.rangeOffset(this.#r, 1); }
    #set(s, so, e, eo) { $.setRange(this.#r, s, so, e, eo); }
    #isCollapsed() { return this.#s === this.#e && this.#so === this.#eo; }
    #common() {
      let c = this.#s;
      while (!tree.contains(c, this.#e)) c = parentOf(c);
      return c;
    }
    constructor() {
      super(secret);
      this.#r = $.newRange(true, doc, 0, doc, 0);
    }
    get commonAncestorContainer() { return this.#common(); }
    setStart(n, offset) {
      offset = point(n, offset);
      if (rootOf(n) !== rootOf(this.#s) || compare(n, offset, this.#e, this.#eo) === 1) this.#set(n, offset, n, offset);
      else this.#set(n, offset, this.#e, this.#eo);
    }
    setEnd(n, offset) {
      offset = point(n, offset);
      if (rootOf(n) !== rootOf(this.#s) || compare(n, offset, this.#s, this.#so) === -1) this.#set(n, offset, n, offset);
      else this.#set(this.#s, this.#so, n, offset);
    }
    setStartBefore(n) { const p = parentOrFail(n); RP.setStart.call(this, p, index(n)); }
    setStartAfter(n) { const p = parentOrFail(n); RP.setStart.call(this, p, index(n) + 1); }
    setEndBefore(n) { const p = parentOrFail(n); RP.setEnd.call(this, p, index(n)); }
    setEndAfter(n) { const p = parentOrFail(n); RP.setEnd.call(this, p, index(n) + 1); }
    collapse(toStart = false) {
      const p = points(this), i = toStart ? 0 : 2;
      this.#set(p[i], p[i + 1], p[i], p[i + 1]);
    }
    selectNode(n) {
      const p = parentOrFail(n), i = index(n);
      this.#set(p, i, p, i + 1);
    }
    selectNodeContents(n) {
      point(n, 0);
      this.#set(n, 0, n, length(n));
    }
    compareBoundaryPoints(how, source) {
      how = num(how);
      if (rangeState(source) === null) throw new TypeError('The argument is not a Range');
      if (![0, 1, 2, 3].includes(how)) fail('NotSupportedError', 'The comparison is not one of the four constants');
      if (rootOf(this.#s) !== rootOf(points(source)[0])) fail('WrongDocumentError', 'The two ranges are in different trees');
      const [a, ao] = how === 0 || how === 3 ? [this.#s, this.#so] : [this.#e, this.#eo];
      const [b, bo] = how === 0 || how === 1 ? [source.#s, source.#so] : [source.#e, source.#eo];
      return compare(a, ao, b, bo);
    }
    comparePoint(n, offset) {
      node(n);
      offset = num(offset);
      if (rootOf(n) !== rootOf(this.#s)) fail('WrongDocumentError', 'The node is in a different tree');
      offset = point(n, offset);
      if (compare(n, offset, this.#s, this.#so) === -1) return -1;
      return compare(n, offset, this.#e, this.#eo) === 1 ? 1 : 0;
    }
    isPointInRange(n, offset) {
      node(n);
      offset = num(offset);
      if (rootOf(n) !== rootOf(this.#s)) return false;
      return RP.comparePoint.call(this, n, offset) === 0;
    }
    intersectsNode(n) {
      if (rootOf(node(n)) !== rootOf(this.#s)) return false;
      const p = parentOf(n);
      if (p === null) return true;
      const i = index(n);
      return compare(p, i, this.#e, this.#eo) === -1 && compare(p, i + 1, this.#s, this.#so) === 1;
    }
    cloneRange() {
      const r = new Range();
      r.#set(this.#s, this.#so, this.#e, this.#eo);
      return r;
    }
    detach() {}
    // The nodes of the range in tree order: each node whose start is in the range.
    *#nodes() {
      const s = this.#s, e = this.#e;
      const stop = isData(e) || this.#eo >= childCount(e) ? next(e, true) : childAt(e, this.#eo);
      let n = isData(s) ? s : this.#so < childCount(s) ? childAt(s, this.#so) : next(s, true);
      for (; n !== null && n !== stop; n = next(n, false)) yield n;
    }
    toString() {
      let out = '';
      const [s, so, e, eo] = points(this);
      for (const n of this.#nodes()) {
        if ($.kind(n) !== 3) continue;
        const from = n === s ? so : 0, to = n === e ? eo : dataOf(n).length;
        out += dataOf(n).substring(from, to);
      }
      return out;
    }
    // `cloneContents` (`move` false) and `extractContents`: the algorithms of the DOM Standard, section 5.5.
    #contents(move) {
      const s = this.#s, so = this.#so, e = this.#e, eo = this.#eo;
      const fragment = P('Document').createDocumentFragment.call($.kind(s) === 9 ? s : ownerOf(s));
      if (this.#isCollapsed()) return fragment;
      const part = (n, from, to) => {
        const copy = tree.clone(n, false);
        setDataOf(copy, dataOf(n).substring(from, to));
        if (move) P('CharacterData').replaceData.call(n, from, to - from, '');
        return copy;
      };
      if (s === e && isData(s)) {
        tree.appendChild(fragment, part(s, so, eo));
        return fragment;
      }
      const common = this.#common();
      const childWith = (n) => {
        while (parentOf(n) !== common) n = parentOf(n);
        return n;
      };
      const first = tree.contains(s, e) ? null : childWith(s);
      const last = tree.contains(e, s) ? null : childWith(e);
      const from = first === null ? so : index(first) + 1, to = last === null ? eo : index(last);
      const contained = listArray(childNodesOf(common)).slice(from, to);
      if (contained.some((c) => $.kind(c) === 10)) fail('HierarchyRequestError', 'The range contains a doctype');
      let after = [s, so];
      if (!tree.contains(s, e)) {
        let ref = s;
        while (parentOf(ref) !== null && !tree.contains(parentOf(ref), e)) ref = parentOf(ref);
        after = [parentOf(ref), index(ref) + 1];
      }
      const sub = (a, ao, b, bo) => {
        const r = new Range();
        r.#set(a, ao, b, bo);
        return r.#contents(move);
      };
      if (first !== null && isData(first)) tree.appendChild(fragment, part(s, so, length(s)));
      else if (first !== null) tree.appendChild(tree.appendChild(fragment, tree.clone(first, false)), sub(s, so, first, length(first)));
      for (const c of contained) tree.appendChild(fragment, move ? c : tree.clone(c, true));
      if (last !== null && isData(last)) tree.appendChild(fragment, part(e, 0, eo));
      else if (last !== null) tree.appendChild(tree.appendChild(fragment, tree.clone(last, false)), sub(last, 0, e, eo));
      if (move) this.#set(after[0], after[1], after[0], after[1]);
      return fragment;
    }
    cloneContents() { return this.#contents(false); }
    extractContents() { return this.#contents(true); }
    // DOM Standard, section 5.5, "delete the contents". It moves no node into a fragment: a removed node has no parent.
    deleteContents() {
      const s = this.#s, so = this.#so, e = this.#e, eo = this.#eo;
      if (this.#isCollapsed()) return;
      const replace = (n, from, count) => P('CharacterData').replaceData.call(n, from, count, '');
      if (s === e && isData(s)) return replace(s, so, eo - so);
      const ends = new Set();
      for (let n = e; n !== null; n = parentOf(n)) ends.add(n);
      const gone = [], stop = isData(e) || eo >= childCount(e) ? next(e, true) : childAt(e, eo);
      let n = isData(s) || so >= childCount(s) ? next(s, true) : childAt(s, so);
      while (n !== null && n !== stop) {
        const inside = !ends.has(n);
        if (inside) gone.push(n);
        n = next(n, inside);
      }
      let at = s, offset = so;
      if (!ends.has(s)) {
        while (parentOf(at) !== null && !ends.has(parentOf(at))) at = parentOf(at);
        offset = index(at) + 1;
        at = parentOf(at);
      }
      if (isData(s)) replace(s, so, length(s) - so);
      for (const c of gone) if (parentOf(c) !== null) tree.removeChild(parentOf(c), c);
      if (isData(e)) replace(e, 0, eo);
      this.#set(at, offset, at, offset);
    }
    insertNode(n) {
      node(n);
      const s = this.#s;
      if ($.kind(s) === 7 || $.kind(s) === 8 || ($.kind(s) === 3 && parentOf(s) === null) || s === n) fail('HierarchyRequestError', 'The node cannot be inserted at the start of the range');
      const collapsed = this.#isCollapsed();
      let ref = $.kind(s) === 3 ? s : childAt(s, this.#so);
      const parent = ref === null ? s : parentOf(ref);
      if ($.kind(s) === 3) ref = P('Text').splitText.call(s, this.#so);
      if (n === ref) ref = nextOf(ref);
      if (parentOf(n) !== null) tree.removeChild(parentOf(n), n);
      let offset = ref === null ? length(parent) : index(ref);
      offset += $.kind(n) === 11 ? length(n) : 1;
      tree.insertBefore(parent, n, ref);
      if (collapsed) this.#set(this.#s, this.#so, parent, offset);
    }
    surroundContents(parent) {
      node(parent);
      const outer = (n) => (isData(n) ? parentOf(n) : n);
      if (outer(this.#s) !== outer(this.#e)) fail('InvalidStateError', 'The range contains a part of a node that is not text');
      if ([9, 10, 11].includes($.kind(parent))) fail('InvalidNodeTypeError', 'The new parent cannot be this kind of node');
      const fragment = this.#contents(true);
      P('Element').replaceChildren.call(parent);
      RP.insertNode.call(this, parent);
      tree.appendChild(parent, fragment);
      RP.selectNode.call(this, parent);
    }
    createContextualFragment(text) {
      text = $.trusted(0, text, 'Range createContextualFragment', this.#s);
      const s = this.#s;
      // `$.parseFragment` makes a `body` element for a context that is not an element.
      return $.parseFragment($.kind(s) === 1 ? s : parentOf(s) || s, text, true);
    }
    // The rectangles of each element that the range has in full and whose parent it does not have in full, and
    // the rectangles of the part of each text node in the range (CSSOM View, section 8).
    getClientRects() { return S.domRectList(this.#rects()); }
    getBoundingClientRect() {
      const list = this.#rects();
      let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
      for (let i = 0; i < list.length; i += 4) {
        if (list[i + 2] === 0 && list[i + 3] === 0) continue;
        left = Math.min(left, list[i]); top = Math.min(top, list[i + 1]);
        right = Math.max(right, list[i] + list[i + 2]); bottom = Math.max(bottom, list[i + 1] + list[i + 3]);
      }
      if (left !== Infinity) return S.rectList([left, top, right - left, bottom - top])[0];
      return S.rectList(list.length === 0 ? [0, 0, 0, 0] : list)[0];
    }
    #rects() {
      const out = [];
      const add = (list) => { for (let i = 0; i < list.length; i++) out.push(list[i]); };
      let outer = null;
      const [s, so, e, eo] = points(this);
      for (const n of this.#nodes()) {
        if ($.kind(n) === 3) {
          add($.textRects(n, n === s ? so : 0, n === e ? eo : dataOf(n).length));
        } else if ($.kind(n) === 1 && (outer === null || !tree.contains(outer, n)) && compare(parentOf(n), index(n) + 1, e, eo) !== 1) {
          add($.rects(n));
          outer = n;
        }
      }
      return out;
    }
  }
  for (const [name, value] of [['START_TO_START', 0], ['START_TO_END', 1], ['END_TO_END', 2], ['END_TO_START', 3]]) {
    for (const o of [Range, Range.prototype]) Object.defineProperty(o, name, { value, enumerable: true });
  }
  const RP = Range.prototype;
  tag(Range, 'Range');
  expose('Range', Range);

  // ---- The boundary point at a point of the viewport (CSSOM View, section 6) ----

  const isControl = (n) => $.isHtml(n, 'input') || $.isHtml(n, 'textarea');
  class CaretPosition {
    #node; #offset;
    constructor(key, n, offset) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#node = n;
      this.#offset = offset;
    }
    get offsetNode() { return this.#node; }
    get offset() { return this.#offset; }
    getClientRect() {
      const n = this.#node;
      if (isControl(n)) { const r = tree.boundingRect(n); return S.rectList([r.x, r.y, 0, r.height])[0]; }
      const range = new Range();
      RP.setStart.call(range, n, this.#offset);
      return RP.getBoundingClientRect.call(range);
    }
  }
  tag(CaretPosition, 'CaretPosition');
  expose('CaretPosition', CaretPosition);
  // A node in a shadow tree that the caller does not know becomes the place of the host.
  const caretAt = (x, y, roots, controls) => {
    const at = $.caretAt(x, y);
    if (at === null) return null;
    let [n, offset] = at;
    const up = (el) => { offset = index(el); n = parentOf(el); };
    if (!controls && isControl(n)) up(n);
    for (;;) {
      const root = tree.root(n), host = $.kind(root) === 11 ? $.shadowHost(root) : null;
      if (host === null || roots.includes(root)) return [n, offset];
      up(host);
    }
  };
  S.mix(P('Document'), {
    caretPositionFromPoint(x, y, options = undefined) {
      document(this);
      S.needs(arguments, 2);
      [x, y] = [S.finite(x), S.finite(y)];
      const given = S.member(options, 'shadowRoots');
      const roots = given === undefined ? [] : S.seq(given, (r) => { if (!isNode(r) || $.kind(r) !== 11 || $.shadowHost(r) === null) throw new TypeError('A value of shadowRoots is not a ShadowRoot'); return r; });
      const at = this === doc ? caretAt(x, y, roots, true) : null;
      return at === null ? null : new CaretPosition(secret, at[0], at[1]);
    },
    // The older function of Chrome and of Safari.
    caretRangeFromPoint(x = 0, y = 0) {
      document(this);
      x = S.num(x) | 0; y = S.num(y) | 0;
      const at = this === doc ? caretAt(x, y, [], false) : null;
      if (at === null) return null;
      const range = new Range();
      RP.setStart.call(range, at[0], at[1]);
      return range;
    },
  });

  // ---- Selection ----

  // The selection of the document has zero ranges or one range. The selection is in Rust: the page changes it
  // for the user and paints it (`input/select.rs`). This object keeps a Range with the same boundary points.
  // `#sync` makes the two the same before each read; each function that changes the selection writes it to Rust
  // (`#push`). The text selection of a text control is not part of it.
  let syncSelection;
  class Selection {
    #range = null;
    #backward = false;
    // The epoch of the selection of Rust that this object has.
    #epoch = -1;
    // The number of changes of the Range object that Rust has, and true if a script has that object. A change of
    // the tree moves the selection of Rust and the Range object in the same way.
    #pushed = null;
    #watched = false;
    static { syncSelection = (s) => s.#sync(); }
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    #sync() {
      const r = this.#range;
      if (r !== null && this.#watched) {
        // A script changed the Range object of the selection: the selection of Rust follows.
        if (rangeEdits(r) !== this.#pushed) {
          this.#backward = false;
          this.#push();
          return;
        }
      }
      const epoch = $.selEpoch(doc);
      if (epoch === this.#epoch) return;
      this.#epoch = epoch;
      const state = $.selGet(doc);
      if (state === null) { this.#range = null; this.#pushed = null; this.#watched = false; return; }
      const a = state[0], ao = state[1], f = state[2], fo = state[3];
      const backward = compare(f, fo, a, ao) === -1;
      const range = r === null ? new Range() : r;
      if (backward) setRange(range, f, fo, a, ao); else setRange(range, a, ao, f, fo);
      this.#range = range;
      this.#backward = backward;
      this.#pushed = rangeEdits(range);
    }
    #push() {
      const r = this.#range;
      if (r === null) {
        $.selSet(doc, null, 0, null, 0);
        this.#pushed = null;
        this.#watched = false;
      } else {
        const p = rangeState(r), b = this.#backward;
        // Rust takes only boundary points in the document that the page shows.
        if ($.selSet(doc, p[b ? 2 : 0], p[b ? 3 : 1], p[b ? 0 : 2], p[b ? 1 : 3])) this.#pushed = rangeEdits(r);
        else { this.#range = null; this.#pushed = null; this.#watched = false; }
      }
      this.#epoch = $.selEpoch(doc);
    }
    #set(a, ao, f, fo) {
      const r = new Range();
      this.#backward = compare(f, fo, a, ao) === -1;
      if (this.#backward) { RP.setStart.call(r, f, fo); RP.setEnd.call(r, a, ao); } else { RP.setStart.call(r, a, ao); RP.setEnd.call(r, f, fo); }
      this.#range = r;
      this.#watched = false;
      this.#push();
    }
    #clear() { this.#range = null; this.#push(); }
    // The boundary points of the range: [start, start offset, end, end offset].
    #points() { return rangeState(this.#range); }
    #collapsed() { const p = this.#points(); return p[0] === p[2] && p[1] === p[3]; }
    get rangeCount() { this.#sync(); return this.#range === null ? 0 : 1; }
    get anchorNode() { this.#sync(); return this.#range === null ? null : this.#points()[this.#backward ? 2 : 0]; }
    get anchorOffset() { this.#sync(); return this.#range === null ? 0 : this.#points()[this.#backward ? 3 : 1]; }
    get focusNode() { this.#sync(); return this.#range === null ? null : this.#points()[this.#backward ? 0 : 2]; }
    get focusOffset() { this.#sync(); return this.#range === null ? 0 : this.#points()[this.#backward ? 1 : 3]; }
    get baseNode() { return Reflect.get(Selection.prototype, 'anchorNode', this); }
    get baseOffset() { return Reflect.get(Selection.prototype, 'anchorOffset', this); }
    get extentNode() { return Reflect.get(Selection.prototype, 'focusNode', this); }
    get extentOffset() { return Reflect.get(Selection.prototype, 'focusOffset', this); }
    // The selection has no boundary point in a shadow tree, so `shadowRoots` changes nothing.
    getComposedRanges(options = undefined) {
      this.#sync();
      const roots = S.member(options, 'shadowRoots');
      if (roots !== undefined) S.seq(roots, (r) => { if (!(r instanceof win.ShadowRoot)) throw new TypeError('A value is not a ShadowRoot'); return r; });
      return this.#range === null ? [] : [S.newStaticRange(...this.#points())];
    }
    get isCollapsed() { this.#sync(); return this.#range === null || this.#collapsed(); }
    get type() { this.#sync(); return this.#range === null ? 'None' : this.#collapsed() ? 'Caret' : 'Range'; }
    get direction() { this.#sync(); return this.#range === null || this.#collapsed() ? 'none' : this.#backward ? 'backward' : 'forward'; }
    getRangeAt(i) {
      this.#sync();
      if (num(i) >>> 0 !== 0 || this.#range === null) fail('IndexSizeError', 'The selection has no range with this index');
      // The script can change the Range object from now on: the page asks for the state before it paints.
      this.#watched = true;
      $.selWatch(doc);
      return this.#range;
    }
    addRange(r) {
      this.#sync();
      const state = rangeState(r);
      if (state === null) throw new TypeError('The argument is not a Range');
      // A range of another tree is not added, and a selection has only one range.
      if (this.#range !== null || rootOf(state[0]) !== doc) return;
      this.#range = r;
      this.#backward = false;
      this.#push();
      if (this.#range !== null) { this.#watched = true; $.selWatch(doc); }
    }
    removeRange(r) {
      this.#sync();
      if (r !== this.#range) fail('NotFoundError', 'The range is not in the selection');
      this.#clear();
    }
    removeAllRanges() { this.#sync(); this.#clear(); }
    empty() { this.#sync(); this.#clear(); }
    collapse(n, offset = 0) {
      this.#sync();
      if (n !== null && n !== undefined) node(n);
      offset = num(offset);
      if (n === null || n === undefined) { this.#clear(); return; }
      offset = point(n, offset);
      if (rootOf(n) !== doc) return;
      this.#set(n, offset, n, offset);
    }
    setPosition(n, offset = 0) { SP.collapse.call(this, n, offset); }
    collapseToStart() {
      this.#sync();
      if (this.#range === null) fail('InvalidStateError', 'The selection has no range');
      RP.collapse.call(this.#range, true);
      this.#backward = false;
      this.#push();
    }
    collapseToEnd() {
      this.#sync();
      if (this.#range === null) fail('InvalidStateError', 'The selection has no range');
      RP.collapse.call(this.#range, false);
      this.#backward = false;
      this.#push();
    }
    extend(n, offset = 0) {
      this.#sync();
      node(n);
      offset = num(offset);
      if (this.#range === null) fail('InvalidStateError', 'The selection has no range');
      offset = point(n, offset);
      if (rootOf(n) !== doc) return;
      const p = this.#points(), b = this.#backward;
      this.#set(p[b ? 2 : 0], p[b ? 3 : 1], n, offset);
    }
    setBaseAndExtent(a, ao, f, fo) {
      this.#sync();
      node(a);
      ao = num(ao);
      node(f);
      fo = num(fo);
      ao = point(a, ao);
      fo = point(f, fo);
      if (rootOf(a) !== doc || rootOf(f) !== doc) return;
      this.#set(a, ao, f, fo);
    }
    selectAllChildren(n) {
      this.#sync();
      point(n, 0);
      if (rootOf(n) !== doc) return;
      this.#set(n, 0, n, length(n));
    }
    deleteFromDocument() {
      this.#sync();
      if (this.#range === null) return;
      RP.deleteContents.call(this.#range);
      this.#push();
    }
    containsNode(n, partial = false) {
      this.#sync();
      const r = this.#range;
      if (r === null || rootOf(node(n)) !== doc) return false;
      const p = parentOf(n);
      if (p === null) return false;
      const i = index(n), [s, so, e, eo] = this.#points();
      const startsIn = compare(p, i, s, so) !== -1, endsIn = compare(p, i + 1, e, eo) !== 1;
      return partial ? RP.intersectsNode.call(r, n) : startsIn && endsIn;
    }
    // Moves the focus of the selection as the keys of the user do. Rust has the layout, so Rust moves it;
    // the next read takes the new selection from Rust.
    modify(alter = '', direction = '', granularity = '') {
      alter = str(alter);
      direction = str(direction);
      granularity = str(granularity);
      this.#sync();
      if (this.#range === null) return;
      $.selModify(doc, alter, direction, granularity);
      this.#sync();
    }
    // The text that the user sees, as in Chrome: not the text of the range.
    toString() { this.#sync(); return $.selText(doc); }
  }
  const SP = Selection.prototype;
  tag(Selection, 'Selection');
  expose('Selection', Selection);
  const selection = new Selection(secret);
  // Rust calls this before it reads the selection for the paint, if a script has the Range object.
  hooks.syncSelection = () => { syncSelection(selection); };
  // The editing code makes the target ranges of its `beforeinput` events.
  S.newStaticRange = (sc, so, ec, eo) => new StaticRange({ __proto__: null, startContainer: sc, startOffset: so, endContainer: ec, endOffset: eo });
  Object.defineProperty(win, 'getSelection', { value: function getSelection() { return selection; }, writable: true, configurable: true, enumerable: true });
})
