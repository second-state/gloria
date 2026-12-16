// The part of the bindings for the top layer (HTML Standard): popovers (section 6.12), the `dialog` element (section
// 4.11.4), the commands of the buttons (section 4.10.6), and the close watchers (section 6.10).
// Rust has the list of the top layer (`crate::toplayer`), and it calls the hooks of this file for the actions of the user.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const doc = win.document;
  const { P, mix, dispatch, fail, setTimer, str, member, fill, props, eventType, eventInit, exposeEvents, expose, handlerAccessor, isNode, connected, ownerOf, tree, reflect, enumMember, ToggleEvent, exposeSource, isSignal, isAborted, follow } = S;
  const Event = win.Event;

  const isElement = (v) => isNode(v) && $.kind(v) === 1;
  const isHTMLElement = (v) => isElement(v) && win.HTMLElement.prototype.isPrototypeOf(v);
  const lower = (s) => s.replace(/[A-Z]+/g, (c) => c.toLowerCase());

  // ---- The close watchers ----

  // A watcher has the functions `active`, `enabled`, `cancel` (its argument tells if the answer false keeps the
  // thing open), and `close`. The watchers are in groups: one press of the Escape key closes the watchers of
  // one group. A script gets a new group only after an action of the user.
  let groups = [], allowed = 1, fresh = true, seen = $.activatedAt(), consumed = -Infinity, scripts = 0;
  const alive = (w) => !w.dead && w.active();
  const refresh = () => {
    const at = $.activatedAt();
    if (at !== seen) {
      seen = at;
      if (fresh) { allowed++; fresh = false; }
    }
    groups = groups.map((g) => g.filter(alive)).filter((g) => g.length > 0);
  };
  // Rust calls the hooks only if a popover, a dialog, or an object `CloseWatcher` can close.
  const count = (change) => { scripts += change; $.closeWatchers(scripts); };
  // `again`: the caller called `refresh` for this list of watchers.
  const establish = (w, again = false) => {
    if (!again) refresh();
    if (groups.length < allowed) groups.push([w]);
    else groups[groups.length - 1].push(w);
    fresh = true;
    return w;
  };
  const closeWatcher = (w) => {
    if (!alive(w)) return;
    w.dead = true;
    w.close();
  };
  // `user`: the Escape key asks. Then the watcher can refuse only after an action of the user.
  const requestWatcher = (w, user) => {
    if (!alive(w) || !w.enabled() || w.running) return true;
    const at = $.activatedAt();
    const can = !user || (groups.length < allowed && at !== consumed);
    w.running = true;
    let go;
    try { go = w.cancel(can); } finally { w.running = false; }
    if (!go && can) { consumed = at; return false; }
    closeWatcher(w);
    return true;
  };
  hooks.closeRequest = () => {
    watchDialogs();
    refresh();
    let done = false;
    if (groups.length > 0) {
      const group = [...groups[groups.length - 1]];
      for (let i = group.length - 1; i >= 0; i--) {
        if (!alive(group[i]) || !group[i].enabled()) continue;
        done = true;
        if (!requestWatcher(group[i], true)) break;
      }
    }
    if (allowed > 1) allowed--;
    return done;
  };

  class CloseWatcher extends win.EventTarget {
    #w;
    constructor(options) {
      super();
      const signal = member(options, 'signal');
      if (signal !== undefined && !isSignal(signal)) throw new TypeError('The member signal is not an AbortSignal');
      if (!$.documentActive()) fail('InvalidStateError', 'The document is not active');
      const w = this.#w = {
        dead: false, running: false, active: () => true, enabled: () => true,
        cancel: (can) => dispatch.call(this, new Event('cancel', { __proto__: null, cancelable: can })),
        close: () => { count(-1); dispatch.call(this, new Event('close')); },
      };
      count(1);
      establish(w);
      if (signal !== undefined) {
        if (isAborted(signal)) this.#destroy();
        else follow(signal, () => this.#destroy());
      }
    }
    #destroy() { if (!this.#w.dead) { this.#w.dead = true; count(-1); } }
    requestClose() { requestWatcher(this.#w, false); }
    close() { closeWatcher(this.#w); }
    // A subclass can have its own `destroy`, so the abort step calls the private function.
    destroy() { this.#destroy(); }
  }
  for (const name of ['requestClose', 'close', 'destroy']) Object.defineProperty(CloseWatcher.prototype, name, { enumerable: true });
  Object.defineProperty(CloseWatcher.prototype, Symbol.toStringTag, { value: 'CloseWatcher', configurable: true });
  handlerAccessor(CloseWatcher.prototype, 'cancel');
  handlerAccessor(CloseWatcher.prototype, 'close');
  expose('CloseWatcher', CloseWatcher);

  // ---- The toggle events ----

  const beforeToggle = (el, from, to, cancelable, source) =>
    dispatch.call(el, new ToggleEvent('beforetoggle', { __proto__: null, oldState: from, newState: to, cancelable, source }));
  // The `toggle` event comes in a later task. One event stands for the changes before it: it has the state
  // before the first change.
  const toggles = new WeakMap();
  const queueToggle = (el, from, to, source) => {
    const last = toggles.get(el);
    const task = { from: last === undefined ? from : last.from };
    toggles.set(el, task);
    setTimer(false, () => {
      if (toggles.get(el) !== task) return;
      toggles.delete(el);
      dispatch.call(el, new ToggleEvent('toggle', { __proto__: null, oldState: task.from, newState: to, source }));
    }, 0, []);
  };

  // ---- Popovers ----

  // The kinds of `crate::toplayer::TopKind`. `$.topKind(el)` is 0 for an element that is not in the top layer, and
  // `$.popoverState(el)` is 0 for an element that is not a popover.
  const MODAL = 1, AUTO = 2, HINT = 3, MANUAL = 4, FULLSCREEN = 5;
  const popovers = new WeakMap();
  const popover = (el) => {
    let s = popovers.get(el);
    // `busy`: the popover shows or hides now. `previous`: the element that gets the focus again.
    if (s === undefined) popovers.set(el, s = { busy: false, previous: null });
    return s;
  };
  const showing = (el) => { const kind = $.topKind(el); return kind > MODAL && kind < FULLSCREEN; };
  const valid = (el, open, throws, owner = ownerOf(el)) => {
    if ($.popoverState(el) === 0) {
      if (throws) fail('NotSupportedError', 'The element is not a popover');
      return false;
    }
    if (showing(el) !== open) return false;
    if (!connected(el) || ownerOf(el) !== owner || (!open && $.topKind(el) !== 0)) {
      if (throws) fail('InvalidStateError', 'The element is not in a document, or it is in the top layer');
      return false;
    }
    return true;
  };
  const openPopoverOf = (n) => {
    while (n !== null) {
      const kind = $.topKind(n);
      if (kind === AUTO || kind === HINT) return n;
      n = $.flatParent(n);
    }
    return null;
  };
  // The topmost popover of a list that contains `el` or the element `source` that opens it.
  const ancestor = (el, kind, source, isPopover) => {
    const list = $.topList(kind);
    let best = -1;
    const check = (n) => {
      while (n !== null) {
        const a = openPopoverOf(n);
        const i = a === null ? -1 : list.indexOf(a);
        if (i < 0) return;
        if (!isPopover || $.popoverState(el) === HINT || $.popoverState(a) === AUTO) {
          if (i > best) best = i;
          return;
        }
        n = $.flatParent(a);
      }
    };
    check($.flatParent(el));
    check(source);
    return best < 0 ? null : list[best];
  };
  const lastOf = (list) => (list.length === 0 ? null : list[list.length - 1]);
  const closeList = (kind, focus, events) => {
    for (let el = lastOf($.topList(kind)); el !== null; el = lastOf($.topList(kind))) {
      hidePopover(el, focus, events, false, null);
      // A listener cannot keep the popover open, but an error can: stop then.
      if (showing(el)) return;
    }
  };
  // Hides the popovers that are over `end` (`null`: all auto and hint popovers).
  const hideUntil = (end, focus, events) => {
    if (end === null) {
      closeList(HINT, focus, events);
      closeList(AUTO, focus, events);
      return;
    }
    let kind = HINT;
    if (!$.topList(HINT).includes(end)) {
      closeList(HINT, focus, events);
      kind = AUTO;
    }
    for (;;) {
      const at = $.topList(kind).indexOf(end);
      // A listener hid the popover that is the end: then all others of the list hide.
      if (at < 0) { closeList(kind, focus, events); return; }
      const last = $.topList(kind)[at + 1];
      if (last === undefined) return;
      while (showing(last)) {
        const top = lastOf($.topList(kind));
        if (top === null) return;
        hidePopover(top, focus, events, false, null);
        if (showing(top)) return;
      }
      // A listener showed another popover: it goes away without events.
      events = false;
    }
  };
  const showPopover = (el, throws, source) => {
    const owner = ownerOf(el);
    if (!valid(el, false, throws, owner)) return;
    const state = popover(el), nested = state.busy;
    state.busy = true;
    try {
      if (!beforeToggle(el, 'closed', 'open', true, source)) return;
      if (!valid(el, false, throws, owner)) return;
      const type = $.popoverState(el);
      let restore = false, kind = MANUAL;
      if (type !== MANUAL) {
        const inAuto = ancestor(el, AUTO, source, true), inHint = ancestor(el, HINT, source, true);
        kind = type;
        if (type === AUTO) {
          closeList(HINT, false, !nested);
          hideUntil(inAuto, false, !nested);
        } else if (inHint !== null) {
          hideUntil(inHint, false, !nested);
        } else {
          closeList(HINT, false, !nested);
          if (inAuto !== null) {
            hideUntil(inAuto, false, !nested);
            kind = AUTO;
          }
        }
        // The listeners of the other popovers can change this one.
        if ($.popoverState(el) !== type) {
          if (throws) fail('InvalidStateError', 'The popover attribute changed');
          return;
        }
        if (!valid(el, false, throws, owner)) return;
        restore = $.topList(AUTO).length === 0 && $.topList(HINT).length === 0;
      }
      const previous = $.focused();
      state.previous = null;
      $.topAdd(el, kind, source);
      if (kind !== MANUAL) {
        establish({ dead: false, running: false, active: () => showing(el), enabled: () => true, cancel: () => true, close: () => hidePopover(el, true, true, false, null) });
      }
      if ($.isHtml(el, 'dialog')) {
        focusDialog(el);
      } else {
        // Only an element with `autofocus` gets the focus.
        const to = $.focusArea(el, $.attr(el, 'autofocus') !== null ? 0 : 1);
        if (to !== null) $.focus(to);
      }
      if (restore && $.popoverState(el) !== 0) state.previous = previous;
      queueToggle(el, 'closed', 'open', source);
    } finally {
      if (!nested) state.busy = false;
    }
  };
  function hidePopover(el, focus, events, throws, source) {
    const owner = ownerOf(el);
    if (!valid(el, true, throws, owner)) return;
    const state = popover(el), nested = state.busy;
    state.busy = true;
    if (nested) events = false;
    try {
      const kind = $.topKind(el);
      if (kind !== MANUAL) {
        hideUntil(el, focus, events);
        if (!valid(el, true, throws, owner)) return;
      }
      if (events) {
        beforeToggle(el, 'open', 'closed', false, source);
        // The listeners showed other popovers. A hint popover does not stay without the auto popovers before it.
        if (kind !== MANUAL && (lastOf($.topList(kind)) !== el || (kind === AUTO && $.topList(HINT).length > 0))) hideUntil(el, focus, false);
        if (!valid(el, true, throws, owner)) return;
      }
      $.topRemove(el);
      if (events) queueToggle(el, 'open', 'closed', source);
      const previous = state.previous;
      state.previous = null;
      if (previous !== null && focus) {
        const now = $.focused();
        if (now !== null && $.composedContains(el, now)) $.focus(previous, true);
      }
    } finally {
      if (!nested) state.busy = false;
    }
  }
  // The `popover` attribute of a popover that shows got another state.
  hooks.popoverChanges = () => { for (const el of $.takePopoverChanges()) if (showing(el)) changeType(el); };
  const changeType = (el) => {
    if ($.popoverState(el) !== 0) { hidePopover(el, true, true, false, null); return; }
    // The element is not a popover any more: `valid` refuses it, but it hides with its events.
    beforeToggle(el, 'open', 'closed', false, null);
    if (!showing(el)) return;
    const kind = $.topKind(el);
    if (kind !== MANUAL) hideUntil(el, true, true);
    $.topRemove(el);
    popover(el).previous = null;
    queueToggle(el, 'open', 'closed', null);
  };

  const sourceOf = (options) => {
    const source = member(options, 'source');
    if (source !== undefined && !isHTMLElement(source)) throw new TypeError('The member source is not an HTMLElement');
    return source === undefined ? null : source;
  };
  const popoverNames = [null, null, 'auto', 'hint', 'manual'];
  mix(P('HTMLElement'), {
    get popover() { return popoverNames[$.popoverState(this)]; },
    set popover(v) { $.setAttr(this, 'popover', v === null || v === undefined ? null : str(v)); },
    showPopover(options) { $.popoverState(this); showPopover(this, true, sourceOf(options)); },
    hidePopover() { $.popoverState(this); hidePopover(this, true, true, true, null); },
    togglePopover(options) {
      $.popoverState(this);
      let force, source = null;
      if (options !== undefined && options !== null && typeof options !== 'object' && typeof options !== 'function') {
        force = !!options;
      } else {
        force = member(options, 'force');
        if (force !== undefined) force = !!force;
        source = sourceOf(options);
      }
      const open = showing(this);
      if (open && force !== true) hidePopover(this, true, true, true, source);
      else if (!open && force !== false) showPopover(this, true, source);
      else valid(this, open, true);
      return showing(this);
    },
  });

  // ---- Dialogs ----

  const dialogs = new WeakMap();
  const dialog = (el) => {
    if (!$.isHtml(el, 'dialog')) throw new TypeError('Illegal invocation');
    let s = dialogs.get(el);
    // `value`: the return value. `request` and `source`: the arguments of `requestClose` and of its command.
    // `forced`: `requestClose` runs, so the dialog closes also with `closedby=none`.
    if (s === undefined) dialogs.set(el, s = { value: '', previous: null, request: null, source: null, forced: false, watcher: null });
    return s;
  };
  const isOpen = (el) => $.attr(el, 'open') !== null;
  const isModal = (el) => $.topKind(el) === MODAL;
  const closedBy = (el) => {
    const v = lower($.attr(el, 'closedby') ?? '');
    if (v === 'any' || v === 'closerequest' || v === 'none') return v;
    return isModal(el) ? 'closerequest' : 'none';
  };
  const watchDialog = (el, again = false) => {
    const s = dialog(el);
    if (!connected(el) || (s.watcher !== null && alive(s.watcher))) return;
    s.watcher = establish({
      dead: false, running: false, active: () => isOpen(el) && connected(el), enabled: () => s.forced || closedBy(el) !== 'none',
      cancel: (can) => dispatch.call(el, new Event('cancel', { __proto__: null, cancelable: can })),
      close: () => closeDialog(el, s.request, s.source),
    }, again);
  };
  // A dialog can open with its attribute only. It gets its watcher when the user does something.
  const watchDialogs = () => { refresh(); for (const el of $.openDialogs()) watchDialog(el, true); };
  const focusDialog = (el) => {
    const to = $.focusArea(el, $.attr(el, 'autofocus') !== null ? 0 : 2);
    if (to !== null) $.focus(to);
    // The dialog gets the focus if nothing in it can have the focus.
    else $.focusAny(el);
  };
  // Hides the popovers that do not contain the element.
  const hideOthers = (el) => hideUntil(ancestor(el, HINT, null, false) ?? ancestor(el, AUTO, null, false), false, true);
  const openDialog = (el, modal, source) => {
    const s = dialog(el);
    if (isOpen(el)) {
      if (isModal(el) === modal) return;
      fail('InvalidStateError', 'The dialog is open');
    }
    const check = (throws) => {
      if (!modal || (connected(el) && !showing(el))) return true;
      if (throws) fail('InvalidStateError', 'The dialog is not in a document, or it shows as a popover');
      return false;
    };
    check(true);
    if (!beforeToggle(el, 'closed', 'open', true, source)) return;
    if (isOpen(el) || !check(false)) return;
    queueToggle(el, 'closed', 'open', source);
    $.setAttr(el, 'open', '');
    if (modal) $.topAdd(el, MODAL);
    watchDialog(el);
    s.previous = $.focused();
    hideOthers(el);
    focusDialog(el);
  };
  function closeDialog(el, value, source) {
    const s = dialog(el);
    if (!isOpen(el)) return;
    beforeToggle(el, 'open', 'closed', false, source);
    if (!isOpen(el)) return;
    const modal = isModal(el);
    $.setAttr(el, 'open', null);
    if (modal) $.topRemove(el);
    s.watcher = null;
    if (value !== null) s.value = value;
    s.request = s.source = null;
    const previous = s.previous;
    s.previous = null;
    if (previous !== null) {
      const now = $.focused();
      if (modal || (now !== null && $.composedContains(el, now))) $.focus(previous, true);
    }
    // The `close` event comes before the `toggle` event, as in Chrome.
    setTimer(false, () => dispatch.call(el, new Event('close')), 0, []);
    queueToggle(el, 'open', 'closed', source);
  }
  const requestClose = (el, value, source) => {
    const s = dialog(el);
    if (!isOpen(el) || !connected(el)) return;
    watchDialog(el);
    s.forced = true;
    s.request = value;
    s.source = source;
    try { requestWatcher(s.watcher, false); } finally { s.forced = false; }
  };
  // A form with the method `dialog` closes its dialog.
  hooks.closeDialog = closeDialog;
  reflect('HTMLDialogElement', { open: 'bool' });
  mix(P('HTMLDialogElement'), {
    get returnValue() { return dialog(this).value; },
    set returnValue(v) { dialog(this).value = str(v); },
    get closedBy() { dialog(this); return closedBy(this); },
    set closedBy(v) { $.setAttr(this, 'closedby', str(v)); },
    show() { openDialog(this, false, null); },
    showModal() { openDialog(this, true, null); },
    close(value) { dialog(this); closeDialog(this, value === undefined ? null : str(value), null); },
    requestClose(value) { dialog(this); requestClose(this, value === undefined ? null : str(value), null); },
  });

  // ---- The Fullscreen API ----

  // Rust has the state (`crate::fullscreen`). It calls `fullscreenDone` for each promise.
  const asks = new Map();
  const refuse = (reject) => reject(new TypeError('The request for the full screen failed'));
  const ask = (node) => new Promise((resolve, reject) => {
    const id = $.fullscreenAsk(node);
    if (id === 0) refuse(reject);
    else asks.set(id, [resolve, reject]);
  });
  hooks.fullscreenDone = (id, ok) => {
    const [resolve, reject] = asks.get(id);
    asks.delete(id);
    if (ok) resolve();
    else refuse(reject);
  };
  hooks.fullscreenPopovers = hideOthers;
  mix(P('Element'), {
    async requestFullscreen(options) {
      if (!isElement(this)) throw new TypeError('Illegal invocation');
      enumMember(options, 'navigationUI', ['auto', 'show', 'hide']);
      return ask(this);
    },
  });
  mix(P('Document'), {
    get fullscreenEnabled() { return $.fullscreenEnabled(this); },
    get fullscreen() { return $.fullscreenElement(this) !== null; },
    async exitFullscreen() {
      if (!isNode(this) || $.kind(this) !== 9) throw new TypeError('Illegal invocation');
      return ask(this);
    },
  });
  for (const name of ['Document', 'ShadowRoot']) mix(P(name), { get fullscreenElement() { return $.fullscreenElement(this); } });
  for (const name of ['Document', 'Element']) for (const kind of ['fullscreenchange', 'fullscreenerror']) handlerAccessor(P(name), kind);

  // ---- The light dismiss ----

  // The popover that a press of the pointer hit: a popover that contains the element, or the popover of a button
  // that contains it.
  const clickedPopover = (target) => {
    let button = null;
    for (let n = target; n !== null && button === null; n = $.flatParent(n)) {
      const p = popoverTarget(n);
      if (p !== null && ($.topKind(p) === AUTO || $.topKind(p) === HINT)) button = p;
    }
    const place = (p) => {
      if (p === null) return 0;
      const i = $.topList(HINT).indexOf(p);
      return i < 0 ? $.topList(AUTO).indexOf(p) + 1 : $.topList(AUTO).length + i + 1;
    };
    const around = openPopoverOf(target);
    return place(around) > place(button) ? around : button;
  };
  // A press on the backdrop of a modal dialog has the dialog as its target.
  const clickedDialog = (target, x, y) => {
    if (target !== null && $.isHtml(target, 'dialog') && isOpen(target) && isModal(target)) {
      const r = tree.boundingRect(target);
      if (x < r.left || x >= r.right || y < r.top || y >= r.bottom) return null;
    }
    for (let n = target; n !== null; n = $.flatParent(n)) if ($.isHtml(n, 'dialog') && isOpen(n)) return n;
    return null;
  };
  let pressedPopover = null, pressedDialog = null;
  // `down`: the pointer is down now, else it is up. `target` is the element that got the event.
  hooks.lightDismiss = (down, target, x, y) => {
    watchDialogs();
    const p = clickedPopover(target), d = clickedDialog(target, x, y);
    if (down) {
      pressedPopover = p;
      pressedDialog = d;
      return false;
    }
    const samePopover = p === pressedPopover, sameDialog = d === pressedDialog;
    pressedPopover = pressedDialog = null;
    if (samePopover) hideUntil(p, false, true);
    if (!sameDialog) return false;
    const top = lastOf($.openDialogs());
    if (top !== null && top !== d && closedBy(top) === 'any') {
      const s = dialog(top);
      s.request = s.source = null;
      requestWatcher(s.watcher, false);
      return !isOpen(top);
    }
    return false;
  };

  // ---- The buttons ----

  // The element that an attribute of a button names: an element that a script set, or the element with that ID in the
  // tree of the button.
  const named = (el, attr) => $.elementRef(el, attr);
  const setNamed = (el, attr, v) => {
    if (v !== null && v !== undefined && !isElement(v)) throw new TypeError('The value is not an Element');
    $.setElementRefs(el, attr, v === null || v === undefined ? null : [v]);
  };
  const BUTTON_INPUTS = ['submit', 'image', 'reset', 'button'];
  const isButton = (el) => $.isHtml(el, 'button') || ($.isHtml(el, 'input') && BUTTON_INPUTS.includes(lower($.attr(el, 'type') ?? '')));
  // The popover of a button, or null.
  const popoverTarget = (el) => {
    if ($.attr(el, 'popovertarget') === null || !isButton(el) || $.buttonState(el) > 1) return null;
    const p = named(el, 'popovertarget');
    return p !== null && isHTMLElement(p) && $.popoverState(p) !== 0 ? p : null;
  };
  const popoverAction = ['enum', 'popovertargetaction', ['toggle', 'show', 'hide'], 'toggle'];
  const buttonMembers = {
    get popoverTargetElement() { $.popoverState(this); return named(this, 'popovertarget'); },
    set popoverTargetElement(v) { $.popoverState(this); setNamed(this, 'popovertarget', v); },
  };
  for (const name of ['HTMLButtonElement', 'HTMLInputElement']) {
    mix(P(name), buttonMembers);
    reflect(name, { popoverTargetAction: popoverAction });
  }
  const COMMANDS = ['toggle-popover', 'show-popover', 'hide-popover', 'close', 'request-close', 'show-modal'];
  const commandOf = (el) => {
    const v = $.attr(el, 'command') ?? '';
    if (v.startsWith('--')) return v;
    const l = lower(v);
    return COMMANDS.includes(l) ? l : '';
  };
  const buttonType = Object.getOwnPropertyDescriptor(P('HTMLButtonElement'), 'type');
  mix(P('HTMLButtonElement'), {
    get commandForElement() { $.popoverState(this); return named(this, 'commandfor'); },
    set commandForElement(v) { $.popoverState(this); setNamed(this, 'commandfor', v); },
    get command() { return commandOf(this); },
    set command(v) { $.setAttr(this, 'command', str(v)); },
    // A button with a command and without a type does not submit its form.
    get type() {
      const t = buttonType.get.call(this);
      return t === 'submit' && lower($.attr(this, 'type') ?? '') !== 'submit' && ($.attr(this, 'command') !== null || $.attr(this, 'commandfor') !== null) ? 'button' : t;
    },
    set type(v) { buttonType.set.call(this, v); },
  });
  const commandF = { source: null, command: '' };
  class CommandEvent extends Event {
    #d;
    constructor(type, init) {
      super(eventType(arguments.length, type), eventInit(init));
      this.#d = fill(init, commandF);
      if (this.#d.source !== null && !isElement(this.#d.source)) throw new TypeError('The member source is not an Element');
    }
    static { props(this, commandF, (o) => o.#d); exposeSource(this, (o) => o.#d); }
  }
  exposeEvents({ CommandEvent });
  // The activation behavior of a button with `popovertarget` or `commandfor`. `target` is the target of the `click`.
  hooks.invokeButton = (el, target) => {
    // 0: no form. 1: a button of a form that does nothing with the form. 2: it submits or resets the form.
    // 3: the button is disabled. A button of a form with a command and without a type does nothing.
    const state = $.buttonState(el);
    if (state > 1) return;
    if ($.isHtml(el, 'button')) {
      if (state === 1 && lower($.attr(el, 'type') ?? '') !== 'button') return;
      const to = named(el, 'commandfor');
      if (to !== null) { runCommand(el, to); return; }
    }
    const p = popoverTarget(el);
    // A click in a popover that is in its button.
    if (p === null || ($.composedContains(p, target) && $.composedContains(el, p))) return;
    const action = lower($.attr(el, 'popovertargetaction') ?? ''), open = showing(p);
    if ((action === 'show' && open) || (action === 'hide' && !open)) return;
    if (open) hidePopover(p, true, true, false, el);
    else if (valid(p, false, false)) showPopover(p, false, el);
  };
  const runCommand = (el, to) => {
    const command = commandOf(el);
    if (command === '') return;
    const on = isHTMLElement(to), isDialog = on && $.isHtml(to, 'dialog');
    if (!command.startsWith('--')) {
      // A command that the element does not know gives no event.
      if (command.endsWith('-popover') ? !on : !isDialog) return;
    }
    if (!dispatch.call(to, new CommandEvent('command', { __proto__: null, cancelable: true, composed: true, command, source: el }))) return;
    if (!connected(to)) return;
    switch (command) {
      case 'hide-popover': if (valid(to, true, false)) hidePopover(to, true, true, false, el); break;
      case 'show-popover': if (valid(to, false, false)) showPopover(to, false, el); break;
      case 'toggle-popover':
        if (valid(to, false, false)) showPopover(to, false, el);
        else if (valid(to, true, false)) hidePopover(to, true, true, false, el);
        break;
      case 'close': if (isOpen(to)) closeDialog(to, $.attr(el, 'value'), el); break;
      case 'request-close': if (isOpen(to)) requestClose(to, $.attr(el, 'value'), el); break;
      case 'show-modal': if (!isOpen(to) && connected(to) && !showing(to)) openDialog(to, true, el); break;
      default:
    }
  };
})
