// The Web Animations API: `Animation`, `AnimationEffect`, `KeyframeEffect`, `AnimationTimeline`,
// `DocumentTimeline`, `AnimationPlaybackEvent`, `CSSAnimation`, `CSSTransition`, `Element.animate`, and
// `getAnimations`.
//
// The state of an animation is in Rust (`animations.rs`, `crate::animate`): the playback state and the effect that
// the element shows. An `Animation` object holds the handle of its animation. A transition or an animation that the
// cascade made gets its object when a script asks for the animations. The keyframes that a script gave stay in the
// object of the effect, in the heap: Rust has a copy of them only while the effect is the effect of an animation.
// Rust calls `hooks.animationsUpdate` in each `pump` after a change of an animation that a script holds: the
// promises settle, and the events go out.
//
// The value of the file is a function. `$` has the internal functions of Rust, `hooks` has the functions that Rust
// calls, and `S` has the values that the prelude shares.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, fail, str, num, member, dispatch, secret, eventType, eventInit, DOMException, handlers } = S;
  const Promise = win.Promise, Map = win.Map, WeakMap = win.WeakMap, WeakRef = win.WeakRef, Object = win.Object, Number = win.Number;
  const doc = win.document;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const isObject = (v) => v !== null && (typeof v === 'object' || typeof v === 'function');
  const illegal = () => { throw new TypeError('Illegal invocation'); };

  const PLAY_STATES = ['idle', 'running', 'paused', 'finished'];
  const REPLACE_STATES = ['active', 'removed', 'persisted'];
  const FILLS = ['none', 'forwards', 'backwards', 'both', 'auto'];
  const DIRECTIONS = ['normal', 'reverse', 'alternate', 'alternate-reverse'];
  const COMPOSITES = ['replace', 'add', 'accumulate'];
  const ITERATION_COMPOSITES = ['replace', 'accumulate'];
  // The largest number of keyframes of one effect (`animate::MAX_KEYFRAMES`).
  const MAX_KEYFRAMES = 4096;
  // The bits of `$.animSetTiming` (`animate::SET_DURATION` and the others).
  const SET = { __proto__: null, duration: 1, delay: 2, iterations: 4, direction: 8, fill: 16 };

  const pendingPromise = () => {
    const p = { __proto__: null, promise: null, resolve: null, reject: null, settled: false };
    p.promise = new Promise((resolve, reject) => { p.resolve = resolve; p.reject = reject; });
    // A script that asks for the promise gets its rejection. The page reports no rejection that no script saw.
    p.promise.catch(() => {});
    return p;
  };
  const enumOf = (list, v, what) => {
    const s = str(v);
    if (!list.includes(s)) throw new TypeError(`'${s}' is not a value of ${what}`);
    return s;
  };
  const finite = (v, what) => {
    const n = num(v);
    if (!Number.isFinite(n)) throw new TypeError(`The value of ${what} is not a finite number`);
    return n;
  };

  // ---- Timelines ----

  let originOf, isTimeline;
  class AnimationTimeline {
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
    }
    get currentTime() {
      const origin = originOf(this);
      return origin === null ? null : $.timelineNow(origin);
    }
    // Only a timeline of a scroll has a duration.
    get duration() { originOf(this); return null; }
  }
  tag(AnimationTimeline, 'AnimationTimeline');
  expose('AnimationTimeline', AnimationTimeline);

  // The origin time of the timeline that the constructor makes, if it is not `undefined`: `null` is the timeline
  // of a document that the page does not show, which has no time.
  let presetOrigin;
  class DocumentTimeline extends AnimationTimeline {
    #origin;
    constructor(options = undefined) {
      super(secret);
      if (presetOrigin !== undefined) {
        this.#origin = presetOrigin;
        presetOrigin = undefined;
        return;
      }
      const origin = member(options, 'originTime');
      this.#origin = origin === undefined ? 0 : finite(origin, 'originTime');
    }
    static {
      isTimeline = (v) => isObject(v) && #origin in v;
      originOf = (v) => (isTimeline(v) ? v.#origin : illegal());
    }
  }
  tag(DocumentTimeline, 'DocumentTimeline');
  expose('DocumentTimeline', DocumentTimeline);

  const timelines = new WeakMap();
  const timelineOf = (document) => {
    let t = timelines.get(document);
    if (t === undefined) {
      presetOrigin = document === doc ? 0 : null;
      t = new DocumentTimeline();
      timelines.set(document, t);
    }
    return t;
  };
  Object.defineProperty(win.Document.prototype, 'timeline', {
    get() {
      if (!isObject(this) || $.kind(this) !== 9) illegal();
      return timelineOf(this);
    },
    enumerable: true, configurable: true,
  });

  // ---- The timing of an effect ----

  const defaultTiming = () => ({ __proto__: null, delay: 0, endDelay: 0, fill: 'auto', iterationStart: 0, iterations: 1, duration: 'auto', direction: 'normal', easing: 'linear' });
  const timingList = (t) => [t.delay, t.endDelay, FILLS.indexOf(t.fill), t.iterationStart, t.iterations, t.duration === 'auto' ? null : t.duration, DIRECTIONS.indexOf(t.direction), t.easing];
  const timingFrom = (list) => ({ __proto__: null, delay: list[0], endDelay: list[1], fill: FILLS[list[2]], iterationStart: list[3], iterations: list[4],
    duration: list[5] === null ? 'auto' : list[5], direction: DIRECTIONS[list[6]], easing: list[7] });
  const easingOf = (v) => {
    const text = str(v);
    const easing = $.animEasing(text);
    if (easing === null) throw new TypeError(`'${text}' is not a timing function`);
    return easing;
  };
  const durationOf = (v) => {
    if (typeof v !== 'number') {
      const s = str(v);
      if (s !== 'auto') throw new TypeError(`'${s}' is not a duration`);
      return s;
    }
    const n = num(v);
    if (!(n >= 0)) throw new TypeError('The duration is negative or not a number');
    return n;
  };
  // Reads the members of `EffectTiming` or `OptionalEffectTiming` of a dictionary into `t`, in the order of
  // Web IDL. Returns the bits of the members that the dictionary has.
  const readTiming = (input, t) => {
    let set = 0;
    let v = member(input, 'delay');
    if (v !== undefined) { t.delay = finite(v, 'delay'); set |= SET.delay; }
    v = member(input, 'direction');
    if (v !== undefined) { t.direction = enumOf(DIRECTIONS, v, 'PlaybackDirection'); set |= SET.direction; }
    v = member(input, 'duration');
    if (v !== undefined) { t.duration = durationOf(v); set |= SET.duration; }
    v = member(input, 'easing');
    if (v !== undefined) t.easing = easingOf(v);
    v = member(input, 'endDelay');
    if (v !== undefined) t.endDelay = finite(v, 'endDelay');
    v = member(input, 'fill');
    if (v !== undefined) { t.fill = enumOf(FILLS, v, 'FillMode'); set |= SET.fill; }
    v = member(input, 'iterationStart');
    if (v !== undefined) {
      const n = finite(v, 'iterationStart');
      if (n < 0) throw new TypeError('The value of iterationStart is negative');
      t.iterationStart = n;
    }
    v = member(input, 'iterations');
    if (v !== undefined) {
      const n = num(v);
      if (!(n >= 0)) throw new TypeError('The value of iterations is negative or not a number');
      t.iterations = n;
      set |= SET.iterations;
    }
    return set;
  };
  // A pseudo-element selector of `pseudoElement`. The old forms with one colon become the forms with two.
  const pseudoOf = (v) => {
    if (v === undefined || v === null) return null;
    let s = str(v);
    // The names of the pseudo-elements of CSS 2 and of the marker have no case.
    const low = s.replace(/[A-Z]+/g, (c) => c.toLowerCase());
    if (/^(::?(before|after|first-letter|first-line)|::marker|::backdrop|::details-content)$/.test(low)) s = low;
    if (/^:(before|after|first-letter|first-line)$/.test(s)) s = ':' + s;
    if (!/^::[a-zA-Z][a-zA-Z0-9-]*(\([^()]*\))?$/.test(s)) fail('SyntaxError', `'${s}' is not a pseudo-element`);
    return s;
  };
  // The number of the part of an element for Rust: the element, the five pseudo-elements that have effects, and
  // each other pseudo-element.
  const PARTS = [null, '::marker', '::before', '::after', '::backdrop', '::details-content'];
  const partOf = (pseudo) => {
    const i = PARTS.indexOf(pseudo);
    return i < 0 ? 6 : i;
  };
  // The options of the constructor of `KeyframeEffect` or of `animate`: a duration, or a dictionary.
  const readOptions = (options, forAnimate) => {
    const o = { __proto__: null, timing: defaultTiming(), composite: 'replace', accumulate: false, pseudo: null, id: '', timeline: undefined };
    if (options === undefined || options === null) return o;
    if (!isObject(options)) {
      o.timing.duration = durationOf(num(options));
      return o;
    }
    readTiming(options, o.timing);
    let v = member(options, 'composite');
    if (v !== undefined) o.composite = enumOf(COMPOSITES, v, 'CompositeOperation');
    v = member(options, 'iterationComposite');
    if (v !== undefined) o.accumulate = enumOf(ITERATION_COMPOSITES, v, 'IterationCompositeOperation') === 'accumulate';
    o.pseudo = pseudoOf(member(options, 'pseudoElement'));
    if (forAnimate) {
      v = member(options, 'id');
      if (v !== undefined) o.id = str(v);
      v = member(options, 'timeline');
      if (v !== undefined && v !== null && !isTimeline(v)) throw new TypeError('The timeline is not an AnimationTimeline');
      o.timeline = v;
    }
    return o;
  };

  // ---- Keyframes ----

  // The name of a property of CSS for the name of a member of a keyframe, or `null`.
  const cssName = (key) => {
    let name;
    if (key.startsWith('--')) name = key;
    else if (key === 'cssFloat') name = 'float';
    else if (key === 'cssOffset') name = 'offset';
    else if (key === 'offset' || key === 'float' || key === 'easing' || key === 'composite' || key.includes('-')) return null;
    else name = key.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
    return $.animProp(name) ? name : null;
  };
  const idlName = (name) => {
    if (name.startsWith('--')) return name;
    if (name === 'float') return 'cssFloat';
    if (name === 'offset') return 'cssOffset';
    return name.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
  };
  // The names of the members of a keyframe that are properties of CSS, in ascending order, with their names in CSS.
  const propertyKeys = (object) => {
    const out = [];
    for (const key of Object.keys(object).sort()) {
      const name = cssName(key);
      if (name !== null) out.push([key, name]);
    }
    return out;
  };
  const compositeOrAuto = (v) => enumOf(['replace', 'add', 'accumulate', 'auto'], v, 'CompositeOperationOrAuto');
  const offsetOf = (v) => (v === null || v === undefined ? null : finite(v, 'offset'));
  const newFrame = () => ({ __proto__: null, offset: null, computedOffset: 0, easing: 'linear', composite: 'auto', props: [] });
  // One keyframe of the list form.
  const frameItem = (v) => {
    const f = newFrame();
    if (v === null || v === undefined) return f;
    if (!isObject(v)) throw new TypeError('A keyframe is not an object');
    let x = member(v, 'composite');
    if (x !== undefined) f.composite = compositeOrAuto(x);
    x = member(v, 'easing');
    if (x !== undefined) f.easing = str(x);
    f.offset = offsetOf(member(v, 'offset'));
    for (const [key, name] of propertyKeys(v)) f.props.push([name, str(member(v, key))]);
    return f;
  };
  // A value or a list of values of a member of the object form.
  const listOf = (v, convert) => {
    if (isObject(v)) {
      const list = $.sequence(v, convert);
      if (list !== null) return list;
    }
    return [convert(v)];
  };
  // The keyframes of the object form: each property has a value or a list of values.
  const indexedFrames = (object) => {
    let v = member(object, 'composite');
    const composites = v === undefined ? [] : listOf(v, compositeOrAuto);
    v = member(object, 'easing');
    const easings = v === undefined ? [] : listOf(v, str);
    v = member(object, 'offset');
    const offsets = v === undefined ? [] : listOf(v, offsetOf);
    const byOffset = new Map();
    let count = 0;
    for (const [key, name] of propertyKeys(object)) {
      const values = listOf(member(object, key), str);
      const n = values.length;
      for (let i = 0; i < n; i++) {
        const at = n === 1 ? 1 : i / (n - 1);
        let f = byOffset.get(at);
        if (f === undefined) {
          if (++count > MAX_KEYFRAMES) throw new RangeError('The effect has too many keyframes');
          f = newFrame();
          f.computedOffset = at;
          byOffset.set(at, f);
        }
        f.props.push([name, values[i]]);
      }
    }
    const frames = [...byOffset.values()].sort((a, b) => a.computedOffset - b.computedOffset);
    for (let i = 0; i < frames.length; i++) {
      if (i < offsets.length) frames[i].offset = offsets[i];
      if (easings.length > 0) frames[i].easing = easings[i % easings.length];
      if (composites.length > 0) frames[i].composite = composites[i % composites.length];
    }
    // Each timing function of the list must be valid, also one that no keyframe uses.
    for (let i = frames.length; i < easings.length; i++) easingOf(easings[i]);
    return frames;
  };
  // "Process a keyframes argument" (Web Animations, section 5.3.3): the keyframes of a script as a new list of
  // records of the bindings, with the computed offsets.
  const processKeyframes = (object) => {
    if (object === null || object === undefined) return [];
    if (!isObject(object)) throw new TypeError('The keyframes are not an object');
    let frames = $.sequence(object, frameItem);
    if (frames === null) frames = indexedFrames(object);
    const n = frames.length;
    if (n > MAX_KEYFRAMES) throw new RangeError('The effect has too many keyframes');
    let last = -Infinity;
    for (const f of frames) {
      if (f.offset !== null) {
        if (f.offset < 0 || f.offset > 1) throw new TypeError('The offset of a keyframe is not in the range from 0 to 1');
        if (f.offset < last) throw new TypeError('The offsets of the keyframes are not in order');
        last = f.offset;
      }
      f.easing = easingOf(f.easing);
    }
    computeOffsets(frames);
    return frames;
  };
  // "Compute missing keyframe offsets".
  const computeOffsets = (frames) => {
    const n = frames.length;
    if (n === 0) return;
    for (const f of frames) f.computedOffset = f.offset;
    if (n > 1 && frames[0].computedOffset === null) frames[0].computedOffset = 0;
    if (frames[n - 1].computedOffset === null) frames[n - 1].computedOffset = 1;
    let a = 0;
    for (let b = 1; b < n; b++) {
      if (frames[b].computedOffset === null) continue;
      const from = frames[a].computedOffset, to = frames[b].computedOffset;
      for (let i = a + 1; i < b; i++) frames[i].computedOffset = from + (to - from) * (i - a) / (b - a);
      a = b;
    }
  };
  const framesList = (frames) => frames.map((f) => [f.computedOffset, f.easing, COMPOSITES.indexOf(f.composite), f.props.flat()]);
  const copyFrames = (frames) => frames.map((f) => ({ __proto__: null, offset: f.offset, computedOffset: f.computedOffset, easing: f.easing, composite: f.composite, props: f.props.map((p) => [p[0], p[1]]) }));
  // The keyframes of an effect of CSS, as Rust gives them, as records of the bindings.
  const rustFrames = (list) => (list === null ? [] : list.map(([offset, easing, values]) => {
    const f = newFrame();
    f.offset = offset;
    f.computedOffset = offset;
    f.easing = easing;
    for (let i = 0; i < values.length; i += 2) f.props.push([values[i], values[i + 1]]);
    return f;
  }));

  // ---- AnimationEffect and KeyframeEffect ----

  // The state of an effect: `target`, `pseudo`, `composite`, `accumulate` (true for `iterationComposite:
  // 'accumulate'`); `timing`, which has the timing while the effect has no
  // animation (Rust has it while the effect has one); `frames`, the keyframes of a script, or `null` while the
  // keyframes are the keyframes of CSS that Rust has; `anim`, the animation of the effect.
  let effectState, isEffect;
  // The state that the constructor of `KeyframeEffect` takes, if it is not `null`.
  let presetEffect = null;
  let stateOf, settle;
  const attached = (e) => e.anim !== null;
  const timingOf = (e) => {
    if (attached(e)) {
      const list = $.animTiming(stateOf(e.anim).handle);
      if (list !== null) return timingFrom(list);
    }
    return e.timing;
  };
  const framesOf = (e) => {
    if (e.frames !== null) return e.frames;
    return attached(e) ? rustFrames($.animKeyframes(stateOf(e.anim).handle)) : [];
  };
  // Gives the state of an effect to the animation of the effect. With `frames`, Rust gets the keyframes again.
  const push = (e, timing, frames) => {
    if (!attached(e)) return;
    $.animSetEffect(stateOf(e.anim).handle, e.target, partOf(e.pseudo), COMPOSITES.indexOf(e.composite), timingList(timing), frames && e.frames !== null ? framesList(e.frames) : null, e.accumulate);
    settle(e.anim, false);
  };
  // The effect leaves its animation: the object of the effect keeps the timing and the keyframes.
  const release = (e) => {
    if (!attached(e)) return;
    e.timing = timingOf(e);
    e.frames = copyFrames(framesOf(e));
    e.anim = null;
  };

  class AnimationEffect {
    #e;
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#e = { __proto__: null, target: null, pseudo: null, composite: 'replace', accumulate: false, timing: defaultTiming(), frames: [], anim: null };
    }
    static {
      isEffect = (v) => isObject(v) && #e in v;
      effectState = (v) => (isEffect(v) ? v.#e : illegal());
    }
    getTiming() {
      const t = timingOf(effectState(this));
      return { delay: t.delay, direction: t.direction, duration: t.duration, easing: t.easing, endDelay: t.endDelay, fill: t.fill, iterationStart: t.iterationStart, iterations: t.iterations };
    }
    getComputedTiming() {
      const e = effectState(this);
      const t = timingOf(e);
      const c = $.animComputed(timingList(t), attached(e) ? stateOf(e.anim).handle : null);
      return {
        delay: t.delay, direction: t.direction, duration: t.duration === 'auto' ? 0 : t.duration, easing: t.easing, endDelay: t.endDelay,
        fill: t.fill === 'auto' ? 'none' : t.fill, iterationStart: t.iterationStart, iterations: t.iterations,
        endTime: c[0], activeDuration: c[1], localTime: c[2], progress: c[3], currentIteration: c[4],
      };
    }
    updateTiming(timing = undefined) {
      const e = effectState(this);
      const t = timingOf(e);
      const set = readTiming(timing, t);
      if (attached(e)) {
        $.animSetTiming(stateOf(e.anim).handle, timingList(t), set);
        settle(e.anim, false);
      } else {
        e.timing = t;
      }
    }
  }
  tag(AnimationEffect, 'AnimationEffect');
  expose('AnimationEffect', AnimationEffect);

  const elementOrNull = (v) => {
    if (v === null || v === undefined) return null;
    if (!isObject(v) || $.kind(v) !== 1) throw new TypeError('The target is not an Element');
    return v;
  };
  let isKeyframeEffect;
  class KeyframeEffect extends AnimationEffect {
    #k = true;
    constructor(target, keyframes = undefined, options = undefined) {
      super(secret);
      const e = effectState(this);
      if (presetEffect !== null) {
        const p = presetEffect;
        presetEffect = null;
        e.target = p.target; e.pseudo = p.pseudo; e.composite = p.composite; e.accumulate = p.accumulate === true; e.timing = p.timing; e.frames = p.frames; e.anim = p.anim;
        return;
      }
      if (arguments.length === 0) throw new TypeError('The constructor of KeyframeEffect needs 1 argument');
      if (arguments.length === 1 && isKeyframeEffect(target)) {
        const source = effectState(target);
        e.target = source.target; e.pseudo = source.pseudo; e.composite = source.composite; e.accumulate = source.accumulate;
        e.timing = timingOf(source);
        e.frames = copyFrames(framesOf(source));
        return;
      }
      if (arguments.length < 2) throw new TypeError('The constructor of KeyframeEffect needs a target and the keyframes');
      e.target = elementOrNull(target);
      const o = readOptions(options, false);
      e.pseudo = o.pseudo; e.composite = o.composite; e.accumulate = o.accumulate; e.timing = o.timing;
      e.frames = processKeyframes(keyframes);
    }
    static {
      isKeyframeEffect = (v) => isObject(v) && #k in v;
    }
    get target() { return keyframeState(this).target; }
    set target(value) {
      const e = keyframeState(this);
      value = elementOrNull(value);
      if (value === e.target) return;
      e.target = value;
      push(e, timingOf(e), false);
    }
    get pseudoElement() { return keyframeState(this).pseudo; }
    set pseudoElement(value) {
      const e = keyframeState(this);
      e.pseudo = pseudoOf(value);
      push(e, timingOf(e), false);
    }
    get composite() { return keyframeState(this).composite; }
    set composite(value) {
      const e = keyframeState(this);
      const s = str(value);
      if (!COMPOSITES.includes(s)) return;
      e.composite = s;
      push(e, timingOf(e), false);
    }
    get iterationComposite() { return keyframeState(this).accumulate ? 'accumulate' : 'replace'; }
    set iterationComposite(value) {
      const e = keyframeState(this);
      const s = str(value);
      if (!ITERATION_COMPOSITES.includes(s)) return;
      e.accumulate = s === 'accumulate';
      push(e, timingOf(e), false);
    }
    getKeyframes() {
      const out = [];
      for (const f of framesOf(keyframeState(this))) {
        const frame = { offset: f.offset, computedOffset: f.computedOffset, easing: f.easing, composite: f.composite };
        for (const [name, value] of f.props) frame[idlName(name)] = value;
        out.push(frame);
      }
      return out;
    }
    setKeyframes(keyframes) {
      const e = keyframeState(this);
      if (arguments.length === 0) throw new TypeError('The method setKeyframes needs 1 argument');
      const frames = processKeyframes(keyframes);
      const timing = timingOf(e);
      e.frames = frames;
      push(e, timing, true);
    }
  }
  const keyframeState = (v) => (isKeyframeEffect(v) ? effectState(v) : illegal());
  tag(KeyframeEffect, 'KeyframeEffect');
  expose('KeyframeEffect', KeyframeEffect);
  const makeEffect = (state) => {
    presetEffect = state;
    return new KeyframeEffect();
  };

  // ---- AnimationPlaybackEvent ----

  const timeOrNull = (v) => (v === undefined || v === null ? null : finite(v, 'the time'));
  class AnimationPlaybackEvent extends win.Event {
    #d;
    constructor(type, init = undefined) {
      const t = eventType(arguments.length, type);
      const base = eventInit(init);
      const currentTime = timeOrNull(member(init, 'currentTime')), timelineTime = timeOrNull(member(init, 'timelineTime'));
      super(t, base);
      this.#d = { __proto__: null, currentTime, timelineTime };
    }
    get currentTime() { return this.#d.currentTime; }
    get timelineTime() { return this.#d.timelineTime; }
  }
  tag(AnimationPlaybackEvent, 'AnimationPlaybackEvent');
  expose('AnimationPlaybackEvent', AnimationPlaybackEvent);

  // ---- Animation ----

  // The objects of the animations by their numbers. An animation that is relevant or that waits is in `held`: its
  // object lives while the animation can change what the page shows or can fire an event.
  const byId = new Map();
  const held = new Map();
  // The animations that left `held` after the last events: an event of the frame can wait for one of them, so
  // the object stays until Rust gave the events.
  const late = new Map();
  // The record of an animation of CSS that `wrapper` makes: the constructor takes it.
  let making = null;
  let isAnimation;
  class Animation extends win.EventTarget {
    #a;
    constructor(effect = null, timeline = undefined) {
      if (making !== null) {
        const m = making;
        making = null;
        super();
        this.#a = m;
        return;
      }
      if (effect !== null && !isEffect(effect)) throw new TypeError('The effect is not an AnimationEffect');
      if (timeline === undefined) timeline = timelineOf(doc);
      else if (timeline !== null && !isTimeline(timeline)) throw new TypeError('The timeline is not an AnimationTimeline');
      const made = $.animNew(timeline === null ? null : originOf(timeline));
      super();
      // `effect`: the object of the effect; `undefined` while no script asked for the effect of an animation of CSS.
      const a = { __proto__: null, handle: made[0], id: made[1], kind: 0, cssName: '', name: '', effect: null, timeline, ready: pendingPromise(), finished: pendingPromise() };
      this.#a = a;
      a.ready.settled = true;
      a.ready.resolve(this);
      byId.set(a.id, new WeakRef(this));
      if (effect !== null) setEffect(this, effect);
    }
    static {
      isAnimation = (v) => isObject(v) && #a in v;
      stateOf = (v) => (isAnimation(v) ? v.#a : illegal());
    }
    get id() { return stateOf(this).name; }
    set id(value) { stateOf(this).name = str(value); }
    get effect() { return effectOf(this); }
    set effect(value) {
      stateOf(this);
      if (value === undefined) value = null;
      if (value !== null && !isEffect(value)) throw new TypeError('The effect is not an AnimationEffect');
      setEffect(this, value);
    }
    get timeline() { return stateOf(this).timeline; }
    set timeline(value) {
      const a = stateOf(this);
      if (value === undefined) value = null;
      if (value !== null && !isTimeline(value)) throw new TypeError('The timeline is not an AnimationTimeline');
      if (value === a.timeline) return;
      a.timeline = value;
      run(this, 'timeline', value === null ? null : originOf(value));
    }
    get startTime() { return read(this)[3]; }
    set startTime(value) { stateOf(this); run(this, 'startTime', timeOrNull(value)); }
    get currentTime() { return read(this)[2]; }
    set currentTime(value) { stateOf(this); run(this, 'currentTime', timeOrNull(value)); }
    get playbackRate() { return read(this)[4]; }
    get overallProgress() {
      const time = read(this)[2], effect = effectOf(this);
      if (time === null || effect === null) return null;
      const end = $.animComputed(timingList(timingOf(effectState(effect))), null)[0];
      if (end === 0) return time < 0 ? 0 : 1;
      return end === Infinity ? 0 : Math.min(Math.max(time / end, 0), 1);
    }
    set playbackRate(value) { stateOf(this); run(this, 'rate', finite(value, 'playbackRate')); }
    get playState() { return PLAY_STATES[read(this)[0]]; }
    get replaceState() { return REPLACE_STATES[read(this)[5]]; }
    get pending() { return read(this)[1]; }
    get ready() { return stateOf(this).ready.promise; }
    get finished() { return stateOf(this).finished.promise; }
    play() { run(this, 'play'); }
    pause() { run(this, 'pause'); }
    finish() { run(this, 'finish', undefined, true); }
    reverse() { run(this, 'reverse'); }
    cancel() {
      const a = stateOf(this);
      if ($.animOp(a.handle, 'cancel') === true) cancelSteps(this);
      settle(this, false);
    }
    updatePlaybackRate(playbackRate) {
      stateOf(this);
      if (arguments.length === 0) throw new TypeError('The method updatePlaybackRate needs 1 argument');
      run(this, 'updateRate', finite(playbackRate, 'playbackRate'));
    }
    persist() { run(this, 'persist'); }
    commitStyles() {
      const error = $.animCommit(stateOf(this).handle);
      if (error !== null) fail(error, 'The animation cannot write the style of its target');
    }
  }
  handlers(Animation.prototype, ['finish', 'cancel', 'remove']);
  tag(Animation, 'Animation');
  expose('Animation', Animation);

  const GONE = [0, false, null, null, 1, 0, false, 0, '', 0];
  // The state of an animation, as `$.animState` gives it.
  const read = (anim) => $.animState(stateOf(anim).handle) ?? GONE;
  const abort = () => new DOMException('The animation was canceled', 'AbortError');
  // Makes the promises and the life of the object of an animation follow its state. With `now`, a finished
  // animation resolves its promise in this call; if not, in a microtask (Web Animations, section 4.4.14).
  settle = (anim, now) => {
    const a = stateOf(anim);
    const s = read(anim);
    if (s[1]) {
      if (a.ready.settled) a.ready = pendingPromise();
    } else if (!a.ready.settled) {
      a.ready.settled = true;
      a.ready.resolve(anim);
    }
    if (s[0] !== 3) {
      if (a.finished.settled) a.finished = pendingPromise();
    } else if (!a.finished.settled) {
      const finish = () => {
        if (a.finished.settled || read(anim)[0] !== 3) return;
        a.finished.settled = true;
        a.finished.resolve(anim);
      };
      if (now) finish();
      else Promise.resolve().then(finish);
    }
    if (s[6] || s[1]) held.set(a.id, anim);
    else if (held.delete(a.id)) late.set(a.id, anim);
    return s;
  };
  // The steps of the promises of "cancel an animation".
  const cancelSteps = (anim) => {
    const a = stateOf(anim);
    if (!a.ready.settled) {
      a.ready.settled = true;
      a.ready.reject(abort());
      a.ready = pendingPromise();
      a.ready.settled = true;
      a.ready.resolve(anim);
    }
    if (!a.finished.settled) {
      a.finished.settled = true;
      a.finished.reject(abort());
    }
    a.finished = pendingPromise();
  };
  // Does an operation of an animation in Rust.
  const run = (anim, name, value, now) => {
    const a = stateOf(anim);
    const r = $.animOp(a.handle, name, value);
    if (typeof r === 'string') {
      if (r === 'TypeError') throw new TypeError('The current time of the animation cannot become null');
      fail(r, `The animation cannot do '${name}' in its state`);
    }
    settle(anim, now === true);
  };
  // The object of the effect of an animation. An animation of CSS gets the object at the first read.
  const effectOf = (anim) => {
    const a = stateOf(anim);
    if (a.effect === undefined) {
      a.effect = $.animTiming(a.handle) === null ? null
        : makeEffect({ __proto__: null, target: $.animTarget(a.handle), pseudo: PARTS[read(anim)[9]] ?? null, composite: COMPOSITES[read(anim)[10]] ?? 'replace', timing: defaultTiming(), frames: null, anim });
    }
    return a.effect;
  };
  const setEffect = (anim, effect) => {
    const a = stateOf(anim);
    const old = effectOf(anim);
    if (old === effect) return;
    if (old !== null) release(effectState(old));
    a.effect = effect;
    if (effect === null) {
      $.animClearEffect(a.handle);
      settle(anim, false);
      return;
    }
    const e = effectState(effect);
    if (attached(e)) {
      // The effect leaves its old animation.
      const previous = e.anim;
      release(e);
      stateOf(previous).effect = null;
      $.animClearEffect(stateOf(previous).handle);
      settle(previous, false);
    }
    e.anim = anim;
    push(e, e.timing, true);
  };

  class CSSAnimation extends Animation {
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get animationName() {
      const a = stateOf(this);
      return a.kind === 1 ? a.cssName : illegal();
    }
  }
  tag(CSSAnimation, 'CSSAnimation');
  expose('CSSAnimation', CSSAnimation);
  class CSSTransition extends Animation {
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      super();
    }
    get transitionProperty() {
      const a = stateOf(this);
      return a.kind === 2 ? a.cssName : illegal();
    }
  }
  tag(CSSTransition, 'CSSTransition');
  expose('CSSTransition', CSSTransition);

  // The object of the animation with a number. An animation that the cascade made gets its object here.
  const wrapper = (id) => {
    const ref = byId.get(id);
    let anim = ref === undefined ? undefined : ref.deref();
    if (anim !== undefined) return anim;
    const handle = $.animAdopt(id);
    if (handle === null) return null;
    const s = $.animState(handle);
    if (s === null) return null;
    making = { __proto__: null, handle, id, kind: s[7], cssName: s[8], name: '', effect: undefined, timeline: timelineOf(doc), ready: pendingPromise(), finished: pendingPromise() };
    anim = s[7] === 1 ? new CSSAnimation(secret) : s[7] === 2 ? new CSSTransition(secret) : new Animation();
    byId.set(id, new WeakRef(anim));
    settle(anim, true);
    return anim;
  };
  const animations = (node, subtree) => {
    const out = [];
    for (const id of $.animList(node, subtree)) {
      const anim = wrapper(id);
      if (anim !== null) out.push(anim);
    }
    return out;
  };

  const elementMethods = {
    animate(keyframes, options = undefined) {
      if (!isObject(this) || $.kind(this) !== 1) illegal();
      if (arguments.length === 0) throw new TypeError('The method animate needs 1 argument');
      const o = readOptions(options, true);
      const effect = makeEffect({ __proto__: null, target: this, pseudo: o.pseudo, composite: o.composite, accumulate: o.accumulate, timing: o.timing, frames: processKeyframes(keyframes), anim: null });
      const anim = o.timeline === undefined ? new Animation(effect) : new Animation(effect, o.timeline);
      stateOf(anim).name = o.id;
      run(anim, 'play');
      return anim;
    },
    getAnimations(options = undefined) {
      if (!isObject(this) || $.kind(this) !== 1) illegal();
      return animations(this, !!member(options, 'subtree'));
    },
  };
  for (const name of ['animate', 'getAnimations']) {
    Object.defineProperty(win.Element.prototype, name, { value: elementMethods[name], writable: true, enumerable: true, configurable: true });
  }
  const rootMethods = {
    getAnimations() {
      if (!isObject(this)) illegal();
      const kind = $.kind(this);
      if (kind === 9) return this === doc ? animations(null, false) : [];
      if (kind !== 11) illegal();
      return animations(this, true);
    },
  };
  Object.defineProperty(win.Document.prototype, 'getAnimations', { value: rootMethods.getAnimations, writable: true, enumerable: true, configurable: true });
  Object.defineProperty(win.ShadowRoot.prototype, 'getAnimations', { value: rootMethods.getAnimations, writable: true, enumerable: true, configurable: true });

  // Rust calls this function in a `pump` after a change of an animation that a script holds. `changed` has the
  // numbers of the animations whose state changed, `events` has the events, and `gone` has the numbers of the
  // animations that Rust dropped. Rust calls it two times: the second call (`last`) has the events.
  hooks.animationsUpdate = (changed, events, gone, last) => {
    const find = (id) => {
      const ref = byId.get(id);
      return ref === undefined ? undefined : ref.deref();
    };
    // The objects stay alive until the end of the call.
    const targets = events.map((e) => find(e[0]));
    for (const id of changed) {
      const anim = find(id);
      if (anim !== undefined) settle(anim, true);
    }
    for (let i = 0; i < events.length; i++) {
      const anim = targets[i];
      if (anim === undefined) continue;
      const [, type, currentTime, timelineTime, scripted] = events[i];
      if (type === 'finish') {
        // A script changed the animation after its end: the animation tells no finish.
        if (read(anim)[0] !== 3) continue;
      } else if (type === 'cancel' && !scripted) {
        cancelSteps(anim);
      }
      dispatch.call(anim, new AnimationPlaybackEvent(type, { __proto__: null, currentTime, timelineTime }));
    }
    for (const id of gone) {
      byId.delete(id);
      held.delete(id);
    }
    if (last) late.clear();
  };
});
