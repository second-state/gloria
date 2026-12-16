// The data of the clipboard events and of a drag: `DataTransfer`, `DataTransferItem`, `DataTransferItemList`, and
// `DragEvent` (HTML Standard, section 6.11).
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that Rust
// calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, mix, fail, str, num, member, eventType, exposeEvents, isNode, setTimer, secret } = S;

  // The drag data store: `{ mode, items, types }`. An item is `{ kind, type, value }`, and the value is a string or a
  // File object. The modes:
  // - 'read/write': a `dragstart`, `copy`, or `cut` event, and an object of a script.
  // - 'read-only': a `drop` or `paste` event.
  // - 'protected': the other events of a drag. A script sees the kinds and the types, not the data.
  // - 'none': after the dispatch of the event. The object has no data.
  const READ_WRITE = 'read/write';
  const readable = (store) => store.mode === READ_WRITE || store.mode === 'read-only';
  const ascii = (v) => str(v).replace(/[A-Z]+/g, (c) => c.toLowerCase());
  // The format of `getData` and `setData`.
  const format = (v) => {
    v = ascii(v);
    return v === 'text' ? 'text/plain' : v === 'url' ? 'text/uri-list' : v;
  };
  // The first URL of a `text/uri-list`.
  const firstUrl = (list) => list.split(/[\r\n]+/).find((line) => line !== '' && line[0] !== '#') ?? '';
  const effects = ['none', 'copy', 'link', 'move'];
  const allowed = ['none', 'copy', 'copyLink', 'copyMove', 'link', 'linkMove', 'move', 'all', 'uninitialized'];
  // The largest number of characters, and of items, of the data of one object.
  const MAX_DATA = 16 * 1024 * 1024;
  const MAX_ITEMS = 1024;
  const textAt = (store, type) => store.items.findIndex((i) => i.kind === 'string' && i.type === type);
  // Adds a string. The result is the item, or null if the object has no room.
  const addText = (store, type, value) => {
    const size = value.length + type.length;
    if (store.size + size > MAX_DATA) return null;
    const item = addItem(store, { __proto__: null, kind: 'string', type, value });
    if (item !== null) store.size += size;
    return item;
  };
  // Replaces the list of the items.
  const setItems = (store, items) => {
    store.items = items;
    store.size = 0;
    for (const i of items) if (i.kind === 'string') store.size += i.value.length + i.type.length;
    changed(store);
  };
  const addItem = (store, item) => {
    if (store.items.length >= MAX_ITEMS) return null;
    store.items.push(item);
    changed(store);
    return item;
  };
  const isFile = (v) => { const parts = S.blobs.parts(v); return parts !== null && parts[3] !== null; };

  // ---- DataTransferItem ----

  // The object of an item of a store. The item keeps its object.
  const objectOf = (store, item) => (item.object ??= new DataTransferItem(secret, store, item));
  class DataTransferItem {
    #store;
    #item;
    constructor(key, store, item) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#store = store;
      this.#item = item;
    }
    // An item that the store lost has no data.
    #live() { return this.#store.mode !== 'none' && this.#store.items.includes(this.#item); }
    get kind() { return this.#live() ? this.#item.kind : ''; }
    get type() { return this.#live() ? this.#item.type : ''; }
    getAsString(callback) {
      const item = this.#item;
      if (callback === null || callback === undefined) return;
      if (typeof callback !== 'function') throw new TypeError('The callback of getAsString is not a function');
      if (item.kind !== 'string' || !readable(this.#store) || !this.#live()) return;
      const { value } = item;
      setTimer(false, () => Reflect.apply(callback, win, [value]), 0, []);
    }
    getAsFile() { return this.#item.kind === 'file' && readable(this.#store) && this.#live() ? this.#item.value : null; }
  }

  // ---- DataTransferItemList ----

  let syncList;
  class DataTransferItemList {
    #store;
    // The number of the properties with an index.
    #count = 0;
    constructor(key, store) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#store = store;
      this.#sync();
    }
    static { syncList = (list) => list.#sync(); }
    // A script can freeze the list. That must not stop the end of an event.
    #sync() {
      const items = this.#store.mode === 'none' ? [] : this.#store.items;
      for (let i = 0; i < items.length; i++) Reflect.defineProperty(this, i, { value: objectOf(this.#store, items[i]), enumerable: true, configurable: true });
      for (let i = items.length; i < this.#count; i++) Reflect.deleteProperty(this, i);
      this.#count = items.length;
    }
    get length() { return this.#store.mode === 'none' ? 0 : this.#store.items.length; }
    add(data, type = undefined) {
      const store = this.#store;
      let item;
      if (arguments.length > 1) {
        data = str(data);
        type = ascii(type);
        if (store.mode !== READ_WRITE) return null;
        if (textAt(store, type) >= 0) fail('NotSupportedError', `The list has an item of the type ${type}`);
        item = addText(store, type, data);
      } else {
        if (!isFile(data)) throw new TypeError('The argument is not a File, and the call has no type');
        if (store.mode !== READ_WRITE) return null;
        item = addItem(store, { __proto__: null, kind: 'file', type: S.blobs.parts(data)[2], value: data });
      }
      return item === null ? null : objectOf(store, item);
    }
    remove(index) {
      index = num(index) >>> 0;
      if (this.#store.mode !== READ_WRITE) fail('InvalidStateError', 'A script cannot change the data now');
      if (index >= this.#store.items.length) return;
      setItems(this.#store, this.#store.items.filter((i, at) => at !== index));
    }
    clear() {
      if (this.#store.mode !== READ_WRITE) return;
      setItems(this.#store, []);
    }
  }

  // ---- DataTransfer ----

  let isTransfer, storeOf, makeTransfer, effectsOf;
  // The data of a store changed: the list of the items gets its new indexes, and `types` and `files` are new objects.
  const changed = (store) => {
    store.types = store.files = null;
    if (store.list !== null) syncList(store.list);
  };
  class DataTransfer {
    #store = { __proto__: null, mode: READ_WRITE, items: [], size: 0, types: null, files: null, list: null };
    #dropEffect = 'none';
    #effectAllowed = 'none';
    static {
      isTransfer = (v) => v !== null && typeof v === 'object' && #store in v;
      storeOf = (t) => t.#store;
      effectsOf = (t) => [t.#dropEffect, t.#effectAllowed];
      makeTransfer = (mode, effect, allow) => {
        const t = new DataTransfer();
        t.#store.mode = mode;
        t.#dropEffect = effect;
        t.#effectAllowed = allow;
        return t;
      };
    }
    get dropEffect() { return this.#dropEffect; }
    set dropEffect(v) { v = str(v); if (effects.includes(v)) this.#dropEffect = v; }
    get effectAllowed() { return this.#effectAllowed; }
    // Only a `dragstart` event and an object of a script change the allowed effects.
    set effectAllowed(v) { v = str(v); if (allowed.includes(v) && this.#store.mode === READ_WRITE) this.#effectAllowed = v; }
    get items() { return (this.#store.list ??= new DataTransferItemList(secret, this.#store)); }
    get types() {
      const store = this.#store;
      if (store.types === null) {
        const items = store.mode === 'none' ? [] : store.items;
        const types = items.filter((i) => i.kind === 'string').map((i) => i.type);
        if (items.some((i) => i.kind === 'file')) types.push('Files');
        store.types = Object.freeze(types);
      }
      return store.types;
    }
    get files() {
      const store = this.#store;
      return (store.files ??= S.files.list(readable(store) ? store.items.filter((i) => i.kind === 'file').map((i) => i.value) : []));
    }
    getData(type) {
      const url = ascii(type) === 'url';
      type = format(type);
      const i = readable(this.#store) ? textAt(this.#store, type) : -1;
      const value = i < 0 ? '' : this.#store.items[i].value;
      return url ? firstUrl(value) : value;
    }
    setData(type, data) {
      type = format(type);
      data = str(data);
      const store = this.#store;
      if (store.mode !== READ_WRITE) return;
      // The new string is the last item. Without room for it, the old one stays.
      const old = store.items;
      if (textAt(store, type) >= 0) setItems(store, old.filter((i) => i.kind === 'file' || i.type !== type));
      if (addText(store, type, data) === null) setItems(store, old);
    }
    clearData(type = undefined) {
      const store = this.#store;
      if (type !== undefined) type = format(type);
      if (store.mode !== READ_WRITE) return;
      // The files stay.
      setItems(store, store.items.filter((i) => i.kind === 'file' || (type !== undefined && i.type !== type)));
    }
    // The page shows no image of the drag.
    setDragImage(image, x, y) {
      if (!isNode(image) || $.kind(image) !== 1) throw new TypeError('The image is not an Element');
      num(x);
      num(y);
    }
  }
  const tag = (C, name) => {
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
    expose(name, C);
  };
  tag(DataTransfer, 'DataTransfer');
  tag(DataTransferItem, 'DataTransferItem');
  tag(DataTransferItemList, 'DataTransferItemList');
  Object.defineProperty(DataTransferItemList.prototype, Symbol.iterator, { value: Array.prototype.values, writable: true, configurable: true });
  S.isTransfer = isTransfer;
  S.transfers = {
    // A new object with the strings of `data` (a type, then its string, and so on). An empty string gives no item.
    make: (mode, data) => {
      const t = makeTransfer(mode, 'none', 'none');
      for (let i = 0; i < data.length; i += 2) if (data[i + 1] !== '') addText(storeOf(t), data[i], data[i + 1]);
      return t;
    },
    read: (t, type) => { const i = textAt(storeOf(t), type); return i < 0 ? '' : storeOf(t).items[i].value; },
    close: (t) => { storeOf(t).mode = 'none'; changed(storeOf(t)); },
  };

  // ---- DragEvent ----

  class DragEvent extends win.MouseEvent {
    #transfer;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), init);
      const transfer = member(init, 'dataTransfer');
      if (transfer !== undefined && transfer !== null && !isTransfer(transfer)) throw new TypeError('The member dataTransfer is not a DataTransfer');
      this.#transfer = transfer === undefined ? null : transfer;
    }
    get dataTransfer() { return this.#transfer; }
  }
  exposeEvents({ DragEvent });

  // ---- The functions that Rust calls (`drag.rs`) ----

  // The object of an event of a drag. `texts` has a type and its string for each string, and `files` has
  // `[name, type, time, buffer]` for each file. The strings are empty and the buffers are null in the protected mode.
  hooks.makeTransfer = (mode, effect, allow, texts, files) => {
    const t = makeTransfer(mode, effect, allow), store = storeOf(t);
    for (let i = 0; i < texts.length; i += 2) addItem(store, { __proto__: null, kind: 'string', type: texts[i], value: texts[i + 1] });
    for (const [name, type, time, buffer] of files) {
      const file = buffer === null ? null : S.files.fromHost(name, type, time, buffer);
      addItem(store, { __proto__: null, kind: 'file', type: file === null ? type : S.blobs.parts(file)[2], value: file });
    }
    return t;
  };
  hooks.transferEffects = effectsOf;
  // The data that the listeners of `dragstart` put into the object: `[type, string]` for a string, and
  // `[type, name, time, buffer]` for a file.
  hooks.transferItems = (t) => storeOf(t).items.map(({ kind, type, value }) => {
    if (kind === 'string') return [type, value];
    const [[, name, , buffer]] = S.files.native([value]);
    return [type, name, S.blobs.parts(value)[4], buffer];
  });
  hooks.closeTransfer = S.transfers.close;
  // The files of a drop become the files of a file control.
  hooks.droppedFiles = (control, t) => S.setFiles(control, S.files.native(storeOf(t).items.filter((i) => i.kind === 'file').map((i) => i.value)));
})
