//! The live ranges (`dom/ranges.rs`): the attack tests of an independent review. A random test compares the ranges with
//! a model that has the algorithms of the DOM Standard, section 5.

mod common;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;
use std::time::{Duration, Instant};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

/// The limit of a time. The code of a debug build is many times slower, and a test with GC stress has no limit.
fn limit(seconds: u64) -> Duration {
    if stress() {
        return Duration::MAX;
    }
    Duration::from_secs(seconds * if cfg!(debug_assertions) { 20 } else { 1 })
}

/// The model: a copy of the trees, and the boundary points of the ranges as a node and an offset. Each operation changes
/// the copy and the points as the DOM Standard says, and then it runs on the page.
const MODEL: &str = r#"
var seed = SEED;
var rnd = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return Math.floor(seed / 65536) % n; };
var pick = (l) => l[rnd(l.length)];
var other = document.implementation.createHTMLDocument('');
var host = document.body.appendChild(document.createElement('div'));
var roots = [document.body.appendChild(document.createElement('section')), host.attachShadow({mode: 'open'}), document.createElement('section'), other.body, document.createElement('template').content];
var kids = new Map(), up = new Map(), data = new Map(), fixed = new Set(roots);
var ranges = [], names = new Map();
var label = (n) => { if (n === null) return 'null'; if (!names.has(n)) names.set(n, n.nodeName + names.size); return names.get(n); };
var know = (n) => {
  if (n.nodeType === 3 || n.nodeType === 8) { data.set(n, n.data); return; }
  kids.set(n, [...n.childNodes]);
  for (const c of n.childNodes) { up.set(c, n); know(c); }
};
roots.forEach(know);
var isText = (n) => data.has(n);
var len = (n) => isText(n) ? data.get(n).length : kids.get(n).length;
var index = (n) => kids.get(up.get(n)).indexOf(n);
var rootOf = (n) => { while (up.has(n)) n = up.get(n); return n; };
var inside = (a, n) => { for (; n !== undefined; n = up.get(n)) if (n === a) return true; return false; };
var each = (f) => { for (const r of ranges) for (const p of [r.s, r.e]) f(p); };
var path = (n) => { const out = []; for (; up.has(n); n = up.get(n)) out.unshift(index(n)); return out; };
var before = (a, b) => {
  const x = [...path(a[0]), a[1] - 0.5], y = [...path(b[0]), b[1] - 0.5];
  for (let i = 0; ; i++) { if (i >= x.length || i >= y.length) return false; if (x[i] !== y[i]) return x[i] < y[i]; }
};
// The algorithms of the standard on the model.
var mRemove = (n) => {
  const p = up.get(n), i = index(n);
  each((q) => { if (inside(n, q[0])) { q[0] = p; q[1] = i; } else if (q[0] === p && q[1] > i) q[1]--; });
  kids.get(p).splice(i, 1);
  up.delete(n);
};
var mInsert = (p, n, ref) => {
  if (ref === n) ref = kids.get(p)[index(n) + 1] ?? null;
  const list = n.nodeType === 11 ? [...kids.get(n)] : [n];
  for (const c of list) if (up.has(c)) mRemove(c);
  if (ref !== null) { const i = index(ref); each((q) => { if (q[0] === p && q[1] > i) q[1] += list.length; }); }
  kids.get(p).splice(ref === null ? len(p) : index(ref), 0, ...list);
  for (const c of list) up.set(c, p);
};
var mReplace = (n, at, count, text) => {
  count = Math.min(count, len(n) - at);
  each((q) => {
    if (q[0] !== n || q[1] <= at) return;
    q[1] = q[1] <= at + count ? at : q[1] + text.length - count;
  });
  const old = data.get(n);
  data.set(n, old.slice(0, at) + text + old.slice(at + count));
};
var mSplit = (n, at, rest) => {
  data.set(rest, data.get(n).slice(at));
  const p = up.get(n);
  if (p !== undefined) {
    mInsert(p, rest, kids.get(p)[index(n) + 1] ?? null);
    const i = index(n);
    each((q) => { if (q[0] === n && q[1] > at) { q[0] = rest; q[1] -= at; } else if (q[0] === p && q[1] === i + 1) q[1]++; });
  }
  mReplace(n, at, Infinity, '');
};
var mNormalize = (root) => {
  const texts = [], walk = (n) => { if (isText(n)) { if (n.nodeType === 3) texts.push(n); } else kids.get(n).forEach(walk); };
  walk(root);
  for (const n of texts) {
    if (!up.has(n)) continue;
    if (len(n) === 0) { mRemove(n); continue; }
    const p = up.get(n), run = [];
    for (let i = index(n) + 1; i < len(p) && kids.get(p)[i].nodeType === 3; i++) run.push(kids.get(p)[i]);
    let length = len(n);
    mReplace(n, length, 0, run.map((t) => data.get(t)).join(''));
    run.forEach((t, k) => {
      const i = index(n) + 1 + k;
      each((q) => { if (q[0] === t) { q[0] = n; q[1] += length; } else if (q[0] === p && q[1] === i) { q[0] = n; q[1] = length; } });
      length += len(t);
    });
    run.forEach(mRemove);
  }
};
var mDelete = (r) => {
  const [s, so] = r.s, [e, eo] = r.e;
  if (s === e && so === eo) return;
  if (s === e && isText(s)) { mReplace(s, so, eo - so, ''); return; }
  const gone = [];
  const walk = (n) => {
    const p = up.get(n);
    if (p !== undefined && before(r.s, [p, index(n) + 0.75]) && before([p, index(n) + 0.25], r.e) && before(r.s, [n, 0]) && before([n, len(n)], r.e)) gone.push(n);
    else if (!isText(n)) kids.get(n).forEach(walk);
  };
  walk(rootOf(s));
  let to = [s, so];
  if (!inside(s, e)) {
    let ref = s;
    while (up.has(ref) && !inside(up.get(ref), e)) ref = up.get(ref);
    to = [up.get(ref), index(ref) + 1];
  }
  if (isText(s)) mReplace(s, so, len(s) - so, '');
  gone.forEach(mRemove);
  if (isText(e)) mReplace(e, 0, eo, '');
  r.s = [...to]; r.e = [...to];
};
var show = (p) => label(p[0]) + ':' + p[1];
var check = (what) => {
  for (const [n, list] of kids) {
    const real = [...n.childNodes];
    if (real.length !== list.length || real.some((c, i) => c !== list[i])) throw new Error(`${what}: ${label(n)} has ${real.map(label)}, not ${list.map(label)}`);
  }
  for (const n of movable()) if (n.parentNode !== (up.get(n) ?? null)) throw new Error(`${what}: the parent of ${label(n)} is ${label(n.parentNode)}, not ${label(up.get(n) ?? null)}`);
  for (const [n, text] of data) if (n.data !== text) throw new Error(`${what}: the text of ${label(n)} is ${n.data}, not ${text}`);
  ranges.forEach((r, i) => {
    const real = show([r.real.startContainer, r.real.startOffset]) + ' ' + show([r.real.endContainer, r.real.endOffset]);
    const model = show(r.s) + ' ' + show(r.e);
    if (real !== model) throw new Error(`${what}: range ${i} is ${real}, not ${model}`);
  });
};
var all = () => [...kids.keys(), ...data.keys()];
var parents = () => [...kids.keys()].filter((n) => n.nodeType !== 9);
var texts = () => [...data.keys()];
var movable = () => all().filter((n) => !fixed.has(n));
var make = () => {
  const n = [() => document.createElement('b'), () => document.createTextNode('abcdef'.slice(rnd(6))), () => document.createComment('note'), () => document.createTextNode(''), () => other.createElement('i')][rnd(5)]();
  know(n);
  return n;
};
var place = () => { const n = pick(all()); return [n, rnd(len(n) + 1)]; };
var fresh = () => {
  const r = { real: new Range(), s: [document, 0], e: [document, 0] };
  const a = place(), b = place();
  r.real.setStart(...a); r.s = [...a]; r.e = [...a];
  if (rootOf(a[0]) === rootOf(b[0]) && !before(b, a)) { r.real.setEnd(...b); r.e = [...b]; }
  return r;
};
var OPS = {
  insert() { const p = pick(parents()), n = rnd(2) ? pick(movable()) ?? make() : make(); if (inside(n, p)) return; const ref = rnd(2) ? null : pick(kids.get(p)) ?? null; mInsert(p, n, ref); p.insertBefore(n, ref); },
  remove() { const n = pick(movable()); if (!n || !up.has(n)) return; mRemove(n); n.remove(); },
  replaceChild() { const p = pick(parents()), old = pick(kids.get(p)), n = make(); if (!old) return; const ref = kids.get(p)[index(old) + 1] ?? null; mRemove(old); mInsert(p, n, ref); p.replaceChild(n, old); },
  replaceChildren() { if (rnd(4)) return; const p = pick(parents()), n = make(); [...kids.get(p)].forEach(mRemove); mInsert(p, n, null); p.replaceChildren(n); },
  fragment() { const p = pick(parents()), f = document.createDocumentFragment(); for (let i = 0; i < 3; i++) f.append(make()); know(f); const ref = pick(kids.get(p)) ?? null; mInsert(p, f, ref); p.insertBefore(f, ref); kids.delete(f); },
  html() { if (rnd(3)) return; const p = pick(parents().filter((n) => n.nodeType === 1 && n.localName !== 'template')); [...kids.get(p)].forEach(mRemove); p.innerHTML = 'one<b>two</b><!--three-->'; know(p); },
  content() { if (rnd(3)) return; const p = pick(parents()); [...kids.get(p)].forEach(mRemove); p.textContent = 'text'; know(p); },
  adopt() { const n = pick(movable()); if (!n) return; if (up.has(n)) mRemove(n); pick([document, other]).adoptNode(n); },
  split() { const n = pick(texts().filter((t) => t.nodeType === 3)); if (!n) return; const at = rnd(len(n) + 1), rest = n.splitText(at); mSplit(n, at, rest); },
  normalize() { const p = pick(parents()); mNormalize(p); p.normalize(); },
  replaceData() { const n = pick(texts()); if (!n) return; const at = rnd(len(n) + 1), count = rnd(4), text = 'XYZ'.slice(rnd(4)); mReplace(n, at, count, text); n.replaceData(at, count, text); },
  appendData() { const n = pick(texts()); if (!n) return; mReplace(n, len(n), 0, 'more'); n.appendData('more'); },
  setData() { const n = pick(texts()); if (!n) return; mReplace(n, 0, len(n), 'new'); if (rnd(2)) n.data = 'new'; else n.nodeValue = 'new'; },
  range() { if (ranges.length < 12) ranges.push(fresh()); else ranges[rnd(12)] = fresh(); },
  deleteContents() { const r = pick(ranges); if (!r) return; mDelete(r); r.real.deleteContents(); },
  extract() { const r = pick(ranges); if (!r) return; mDelete(r); know(r.real.extractContents()); },
  surround() {
    const r = pick(ranges), n = document.createElement('u'), outer = (m) => (isText(m) ? up.get(m) : m);
    if (!r || r.s[0].nodeType === 8 || !outer(r.s[0]) || outer(r.s[0]) !== outer(r.e[0])) return;
    mDelete(r);
    r.real.surroundContents(n);
    kids.set(n, []);
    const [s, so] = r.s;
    let ref = isText(s) ? n.nextSibling : kids.get(s)[so] ?? null;
    const p = outer(s);
    if (isText(s)) mSplit(s, so, ref);
    mInsert(p, n, ref);
    know(n);
    r.s = [p, index(n)]; r.e = [p, index(n) + 1];
  },
  insertNode() {
    const r = pick(ranges), n = make();
    if (!r || r.s[0].nodeType === 8) return;
    const [s, so] = r.s;
    if (isText(s) && !up.has(s)) return;
    let ref = isText(s) ? s : kids.get(s)[so] ?? null;
    const p = ref === null ? s : up.get(ref);
    r.real.insertNode(n);
    if (isText(s)) { ref = n.nextSibling; mSplit(s, so, ref); }
    const at = (ref === null ? len(p) : index(ref)) + 1;
    mInsert(p, n, ref);
    if (r.s[0] === r.e[0] && r.s[1] === r.e[1]) r.e = [p, at];
  },
};
var run = (count) => {
  for (let i = 0; i < count; i++) {
    const op = pick(Object.keys(OPS));
    try { OPS[op](); } catch (e) { throw new Error(`${i} ${op}: ${e}`); }
    check(SEED + '/' + i + ' ' + op);
    // The trees must stay small.
    if (kids.size + data.size > 120) for (const n of movable()) if (!up.has(n) && !ranges.some((r) => inside(n, r.s[0]))) { const drop = (m) => { (kids.get(m) ?? []).forEach((c) => { up.delete(c); drop(c); }); kids.delete(m); data.delete(m); }; drop(n); }
  }
  return 'ok';
};
run(COUNT)
"#;

fn model(seeds: std::ops::Range<u32>, count: u32) {
    for seed in seeds {
        let mut h = harness("<!DOCTYPE html><body></body>");
        let js = MODEL.replace("SEED", &seed.to_string()).replace("COUNT", &count.to_string());
        assert_eq!(h.page.eval(&js).unwrap_or_else(|e| panic!("seed {seed}: {e}")), "ok");
    }
}

/// `GLORIA_RANGES_SEEDS` sets the number of seeds.
#[test]
fn the_ranges_follow_the_model_of_the_standard() {
    let seeds = std::env::var("GLORIA_RANGES_SEEDS").ok().and_then(|s| s.parse().ok());
    if stress() {
        return model(1..seeds.unwrap_or(1) + 1, 60);
    }
    model(1..seeds.unwrap_or(if cfg!(debug_assertions) { 4 } else { 30 }) + 1, 300);
}

/// A page at `http://a.test/` with a frame of `http://b.test`.
fn framed() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><p id=p>text</p><iframe src='{B}/frame'></iframe>")));
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html("<!doctype html><p id=p>text</p>"));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    h
}

/// Each change of the page read the ranges of all documents: a frame took the steps of the tasks of the page.
#[test]
fn the_ranges_of_a_frame_do_not_take_the_steps_of_the_page() {
    let count = if stress() { 100 } else { 20_000 };
    let mut h = framed();
    h.page.eval_in_frame(0, &format!("var keep = []; for (let i = 0; i < {count}; i++) {{ const r = new Range(); r.setStart(p.firstChild, 1); keep.push(r); }} 0")).unwrap();
    h.page.set_step_budget(1_000_000);
    let own = "var r = new Range(); r.setStart(p, 0); r.setEnd(p, 1); for (let i = 0; i < 1000; i++) { p.textContent = 'text ' + i; p.append('x'); p.lastChild.remove(); } p.append('more'); r.endOffset + ' ' + p.textContent";
    assert_eq!(eval(&mut h, own), "0 text 999more");
}

/// The time that a loop of a script takes until its 20 million steps end. The interpreter alone needs less than 0.2 seconds.
fn drain(body: &str, setup: &str, each: &str) -> Duration {
    let mut h = harness(&format!("<!DOCTYPE html><body>{body}</body>"));
    eval(&mut h, &format!("{setup}; 0"));
    h.page.set_step_budget(if cfg!(debug_assertions) { 2_000_000 } else { 20_000_000 });
    let start = Instant::now();
    let out = h.page.eval(&format!("for (;;) {{ {each} }}"));
    assert_eq!(out.unwrap_err().to_string(), "the task stopped", "{each}");
    start.elapsed()
}

/// The work of a change for many ranges counts as steps.
#[test]
fn many_ranges_and_many_changes() {
    if stress() {
        return;
    }
    for each in [
        "b.textContent = 'x'",
        "b.innerHTML = '<i>x</i>'",
        "b.replaceChildren('x')",
        "b.append('x'); b.firstChild.remove()",
        "b.firstChild.data = 'y' + n++",
        "b.firstChild.appendData('y')",
        "b.outerHTML = '<b id=b>x</b>'; b = document.getElementById('b')",
        "other.adoptNode(b.firstChild); b.append('x')",
        "b.innerText = 'x'",
        "b.setHTMLUnsafe('x')",
        "getSelection().selectAllChildren(b); document.execCommand('insertText', false, 'xx')",
        "var r = keep[0]; r.selectNodeContents(b); r.deleteContents(); b.append('x')",
        "b.append('x'); b.normalize()",
        "t.value = 'x' + n++",
        "o.text = 'x' + n++",
        "document.title = 'x' + n++",
        "T.deleteRow(0); T.insertRow(0)",
    ] {
        let body = "<div contenteditable><b id=b>x</b></div><textarea id=t></textarea><select><option id=o></option></select><table id=T><tr></tr></table>";
        let setup = "var n = 0, b = document.getElementById('b'), other = document.implementation.createHTMLDocument(''), keep = []; for (let i = 0; i < 50000; i++) keep.push(new Range())";
        let t = drain(body, setup, each);
        assert!(t < limit(6), "{each}: {t:?}");
    }
    // The walk from each range to the root of its tree, and the search for the index of a child.
    let deep = "var d = document.createElement('p'), n = d; for (let i = 0; i < 20000; i++) { n.append(document.createElement('b')); n = n.lastChild; } var keep = []; for (let i = 0; i < 1000; i++) { const r = new Range(); r.setStart(n, 0); keep.push(r); n = n.parentNode; } var b = document.body.appendChild(document.createElement('b'))";
    let wide = "var p = document.createElement('p'), r = new Range(); for (let i = 0; i < 20000; i++) p.append(document.createElement('b'))";
    for (setup, each) in [(deep, "b.innerHTML = '<i>x</i>'"), (deep, "var x = document.createElement('p'); x.innerHTML = '<i><b>x</b></i>'; x.firstChild.remove()"), (wide, "r.setStart(p, 19000)")] {
        let t = drain("", setup, each);
        assert!(t < limit(10), "{each}: {t:?}");
    }
}

/// The list of a document drops the entries of the ranges that went away and of the ranges that moved.
#[test]
fn the_memory_of_ranges() {
    if stress() {
        return;
    }
    let mut h = harness("<!DOCTYPE html><p id=p>text</p>");
    let code = "var other = document.implementation.createHTMLDocument(''), r = new Range(); for (let i = 0; i < 300000; i++) { r.setStart(other, 0); r.setStart(p.firstChild, 2); } p.firstChild.insertData(0, 'ab'); r.startOffset";
    assert_eq!(eval(&mut h, code), "4");
    h.page.gc();
    let held = h.page.heap_memory().bytes;
    eval(&mut h, "for (let i = 0; i < 300000; i++) { r.setStart(other, 0); r.setStart(p.firstChild, 2); } 0");
    h.page.gc();
    assert!(h.page.heap_memory().bytes < held + 1_000_000, "{held} {}", h.page.heap_memory().bytes);
}

/// A range whose document goes away, and a range whose nodes go to other documents.
#[test]
fn a_range_after_its_document() {
    let mut h = harness("<!DOCTYPE html><p id=p>text</p><iframe></iframe>");
    let code = "var f = document.querySelector('iframe'), d = f.contentDocument; d.body.innerHTML = '<b>one</b>two'; var r = d.createRange(); r.setStart(d.body.firstChild.firstChild, 1); r.setEnd(d.body, 2); var text = d.body.firstChild; f.remove(); r.toString()";
    assert_eq!(eval(&mut h, code), "netwo");
    h.settle();
    h.page.gc();
    assert_eq!(eval(&mut h, "d = null; f = null; r.startContainer.data + r.startOffset + r.endContainer.localName + r.endOffset"), "one1body2");
    // The element with one end leaves the tree of the dead document: the range stays in that tree.
    assert_eq!(eval(&mut h, "p.append(text); r.startContainer.localName + r.startOffset + r.endOffset"), "body01");
    // A tree with both ends goes from document to document. Each change moves the range one time.
    let code = "text.remove(); r.selectNodeContents(text.firstChild); var other = document.implementation.createHTMLDocument('');
      for (const d of [other, document, other, document, document]) d.adoptNode(text); text.firstChild.insertData(0, 'ab'); text.firstChild.deleteData(0, 1); [r.startOffset, r.endOffset, r.toString()].join()";
    assert_eq!(eval(&mut h, code), "0,4,bone");
    let code = "var t = document.createElement('template'); t.innerHTML = '<i>abc</i>'; r.setStart(t.content.firstChild.firstChild, 1); r.setEnd(t.content.firstChild.firstChild, 2); p.append(t); other.adoptNode(t); t.content.firstChild.firstChild.insertData(0, 'xy'); [r.startOffset, r.endOffset].join()";
    assert_eq!(eval(&mut h, code), "3,4");
}

/// The other ways that change a text and a tree: the editing commands, undo, and drag and drop move the ranges too, and each
/// range stays valid.
#[test]
fn the_ranges_after_editing_commands() {
    let mut h = harness("<!DOCTYPE html><div id=e contenteditable><p>one <b>two</b> three</p><p>four</p></div>");
    let code = "e.focus(); var ranges = []; const w = document.createTreeWalker(e, 5); for (let n = e; n; n = w.nextNode()) for (let i = 0; i <= (n.length ?? n.childNodes.length); i++) { const r = new Range(); r.setStart(n, i); r.setEnd(e, e.childNodes.length); ranges.push(r); }
      var check = (what) => ranges.forEach((r) => { for (const [n, at] of [[r.startContainer, r.startOffset], [r.endContainer, r.endOffset]]) if (at > (n.length ?? n.childNodes.length)) throw new Error(what + ' ' + n.nodeName + at); if (r.startContainer.getRootNode() !== r.endContainer.getRootNode() || r.comparePoint(r.endContainer, r.endOffset) !== 0) throw new Error(what + ' order'); });
      var names = [['bold'], ['insertText', 'xy'], ['delete'], ['insertParagraph'], ['formatBlock', 'h1'], ['insertOrderedList'], ['indent'], ['justifyCenter'], ['createLink', 'x'], ['unlink'], ['insertHTML', '<i>q</i>w'], ['removeFormat'], ['undo'], ['undo'], ['redo'], ['undo'], ['undo'], ['undo'], ['redo'], ['selectAll'], ['delete'], ['undo']];
      for (let at = 0; at < 30; at++) for (const [name, value] of names) { const l = []; const w = document.createTreeWalker(e, 4); while (w.nextNode()) l.push(w.currentNode); const n = l[at % l.length]; if (n && name !== 'undo' && name !== 'redo') getSelection().setBaseAndExtent(n, at % (n.length + 1), l[(at * 7) % l.length], 0); const before = e.innerHTML; try { document.execCommand(name, false, value); } catch (x) { throw new Error(at + ' ' + name + ' ' + x + ' ' + before); } check(at + ' ' + name); } 'ok'";
    assert_eq!(eval(&mut h, code), "ok");
}
