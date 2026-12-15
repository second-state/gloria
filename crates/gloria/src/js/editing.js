// The clipboard events and the editing of a document: `DataTransfer`, `ClipboardEvent`, the input events of an
// editing host, `contentEditable`, `designMode`, and the editing commands (`document.execCommand`).
//
// The value of the file is a function. `$` has the internal functions of Rust (`editing.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, mix, fail, str, member, record, seq, secret, eventType, eventInit, exposeEvents } = S;
  const Event = win.Event;

  // ---- DataTransfer ----

  // The format of `getData` and `setData` (HTML Standard, "The DataTransfer interface").
  const format = (v) => {
    v = str(v).toLowerCase();
    return v === 'text' ? 'text/plain' : v === 'url' ? 'text/uri-list' : v;
  };
  const effects = ['none', 'copy', 'link', 'move'];
  const allowed = ['none', 'copy', 'copyLink', 'copyMove', 'link', 'linkMove', 'move', 'all', 'uninitialized'];
  // The largest number of bytes of the data of one object.
  const MAX_DATA = 16 * 1024 * 1024;
  let isTransfer, readTransfer, fillTransfer, protectTransfer;
  class DataTransfer {
    #types = [];
    #values = [];
    // 'read/write' for a `copy` and a `cut` event and for an object of a script, 'read-only' for a `paste`
    // event, 'protected' after the dispatch of the event.
    #mode = 'read/write';
    #dropEffect = 'none';
    #effectAllowed = 'none';
    static {
      isTransfer = (v) => v !== null && typeof v === 'object' && #types in v;
      readTransfer = (t, type) => { const i = t.#types.indexOf(type); return i < 0 ? '' : t.#values[i]; };
      fillTransfer = (t, type, value, mode) => {
        if (value !== '') { t.#types.push(type); t.#values.push(value); }
        t.#mode = mode;
      };
      protectTransfer = (t) => { t.#mode = 'protected'; };
    }
    get dropEffect() { return this.#dropEffect; }
    set dropEffect(v) { v = str(v); if (effects.includes(v)) this.#dropEffect = v; }
    get effectAllowed() { return this.#effectAllowed; }
    set effectAllowed(v) { v = str(v); if (allowed.includes(v)) this.#effectAllowed = v; }
    get types() { return Object.freeze(this.#mode === 'protected' ? [] : [...this.#types]); }
    getData(type) {
      type = format(type);
      return this.#mode === 'protected' ? '' : readTransfer(this, type);
    }
    setData(type, data) {
      type = format(type);
      data = str(data);
      if (this.#mode !== 'read/write') return;
      const i = this.#types.indexOf(type);
      let size = data.length;
      for (let k = 0; k < this.#values.length; k++) if (k !== i) size += this.#values[k].length;
      if (size > MAX_DATA) return;
      if (i < 0) { this.#types.push(type); this.#values.push(data); } else this.#values[i] = data;
    }
    clearData(type) {
      if (this.#mode !== 'read/write') return;
      if (type === undefined) { this.#types = []; this.#values = []; return; }
      const i = this.#types.indexOf(format(type));
      if (i >= 0) { this.#types.splice(i, 1); this.#values.splice(i, 1); }
    }
    setDragImage() {}
  }
  Object.defineProperty(DataTransfer.prototype, Symbol.toStringTag, { value: 'DataTransfer', configurable: true });
  expose('DataTransfer', DataTransfer);
  S.isTransfer = isTransfer;

  // ---- ClipboardEvent ----

  let transferOf;
  class ClipboardEvent extends Event {
    #data;
    static { transferOf = (e) => e.#data; }
    constructor(type, init) {
      super(eventType(arguments.length, type), eventInit(init));
      const data = member(init, 'clipboardData');
      if (data !== undefined && data !== null && !isTransfer(data)) throw new TypeError('The member clipboardData is not a DataTransfer');
      this.#data = data === undefined ? null : data;
    }
    get clipboardData() { return this.#data; }
  }
  exposeEvents({ ClipboardEvent });

  // The event of a copy, a cut, or a paste of the user. A paste has the data of the clipboard.
  hooks.makeClipboardEvent = (type, text, html) => {
    const data = new DataTransfer();
    const mode = type === 'paste' ? 'read-only' : 'read/write';
    fillTransfer(data, 'text/plain', text, mode);
    fillTransfer(data, 'text/html', html, mode);
    return new ClipboardEvent(type, { __proto__: null, bubbles: true, cancelable: true, composed: true, clipboardData: data });
  };
  hooks.clipboardData = (event, type) => readTransfer(transferOf(event), type);
  hooks.closeClipboardEvent = (event) => { protectTransfer(transferOf(event)); };

  // ---- The clipboard for scripts ----
  //
  // `navigator.clipboard` and `ClipboardItem` (Clipboard API). Only a secure context has the names. Rust decides
  // each read and each write (`clipboard_allowed` in `editing.rs`).

  if ($.secureContext()) {
    const TYPES = ['text/plain', 'text/html'];
    const refuse = () => fail('NotAllowedError', 'The document cannot use the clipboard now');
    const styles = ['unspecified', 'inline', 'attachment'];
    let isItem, itemTypes, itemValue;
    class ClipboardItem {
      #types; #values; #style = 'unspecified';
      static {
        isItem = (v) => v !== null && typeof v === 'object' && #types in v;
        itemTypes = (item) => item.#types;
        // The value of a type (a string, a Blob, or a promise of one), or `undefined`.
        itemValue = (item, type) => { const i = item.#types.indexOf(type); return i < 0 ? undefined : item.#values[i]; };
      }
      constructor(items, options) {
        const entries = record(items);
        if (entries.length === 0) throw new TypeError('The item has no data');
        const style = member(options, 'presentationStyle');
        if (style !== undefined) {
          this.#style = str(style);
          if (!styles.includes(this.#style)) throw new TypeError('The value is not a presentation style');
        }
        this.#types = Object.freeze(entries.map(([type]) => {
          if ($.mime(type) === null) throw new TypeError(`'${type}' is not a MIME type`);
          return type;
        }));
        this.#values = entries.map(([, value]) => value);
      }
      get types() { return this.#types; }
      get presentationStyle() { return this.#style; }
      async getType(type) {
        type = str(type);
        if (!this.#types.includes(type)) fail('NotFoundError', 'The item does not have the type');
        const value = await itemValue(this, type);
        return S.blobs.parts(value) === null ? S.blobs.ofText(str(value), type) : value;
      }
      static supports(type) { return TYPES.includes(str(type)); }
    }

    class Clipboard extends win.EventTarget {
      #own = true;
      constructor(key) {
        if (key !== secret) throw new TypeError('Illegal constructor');
        super();
      }
      async readText() {
        this.#own;
        const data = $.clipboardRead(false);
        if (data === null) refuse();
        return data[0] ?? '';
      }
      async read() {
        this.#own;
        const data = $.clipboardRead(true);
        if (data === null) refuse();
        const items = { __proto__: null };
        for (let i = 0; i < TYPES.length; i++) if (data[i] !== null) items[TYPES[i]] = S.blobs.ofText(data[i], TYPES[i]);
        return Object.keys(items).length === 0 ? [] : [new ClipboardItem(items)];
      }
      async writeText(text) {
        this.#own;
        if (!$.clipboardWrite(str(text), null, false)) refuse();
      }
      async write(data) {
        this.#own;
        const items = seq(data, (v) => { if (!isItem(v)) throw new TypeError('A value is not a ClipboardItem'); return v; });
        if (items.length === 0) return;
        const item = items[0], types = itemTypes(item);
        if (items.length > 1 || !types.every((t) => TYPES.includes(t))) fail('NotAllowedError', 'The clipboard takes one item with text/plain and text/html');
        if (!$.clipboardStart()) refuse();
        const parts = [null, null];
        try {
          for (let i = 0; i < TYPES.length; i++) {
            const value = await itemValue(item, TYPES[i]);
            if (types.includes(TYPES[i])) parts[i] = S.blobs.read(value) ?? str(value);
          }
        } catch (e) {
          $.clipboardWrite(null, null, true);
          throw e;
        }
        if (!$.clipboardWrite(parts[0], parts[1], true)) refuse();
      }
    }
    for (const C of [Clipboard, ClipboardItem]) {
      Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
      expose(C.name, C);
    }
    const clipboard = new Clipboard(secret);
    Object.defineProperty(win.navigator, 'clipboard', { get: () => clipboard, enumerable: true, configurable: true });
  }

  // ---- The input events of an editing host ----

  // The `beforeinput` or `input` event of an edit. `range` has the two boundary points of the range that the
  // edit changes, or it is null.
  // `text` and `html` are the content of a paste or of a replacement for `dataTransfer`, or they are null.
  hooks.makeInputEvent = (type, inputType, data, cancelable, isComposing, range, text, html) => {
    const event = new win.InputEvent(type, { __proto__: null, bubbles: true, cancelable, composed: true, view: win, inputType, data, isComposing });
    if (text !== null) {
      // The object is in the read-only mode (Input Events, section 5.1.3).
      const transfer = new DataTransfer();
      fillTransfer(transfer, 'text/plain', text, 'read-only');
      fillTransfer(transfer, 'text/html', html, 'read-only');
      S.setDataTransfer(event, transfer);
    }
    if (range !== null) S.setTargetRanges(event, [S.newStaticRange(range[0], range[1], range[2], range[3])]);
    return event;
  };

  // ---- contentEditable and designMode ----

  mix(win.HTMLElement.prototype, {
    get isContentEditable() { return $.editable(this) > 0; },
    get contentEditable() {
      const v = $.attr(this, 'contenteditable');
      if (v === null) return 'inherit';
      const state = v.toLowerCase();
      return state === '' || state === 'true' ? 'true' : state === 'false' || state === 'plaintext-only' ? state : 'inherit';
    },
    set contentEditable(v) {
      const state = str(v).toLowerCase();
      $.attr(this, 'contenteditable');
      if (state === 'inherit') $.setAttr(this, 'contenteditable', null);
      else if (state === 'true' || state === 'false' || state === 'plaintext-only') $.setAttr(this, 'contenteditable', state);
      else fail('SyntaxError', 'The value is not true, false, plaintext-only, or inherit');
    },
  });

  // ---- The editing commands ----

  mix(win.Document.prototype, {
    get designMode() { return $.designMode(this) ? 'on' : 'off'; },
    set designMode(v) {
      const state = str(v).toLowerCase();
      if (state === 'on' || state === 'off') $.designMode(this, state === 'on');
    },
    // A command that is not implemented gives false. `copy`, `cut`, and `paste` are not commands of a script:
    // only the user starts them.
    execCommand(command, showUI, value) {
      command = str(command);
      return $.execCommand(this, command, value === undefined ? '' : str(value));
    },
    queryCommandSupported(command) { $.designMode(this); return $.commandSupported(str(command)); },
    queryCommandEnabled(command) { return $.commandEnabled(this, str(command)); },
    queryCommandState(command) { return $.commandState(this, str(command)); },
    queryCommandIndeterm(command) { $.designMode(this); str(command); return false; },
    queryCommandValue(command) { return $.commandValue(this, str(command)); },
  });
})
