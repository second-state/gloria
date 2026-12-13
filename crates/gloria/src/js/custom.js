// Custom elements: `customElements` and the reactions of autonomous custom elements.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, mix, fail, isNode, str, member, seq } = S;
  const doc = win.document;
  const P = (name) => win[name].prototype;
  const createElement = P('Document').createElement, importNode = P('Document').importNode, cloneNode = P('Node').cloneNode;
  const getAttribute = P('Element').getAttribute;
  const report = (e) => hooks.reportError(e);

  // The definitions, by name and by constructor.
  const byName = new Map(), byConstructor = new Map();
  S.shadowDisabled = (el) => byName.get(el.localName)?.noShadow === true;
  // The promises of `whenDefined` for the names that have no definition.
  const waiting = new Map();
  // The definition of each custom element. The value is `null` for an element whose constructor failed.
  const state = new WeakMap();
  // The elements that an upgrade constructs now, with their definitions. `super()` of the constructor takes the
  // element at the top; the item is `null` after that.
  const construction = [];
  let defining = false;

  const NAME = /^[a-z][-.0-9_a-z·À-ÖØ-öø-ͽͿ-῿‌‍‿⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}]*-[-.0-9_a-z·À-ÖØ-öø-ͽͿ-῿‌‍‿⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}]*$/u;
  const RESERVED = ['annotation-xml', 'color-profile', 'font-face', 'font-face-src', 'font-face-uri', 'font-face-format', 'font-face-name', 'missing-glyph'];
  const valid = (name) => NAME.test(name) && !RESERVED.includes(name);
  const HTML = 'http://www.w3.org/1999/xhtml';

  // True for a node in a document that the page shows.
  const shown = (n) => n.isConnected && $.isShown(n.ownerDocument || n);
  // The elements of a subtree and of the shadow trees in it, in the order of the tree.
  const elements = (root) => (root.nodeType === 1 ? [root] : []).concat($.composedDescendants(root).filter((n) => n.nodeType === 1));

  // Calls a reaction. An error goes to the error handler of the window, not to the script that changed the tree.
  const react = (el, callback, args) => {
    if (callback === undefined) return;
    try {
      Reflect.apply(callback, el, args);
    } catch (e) {
      report(e);
    }
  };

  function upgrade(el) {
    if (state.has(el) || el.namespaceURI !== HTML) return;
    const def = byName.get(el.localName);
    if (def === undefined) return;
    // An element whose constructor fails is not constructed again.
    state.set(el, null);
    construction.push({ def, el });
    try {
      const result = Reflect.construct(def.ctor, []);
      if (result !== el) throw new TypeError('The constructor of the custom element returned a different object');
    } catch (e) {
      report(e);
      return;
    } finally {
      construction.pop();
    }
    state.set(el, def);
    $.customDefined(el);
    if (def.attributeChanged !== undefined) {
      for (const attr of [...el.attributes]) {
        if (def.observed.has(attr.name)) react(el, def.attributeChanged, [attr.name, null, attr.value, null]);
      }
    }
    if (shown(el)) react(el, def.connected, []);
  }

  // `super()` in the constructor of a custom element.
  hooks.constructElement = (newTarget) => {
    const def = byConstructor.get(newTarget);
    if (def === undefined) throw new TypeError('Illegal constructor');
    let proto = newTarget.prototype;
    if (proto === null || (typeof proto !== 'object' && typeof proto !== 'function')) proto = P('HTMLElement');
    const top = construction[construction.length - 1];
    if (top === undefined || top.def !== def) {
      // `new C()` of a script.
      const el = createElement.call(doc, def.name);
      Object.setPrototypeOf(el, proto);
      state.set(el, def);
      $.customDefined(el);
      return el;
    }
    if (top.el === null) throw new TypeError('The custom element is constructed already');
    const el = top.el;
    top.el = null;
    Object.setPrototypeOf(el, proto);
    return el;
  };

  // The reactions that wait (HTML Standard, "custom element reactions"). A change of the tree puts its reactions
  // here. They run when the function of the DOM that made the change is at its end (`js::boundary` of Rust):
  // a reaction is code of the page, and it must not run in the middle of an algorithm of the tree.
  const reactions = [];
  hooks.runReactions = () => {
    while (reactions.length > 0) reactions.shift()();
  };

  // A change of the tree (`node::record` of Rust). The result is true if a reaction waits.
  hooks.customReaction = (kind, target, added, removed, prev, next, attr, old) => {
    if (kind === 'attributes') {
      const def = state.get(target);
      if (def && def.observed.has(attr)) {
        const args = [attr, old, getAttribute.call(target, attr), null];
        reactions.push(() => react(target, def.attributeChanged, args));
      }
      return reactions.length > 0;
    }
    // The removed nodes were children of the target, and the added nodes are its children.
    if (kind !== 'childList' || !shown(target)) return reactions.length > 0;
    for (const n of removed) {
      for (const el of elements(n)) {
        const def = state.get(el);
        if (def) reactions.push(() => react(el, def.disconnected, []));
      }
    }
    for (const n of added) {
      for (const el of elements(n)) {
        reactions.push(() => {
          const def = state.get(el);
          if (def) react(el, def.connected, []);
          else upgrade(el);
        });
      }
    }
    return reactions.length > 0;
  };

  // The elements that the parser made (`Page::upgrade_custom_elements`).
  hooks.upgradeDocument = () => {
    for (const el of elements(doc)) upgrade(el);
  };

  class CustomElementRegistry {
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
    }
    define(name, ctor, options) {
      name = str(name);
      if (typeof ctor !== 'function' || !Reflect.ownKeys(ctor).includes('prototype')) throw new TypeError('The second argument is not a constructor');
      const extended = member(options, 'extends');
      try {
        Reflect.construct(Object, [], ctor);
      } catch (e) {
        throw new TypeError('The second argument is not a constructor');
      }
      if (!valid(name)) fail('SyntaxError', `'${name}' is not a valid name of a custom element`);
      if (byName.has(name)) fail('NotSupportedError', `The name '${name}' has a definition already`);
      if (byConstructor.has(ctor)) fail('NotSupportedError', 'The constructor has a definition already');
      if (extended !== undefined) fail('NotSupportedError', 'A customized built-in element is not implemented');
      if (defining) fail('NotSupportedError', 'A definition is in progress');
      defining = true;
      let def;
      try {
        // The constructor and its prototype are objects of the script: the reads see them as the script sees them.
        const proto = member(ctor, 'prototype');
        if (proto === null || (typeof proto !== 'object' && typeof proto !== 'function')) throw new TypeError('The prototype of the constructor is not an object');
        const callback = (key) => {
          const f = member(proto, key);
          if (f !== undefined && typeof f !== 'function') throw new TypeError(`${key} is not a function`);
          return f;
        };
        def = { name, ctor, connected: callback('connectedCallback'), disconnected: callback('disconnectedCallback'), adopted: callback('adoptedCallback'), attributeChanged: callback('attributeChangedCallback'), observed: new Set() };
        if (def.attributeChanged !== undefined) {
          const list = member(ctor, 'observedAttributes');
          if (list !== undefined) def.observed = new Set(seq(list, 'string'));
        }
        // `disabledFeatures` with 'shadow': `attachShadow` of an element of the class is an error.
        const disabled = member(ctor, 'disabledFeatures');
        def.noShadow = disabled !== undefined && seq(disabled, 'string').includes('shadow');
        // Form-associated custom elements are not implemented. The reads and the checks of the standard are here.
        if (member(ctor, 'formAssociated')) {
          for (const key of ['formAssociatedCallback', 'formResetCallback', 'formDisabledCallback', 'formStateRestoreCallback']) callback(key);
        }
      } finally {
        defining = false;
      }
      byName.set(name, def);
      byConstructor.set(ctor, def);
      $.setCustom();
      for (const el of elements(doc)) upgrade(el);
      const w = waiting.get(name);
      if (w !== undefined) {
        waiting.delete(name);
        w.resolve(ctor);
      }
    }
    get(name) {
      return byName.get(str(name))?.ctor;
    }
    getName(ctor) {
      return byConstructor.get(ctor)?.name ?? null;
    }
    whenDefined(name) {
      // An error of the conversion is a rejected promise: the operation returns a promise.
      try {
        name = str(name);
      } catch (e) {
        return Promise.reject(e);
      }
      if (!valid(name)) return Promise.reject(new DOMException(`'${name}' is not a valid name of a custom element`, 'SyntaxError'));
      const def = byName.get(name);
      if (def !== undefined) return Promise.resolve(def.ctor);
      let w = waiting.get(name);
      if (w === undefined) {
        w = {};
        w.promise = new Promise((resolve) => {
          w.resolve = resolve;
        });
        waiting.set(name, w);
      }
      return w.promise;
    }
    upgrade(root) {
      if (!isNode(root)) throw new TypeError('The argument is not a Node');
      for (const el of elements(root)) upgrade(el);
    }
  }
  Object.defineProperty(CustomElementRegistry.prototype, Symbol.toStringTag, { value: 'CustomElementRegistry', configurable: true });
  expose('CustomElementRegistry', CustomElementRegistry);
  const registry = new CustomElementRegistry(secret);
  Object.defineProperty(win, 'customElements', { get: () => registry, enumerable: true, configurable: true });

  // An element that a script makes is upgraded at once.
  mix(P('Document'), {
    createElement(name, options) {
      name = str(name);
      // `(DOMString or ElementCreationOptions)`: a customized built-in element (`is`) is not implemented, and the
      // conversion runs for the getters of the script.
      if (options !== null && (typeof options === 'object' || typeof options === 'function')) { member(options, 'customElementRegistry'); const is = member(options, 'is'); if (is !== undefined) str(is); }
      else if (options !== undefined) str(options);
      const el = createElement.call(this, name);
      if (byName.size !== 0 && $.isShown(this)) upgrade(el);
      return el;
    },
    // The copy is in this document, so its elements are upgraded before the call returns. Thus each element of
    // the copy has its class when the first `connectedCallback` runs (a template that a library copies).
    importNode(n, options) {
      if (!isNode(n)) throw new TypeError('The argument is not a Node');
      // `(boolean or ImportNodeOptions)`: a dictionary copies the descendants unless `selfOnly` is true.
      let deep = Boolean(options);
      if (options !== null && (typeof options === 'object' || typeof options === 'function')) { member(options, 'customElementRegistry'); deep = !member(options, 'selfOnly'); }
      const copy = importNode.call(this, n, deep);
      if (byName.size !== 0 && $.isShown(this)) {
        for (const el of elements(copy)) upgrade(el);
      }
      return copy;
    },
  });
  mix(P('Node'), {
    cloneNode() {
      const copy = cloneNode.call(this, arguments[0]);
      if (byName.size !== 0 && $.isShown(copy.ownerDocument || copy)) {
        for (const el of elements(copy)) upgrade(el);
      }
      return copy;
    },
  });
});
