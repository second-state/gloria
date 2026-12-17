// The media elements (HTML Standard, section 4.8.11): the members of `HTMLMediaElement`, `HTMLVideoElement`, and
// `HTMLTrackElement`, the `Audio` constructor, `TimeRanges`, `MediaError`, the text tracks, and the cues.
//
// The state of an element is in Rust (`crate::media`): a member reads and writes it with `$.mediaGet` and `$.mediaSet`.
// The text tracks are objects of this file. Rust calls `hooks.mediaCues` when the position comes to a place at which a
// cue starts or ends (`cuesAt` gives Rust the next place), and after a change of the tracks.
//
// The value of the file is a function. `$` has the internal functions of Rust (`media.rs`), `hooks` has the functions
// that Rust calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { P, expose, mix, fail, dispatch, handlers, str, usv, num, member, needs, isNode, parentOf, firstOf, nextOf, tree, tag, fill, eventType, eventInit, DOMException } = S;
  const { constants } = S.net;
  const EventTarget = win.EventTarget, Event = win.Event, doc = win.document;
  const key = {};
  const illegal = (k) => { if (k !== key) throw new TypeError('Illegal constructor'); };
  const get = $.mediaGet, set = $.mediaSet;
  const finite = (v) => { const n = num(v); if (n - n !== 0) throw new TypeError('The value is not a finite number'); return n; };
  const media = (el) => { get(el, 'paused'); return el; };

  // ---- TimeRanges and MediaError ----

  class TimeRanges {
    // The starts and the ends, one after the other.
    #r;
    constructor(k, list) { illegal(k); this.#r = list; }
    #at(args, end) {
      const list = this.#r;
      needs(args, 1);
      const i = num(args[0]) >>> 0;
      if (i * 2 >= list.length) fail('IndexSizeError', `The index ${i} is not less than the number of ranges (${list.length / 2})`);
      return list[i * 2 + end];
    }
    get length() { return this.#r.length / 2; }
    start(index) { return this.#at(arguments, 0); }
    end(index) { return this.#at(arguments, 1); }
  }
  class MediaError {
    #e;
    constructor(k, e) { illegal(k); this.#e = e; }
    get code() { return this.#e[0]; }
    get message() { return this.#e[1]; }
  }
  constants(MediaError, [['MEDIA_ERR_ABORTED', 1], ['MEDIA_ERR_NETWORK', 2], ['MEDIA_ERR_DECODE', 3], ['MEDIA_ERR_SRC_NOT_SUPPORTED', 4]]);
  const errors = new WeakMap();
  const ranges = (el, name) => new TimeRanges(key, get(el, name));

  // ---- HTMLMediaElement ----

  const settlers = new Map();
  hooks.mediaSettle = (numbers, name, message) => {
    for (const n of numbers) {
      const s = settlers.get(n);
      settlers.delete(n);
      if (name === null) s?.resolve(); else s?.reject(new DOMException(message, name));
    }
  };
  constants(win.HTMLMediaElement, [['NETWORK_EMPTY', 0], ['NETWORK_IDLE', 1], ['NETWORK_LOADING', 2], ['NETWORK_NO_SOURCE', 3], ['HAVE_NOTHING', 0], ['HAVE_METADATA', 1], ['HAVE_CURRENT_DATA', 2], ['HAVE_FUTURE_DATA', 3], ['HAVE_ENOUGH_DATA', 4]]);
  mix(P('HTMLMediaElement'), {
    // The same object until the next load: Rust gives a number to each error.
    get error() {
      const e = get(this, 'error');
      if (e === null) return null;
      let old = errors.get(this);
      if (old === undefined || old.code !== e[0] || old.message !== e[1]) errors.set(this, old = { code: e[0], message: e[1], object: new MediaError(key, e) });
      return old.object;
    },
    get currentSrc() { return get(this, 'currentSrc'); },
    get srcObject() { media(this); return null; },
    // The page has no `MediaStream` and no `MediaSource`.
    set srcObject(v) { media(this); if (v !== null && v !== undefined) throw new TypeError('The value is not a MediaStream, a MediaSource, or null'); },
    get networkState() { return get(this, 'networkState'); },
    get preload() { media(this); const v = $.attr(this, 'preload')?.toLowerCase(); return v === '' ? 'auto' : v === 'none' || v === 'auto' ? v : 'metadata'; },
    set preload(v) { media(this); $.setAttr(this, 'preload', str(v)); },
    get buffered() { return ranges(this, 'buffered'); },
    load() { set(this, 'load'); },
    canPlayType(type) { media(this); needs(arguments, 1); return $.mediaCanPlay(str(type)); },
    get readyState() { return get(this, 'readyState'); },
    get seeking() { return get(this, 'seeking'); },
    get currentTime() { return get(this, 'currentTime'); },
    set currentTime(v) { media(this); set(this, 'currentTime', finite(v)); },
    fastSeek(time) { media(this); needs(arguments, 1); set(this, 'currentTime', finite(time)); },
    get duration() { return get(this, 'duration'); },
    get paused() { return get(this, 'paused'); },
    get defaultPlaybackRate() { return get(this, 'defaultPlaybackRate'); },
    set defaultPlaybackRate(v) { media(this); set(this, 'defaultPlaybackRate', rate(v)); },
    get playbackRate() { return get(this, 'playbackRate'); },
    set playbackRate(v) { media(this); set(this, 'playbackRate', rate(v)); },
    get preservesPitch() { return get(this, 'preservesPitch'); },
    set preservesPitch(v) { set(this, 'preservesPitch', Boolean(v)); },
    get played() { return ranges(this, 'played'); },
    get seekable() { return ranges(this, 'seekable'); },
    get ended() { return get(this, 'ended'); },
    async play() {
      const n = $.mediaPlay(this);
      if (typeof n !== 'number') throw new DOMException(n[1], n[0]);
      return new Promise((resolve, reject) => { settlers.set(n, { resolve, reject }); });
    },
    pause() { set(this, 'pause'); },
    get volume() { return get(this, 'volume'); },
    set volume(v) {
      media(this);
      v = finite(v);
      if (v < 0 || v > 1) fail('IndexSizeError', `The volume ${v} is not from 0 to 1`);
      set(this, 'volume', v);
    },
    get muted() { return get(this, 'muted'); },
    set muted(v) { set(this, 'muted', Boolean(v)); },
    get textTracks() { return settle(media(this)).list; },
    addTextTrack(kind, label = '', language = '') {
      media(this);
      needs(arguments, 1);
      kind = str(kind);
      if (!kinds.includes(kind)) throw new TypeError(`The value '${kind}' is not a kind of a text track`);
      const t = new TextTrack(key, { el: this, node: null, kind, label: str(label), language: str(language), id: '', mode: 'hidden', cues: [], state: 2 });
      tracksOf(this).made.push(t);
      settle(this);
      return t;
    },
  });
  // Chrome plays no faster than 16 and no slower than 1/16, and 0 stops the position.
  const rate = (v) => {
    v = finite(v);
    if (v !== 0 && (v < 0.0625 || v > 16)) fail('NotSupportedError', `The playback rate ${v} is not in the supported range`);
    return v;
  };

  // ---- HTMLVideoElement ----

  class VideoPlaybackQuality {
    #q;
    constructor(k, q) { illegal(k); this.#q = q; }
    get creationTime() { return this.#q[0]; }
    get totalVideoFrames() { return this.#q[1]; }
    get droppedVideoFrames() { this.#q; return 0; }
    get corruptedVideoFrames() { this.#q; return 0; }
  }
  const frameCalls = new WeakMap();
  let frameNumber = 0;
  const video = (el) => { media(el); if (!$.isHtml(el, 'video')) throw new TypeError('Illegal invocation'); return el; };
  mix(P('HTMLVideoElement'), {
    get videoWidth() { return get(video(this), 'videoWidth'); },
    get videoHeight() { return get(video(this), 'videoHeight'); },
    getVideoPlaybackQuality() { return new VideoPlaybackQuality(key, [$.now(), get(video(this), 'frames')]); },
    requestVideoFrameCallback(callback) {
      video(this);
      if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
      let calls = frameCalls.get(this);
      if (calls === undefined) frameCalls.set(this, calls = new Map());
      calls.set(++frameNumber, callback);
      set(this, 'wantsFrame');
      return frameNumber;
    },
    cancelVideoFrameCallback(handle) { needs(arguments, 1); frameCalls.get(video(this))?.delete(num(handle) >>> 0); },
  });
  hooks.mediaFrame = (el, width, height, mediaTime, presentedFrames) => {
    const calls = frameCalls.get(el);
    if (calls === undefined) return;
    frameCalls.delete(el);
    const now = $.now();
    for (const callback of calls.values()) {
      try {
        callback.call(undefined, now, { presentationTime: now, expectedDisplayTime: now, width, height, mediaTime, presentedFrames, processingDuration: 0 });
      } catch (e) { S.report(e); }
    }
  };

  const Audio = function Audio(src = undefined) {
    if (!new.target) throw new TypeError("The constructor Audio needs 'new'");
    const el = doc.createElement('audio');
    $.setAttr(el, 'preload', 'auto');
    if (src !== undefined) $.setAttr(el, 'src', usv(src));
    return el;
  };
  Audio.prototype = P('HTMLAudioElement');

  // ---- Text tracks ----

  const kinds = ['subtitles', 'captions', 'descriptions', 'chapters', 'metadata'];
  const shows = (t) => t.kind === 'subtitles' || t.kind === 'captions';
  // The state of a text track: `el` is the media element, or null. `node` is the `track` element, or null.
  // `cues` has the cues in their order. `state` is the ready state of the `track` element.
  let stateOf, cueOf, newCue, listState;
  // A change of a cue or of a track: Rust calls `hooks.mediaCues` in the next task.
  const changed = (t) => { if (t?.el) set(t.el, 'cues'); };

  // A live list with an index for each item. `S.listClass` makes lists with `item`, which these lists do not have.
  const index = (list, old, items) => {
    for (let i = 0; i < items.length; i++) if (items[i] !== old[i]) Object.defineProperty(list, i, { value: items[i], enumerable: true, configurable: true });
    for (let i = items.length; i < old.length; i++) delete list[i];
    return items.slice();
  };

  class TextTrackCueList {
    #read;
    #items = [];
    constructor(k, read) { illegal(k); this.#read = read; this.#now(); }
    #now() { return this.#items = index(this, this.#items, this.#read()); }
    static now(list) { list.#now(); return list; }
    get length() { return this.#now().length; }
    getCueById(id) { needs(arguments, 1); id = str(id); return id === '' ? null : this.#now().find((c) => cueOf(c).id === id) ?? null; }
  }
  const cueListNow = TextTrackCueList.now;
  delete TextTrackCueList.now;

  class TextTrackCue extends EventTarget {
    #c;
    constructor(k, c) { illegal(k); super(); this.#c = c; }
    static { cueOf = (cue) => cue.#c; }
    get track() { return this.#c.track; }
    get id() { return this.#c.id; }
    set id(v) { this.#c.id = str(v); }
    get startTime() { return this.#c.start; }
    set startTime(v) { this.#c; this.#c.start = finite(v); this.#moved(); }
    get endTime() { return this.#c.end; }
    set endTime(v) { this.#c; this.#c.end = endOf(v); this.#moved(); }
    get pauseOnExit() { return this.#c.pauseOnExit; }
    set pauseOnExit(v) { this.#c.pauseOnExit = Boolean(v); }
    #moved() {
      const t = this.#c.track && stateOf(this.#c.track);
      if (t) { order(t.cues); changed(t); }
    }
  }
  handlers(TextTrackCue.prototype, ['enter', 'exit']);
  const endOf = (v) => { v = num(v); if (v !== v || v === -Infinity) throw new TypeError('The end time is not a number'); return v; };
  // The order of the cues: the start, then the end (the later one is first), then the order in which they came.
  const order = (cues) => cues.sort((a, b) => { a = cueOf(a); b = cueOf(b); return a.start - b.start || (a.end === b.end ? 0 : b.end - a.end) || a.number - b.number; });

  const verticals = ['', 'rl', 'lr'], aligns = ['start', 'center', 'end', 'left', 'right'];
  const percent = (v) => { v = finite(v); if (v < 0 || v > 100) fail('IndexSizeError', `The value ${v} is not from 0 to 100`); return v; };
  // `auto`, or a number.
  const autoOr = (v, convert) => (v === 'auto' ? v : convert(v));
  class VTTCue extends TextTrackCue {
    constructor(startTime, endTime, text) {
      needs(arguments, 3);
      super(key, newCue(finite(startTime), endOf(endTime), str(text)));
    }
    #c(change) { const c = cueOf(this); if (c.text === undefined) throw new TypeError('Illegal invocation'); if (change) changed(c.track && stateOf(c.track)); return c; }
    get vertical() { return this.#c().vertical; }
    set vertical(v) { v = str(v); if (verticals.includes(v)) this.#c(true).vertical = v; }
    get snapToLines() { return this.#c().snapToLines; }
    set snapToLines(v) { this.#c(true).snapToLines = Boolean(v); }
    get line() { return this.#c().line; }
    set line(v) { v = autoOr(v, finite); this.#c(true).line = v; }
    get position() { return this.#c().position; }
    set position(v) { v = autoOr(v, percent); this.#c(true).position = v; }
    get size() { return this.#c().size; }
    set size(v) { v = percent(v); this.#c(true).size = v; }
    get align() { return this.#c().align; }
    set align(v) { v = str(v); if (aligns.includes(v)) this.#c(true).align = v; }
    get text() { return this.#c().text; }
    set text(v) { v = str(v); this.#c(true).text = v; }
    getCueAsHTML() { return cueNodes(this.#c().text); }
  }
  let cueNumber = 0;
  newCue = (start, end, text) => ({ track: null, id: '', start, end, pauseOnExit: false, text, vertical: '', snapToLines: true, line: 'auto', position: 'auto', size: 100, align: 'center', active: false, number: ++cueNumber });

  // The nodes of the text of a cue (WebVTT, "DOM construction rules").
  const elementOf = { c: 'span', i: 'i', b: 'b', u: 'u', ruby: 'ruby', rt: 'rt', v: 'span', lang: 'span' };
  const cueNodes = (text) => {
    const root = doc.createDocumentFragment(), open = [];
    let at = root;
    for (const [what, value, classes, annotation] of $.cueTokens(text)) {
      if (what === 'text') tree.appendChild(at, doc.createTextNode(value));
      else if (what === 'time') tree.appendChild(at, doc.createProcessingInstruction('timestamp', value));
      else if (what === 'start') {
        if (value === 'rt' && open.at(-1)?.[0] !== 'ruby') continue;
        const el = doc.createElement(elementOf[value]);
        if (classes !== '') $.setAttr(el, 'class', classes);
        if (value === 'v') $.setAttr(el, 'title', annotation);
        if (value === 'lang') $.setAttr(el, 'lang', annotation);
        tree.appendChild(at, el);
        open.push([value, at]);
        at = el;
      } else if (open.at(-1)?.[0] === value) at = open.pop()[1];
      else if (value === 'ruby' && open.at(-1)?.[0] === 'rt') { open.pop(); at = open.pop()[1]; }
    }
    return root;
  };

  class TextTrack extends EventTarget {
    #t;
    constructor(k, t) { illegal(k); super(); this.#t = t; }
    static { stateOf = (track) => track.#t; }
    #cues(name, read) {
      const t = this.#t;
      if (t.mode === 'disabled') return null;
      return cueListNow(t[name] ??= new TextTrackCueList(key, read));
    }
    get kind() { return this.#t.kind; }
    get label() { return this.#t.label; }
    get language() { return this.#t.language; }
    get id() { return this.#t.id; }
    get mode() { const t = this.#t; if (t.el) settle(t.el); return t.mode; }
    set mode(v) {
      const t = this.#t;
      v = str(v);
      if ((v !== 'disabled' && v !== 'hidden' && v !== 'showing') || v === t.mode) return;
      t.mode = v;
      if (v === 'disabled') for (const c of t.cues) cueOf(c).active = false;
      if (t.el) {
        const { list } = settle(t.el);
        later(() => dispatch.call(list, new Event('change')));
        changed(t);
      }
    }
    get cues() { const t = this.#t; return this.#cues('cueList', () => t.cues); }
    get activeCues() { const t = this.#t; return this.#cues('activeList', () => t.cues.filter((c) => cueOf(c).active)); }
    addCue(cue) {
      const t = this.#t;
      needs(arguments, 1);
      const c = cueOf(cue);
      if (c.track !== null) {
        const old = stateOf(c.track);
        old.cues.splice(old.cues.indexOf(cue), 1);
        changed(old);
      }
      c.track = this;
      t.cues.push(cue);
      order(t.cues);
      changed(t);
    }
    removeCue(cue) {
      const t = this.#t;
      needs(arguments, 1);
      const c = cueOf(cue);
      if (c.track !== this) fail('NotFoundError', 'The cue is not in the list of the text track');
      t.cues.splice(t.cues.indexOf(cue), 1);
      c.track = null;
      c.active = false;
      changed(t);
    }
  }
  handlers(TextTrack.prototype, ['cuechange']);

  class TextTrackList extends EventTarget {
    #el;
    #items = [];
    constructor(k, el) { illegal(k); super(); this.#el = el; }
    static { listState = (list, items) => { const old = list.#items; list.#items = index(list, old, items); return old; }; }
    get length() { return settle(this.#el).items.length; }
    getTrackById(id) { const el = this.#el; needs(arguments, 1); id = str(id); return settle(el).items.find((t) => stateOf(t).id === id) ?? null; }
  }
  handlers(TextTrackList.prototype, ['change', 'addtrack', 'removetrack']);
  for (const [name, C] of Object.entries({ TimeRanges, MediaError, VideoPlaybackQuality, TextTrackCueList, TextTrackCue, VTTCue, TextTrack, TextTrackList })) { tag(C, name); expose(name, C); }
  expose('Audio', Audio);
  for (const C of [TextTrackList, TextTrackCueList]) Object.defineProperty(C.prototype, Symbol.iterator, { value: Array.prototype.values, writable: true, configurable: true });

  class TrackEvent extends Event {
    #track;
    constructor(type, init = undefined) {
      super(eventType(arguments.length, type), eventInit(init));
      const t = member(init, 'track') ?? null;
      if (t !== null) stateOf(t);
      this.#track = t;
    }
    get track() { return this.#track; }
  }
  S.exposeEvents({ TrackEvent });
  const later = (f) => S.setTimer(false, f, 0, []);

  // The tracks of a media element: `list` is the TextTrackList, `made` has the tracks of `addTextTrack`, and `items`
  // has all tracks. The tracks of the `track` elements come first, in the order of the tree.
  const all = new WeakMap(), trackOfNode = new WeakMap();
  const tracksOf = (el) => {
    let m = all.get(el);
    if (m === undefined) all.set(el, m = { list: new TextTrackList(key, el), made: [], items: [] });
    return m;
  };
  const kindOf = (node) => { const k = $.attr(node, 'kind')?.toLowerCase(); return k === undefined ? 'subtitles' : kinds.includes(k) ? k : 'metadata'; };
  const trackOf = (node) => {
    let t = trackOfNode.get(node);
    if (t === undefined) trackOfNode.set(node, t = new TextTrack(key, { el: null, node, kind: '', label: '', language: '', id: '', mode: 'disabled', cues: [], state: 0, src: null, number: 0 }));
    const s = stateOf(t);
    s.kind = kindOf(node);
    s.label = $.attr(node, 'label') ?? '';
    s.language = $.attr(node, 'srclang') ?? '';
    s.id = $.attr(node, 'id') ?? '';
    return t;
  };
  // Makes the list of the tracks follow the children of the element, and selects a track for a new `default`.
  const settle = (el) => {
    const m = tracksOf(el), items = [], old = m.items;
    for (let n = firstOf(el); n !== null; n = nextOf(n)) if ($.isHtml(n, 'track')) items.push(trackOf(n));
    items.push(...m.made);
    if (items.length === old.length && items.every((t, i) => t === old[i])) return m;
    m.items = items;
    listState(m.list, items);
    const came = items.filter((t) => !old.includes(t)), went = old.filter((t) => !items.includes(t));
    for (const t of came) stateOf(t).el = el;
    for (const t of went) {
      const s = stateOf(t);
      if (s.el === el) s.el = null;
    }
    // "Honor user preferences for automatic text track selection": the user has none here.
    const byDefault = came.map(stateOf).filter((s) => s.node !== null && s.mode === 'disabled' && $.attr(s.node, 'default') !== null);
    for (const group of [['subtitles', 'captions'], ['descriptions']]) {
      const first = byDefault.find((s) => group.includes(s.kind));
      if (first !== undefined && !items.map(stateOf).some((s) => group.includes(s.kind) && s.mode === 'showing')) first.mode = 'showing';
    }
    for (const s of byDefault) if (s.kind === 'chapters' || s.kind === 'metadata') s.mode = 'hidden';
    set(el, 'cues');
    later(() => {
      for (const track of went) dispatch.call(m.list, new TrackEvent('removetrack', { __proto__: null, track }));
      for (const track of came) dispatch.call(m.list, new TrackEvent('addtrack', { __proto__: null, track }));
    });
    return m;
  };
  constants(win.HTMLTrackElement, [['NONE', 0], ['LOADING', 1], ['LOADED', 2], ['ERROR', 3]]);
  mix(P('HTMLTrackElement'), {
    get readyState() { trackNode(this); return stateOf(trackOf(this)).state; },
    get track() { trackNode(this); const p = parentOf(this); if (p !== null && isMedia(p)) settle(p); return trackOf(this); },
  });
  const trackNode = (el) => { if (!isNode(el) || !$.isHtml(el, 'track')) throw new TypeError('Illegal invocation'); };
  const isMedia = (n) => $.isHtml(n, 'video') || $.isHtml(n, 'audio');

  // ---- The files of the tracks ----

  const loading = new Map();
  let trackNumber = 0;
  // Starts the load of each enabled track with a new URL.
  const loadTracks = (el, m) => {
    let waits = false;
    for (const t of m.items) {
      const s = stateOf(t);
      if (s.node === null || s.mode === 'disabled') continue;
      const src = $.attr(s.node, 'src') ?? '';
      if (src !== s.src) {
        s.src = src;
        if (s.number !== 0) { loading.delete(s.number); $.trackCancel(s.number); }
        s.number = ++trackNumber;
        s.state = 1;
        loading.set(s.number, t);
        if (!$.trackLoad(el, s.number, src)) { const n = s.number; later(() => hooks.trackLoaded(n, null)); }
      }
      waits ||= s.state === 1;
    }
    set(el, 'tracksLoad', waits);
  };
  // `file`: the cues of the file, or null if it did not load.
  hooks.trackLoaded = (number, file) => {
    const t = loading.get(number);
    if (t === undefined) return;
    loading.delete(number);
    const s = stateOf(t);
    s.number = 0;
    s.state = file === null ? 3 : 2;
    for (const c of s.cues) { cueOf(c).track = null; cueOf(c).active = false; }
    s.cues = [];
    for (const [id, start, end, text, vertical, line, percentage, position, size, align] of file ?? []) {
      const cue = new VTTCue(start, end, text), c = cueOf(cue);
      Object.assign(c, { __proto__: null, id, vertical, line, snapToLines: !percentage, position, size, align, track: t });
      s.cues.push(cue);
    }
    order(s.cues);
    changed(s);
    dispatch.call(s.node, new Event(file === null ? 'error' : 'load'));
  };

  // ---- The cues at a position ----

  // "Time marches on": the events of the cues between `from` and `to`, and the cues that show at `to`. The result is
  // the next position at which a cue starts or ends.
  hooks.mediaCues = (el, from, to) => {
    const m = settle(el);
    loadTracks(el, m);
    if (get(el, 'readyState') === 0) return Infinity;
    const events = [], affected = [], shown = [];
    let next = Infinity, pause = false;
    m.items.forEach((t, place) => {
      const s = stateOf(t);
      if (s.mode === 'disabled') return;
      let touched = false;
      const texts = [];
      for (const cue of s.cues) {
        const c = cueOf(cue), now = c.start <= to && c.end > to;
        const missed = !now && !c.active && c.start >= from && c.start <= to && c.end <= to && from < to;
        if (c.start > to && c.start < next) next = c.start;
        if (c.end > to && c.end < next) next = c.end;
        if (missed || (now && !c.active)) events.push([c.start, place, 'enter', cue]);
        if (missed || (!now && c.active)) { events.push([Math.max(c.start, c.end), place, 'exit', cue]); pause ||= c.pauseOnExit; }
        touched ||= missed || now !== c.active;
        c.active = now;
        if (now && s.mode === 'showing' && shows(s)) texts.push([c.text, c.line, c.snapToLines, c.position, c.size, c.align]);
      }
      if (touched) affected.push(t);
      shown.unshift(...texts);
    });
    $.mediaShow(el, shown);
    if (pause) set(el, 'pause');
    events.sort((a, b) => a[0] - b[0]);
    for (const [, , type, cue] of events) dispatch.call(cue, new Event(type));
    for (const t of affected) {
      dispatch.call(t, new Event('cuechange'));
      const node = stateOf(t).node;
      if (node !== null) dispatch.call(node, new Event('cuechange'));
    }
    return next;
  };
})
