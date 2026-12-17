// Shadow trees: `attachShadow`, `ShadowRoot`, and `HTMLSlotElement`.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { mix, dispatch, str, finite, member, seq, tree } = S;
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
  // A member of a dictionary of a script with an enumeration type.
  const enumMember = (init, name, values, missing) => {
    const m = member(init, name);
    const v = m === undefined ? missing : str(m);
    if (!values.includes(v)) throw new TypeError(`'${v}' is not a value of '${name}'`);
    return v;
  };
  // The slot of a node. A slot in a shadow tree with the mode `closed` is not shown.
  const slotOf = (node) => {
    const slot = $.assignedSlot(node);
    return slot !== null && isOpen(tree.root(slot)) ? slot : null;
  };
  // The element or the shadow root whose content a member changes.
  const owner = (v) => {
    const kind = v !== null && typeof v === 'object' ? $.kind(v) : 0;
    if (kind !== 1) info(v);
    return v;
  };
  const html = {
    getHTML(options = undefined) {
      // The members of `GetHTMLOptions`, in the order of Web IDL.
      const serializable = Boolean(member(options, 'serializableShadowRoots'));
      const list = member(options, 'shadowRoots');
      const roots = list === undefined ? [] : seq(list, (r) => { info(r); return r; });
      return $.getHTML(this, serializable, roots);
    },
    setHTML(text, options = undefined) {
      const place = owner(this);
      S.needs(arguments, 1);
      text = str(text);
      $.setHTML(place, text, S.sanitizerOf(options, true), true);
    },
    setHTMLUnsafe(text, options = undefined) {
      const place = owner(this);
      S.needs(arguments, 1);
      if ($.trustedKind(text) !== 0) text = str(text);
      const sanitizer = S.sanitizerOf(options, false);
      $.setHTML(place, $.trusted(0, text, `${$.kind(place) === 11 ? 'ShadowRoot' : 'Element'} setHTMLUnsafe`, place), sanitizer, false);
    },
  };

  mix(P('Element'), {
    attachShadow(init) {
      if (init === null || (typeof init !== 'object' && typeof init !== 'function')) throw new TypeError('attachShadow needs an object with a mode');
      // The members of `ShadowRootInit`, in the order of Web IDL.
      const clonable = Boolean(member(init, 'clonable'));
      const delegatesFocus = Boolean(member(init, 'delegatesFocus'));
      const mode = enumMember(init, 'mode', ['open', 'closed'], undefined);
      const serializable = Boolean(member(init, 'serializable'));
      const assignment = enumMember(init, 'slotAssignment', ['named', 'manual'], 'named');
      if (S.shadowDisabled(this)) throw new DOMException('The definition of the element disables shadow trees', 'NotSupportedError');
      return $.attachShadow(this, mode === 'open', delegatesFocus, assignment === 'manual', clonable, serializable);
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
    elementFromPoint(x, y) { info(this); x = finite(x); return $.shadowHit(this, x, finite(y)); },
    elementsFromPoint(x, y) { info(this); x = finite(x); return $.hitList(this, x, finite(y)); },
  });
  mix(P('ShadowRoot'), html);

  const slot = (el) => {
    if (el === null || typeof el !== 'object' || $.kind(el) !== 1 || !$.isHtml(el, 'slot')) throw new TypeError('Illegal invocation');
    return el;
  };
  mix(P('HTMLSlotElement'), {
    get name() { return $.attr(slot(this), 'name') ?? ''; },
    set name(v) { slot(this); setAttribute.call(this, 'name', str(v)); },
    assignedNodes(options = undefined) { slot(this); return $.assignedNodes(this, Boolean(member(options, 'flatten'))); },
    assignedElements(options = undefined) { slot(this); return $.assignedNodes(this, Boolean(member(options, 'flatten'))).filter((n) => $.kind(n) === 1); },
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
