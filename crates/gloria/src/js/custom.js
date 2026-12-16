// Custom elements: `customElements`, the reactions of autonomous custom elements and of customized built-in
// elements, `ElementInternals`, and the form-associated custom elements.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that
// Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, mix, fail, isNode, dispatch, str, usv, member, seq } = S;
  const doc = win.document, Event = win.Event;
  const P = (name) => win[name].prototype;
  const createElement = P('Document').createElement, createElementNS = P('Document').createElementNS, importNode = P('Document').importNode, cloneNode = P('Node').cloneNode;
  const getAttributeNS = P('Element').getAttributeNS;
  const report = (e) => hooks.reportError(e);
  // The getters of the start. A script can give a node its own `localName`, `isConnected`, or `ownerDocument`, and
  // some functions here run in an algorithm of the tree.
  const getter = (proto, name) => Object.getOwnPropertyDescriptor(proto, name).get;
  const localNameOf = getter(P('Element'), 'localName'), isConnectedOf = getter(P('Node'), 'isConnected'), ownerDocumentOf = getter(P('Node'), 'ownerDocument');

  // The definitions, by name and by constructor. `localName` of a definition is the local name of its elements:
  // the name of the definition for an autonomous custom element, and the name of the extended element for a
  // customized built-in element.
  const byName = new Map(), byConstructor = new Map();
  // The number of definitions of customized built-in elements. The lookup reads the "is value" of an element
  // only if it is not 0.
  let customized = 0;
  // HTML Standard, "look up a custom element definition", for an HTML element with the local name `name`.
  // The "is value" comes from Rust (`dom::is_value`): a script cannot change it after the element is made.
  const lookup = (el, name) => {
    let def = byName.get(name);
    if (def !== undefined && def.localName === name) return def;
    if (customized === 0) return undefined;
    const is = $.isValue(el);
    if (is === null) return undefined;
    def = byName.get(is);
    return def !== undefined && def.localName === name ? def : undefined;
  };
  S.shadowDisabled = (el) => lookup(el, localNameOf.call(el))?.noShadow === true;
  // The promises of `whenDefined` for the names that have no definition.
  const waiting = new Map();
  // The definition of each custom element. The value is `null` for an element whose constructor failed.
  const state = new WeakMap();
  // The elements that an upgrade constructs now, with their definitions. `super()` of the constructor takes the
  // element at the top; `el` is `null` after that. `target` stays: `attachInternals` in the constructor finds it.
  const construction = [];
  // The number of definitions with `formAssociated`. The checks of the form owner run only if it is not 0.
  let formDefinitions = 0;
  let defining = false;

  const NAME = /^[a-z][-.0-9_a-z·À-ÖØ-öø-ͽͿ-῿‌‍‿⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}]*-[-.0-9_a-z·À-ÖØ-öø-ͽͿ-῿‌‍‿⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}]*$/u;
  const RESERVED = ['annotation-xml', 'color-profile', 'font-face', 'font-face-src', 'font-face-uri', 'font-face-format', 'font-face-name', 'missing-glyph'];
  const valid = (name) => NAME.test(name) && !RESERVED.includes(name);

  // True for a node in a document that the page shows.
  const shown = (n) => isConnectedOf.call(n) && $.isShown(ownerDocumentOf.call(n) || n);
  // The elements of a subtree and of the shadow trees in it, in the order of the tree. The node type comes from
  // Rust: the function runs in an algorithm of the tree, and a node can have an own `nodeType` of a script.
  // An `Attr` object has no descendants.
  const elements = (root) => ($.kind(root) === 2 ? [] : ($.kind(root) === 1 ? [root] : []).concat($.composedDescendants(root).filter((n) => $.kind(n) === 1)));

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
    const name = localNameOf.call(el);
    if (state.has(el) || !$.isHtml(el, name)) return;
    const def = lookup(el, name);
    if (def === undefined) return;
    // An element whose constructor fails is not constructed again.
    state.set(el, null);
    construction.push({ def, el, target: el });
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
    const face = def.formAssociated ? associate(el) : null;
    if (def.attributeChanged !== undefined) {
      // Each attribute of the list, with its local name, its value, and its namespace.
      const list = $.attrList(el);
      for (let i = 0; i < list.length; i += 3) {
        if (def.observed.has(list[i + 1])) react(el, def.attributeChanged, [list[i + 1], null, list[i + 2], list[i]]);
      }
    }
    if (shown(el)) react(el, def.connected, []);
    // HTML Standard, "upgrade an element": the form owner, then the disabled state.
    if (face !== null) {
      if (face.form !== null) react(el, def.formAssociatedCallback, [face.form]);
      if (face.disabled) react(el, def.formDisabledCallback, [true]);
    }
  }

  // `super()` in the constructor of a custom element (HTML Standard, "HTML element constructors"). `face` is
  // the name of the interface whose constructor the script called; it comes from Rust.
  hooks.constructElement = (newTarget, face) => {
    const def = byConstructor.get(newTarget);
    if (def === undefined) throw new TypeError('Illegal constructor');
    // An autonomous custom element extends `HTMLElement`. A customized built-in element extends the interface
    // of the element that its definition names.
    if (def.localName === def.name ? face !== 'HTMLElement' : $.htmlInterface(def.localName) !== face) {
      throw new TypeError(`The definition '${def.name}' does not extend ${face}`);
    }
    let proto = newTarget.prototype;
    if (proto === null || (typeof proto !== 'object' && typeof proto !== 'function')) proto = P(face);
    const top = construction[construction.length - 1];
    if (top === undefined || top.def !== def) {
      // `new C()` of a script.
      const el = createElement.call(doc, def.localName);
      if (def.localName !== def.name) $.setIsValue(el, def.name);
      Object.setPrototypeOf(el, proto);
      state.set(el, def);
      $.customDefined(el);
      if (def.formAssociated) associate(el);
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

  // ---- The form owner and the disabled state of the form-associated custom elements ----

  // The form owner and the disabled state of each form-associated custom element at the last check. A change
  // gives the element a `formAssociatedCallback` or a `formDisabledCallback` reaction.
  const faceSeen = new WeakMap();
  // The form-associated custom elements with a `form` attribute: a change of an id or of a form element
  // elsewhere in the tree can change their form owner. The list holds them weakly.
  let byFormAttribute = [];
  const inFormAttributeList = new WeakSet();
  const isFace = (el) => state.get(el)?.formAssociated === true;
  // The definition of a custom element, or of an element that an upgrade constructs now ("precustomized").
  const definitionOf = (el) => state.get(el) || construction.find((c) => c.target === el)?.def;

  // Makes an element a form-associated custom element, and records its first state.
  const associate = (el) => {
    $.internals('associate', el);
    const [form, disabled] = $.internals('state', el);
    const seen = { form, disabled };
    faceSeen.set(el, seen);
    noteFormAttribute(el);
    return seen;
  };
  const noteFormAttribute = (el) => {
    if ($.attr(el, 'form') !== null && !inFormAttributeList.has(el)) {
      inFormAttributeList.add(el);
      byFormAttribute.push(new WeakRef(el));
    }
  };
  // Compares the form owner and the disabled state of an element with the last check, and queues the reactions.
  const checkFace = (el) => {
    const seen = faceSeen.get(el);
    if (seen === undefined || !isFace(el)) return;
    const def = state.get(el);
    const [form, disabled] = $.internals('state', el);
    noteFormAttribute(el);
    if (form !== seen.form) {
      seen.form = form;
      if (def.formAssociatedCallback !== undefined) reactions.push(() => react(el, def.formAssociatedCallback, [form]));
    }
    if (disabled !== seen.disabled) {
      seen.disabled = disabled;
      if (def.formDisabledCallback !== undefined) reactions.push(() => react(el, def.formDisabledCallback, [disabled]));
    }
  };
  const checkFormAttributes = () => {
    const live = [];
    for (const ref of byFormAttribute) {
      const el = ref.deref();
      if (el === undefined) continue;
      live.push(ref);
      checkFace(el);
    }
    byFormAttribute = live;
  };
  const checkSubtree = (root) => {
    for (const el of elements(root)) checkFace(el);
  };
  // A change of the tree that can change the form owner or the disabled state of a form-associated custom element
  // (HTML Standard, "reset the form owner", and the disabled state of a form control).
  const formChange = (kind, target, added, removed, attr) => {
    if (kind === 'attributes') {
      if (attr === 'form' || attr === 'disabled') checkFace(target);
      if (attr === 'disabled' && $.isHtml(target, 'fieldset')) checkSubtree(target);
      if (attr === 'id') checkFormAttributes();
      return;
    }
    if (kind !== 'childList') return;
    let ids = false, legend = false;
    for (const n of added.concat(removed)) {
      for (const el of elements(n)) {
        checkFace(el);
        if (!ids && ($.isHtml(el, 'form') || $.attr(el, 'id') !== null)) ids = true;
      }
      if ($.isHtml(n, 'legend')) legend = true;
    }
    // The first `legend` of a disabled `fieldset` is not disabled.
    if (legend && $.isHtml(target, 'fieldset')) checkSubtree(target);
    if (ids) checkFormAttributes();
  };

  // `form.reset()` and a reset button (`js::queue_form_resets`).
  hooks.formReset = (el) => {
    const def = state.get(el);
    if (def && def.formAssociated && def.formResetCallback !== undefined) reactions.push(() => react(el, def.formResetCallback, []));
  };

  // A change of the tree (`node::record` of Rust). The result is true if a reaction waits.
  hooks.customReaction = (kind, target, added, removed, prev, next, attr, old, ns) => {
    // Only an attribute without a namespace is a `form` or a `disabled` attribute.
    if (formDefinitions !== 0) formChange(kind, target, added, removed, ns === null ? attr : null);
    if (kind === 'attributes') {
      const def = state.get(target);
      if (def && def.observed.has(attr)) {
        const args = [attr, old, getAttributeNS.call(target, ns, attr), ns];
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

  // A node went from one document to another (`node::adopted` of Rust). The result is true if a reaction waits.
  hooks.customAdopted = (root, from, to) => {
    for (const el of elements(root)) {
      const def = state.get(el);
      if (def && def.adopted !== undefined) reactions.push(() => react(el, def.adopted, [from, to]));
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
      let extended = member(options, 'extends');
      if (extended !== undefined) extended = str(extended);
      try {
        Reflect.construct(Object, [], ctor);
      } catch (e) {
        throw new TypeError('The second argument is not a constructor');
      }
      if (!valid(name)) fail('SyntaxError', `'${name}' is not a valid name of a custom element`);
      if (byName.has(name)) fail('NotSupportedError', `The name '${name}' has a definition already`);
      if (byConstructor.has(ctor)) fail('NotSupportedError', 'The constructor has a definition already');
      if (extended !== undefined) {
        if (valid(extended)) fail('NotSupportedError', `'${extended}' is the name of a custom element`);
        if ($.htmlInterface(extended) === 'HTMLUnknownElement') fail('NotSupportedError', `'${extended}' is not the name of an HTML element`);
      }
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
        def = { name, localName: extended ?? name, ctor, connected: callback('connectedCallback'), disconnected: callback('disconnectedCallback'), adopted: callback('adoptedCallback'), attributeChanged: callback('attributeChangedCallback'), observed: new Set() };
        if (def.attributeChanged !== undefined) {
          const list = member(ctor, 'observedAttributes');
          if (list !== undefined) def.observed = new Set(seq(list, 'string'));
        }
        // `disabledFeatures` with 'shadow': `attachShadow` of an element of the class is an error.
        const disabled = member(ctor, 'disabledFeatures');
        const features = disabled === undefined ? [] : seq(disabled, 'string');
        def.noShadow = features.includes('shadow');
        def.noInternals = features.includes('internals');
        const formAssociated = Boolean(member(ctor, 'formAssociated'));
        // `formStateRestoreCallback` is read and checked, but the page does not restore a state: it has no
        // history of the controls.
        if (formAssociated) {
          for (const key of ['formAssociatedCallback', 'formResetCallback', 'formDisabledCallback', 'formStateRestoreCallback']) def[key] = callback(key);
        }
        // Only an autonomous custom element is a form-associated custom element. A customized built-in element
        // has the form behavior of the element that it extends, and it gets no form reaction.
        def.formAssociated = formAssociated && extended === undefined;
      } finally {
        defining = false;
      }
      byName.set(name, def);
      byConstructor.set(ctor, def);
      if (def.formAssociated) formDefinitions++;
      if (extended !== undefined) customized++;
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

  // The `is` member of `(DOMString or ElementCreationOptions)`. The conversion runs for the getters of the script.
  const isOption = (options) => {
    let is;
    if (options !== null && (typeof options === 'object' || typeof options === 'function')) { member(options, 'customElementRegistry'); is = member(options, 'is'); if (is !== undefined) is = str(is); }
    else if (options !== undefined) str(options);
    return is;
  };
  // An element that a script makes is upgraded at once.
  mix(P('Document'), {
    createElement(name) {
      name = str(name);
      const is = isOption(arguments[1]);
      const el = createElement.call(this, name);
      // The element keeps its "is value", with a definition and without one (DOM Standard, "create an element").
      if (is !== undefined) $.setIsValue(el, is);
      if (byName.size !== 0 && $.isShown(this)) upgrade(el);
      return el;
    },
    createElementNS(namespace, name) {
      namespace = namespace === null || namespace === undefined ? null : str(namespace);
      name = str(name);
      const is = isOption(arguments[2]);
      const el = createElementNS.call(this, namespace, name);
      if (is !== undefined) $.setIsValue(el, is);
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
      if (byName.size !== 0 && $.isShown(ownerDocumentOf.call(copy) || copy)) {
        for (const el of elements(copy)) upgrade(el);
      }
      return copy;
    },
  });

  // ---- ElementInternals ----

  // The `ElementInternals` object of each element (the "attached internals").
  const internalsOf = new WeakMap();
  // The validity flags in the order of `ValidityState` (`dom::VALIDITY_FLAGS` of Rust).
  const FLAGS = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
  // The members of `ValidityStateFlags` in the order of Web IDL (lexicographic).
  const FLAG_MEMBERS = [...FLAGS].sort();
  // The validity of a form-associated custom element, with the shape of the validity of the other controls (`dom.js`).
  const validityOf = (bits) => {
    const on = (name) => (bits & (1 << FLAGS.indexOf(name))) !== 0;
    return Object.freeze({ valueMissing: on('valueMissing'), typeMismatch: on('typeMismatch'), patternMismatch: on('patternMismatch'), tooLong: on('tooLong'),
      tooShort: on('tooShort'), rangeUnderflow: on('rangeUnderflow'), rangeOverflow: on('rangeOverflow'), stepMismatch: on('stepMismatch'), badInput: on('badInput'),
      customError: on('customError'), valid: bits === 0 });
  };
  // "Check validity" and "report validity" of a form-associated custom element.
  const checkFaceValidity = (el, report) => {
    const [bits, message] = $.internals('validity', el);
    if (bits === 0 || $.internals('barred', el)) return true;
    const go = dispatch.call(el, new Event('invalid', { __proto__: null, cancelable: true }));
    if (report && go) $.page('reportValidity', $.internals('anchor', el) ?? el, message);
    return false;
  };
  // For `form.checkValidity()` and `form.reportValidity()` in `dom.js`.
  S.face = { check: checkFaceValidity, defined: () => formDefinitions !== 0 };

  // The string properties of `ARIAMixin`. The page has no accessibility tree: the values are only kept.
  const ARIA = ['role', 'ariaAtomic', 'ariaAutoComplete', 'ariaBrailleLabel', 'ariaBrailleRoleDescription', 'ariaBusy', 'ariaChecked', 'ariaColCount',
    'ariaColIndex', 'ariaColIndexText', 'ariaColSpan', 'ariaCurrent', 'ariaDescription', 'ariaDisabled', 'ariaExpanded', 'ariaHasPopup', 'ariaHidden',
    'ariaInvalid', 'ariaKeyShortcuts', 'ariaLabel', 'ariaLevel', 'ariaLive', 'ariaModal', 'ariaMultiLine', 'ariaMultiSelectable', 'ariaOrientation',
    'ariaPlaceholder', 'ariaPosInSet', 'ariaPressed', 'ariaReadOnly', 'ariaRelevant', 'ariaRequired', 'ariaRoleDescription', 'ariaRowCount',
    'ariaRowIndex', 'ariaRowIndexText', 'ariaRowSpan', 'ariaSelected', 'ariaSetSize', 'ariaSort', 'ariaValueMax', 'ariaValueMin', 'ariaValueNow',
    'ariaValueText'];
  // The properties of `ARIAMixin` that refer to elements. The last one refers to one element.
  const ARIA_ELEMENTS = ['ariaControlsElements', 'ariaDescribedByElements', 'ariaDetailsElements', 'ariaErrorMessageElements', 'ariaFlowToElements',
    'ariaLabelledByElements', 'ariaOwnsElements', 'ariaActiveDescendantElement'];
  // The content attribute of a property: `aria-labelledby` for `ariaLabelledByElements`.
  const lower = (s) => s.replace(/[A-Z]+/g, (c) => c.toLowerCase());
  const ariaAttribute = (name) => (name === 'role' ? name : 'aria-' + lower(name.slice(4).replace(/Elements?$/, '')));
  const elementItem = (v) => {
    if (!isNode(v) || $.kind(v) !== 1) throw new TypeError('The value is not an Element');
    return v;
  };
  // The list that the getter gave before, if it has the same elements: a property gives one object until it changes.
  const sameList = (kept, name, list) => {
    const old = kept[name];
    if (old !== undefined && old.length === list.length && old.every((e, i) => e === list[i])) return old;
    return (kept[name] = Object.freeze(list));
  };
  // The accessors of the properties. `get(o, name, attribute, one)` gives a list, an element, or null, and
  // `set(o, name, attribute, list)` gets a list or null.
  const ariaElements = (proto, get, set) => {
    for (const name of ARIA_ELEMENTS) {
      const one = name === 'ariaActiveDescendantElement', attr = ariaAttribute(name);
      Object.defineProperty(proto, name, {
        get() { return get(this, name, attr, one); },
        set(v) { set(this, name, attr, v === null || v === undefined ? null : one ? [elementItem(v)] : seq(v, elementItem)); },
        enumerable: true,
        configurable: true,
      });
    }
  };
  S.reflect('Element', Object.fromEntries(ARIA.map((name) => [name, ['maybe', ariaAttribute(name)]])));
  // The lists that the getters of the elements gave.
  const ariaLists = new WeakMap();
  ariaElements(P('Element'), (el, name, attr, one) => {
    if (one) return $.elementRef(el, attr);
    const list = $.elementRefs(el, attr);
    if (list === null) return null;
    let kept = ariaLists.get(el);
    if (kept === undefined) ariaLists.set(el, kept = { __proto__: null });
    return sameList(kept, name, list);
  }, (el, name, attr, list) => $.setElementRefs(el, attr, list));

  let targetOf;
  // The target element of an `ElementInternals` object, if it is a form-associated custom element. The constructor
  // of an element that an upgrade constructs can use its internals too, as `new C()` can.
  const faceOf = (internals) => {
    const el = targetOf(internals);
    if (definitionOf(el)?.formAssociated !== true) fail('NotSupportedError', 'The element is not a form-associated custom element');
    return el;
  };
  // A value of `(File or USVString or FormData)?`, in the form of `$.internals('setValue')`: `[mode, entries]`.
  const formValue = (v) => {
    if (v === undefined || v === null) return [0, []];
    if (S.isFile(v)) return [1, [S.fileEntry('', v)]];
    if (S.isFormData(v)) return [2, S.formDataEntries(v)];
    return [1, [['', usv(v)]]];
  };
  class ElementInternals {
    #target;
    #states = null;
    #aria = { __proto__: null };
    #lists = { __proto__: null };
    constructor(key, target) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#target = target;
    }
    get shadowRoot() { return $.shadowRoot(targetOf(this)); }
    setFormValue(value, restore) {
      targetOf(this);
      const v = formValue(value);
      // The state for a restore is converted only: the page does not restore a state.
      if (restore !== undefined) formValue(restore);
      const el = faceOf(this);
      $.internals('setValue', el, v[0], v[1]);
    }
    get form() { return $.control(faceOf(this), 'form'); }
    setValidity(flags, message, anchor) {
      targetOf(this);
      let bits = 0;
      for (const name of FLAG_MEMBERS) {
        if (Boolean(member(flags, name))) bits |= 1 << FLAGS.indexOf(name);
      }
      if (message !== undefined) message = str(message);
      if (anchor !== undefined && !$.internals('isHtmlElement', anchor)) throw new TypeError('The anchor is not an HTMLElement');
      const el = faceOf(this);
      if (bits !== 0 && (message === undefined || message === '')) throw new TypeError('A validity flag needs a message');
      if (!$.internals('setValidity', el, bits, bits === 0 || message === undefined ? '' : message, anchor ?? null)) {
        fail('NotFoundError', 'The anchor is not a shadow-including descendant of the element');
      }
    }
    get willValidate() { return !$.internals('barred', faceOf(this)); }
    get validity() { return validityOf($.internals('validity', faceOf(this))[0]); }
    get validationMessage() { return $.internals('validity', faceOf(this))[1]; }
    checkValidity() { return checkFaceValidity(faceOf(this), false); }
    reportValidity() { return checkFaceValidity(faceOf(this), true); }
    get labels() { return S.labels(faceOf(this)); }
    get states() {
      const el = targetOf(this);
      if (this.#states === null) this.#states = new CustomStateSet(secret, el);
      return this.#states;
    }
    static {
      targetOf = (o) => {
        if (o === null || typeof o !== 'object' || !(#target in o)) throw new TypeError('Illegal invocation');
        return o.#target;
      };
      for (const name of ARIA) {
        Object.defineProperty(ElementInternals.prototype, name, {
          get() { targetOf(this); return this.#aria[name] ?? null; },
          set(v) { targetOf(this); this.#aria[name] = v === null || v === undefined ? null : str(v); },
          enumerable: true,
          configurable: true,
        });
      }
      ariaElements(ElementInternals.prototype, (o, name, attr, one) => {
        const el = targetOf(o), set = o.#aria[name];
        if (set === undefined || set === null) return null;
        const list = $.elementsInScope(el, set);
        return one ? list[0] ?? null : sameList(o.#lists, name, list);
      }, (o, name, attr, list) => {
        targetOf(o);
        o.#aria[name] = list;
      });
    }
  }
  Object.defineProperty(ElementInternals.prototype, Symbol.toStringTag, { value: 'ElementInternals', configurable: true });
  expose('ElementInternals', ElementInternals);

  // `CustomStateSet`: a setlike of strings. The set of the bindings gives the order and the iterators; Rust has a
  // copy for `:state()` (`$.internals('states')`).
  class CustomStateSet {
    #el;
    #set = new Set();
    constructor(key, el) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#el = el;
    }
    static #of(o) {
      if (o === null || typeof o !== 'object' || !(#set in o)) throw new TypeError('Illegal invocation');
      return o.#set;
    }
    get size() { return CustomStateSet.#of(this).size; }
    has(value) { const set = CustomStateSet.#of(this); return set.has(str(value)); }
    add(value) {
      const set = CustomStateSet.#of(this);
      value = str(value);
      if (!set.has(value)) {
        $.internals('states', this.#el, 'add', value);
        set.add(value);
      }
      return this;
    }
    delete(value) {
      const set = CustomStateSet.#of(this);
      value = str(value);
      if (!set.delete(value)) return false;
      $.internals('states', this.#el, 'delete', value);
      return true;
    }
    clear() {
      const set = CustomStateSet.#of(this);
      if (set.size === 0) return;
      set.clear();
      $.internals('states', this.#el, 'clear');
    }
    forEach(callback, thisArg) {
      const set = CustomStateSet.#of(this);
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      for (const v of set) Reflect.apply(callback, thisArg, [v, v, this]);
    }
    entries() { return CustomStateSet.#of(this).entries(); }
    values() { return CustomStateSet.#of(this).values(); }
  }
  Object.defineProperty(CustomStateSet.prototype, 'keys', { value: CustomStateSet.prototype.values, writable: true, enumerable: true, configurable: true });
  Object.defineProperty(CustomStateSet.prototype, Symbol.iterator, { value: CustomStateSet.prototype.values, writable: true, configurable: true });
  Object.defineProperty(CustomStateSet.prototype, Symbol.toStringTag, { value: 'CustomStateSet', configurable: true });
  expose('CustomStateSet', CustomStateSet);

  mix(P('HTMLElement'), {
    attachInternals() {
      if (!$.internals('isHtmlElement', this)) throw new TypeError('Illegal invocation');
      if ($.isValue(this) !== null) fail('NotSupportedError', 'A customized built-in element has no ElementInternals');
      const def = definitionOf(this);
      if (!def) fail('NotSupportedError', 'The element is not a custom element');
      if (def.noInternals) fail('NotSupportedError', 'The definition of the element disables ElementInternals');
      if (internalsOf.has(this)) fail('NotSupportedError', 'The element has an ElementInternals object already');
      const internals = new ElementInternals(secret, this);
      internalsOf.set(this, internals);
      return internals;
    },
  });
});
