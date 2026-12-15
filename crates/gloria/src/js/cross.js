// The cross-origin window: the object that a script gets for the window of a frame whose document has another
// origin (HTML Standard, section 7.2.3, "Security"). It is an object of the realm of the script. It knows only
// the id of the frame: no object of the other document is in it or behind it. Each operation is a native
// function of `frames.rs` that takes the id. Those functions are the security boundary: they are safe for each
// caller and each id. This file gives the object the shape that the standard asks for.
//
// A script of another origin can read `window`, `self`, `frames`, `location`, `closed`, `length`, `top`,
// `parent`, `opener`, and the child frames by index. It can call `postMessage`, `close`, `focus`, and `blur`.
// It can set `location` and `location.href`, and it can call `location.replace`. Each other operation throws
// a `SecurityError`. The prototype is `null`.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { fail, crossWindows, dispatch, transferOf, messageEvent, usv, member } = S;
  const deny = (what) => fail('SecurityError', `A document cannot ${what} a window of another origin`);
  const data = (value, enumerable = false) => ({ __proto__: null, value, writable: false, enumerable, configurable: true });
  const accessor = (get, set) => ({ __proto__: null, get, set, enumerable: false, configurable: true });
  const empty = new Set(['then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable]);
  const emptyKeys = ['then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable];
  const indexOf = (key) => (typeof key === 'string' && /^(0|[1-9][0-9]{0,8})$/.test(key) ? Number(key) : -1);
  // `own(key)` gives the descriptor of a property that the standard permits, or it throws.
  const handler = (own, keys) => ({
    __proto__: null,
    getPrototypeOf: () => null,
    setPrototypeOf: (target, proto) => proto === null,
    isExtensible: () => true,
    preventExtensions: () => false,
    getOwnPropertyDescriptor: (target, key) => own(key),
    defineProperty: () => deny('define a property of'),
    has: (target, key) => own(key) !== undefined,
    get: (target, key, receiver) => {
      const d = own(key);
      if ('value' in d) return d.value;
      if (d.get === undefined) deny(`read the property '${String(key)}' of`);
      return Reflect.apply(d.get, receiver, []);
    },
    set: (target, key, value, receiver) => {
      const d = own(key);
      if (!('value' in d) && d.set !== undefined) {
        Reflect.apply(d.set, receiver, [value]);
        return true;
      }
      return deny(`write the property '${String(key)}' of`);
    },
    deleteProperty: () => deny('delete a property of'),
    ownKeys: () => keys(),
  });
  // The functions are methods, so they are not constructors and they have no `prototype`.
  const makeLocation = (id) => {
    const f = {
      replace(url) {
        if (arguments.length < 1) throw new TypeError('The method replace needs a URL');
        $.xNavigate(id, usv(url), true);
      },
      set href(url) { $.xNavigate(id, usv(url), false); },
    };
    const props = { __proto__: null, replace: data(f.replace), href: accessor(undefined, Object.getOwnPropertyDescriptor(f, 'href').set) };
    const own = (key) => {
      if (typeof key === 'string' && key in props) return props[key];
      if (empty.has(key)) return data(undefined);
      return deny(`read or write the property '${String(key)}' of the location of`);
    };
    const proxy = new Proxy({ __proto__: null }, handler(own, () => ['href', 'replace', ...emptyKeys]));
    crossWindows.add(proxy);
    return proxy;
  };
  // The getter `detached` of `ArrayBuffer.prototype` is a brand check: it throws for a value that is not an
  // ArrayBuffer, and for a SharedArrayBuffer.
  const detachedOf = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'detached').get;
  const transferBuffer = ArrayBuffer.prototype.transfer;
  const isArrayBuffer = (x) => {
    try {
      detachedOf.call(x);
      return true;
    } catch (e) {
      return false;
    }
  };
  const makeWindow = (id) => {
    let location = null;
    let proxy = null;
    const f = {
      postMessage(message, options, transfer) {
        if (arguments.length < 1) throw new TypeError('The method postMessage needs a message');
        // The two forms: `(message, options)` with `transfer` and `targetOrigin`, and `(message, targetOrigin, transfer)`.
        const dictionary = options !== null && typeof options === 'object';
        let target, list;
        if (dictionary) {
          list = transferOf(options);
          const given = member(options, 'targetOrigin');
          target = given === undefined ? '/' : usv(given);
        } else {
          if (options === undefined) fail('SyntaxError', 'The method postMessage needs a target origin');
          target = usv(options);
          list = transferOf(transfer);
        }
        // StructuredSerializeWithTransfer: the types and the duplicates of the list first, then the
        // serialization (getters of the script run), then the check for a detached buffer.
        const buffers = new Set();
        const refuse = () => {
          // A message port cannot go to a window of another origin: this is not implemented.
          $.log('warn', 'A value of the transfer list cannot go to a window of another origin.');
          fail('DataCloneError', 'A value of the transfer list cannot go to a window of another origin');
        };
        for (const x of list) {
          if (!isArrayBuffer(x) || buffers.has(x)) refuse();
          buffers.add(x);
        }
        // The data goes as text: the receiver makes its own objects from it.
        const text = JSON.stringify(S.serialize(message, 'message'));
        for (const x of buffers) if (detachedOf.call(x)) fail('DataCloneError', 'A buffer of the transfer list is detached');
        if (!$.xPost(id, text, target)) fail('SyntaxError', `'${target}' is not an origin`);
        for (const x of buffers) transferBuffer.call(x);
      },
      close() {},
      focus() {},
      blur() {},
      get self() { return proxy; },
      get location() { return location === null ? (location = makeLocation(id)) : location; },
      set location(url) { $.xNavigate(id, usv(url), false); },
      get closed() { return $.xInfo(id)[0]; },
      get length() { return $.xInfo(id)[1]; },
      get top() { return $.xWindow(id, 'top'); },
      get parent() { return $.xWindow(id, 'parent'); },
      get opener() { return null; },
    };
    const getter = (name) => Object.getOwnPropertyDescriptor(f, name).get;
    const props = {
      __proto__: null,
      window: accessor(getter('self')), self: accessor(getter('self')), frames: accessor(getter('self')),
      location: accessor(getter('location'), Object.getOwnPropertyDescriptor(f, 'location').set),
      close: data(f.close), closed: accessor(getter('closed')), focus: data(f.focus), blur: data(f.blur),
      length: accessor(getter('length')), top: accessor(getter('top')), opener: accessor(getter('opener')), parent: accessor(getter('parent')),
      postMessage: data(f.postMessage),
    };
    const names = Object.keys(props);
    const own = (key) => {
      const index = indexOf(key);
      if (index >= 0) {
        const child = $.xWindow(id, 'child', index);
        if (child !== undefined) return data(child, true);
      } else if (typeof key === 'string' && key in props) {
        return props[key];
      } else if (empty.has(key)) {
        return data(undefined);
      }
      return deny(`read or write the property '${String(key)}' of`);
    };
    const keys = () => {
      const out = [];
      const count = $.xInfo(id)[1];
      for (let i = 0; i < count; i++) if ($.xWindow(id, 'child', i) !== undefined) out.push(String(i));
      return [...out, ...names, ...emptyKeys];
    };
    proxy = new Proxy({ __proto__: null }, handler(own, keys));
    crossWindows.add(proxy);
    return proxy;
  };
  // Rust asks for the cross-origin window of a frame (`frames::frame_window`). A frame has one such window in
  // a realm, so that `event.source === frame.contentWindow` is true.
  const windows = new Map();
  hooks.crossWindow = (id) => {
    let w = windows.get(id);
    if (w === undefined) windows.set(id, (w = makeWindow(id)));
    return w;
  };
  // Rust gives a message from a window of another origin (`Page::deliver_messages`). `text` comes from a
  // document that the receiver does not trust: `deserialize` makes only plain values from it.
  hooks.crossMessage = (text, origin, source) => {
    let value;
    try {
      value = S.deserialize(JSON.parse(text));
    } catch {
      dispatch.call(win, messageEvent('messageerror', { __proto__: null, origin, source }));
      return;
    }
    dispatch.call(win, messageEvent('message', { __proto__: null, data: value, origin, source }));
  };
})
