// The clipboard events and the editing of a document: `DataTransfer`, `ClipboardEvent`.
//
// The value of the file is a function. `$` has the internal functions of Rust (`editing.rs`), `hooks` has the
// functions that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, str, member, eventType, eventInit, exposeEvents } = S;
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
})
