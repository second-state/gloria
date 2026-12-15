// The interfaces of the Touch Events specification: `Touch`, `TouchList`, and `TouchEvent`, and the handlers
// `ontouchstart` and the others. Many pages look for `ontouchstart` to find a phone: a document has these names
// only if the host stated a touch screen (`Page::set_touch_points`).
//
// The value of the file is a function. `$` has the internal functions of Rust (`pointer.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  if ($.touchPoints() === 0) return;
  const win = globalThis;
  const { P, expose, num, member, seq, str, secret, eventType, exposeEvents, handlerAccessor } = S;
  const currentTargetOf = Object.getOwnPropertyDescriptor(win.Event.prototype, 'currentTarget').get;
  const tag = (C, name) => {
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
    expose(name, C);
  };

  const numbers = ['screenX', 'screenY', 'clientX', 'clientY', 'pageX', 'pageY', 'radiusX', 'radiusY', 'rotationAngle', 'force'];
  let targetOf, withTarget, isTouch;
  class Touch {
    #identifier;
    #target;
    #n;
    // `key` is the secret for a touch of the bindings: then `init` is the identifier, `target` is the target, and
    // `values` has the numbers. Each other call converts a dictionary of a script.
    constructor(init, key, target, values) {
      if (key === secret) {
        this.#identifier = init;
        this.#target = target;
        this.#n = values;
        return;
      }
      if (arguments.length === 0) throw new TypeError('The constructor Touch needs 1 argument');
      this.#n = { __proto__: null };
      for (const k of numbers) {
        const v = member(init, k);
        this.#n[k] = v === undefined ? 0 : num(v);
        if (!Number.isFinite(this.#n[k])) throw new TypeError(`The member ${k} is not a finite number`);
      }
      const id = member(init, 'identifier'), to = member(init, 'target');
      if (id === undefined) throw new TypeError('The member identifier is missing');
      this.#identifier = num(id) | 0;
      if (!$.isTarget(to)) throw new TypeError('The member target is not an EventTarget');
      this.#target = to;
    }
    static {
      isTouch = (v) => v !== null && typeof v === 'object' && #target in v;
      targetOf = (t) => t.#target;
      withTarget = (t, target) => new Touch(t.#identifier, secret, target, t.#n);
      for (const k of numbers) Object.defineProperty(this.prototype, k, { get() { return this.#n[k]; }, enumerable: true, configurable: true });
    }
    get identifier() { return this.#identifier; }
    get target() { return this.#target; }
  }
  tag(Touch, 'Touch');

  let itemsOf;
  class TouchList {
    #items;
    constructor(key, items) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#items = items;
      for (let i = 0; i < items.length; i++) Object.defineProperty(this, i, { value: items[i], enumerable: true, configurable: true });
    }
    static { itemsOf = (list) => list.#items; }
    get length() { return this.#items.length; }
    item(i) { return this.#items[num(i) >>> 0] ?? null; }
    *[Symbol.iterator]() { for (let i = 0; i < this.#items.length; i++) yield this.#items[i]; }
  }
  tag(TouchList, 'TouchList');

  const modifiers = ['ctrlKey', 'shiftKey', 'altKey', 'metaKey'];
  const touchItem = (v) => {
    if (!isTouch(v)) throw new TypeError('A value of the list is not a Touch');
    return v;
  };
  let setLists;
  class TouchEvent extends win.UIEvent {
    #modifiers = {};
    // The lists as the script or the page gave them: `touches`, `targetTouches`, and `changedTouches`.
    #lists;
    // The lists as the last listener saw them, and the targets that are in them.
    #seen = null;
    constructor(type, init) {
      super(eventType(arguments.length, type), init);
      for (const k of modifiers) this.#modifiers[k] = !!member(init, k);
      const list = (name) => {
        const v = member(init, name);
        return new TouchList(secret, v === undefined ? [] : seq(v, touchItem));
      };
      this.#lists = [list('touches'), list('targetTouches'), list('changedTouches')];
    }
    static {
      setLists = (e, lists) => { e.#lists = lists.map((items) => new TouchList(secret, items)); };
      for (const k of modifiers) Object.defineProperty(this.prototype, k, { get() { return this.#modifiers[k]; }, enumerable: true, configurable: true });
    }
    // The listeners outside of a shadow tree get the host of the tree as the target of a touch.
    #list(i) {
      const against = currentTargetOf.call(this);
      const targets = this.#lists.map((list) => itemsOf(list).map((t) => $.retarget(targetOf(t), against)));
      if (targets.every((row, k) => row.every((t, j) => t === targetOf(itemsOf(this.#lists[k])[j])))) return this.#lists[i];
      const seen = this.#seen;
      if (seen === null || !targets.every((row, k) => row.every((t, j) => t === seen.targets[k][j]))) {
        this.#seen = { targets, lists: this.#lists.map((list, k) => new TouchList(secret, itemsOf(list).map((t, j) => withTarget(t, targets[k][j])))) };
      }
      return this.#seen.lists[i];
    }
    get touches() { return this.#list(0); }
    get targetTouches() { return this.#list(1); }
    get changedTouches() { return this.#list(2); }
  }
  exposeEvents({ TouchEvent });
  S.createEventNames.touchevent = TouchEvent;

  // `fingers` has four values for each finger: the identifier, the target, and the place in the viewport. The
  // first `count` fingers are on the screen, and `changed` is the index of the finger of the event.
  hooks.makeTouchEvent = (type, fingers, count, changed, scrollX, scrollY) => {
    const all = [];
    for (let i = 0; i < fingers.length; i += 4) {
      const x = fingers[i + 2], y = fingers[i + 3];
      all.push(new Touch(fingers[i], secret, fingers[i + 1], { __proto__: null, screenX: x, screenY: y, clientX: x, clientY: y, pageX: x + scrollX, pageY: y + scrollY, radiusX: 1, radiusY: 1, rotationAngle: 0, force: 0 }));
    }
    const event = new TouchEvent(type, { __proto__: null, bubbles: true, cancelable: type !== 'touchcancel', composed: true });
    const touches = all.slice(0, count), target = targetOf(all[changed]);
    setLists(event, [touches, touches.filter((t) => targetOf(t) === target), [all[changed]]]);
    return event;
  };

  for (const kind of ['touchstart', 'touchmove', 'touchend', 'touchcancel']) {
    handlerAccessor(P('HTMLElement'), kind);
    handlerAccessor(P('SVGElement'), kind);
    handlerAccessor(P('Document'), kind);
    handlerAccessor(win, kind);
  }
})
