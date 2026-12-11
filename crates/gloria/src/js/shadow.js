// Shadow trees: `attachShadow`, `ShadowRoot`, and `HTMLSlotElement`.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { mix, dispatch } = S;
  const P = (name) => win[name].prototype;
  const Event = win.Event;
  const setAttribute = P('Element').setAttribute;
  const resolved = Promise.resolve(), then = Promise.prototype.then;

  // The data of a shadow root: `[host, open, delegatesFocus, manual, clonable, serializable]`.
  const info = (root) => {
    const d = root !== null && typeof root === 'object' && $.kind(root) !== 0 ? $.shadowInfo(root) : null;
    if (d === null) throw new TypeError('Illegal invocation');
    return d;
  };
  const isOpen = (root) => root !== null && $.shadowInfo(root)[1];
  const dictionary = (v) => {
    if (v === undefined || v === null) return {};
    if (typeof v !== 'object' && typeof v !== 'function') throw new TypeError('The argument is not an object');
    return v;
  };
  const member = (init, name, values, missing) => {
    const v = init[name] === undefined ? missing : String(init[name]);
    if (!values.includes(v)) throw new TypeError(`'${v}' is not a value of '${name}'`);
    return v;
  };
  // The slot of a node. A slot in a shadow tree with the mode `closed` is not shown.
  const slotOf = (node) => {
    const slot = $.assignedSlot(node);
    return slot !== null && isOpen(slot.getRootNode()) ? slot : null;
  };
  const html = {
    getHTML(options) {
      const o = dictionary(options);
      const roots = o.shadowRoots === undefined ? [] : [...o.shadowRoots];
      for (const r of roots) info(r);
      return $.getHTML(this, Boolean(o.serializableShadowRoots), roots);
    },
    setHTMLUnsafe(text) { $.setHTMLUnsafe(this, String(text)); },
  };

  mix(P('Element'), {
    attachShadow(init) {
      if (init === null || (typeof init !== 'object' && typeof init !== 'function')) throw new TypeError('attachShadow needs an object with a mode');
      const mode = member(init, 'mode', ['open', 'closed'], undefined);
      const assignment = member(init, 'slotAssignment', ['named', 'manual'], 'named');
      if (S.shadowDisabled(this)) throw new DOMException('The definition of the element disables shadow trees', 'NotSupportedError');
      return $.attachShadow(this, mode === 'open', Boolean(init.delegatesFocus), assignment === 'manual', Boolean(init.clonable), Boolean(init.serializable));
    },
    get shadowRoot() {
      const root = $.shadowRoot(this);
      return isOpen(root) ? root : null;
    },
    get assignedSlot() { return slotOf(this); },
  });
  mix(P('Element'), html);
  mix(P('Text'), { get assignedSlot() { return slotOf(this); } });

  mix(P('ShadowRoot'), {
    get host() { return info(this)[0]; },
    get mode() { return info(this)[1] ? 'open' : 'closed'; },
    get delegatesFocus() { return info(this)[2]; },
    get slotAssignment() { return info(this)[3] ? 'manual' : 'named'; },
    get clonable() { return info(this)[4]; },
    get serializable() { return info(this)[5]; },
    get activeElement() { info(this); return $.shadowActive(this); },
    elementFromPoint(x, y) { info(this); return $.shadowHit(this, Number(x), Number(y)); },
  });
  mix(P('ShadowRoot'), html);

  const slot = (el) => {
    if (el === null || typeof el !== 'object' || $.kind(el) !== 1 || !$.isHtml(el, 'slot')) throw new TypeError('Illegal invocation');
    return el;
  };
  mix(P('HTMLSlotElement'), {
    get name() { return $.attr(slot(this), 'name') ?? ''; },
    set name(v) { setAttribute.call(slot(this), 'name', String(v)); },
    assignedNodes(options) { return $.assignedNodes(slot(this), Boolean(dictionary(options).flatten)); },
    assignedElements(options) { return $.assignedNodes(slot(this), Boolean(dictionary(options).flatten)).filter((n) => $.kind(n) === 1); },
    assign(...nodes) {
      slot(this);
      for (const n of nodes) {
        const kind = n !== null && typeof n === 'object' ? $.kind(n) : 0;
        if (kind !== 1 && kind !== 3) throw new TypeError('The argument is not an Element or a Text');
      }
      $.assign(this, nodes);
    },
  });

  // A slot got other nodes (`shadow::slot_signals` of Rust). The events run in a microtask.
  let pending = false;
  hooks.slotSignal = () => {
    if (pending) return;
    pending = true;
    then.call(resolved, () => {
      pending = false;
      for (const s of $.takeSlotSignals()) dispatch.call(s, new Event('slotchange', { bubbles: true }));
    });
  };
})
