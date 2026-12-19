//! The incremental update gives the same result as an update from nothing.
//!
//! Each test loads a page, makes random changes, and calls `Page::check_incremental` after the changes. The
//! check computes the styles, the layout, and the display list again from nothing and compares them with the
//! state of the page.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::input::parse_key;
use gloria::page::{InputEvent, PointerButton};

/// A xorshift generator: the test gives the same changes in each run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
}

/// The script that makes one change of the tree. `op` selects the change; `a`, `b`, and `c` select the elements
/// and the values. A click on a link or a submission does not navigate.
const MUTATE: &str = r#"
if (!window.__ready) {
    window.__ready = true;
    document.addEventListener('click', function (e) {
        for (var n = e.target; n; n = n.parentNode) {
            if (n.tagName === 'A' || n.tagName === 'AREA') e.preventDefault();
        }
    });
    document.addEventListener('submit', function (e) { e.preventDefault(); });
    var classes = ['a', 'b', 'on', 'hl'], ids = ['x', 'y'];
    var all = document.querySelectorAll('*');
    for (var i = 0; i < all.length; i++) {
        var cs = (all[i].getAttribute('class') || '').split(/\s+/);
        for (var j = 0; j < cs.length; j++) if (cs[j] && classes.indexOf(cs[j]) < 0) classes.push(cs[j]);
        var id = all[i].getAttribute('id');
        if (id && ids.indexOf(id) < 0) ids.push(id);
    }
    window.__classes = classes;
    window.__ids = ids;
}
(function (op, a, b, c) {
    var pick = function (list, n) { return list[n % list.length]; };
    var all = document.body ? document.body.querySelectorAll('*') : [];
    if (!all.length) { if (document.body) document.body.appendChild(document.createElement('div')); return; }
    var e = pick(all, a), f = pick(all, b);
    var attrs = ['hidden', 'disabled', 'open', 'checked', 'title', 'data-x', 'href', 'type', 'value', 'placeholder', 'colspan',
        'width', 'align', 'selected', 'readonly', 'required', 'start', 'lang', 'size', 'border', 'bgcolor'];
    var values = ['', '1', '3', 'x', 'checkbox', 'text', 'radio', 'center', '80'];
    var styles = ['', 'color:red', 'display:none', 'font-size:30px', 'background:blue', 'width:50px', 'float:left',
        'position:absolute', 'opacity:.5', 'visibility:hidden', 'transition:color 1s;color:green', 'text-decoration:underline',
        'border:2px solid', 'margin-left:10px', 'counter-increment:c 2', 'display:block', 'display:inline', 'display:list-item',
        'transition:width 1s;width:120px', 'outline:2px solid red', 'transform:rotate(10deg)', 'line-height:40px',
        'z-index:2;position:relative', 'display:flex', 'text-shadow:1px 1px red', 'letter-spacing:2px', 'cursor:pointer'];
    var names = ['div', 'span', 'p', 'li', 'input', 'a', 'b', 'label', 'textarea', 'button'];
    switch (op) {
    case 0: e.setAttribute('class', pick(window.__classes, c) + (c % 3 ? '' : ' ' + pick(window.__classes, c >> 4))); break;
    case 1: e.removeAttribute('class'); break;
    case 2: if (c % 4) e.setAttribute('id', pick(window.__ids, c)); else e.removeAttribute('id'); break;
    case 3: if (c % 3) e.setAttribute(pick(attrs, c), pick(values, c >> 5)); else e.removeAttribute(pick(attrs, c >> 2)); break;
    case 4: e.setAttribute('style', pick(styles, c)); break;
    case 5:
        if (e.contains(f)) break;
        if (c % 2) f.parentNode.insertBefore(e, f); else f.appendChild(e);
        break;
    case 6: if (e.querySelectorAll('*').length < 4) e.parentNode.removeChild(e); else e.setAttribute('class', pick(window.__classes, c)); break;
    case 7:
        var n = document.createElement(pick(names, c));
        n.setAttribute('class', pick(window.__classes, c >> 3));
        if (c % 2) n.appendChild(document.createTextNode('new ' + c % 7));
        if (c % 5 < 2) f.parentNode.insertBefore(n, f); else f.appendChild(n);
        break;
    case 8:
        var texts = [];
        for (var k = e.firstChild; k; k = k.nextSibling) if (k.nodeType === 3) texts.push(k);
        if (texts.length) pick(texts, c).data = pick(['', 'x', 'some words here', '  '], c >> 3);
        else if (!e.firstChild) e.appendChild(document.createTextNode('text'));
        else e.insertBefore(document.createTextNode('t'), e.firstChild);
        break;
    case 9: document.documentElement.setAttribute('style', pick(['', 'font-size:20px', 'font-size:12px', 'color:navy'], c)); break;
    case 10: if (e.querySelectorAll('*').length < 8) f.parentNode.insertBefore(e.cloneNode(true), f); break;
    case 11:
        // The value of a `progress` or of a `meter` element is a number, and a script cannot set the value of a file control.
        try { if (c % 2) e.value = pick(['', 'abc'], c >> 1); else e.checked = !e.checked; } catch (error) { if (!(error instanceof TypeError) && error.name !== 'InvalidStateError') throw error; }
        break;
    case 12:
        var spaces = ['urn:x', 'http://www.w3.org/1999/xlink'];
        if (c % 3) e.setAttributeNS(pick(spaces, c), pick(['x:', 'xlink:'], c) + pick(attrs, c >> 2), pick(values, c >> 5));
        else e.removeAttributeNS(pick(spaces, c >> 1), pick(attrs, c >> 2));
        break;
    case 13:
        var frames = pick([{ opacity: [0.2, 1] }, { width: ['10px', '200px'] }, { color: ['red', 'blue'] }, { transform: ['none', 'rotate(40deg)'] },
            [{ marginLeft: '5px', composite: 'add' }, { marginLeft: '40px' }], { fontSize: ['10px', '30px'], backgroundColor: 'green' },
            { visibility: ['hidden', 'visible'] }, { display: ['none', 'block'], height: '30px' }], c);
        e.animate(frames, { duration: pick([50, 300, 3000], c >> 3), fill: pick(['none', 'both', 'forwards'], c >> 5), delay: pick([0, 100], c >> 7),
            iterations: pick([1, 2.5], c >> 8), direction: pick(['normal', 'alternate'], c >> 9), composite: pick(['replace', 'add', 'accumulate'], c >> 6) });
        break;
    case 14:
        var list = document.getAnimations();
        if (!list.length) break;
        var m = pick(list, b);
        try {
            switch (c % 9) {
            case 0: m.cancel(); break;
            case 1: m.pause(); break;
            case 2: m.play(); break;
            case 3: m.reverse(); break;
            case 4: m.currentTime = c % 400; break;
            case 5: m.finish(); break;
            case 6: m.effect.target = f; break;
            case 7: m.effect.updateTiming({ duration: 200, fill: 'both' }); break;
            case 8: m.commitStyles(); m.effect.setKeyframes({ paddingLeft: ['0px', '20px'], color: 'green' }); break;
            }
        } catch (error) {
            if (error.name !== 'InvalidStateError') throw error;
        }
        break;
    case 15:
        document.body.setAttribute('style', pick(['', 'color:green', 'height:50%', 'margin:0', 'display:flex', 'float:left', 'color:navy;padding:5px',
            'position:absolute', 'overflow:auto', 'min-height:200px', 'writing-mode:vertical-rl'], c));
        break;
    case 16:
        // The focus moves to an element that can have it, or goes away.
        var focusable = document.querySelectorAll('input, button, textarea, a[href], [tabindex]');
        if (focusable.length && c % 5) pick(focusable, a).focus(); else if (document.activeElement) document.activeElement.blur();
        break;
    case 17:
        // A change of the tree around the element with the focus.
        var active = document.activeElement;
        if (!active || active === document.body || !active.parentNode) break;
        var up = active;
        for (var u = c % 3; u > 0 && up.parentNode && up.parentNode !== document.body; u--) up = up.parentNode;
        switch (c % 5) {
        case 0: up.parentNode.removeChild(up); if ((c & 8) && !up.contains(f)) f.appendChild(up); break;
        case 1: up.parentNode.insertBefore(document.createElement(pick(names, c >> 3)), up); break;
        case 2: up.appendChild(document.createElement('i')); break;
        case 3: if (up.nextSibling) up.parentNode.removeChild(up.nextSibling); else if (up.previousSibling) up.parentNode.removeChild(up.previousSibling); break;
        case 4: if (!up.contains(f)) f.appendChild(up); break;
        }
        break;
    case 18:
        // An element around `e` gets `display: none`, and a script reads the styles of `e` and of a descendant. The
        // page computes these styles on demand. Without animations, they are the styles that the cascade gives the
        // two elements when the element around them shows again.
        var up = e;
        for (var v = c % 3; v > 0 && up.parentNode && up.parentNode !== document.body; v--) up = up.parentNode;
        var inner = e.querySelector('*') || e, old = up.getAttribute('style');
        var read = function () {
            return [e, inner].map(function (n) { var cs = getComputedStyle(n); return [cs.color, cs.fontSize, cs.fontWeight, cs.fontStyle, cs.visibility, cs.lineHeight].join(); }).join('|');
        };
        up.style.setProperty('display', 'none', 'important');
        var hidden = read(), quiet = !document.getAnimations().length;
        if (c % 4 === 0) break;
        if (old === null) up.removeAttribute('style'); else up.setAttribute('style', old);
        var shown = read();
        if (quiet && !document.getAnimations().length && hidden !== shown) throw new Error('hidden ' + hidden + ', shown ' + shown);
        break;
    case 19:
        // The form owner of a control.
        if (c % 3) e.setAttribute('form', pick(window.__ids, c)); else e.removeAttribute('form');
        break;
    case 20:
        // Four changes of the tree in one update: a change can move or remove the nodes next to an earlier one.
        for (var r = 0; r < 4; r++) {
            var nodes = document.body.querySelectorAll('*');
            if (!nodes.length) break;
            var x = pick(nodes, a + r * 7), y = pick(nodes, b + r * 13), k = (c >> (2 * r)) & 3;
            if (k === 0 && !x.contains(y)) y.parentNode.insertBefore(x, y);
            else if (k === 1 && x.querySelectorAll('*').length < 4) x.parentNode.removeChild(x);
            else if (k === 2) y.parentNode.insertBefore(document.createElement(pick(names, c + r)), y.nextSibling);
            else if (!x.contains(y)) y.parentNode.insertBefore(x, y.nextSibling);
        }
        break;
    }
})"#;

impl Harness {
    fn check(&mut self, what: &str) {
        if let Err(e) = self.page.check_incremental() {
            panic!("after {what}: {e}");
        }
    }

    /// Makes `count` random changes. The check runs after each change for an even seed, and after each third
    /// change for an odd seed: then a change starts from a state that an incremental update made.
    fn mutate(&mut self, name: &str, seed: u64, count: usize) {
        // A change of a class is the most frequent change.
        self.mutate_with(name, seed, count, MUTATE, &[0, 0, 0, 0, 0, 0, 1, 2, 3, 3, 4, 4, 5, 6, 7, 7, 8, 9, 10, 11, 18]);
    }

    /// The same, with the script that makes a change and the list of its changes. A change that is in the list
    /// more than one time is more frequent.
    fn mutate_with(&mut self, name: &str, seed: u64, count: usize, script: &str, ops: &[u32]) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        self.settle();
        self.check(&format!("the load of {name}"));
        for i in 0..count {
            let what = match rng.below(20) {
                0..=1 => {
                    let (x, y) = (rng.below(400) as f32, rng.below(300) as f32);
                    self.page.handle_event(InputEvent::PointerMove { x, y });
                    format!("a pointer move to {x},{y}")
                }
                2 => {
                    let (x, y) = (rng.below(400) as f32, rng.below(300) as f32);
                    self.page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
                    self.page.pump();
                    self.page.handle_event(InputEvent::PointerUp { x, y, button: PointerButton::Primary });
                    format!("a click at {x},{y}")
                }
                3 => {
                    let (key, modifiers) = parse_key("Tab").unwrap();
                    self.page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers });
                    self.page.handle_event(InputEvent::KeyUp { key, modifiers });
                    "the key Tab".to_string()
                }
                5 => {
                    // A key press in a text control (`Core::relayout_controls`).
                    let n = rng.below(1000);
                    if let Err(e) = self.page.eval(&format!("(function (l) {{ if (l.length) l[{n} % l.length].focus(); }})(document.querySelectorAll('input, textarea'))")) {
                        panic!("{name}: the focus failed: {e}");
                    }
                    let text = ["a", " more words", "\u{4e2d}", "\n", "\u{5d0}"][rng.below(5) as usize];
                    self.page.handle_event(InputEvent::Text(text.to_string()));
                    format!("the text {text:?} in a text control {n}")
                }
                4 => {
                    let ms = [16.0, 100.0, 450.0, 2000.0][rng.below(4) as usize];
                    self.clock.advance(ms);
                    format!("{ms} ms")
                }
                _ => {
                    let op = ops[rng.below(ops.len() as u64) as usize];
                    let call = format!("({op}, {}, {}, {})", rng.below(1000), rng.below(1000), rng.below(1000));
                    if let Err(e) = self.page.eval(&format!("{script}{call}")) {
                        panic!("{name}: the change {call} failed: {e}");
                    }
                    format!("the change {call}")
                }
            };
            self.settle();
            if seed % 2 == 0 || i % 3 == 2 {
                self.check(&format!("{what} (change {i} of {name}, seed {seed})"));
            }
        }
        self.check(&format!("the last change of {name}, seed {seed}"));
    }
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css",
        Some("png") => "image/png",
        _ => "text/plain",
    }
}

/// Loads each HTML file of a directory through the network of the test and makes random changes.
fn files(dir: &str, count: usize) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    for (seed, name) in names.iter().filter(|n| n.ends_with(".html")).enumerate() {
        for round in 0..rounds() {
            let mut h = empty();
            for file in &names {
                let body = std::fs::read(dir.join(file)).unwrap();
                h.net.respond("GET", &format!("{ORIGIN}/{file}"), ScriptedResponse::new(200, content_type(file), &body));
            }
            h.page.navigate(&format!("{ORIGIN}/{name}"));
            h.mutate(name, (seed + 1 + round * 1000) as u64, count);
        }
    }
}

/// The number of runs of each page. `GLORIA_INCREMENTAL_ROUNDS` gives a larger number for a longer search.
fn rounds() -> usize {
    std::env::var("GLORIA_INCREMENTAL_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(1)
}

#[test]
fn reference_pages() {
    files("../gloria-ref/pages", 14);
}

#[test]
fn layout_pages() {
    files("tests/pages", 8);
}

/// Small pages. Each page has selectors of one kind.
const CASES: &[(&str, &str)] = &[
    (
        "sibling combinators",
        "<style>.a + p { color: red } .on ~ div { margin-left: 20px } .b + .b > span { font-weight: bold } p + p + p { background: yellow }</style>
         <div><p class=a>one</p><p>two</p><p class=b>three <span>s</span></p><p class=b>four <span>s</span></p><div>five</div><div class=on>six</div><div>seven</div></div>",
    ),
    (
        "runs of sibling combinators",
        "<style>.a + .b + p { color: red } .on ~ .hl i { margin-left: 3px } li + li > b { font-weight: bold } :is(.a ~ .b) span { color: blue }
         li:not(.on + li) { padding-left: 2px } .a { & + * u { color: green } } li:first-child + li ~ .b { color: teal } h2 ~ * p:nth-child(2) { color: navy }
         .b + ::before { content: '+' } p ~ p::after { content: '~' } .hl + * + * + .a { text-decoration: underline }</style>
         <ul><li class=a>1 <b>b</b></li><li class=b>2 <i>i</i> <span>s</span></li><li>3 <u>u</u></li><li class=on>4</li><li class=hl>5 <i>i</i></li><li class=b>6 <b>b</b></li></ul>
         <div><h2>t</h2><section><p>a</p><p>b</p></section><p class=a>c</p><p class=b>d</p><p>e</p><span class=hl>f</span><b>g</b><i>h</i><p class=a>i</p></div>",
    ),
    (
        "structural pseudo-classes",
        "<style>li:nth-child(2n) { color: red } li:first-child { font-size: 30px } li:last-child a { text-decoration: underline }
         p:only-child { border: 1px solid } span:nth-last-of-type(2) { background: lime } div:empty { height: 10px; background: blue }
         li:nth-child(3) ~ li { margin-left: 10px } b:first-of-type { color: green }</style>
         <ul><li>1</li><li>2 <a href=#>x</a></li><li>3</li><li>4 <a href=#>y</a></li></ul>
         <div><p>only</p></div><div></div><div><span>a</span><b>b</b><span>c</span><b>d</b><span>e</span></div>",
    ),
    (
        "negation and attribute selectors",
        "<style>p:not(.a) { color: red } [data-x] { background: yellow } [title=x] span { font-size: 30px } input:not([type=checkbox]) { width: 50px }
         a[href] { color: green } :is(.a, .b) > i { margin: 4px } :where(#x) + p { padding: 3px } [lang|=en] { border: 1px solid } [class~=on] b { color: blue }</style>
         <p class=a>one <i>i</i></p><p id=x title=x>two <span>s</span></p><p data-x=1 class=b>three <i>i</i> <b>b</b></p><input><input type=checkbox><a>link</a>",
    ),
    (
        "hover, focus, and focus-within",
        "<style>div:hover > p { color: red } div:hover { background: #eee } p:hover span { font-size: 30px } form:focus-within { border: 3px solid }
         input:focus { width: 200px } input:focus + label { color: green } a:active { color: red } button:focus-visible { outline: 3px solid blue }</style>
         <div style='height:60px'><p>one <span>s</span></p><p>two <a href=#>a</a></p></div>
         <form><input id=x><label>label</label><button>go</button></form><div><input><label>l</label></div>",
    ),
    (
        "checked and form states",
        "<style>input:checked + label { color: red; font-size: 30px } input:disabled { width: 30px } :enabled + span { color: green } input:required { border: 3px solid red }
         input:placeholder-shown { background: yellow } option:checked { color: blue } fieldset:disabled input + b { color: red } :read-only { padding: 1px } :default + i { margin: 3px }</style>
         <input type=checkbox id=x><label>one</label><input type=radio name=r checked><label>two</label><input type=radio name=r><label>three</label><i>i</i>
         <input placeholder=p><span>s</span><fieldset><legend><input><b>b</b></legend><input><b>b</b></fieldset><select><option>1<option selected>2</select><textarea placeholder=t></textarea>",
    ),
    (
        "validity",
        "<style>:invalid { color: red } :valid + b { margin: 3px } form:invalid b { font-size: 20px } :in-range { padding: 2px } :out-of-range + i { width: 9px }
         fieldset:valid { border: 2px solid } input:invalid ~ span { color: green }</style>
         <form id=f><fieldset><input required><b>b</b><input type=number min=1 max=3 value=5><i>i</i></fieldset><input type=radio name=r required><input type=radio name=r>
         <select required><option value=''>none<option>one</select><textarea required></textarea><input pattern='a+' value=b><span>s</span></form><input form=f required><b>b</b>",
    ),
    (
        "has",
        "<style>div:has(.a) { color: red } p:has(+ p) { background: yellow } li:has(input:checked) { font-weight: bold }</style>
         <div><p>one</p><p class=a>two</p></div><div><p>three</p></div><ul><li><input type=checkbox>x</li><li class=b>y</li></ul>",
    ),
    (
        "has with each relation",
        "<style>div:has(> .a) { color: red } section:has(.b span) { margin-left: 3px } p:has(+ .on) { background: yellow } li:has(~ .hl) { font-weight: bold }
         h2:has(+ div .a) { padding-left: 2px } .on:has(.b) p { color: blue } .hl:has(+ p) + * { border: 1px solid } div:has(.a > b) ~ p { letter-spacing: 2px }
         :not(:has(.a)) > span { text-decoration: underline } h2:has(~ section > .on) ~ ul li { color: green } .b:has(.hl) { & span { color: maroon } }
         @scope (.on:has(.a)) { p { color: purple } }</style>
         <h2>t</h2><div><p>one <span>s</span></p><p class=a>two <b>b</b></p></div><p>three</p><section><p class=b>four <span>s</span></p><div class=on><p>five</p></div></section>
         <ul><li>1</li><li class=b>2 <span>s</span></li><li>3</li></ul><h2>u</h2><div class=on><p class=b>six <i>i</i></p><p>seven</p></div><p class=hl>eight</p><p>nine</p>",
    ),
    (
        "has with states, attributes, and structure",
        "<style>form:has(:focus) { border: 2px solid } div:has(:hover) > p { color: red } li:has(input:checked) + li { color: green } section:has([data-x]) { padding: 4px }
         div:has(> :empty) { background: lime } ul:has(> li:nth-child(3)) { color: navy } div:has(:is(.on .a)) { color: red } p:has(:dir(rtl)) { margin-left: 5px }
         section:has(#x, #y) p { font-size: 25px } div:has(:disabled) { opacity: 0.5 } ul:has(> li:last-child.a) li { color: teal } p:has(:placeholder-shown) { color: gray }
         div:has([lang|=en]) { font-style: italic } div:has(:invalid) { outline: 1px solid red } section:has(+ p:empty) { margin-top: 3px }</style>
         <form><input id=i placeholder=p><input required><button>b</button></form><div><p>one <span>s</span></p><p class=a>two</p><p></p></div>
         <ul><li><input type=checkbox>x</li><li class=b>y</li><li>z</li></ul><section><p>three <b>b</b></p><p><input placeholder=q></p></section><p></p>
         <div class=on><div><p class=a dir=auto>four</p></div><fieldset><input></fieldset></div><p>five <span lang=fr>s</span></p>",
    ),
    (
        "inherited properties and rem",
        "<style>html { font-size: 16px } .a { color: red; font-size: 2rem } .b { width: 10rem; line-height: 2 } .on { font-size: 1.5em; visibility: hidden }
         .hl { text-decoration: underline; color: blue } span { padding: 0.5rem } div { letter-spacing: inherit; border-color: currentColor }</style>
         <div class=a>one <span>s <b>b <i>i</i></b></span></div><div class=b>two <span class=hl>s <b>b</b></span><p>p <span>q</span></p></div><div>three</div>",
    ),
    (
        "counters and generated content",
        "<style>body { counter-reset: c } h2 { counter-increment: c } h2::before { content: counter(c) '. ' } .a::after { content: ' [' attr(title) ']'; color: red }
         .on::before { content: attr(data-x) attr(class) } li::marker { color: green } ol { counter-reset: d 3 } li.b::before { content: counters(d, '.') ' ' ; counter-increment: d }
         p::first-letter { font-size: 30px } .hl::before { content: 'x'; display: block }</style>
         <h2>one</h2><p class=a title=t>text</p><h2 class=on data-x=q>two</h2><ol><li>1</li><li class=b>2</li><li class=b>3</li></ol><h2>three</h2><ul><li class=a title=z>u</li></ul>",
    ),
    (
        "first lines",
        "<style>p::first-line { color: red; font-size: 1.5em } div::first-line { text-transform: uppercase; background: yellow } .a::first-line { letter-spacing: 2px; text-decoration: underline }
         .on::first-line { color: green } .hl span { color: blue; font-size: .8em } div:hover::first-line { color: blue } p:hover span { color: lime } .b::before { content: 'x y'; color: red }
         .b::first-letter { float: left; font-size: 2em } .on::first-letter { color: navy } p.a::after { content: ' z'; font-size: .5em } .hl:hover i { font-weight: bold }</style>
         <div>one two three four five six seven <span>eight <i>nine <b>ten</b></i></span> eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two</div>
         <div class=on><p>some words here <span>and <i>there</i></span></p><p class=b>a second paragraph with <span class=a>a span</span></p></div>
         <section class='a hl'>text <span>s <i>i</i></span><br>after the break</section><ul class=on><li>item <b>b</b></li></ul><table class=a><td class=on>a cell</table>
         <p class='a b' style='width:90px'>stra\u{df}e <ruby>base<rt>note</rt></ruby> <span style='display:inline-block'>block</span> <input> end of the text</p>",
    ),
    (
        "highlights",
        "<style>::highlight(a) { background: yellow } p::highlight(b) { color: red; text-decoration: underline } .a::highlight(a) { color: blue } .on ::highlight(b) { text-shadow: 1px 1px lime }
         .hl:hover::highlight(a) { background: pink } span::highlight(c) { color: var(--c, navy) } .b { --c: teal; text-emphasis: dot } div:hover::highlight(c) { text-decoration: line-through }</style>
         <div><p>one <span>two <b>three</b></span></p><p class=a>four</p></div><div class=on><p class=b>five <i>six <span>seven</span></i></p></div><p class=hl>eight</p>
         <script>const list = [...document.querySelectorAll('p, span')]; ['a', 'b', 'c'].forEach((name, i) => CSS.highlights.set(name, new Highlight(...list.filter((_, j) => j % 3 !== i).map((e, j) => {
         const r = new Range(); r.setStart(e.firstChild, j % 3); r.setEnd(e, e.childNodes.length); return r; }))));</script>",
    ),
    (
        "anchors",
        "<style>.a { anchor-name: --a } .b { anchor-name: --b, --a; transform: translateX(9px) } .on { position: absolute; position-anchor: --a; position-area: bottom right; position-try-fallbacks: flip-block, --t, left }
         .hl { position: fixed; top: anchor(--b bottom); left: anchor(--a right, 30px); width: anchor-size(--a width, 40px) } span { position: absolute; position-anchor: --b; position-area: top span-all; position-visibility: no-overflow }
         @position-try --t { position-area: center right; width: 60px } .on:hover { position-area: left } section { overflow: scroll; height: 60px; position: relative; anchor-scope: --b }
         .s { position: absolute; inset: 0; align-self: center; justify-self: anchor-center } div:hover { anchor-name: --a }</style>
         <section><p>one</p><p class=a>two</p><p>three</p><div class=on>four <span>five</span></div><p class=b>six</p></section><div class=a>seven</div><div class=hl>eight <i class=on>nine</i></div>
         <p class=on>ten <b class=s>eleven</b></p><button popovertarget=x>open</button><div id=x popover style='position-area:bottom;margin:0'>menu <span class=a>item</span></div><p class=b>twelve</p>
         <script>document.querySelector('section').scrollTop = 15</script>",
    ),
    (
        "text areas",
        "<style>textarea { width: 60px; height: 30px; font: 10px/10px monospace } .a { overflow: hidden } .b { white-space: pre } .on { overflow-y: scroll; direction: rtl } .hl { height: 90px } div:hover { zoom: 2 }</style>
         <div><textarea class=a>one\ntwo\nthree\nfour</textarea><textarea class=b>a long line that does not wrap\nb</textarea></div><p><textarea class=on placeholder='one\ntwo\nthree\nfour'></textarea><input value='a long text in an input' size=5></p>",
    ),
    (
        "text fields",
        "<style>input { width: 80px } .a { field-sizing: content } .b { width: auto; text-align: right } .on { direction: rtl; font-size: 20px } .hl { display: block; width: 50%; text-overflow: ellipsis }
         div:hover input { letter-spacing: 2px } input:placeholder-shown { color: red } input:focus { background: yellow } .x { writing-mode: vertical-rl } .t { text-box: trim-both cap alphabetic }</style>
         <p>one <input value=abc> <input class=a placeholder=p> <input type=password value=x class=b></p><div style='display:flex'><input class=on><span>s</span></div>
         <section style='columns:2'><input class=hl value='a long value of a field'><textarea>t</textarea></section><input type=number value=3 size=3><div class=x><input value=v></div>
         <div class=t><input class=hl style='border:0;padding:0'></div><details><summary>s</summary><input></details><input type=hidden value=h><input type=checkbox><select><option>1</select>",
    ),
    (
        "hanging marks",
        "<style>p { width: 70px } .a { hanging-punctuation: first last } .b { hanging-punctuation: allow-end; text-wrap: balance } .on { hanging-punctuation: force-end; text-align: right } .hl { padding: 0 2px } div:hover { hanging-punctuation: none }</style>
         <div class=a><p>\"one, two.\"<p>(three)</div><div class=b><p>four, five, six, seven.<p class=on>eight, <span class=hl>nine.</span></div><p class='a on'>(ten, eleven)</p>",
    ),
    (
        "text boxes",
        "<style>.a { text-box: trim-both cap alphabetic } .b { text-box-edge: ex text } .on { text-box-trim: trim-start } .hl { padding: 2px 0 } div:hover { text-box: trim-end } span.on { border: 1px solid }</style>
         <div class=a><p>one<br>two</p><div><p class=b>three</p></div></div><div class='b on'>four <span class=on>five</span><br>six</div><section class=a><p class=hl>seven</p><p>eight <span class=a>nine</span></p></section>",
    ),
    (
        "columns",
        "<style>section { columns: 3; column-gap: 4px; width: 300px } .a { break-inside: avoid } .b { break-after: avoid; orphans: 3 } .on { widows: 4; break-before: avoid-column } .hl { break-before: column }
         div:hover { orphans: 1; widows: 1 } .on > p { break-inside: avoid-column; margin-bottom: 7px }</style>
         <section><p>one<br>two<br>three<br>four</p><div class=a><p>five<br>six</p><p>seven</p></div><p class=b>eight<br>nine<br>ten</p><div><p class=on>eleven<br>twelve<br>a<br>b</p><p>c</p></div></section>
         <section style='column-fill:auto;height:50px' class=b><div>d<br>e<br>f<br>g</div><p class=hl>h</p><div class='a on'><span>i</span><br>j<p>k</p></div></section>",
    ),
    (
        "display none",
        "<style>.a { display: none } .on > * { display: none } .b { display: contents } [hidden] + p { color: red } .hl { display: inline-block; transition: opacity 1s } div div { animation: k 1s infinite }
         @keyframes k { from { margin-left: 0 } to { margin-left: 30px } }</style>
         <div><p>one</p><p class=a>two <span>s</span></p><div>three <b>b</b></div></div><div class=on><p>four</p><p>five</p></div><p hidden>six</p><p>seven</p><div class=b><span>eight</span></div>",
    ),
    (
        "transitions",
        "<style>p { transition: color 1s, width 1s, opacity 1s; width: 100px } .a { color: red } .b { width: 200px } .on { opacity: 0.2 } p:hover { color: blue; background: yellow }
         .hl { transition: font-size 1s; font-size: 30px } div { transition: transform 1s, background-color 500ms } div:hover { transform: translateX(20px); background-color: #ccc }
         span { animation: k 700ms 2 alternate } @keyframes k { from { color: red } to { color: blue; letter-spacing: 3px } }</style>
         <div><p>one <span>s</span></p><p class=a>two</p></div><div class=on><p class=b>three <b>b</b></p></div><p>four <i>i <span>t</span></i></p>",
    ),
    (
        "discrete transitions and starting styles",
        "<style>p { transition: all 400ms allow-discrete; width: 100px } .a { float: right; opacity: 0.5 } .b { display: none } .on > p { text-align: right; display: none }
         @starting-style { p { opacity: 0; width: 50px } .hl { margin-left: 40px } } .hl { transition: margin-left 300ms, display 300ms allow-discrete; @starting-style { color: red } }
         div.a { display: none } span { transition: display 200ms allow-discrete 100ms } span.on { display: none }</style>
         <div><p>one <span>s</span></p><p class=a>two</p></div><div class=on><p class=b>three <b>b</b></p></div><p>four <i>i <span>t</span></i></p><div class=a><p>five</p></div>",
    ),
    (
        "counter styles",
        "<style>@counter-style x { system: cyclic; symbols: '+' '-'; suffix: ' ' } @counter-style y { system: extends x; prefix: '<'; suffix: '>' }
         @counter-style z { system: fixed; symbols: A B; fallback: x } ol { list-style-type: x } ol.a { list-style-type: y } .b > li { list-style-type: z }
         li.on { list-style-type: symbols(numeric 'o' 'i') } li.hl { list-style-position: inside } body { counter-reset: c } p { counter-increment: c }
         p::before { content: counter(c, z) ' ' } p.a::before { content: counters(c, '.', y) } .on > p::before { content: counter(c, no-such-style) }</style>
         <ol><li>1</li><li class=a>2</li><li>3</li></ol><ol class=a start=3><li>4</li><li class=b>5</li></ol><ul class=b><li>6</li><li>7</li><li>8</li></ul>
         <div><p>one</p><p class=a>two</p></div><div class=on><p>three</p></div><p>four</p>",
    ),
    (
        "tables and lists",

        "<style>td:hover { background: yellow } tr:nth-child(odd) td { color: red } table.a td { padding: 5px } .b { border-collapse: collapse } td.on { width: 80px } li.a { list-style: square } ul.b li { display: block }</style>
         <table border=1 cellpadding=2><caption>c</caption><tr><td>1</td><td colspan=2>2</td></tr><tr><td>3</td><td>4</td><td>5</td></tr></table>
         <ul><li>a</li><li>b <ol start=3><li>c</li><li>d</li></ol></li></ul>",
    ),
    (
        "flex, grid, and positions",
        "<style>.a { display: flex } .a > * { flex: 1 } .b { display: grid; grid-template-columns: 1fr 2fr } .on { position: absolute; top: 5px; right: 5px } .hl { order: -1; background: #ddd }
         div:hover > .on { top: 20px } .a:hover { gap: 10px } section > div:first-child { float: left; width: 50px }
         .b > div { display: grid; grid-column: 1 / 3; grid-template-columns: subgrid; grid-template-rows: subgrid; padding: 2px } .b > div.hl { column-gap: 6px }</style>
         <div class=a><p>one</p><p>two</p><p class=hl>three</p></div><div class=b><span>1</span><span>2</span><span class=on>3</span><div><span>4</span><p>5</p></div></div><section><div>f</div><div>g</div>text</section>",
    ),
    (
        "details",
        "<style>details[open] { color: red } details > p { margin-left: 10px } summary.a { list-style: none } details[open] > summary { font-weight: bold }
         .on > summary { display: block } details:not([open]) + p { background: yellow } summary:hover { color: blue }</style>
         <details><summary>one</summary><p>two <a href=#>x</a></p>text</details><p>three</p>
         <details open name=g><summary class=a>four</summary><p>five</p><details><summary>six</summary><input><summary>seven</summary></details></details>
         <details name=g>eight<p>nine</p><summary>ten</summary></details><details>eleven<p class=a>twelve</p></details><details open name=g><p>thirteen</p></details>",
    ),
    (
        "explicit inherit",
        "<style>div { transition: width 200ms } .a { background: yellow; width: 150px; transform: rotate(5deg); opacity: 0.5; border: 2px dotted red; --w: 30px; perspective: 90px }
         .b { width: 90px; margin: 4px; overflow: hidden; position: relative; transform-style: preserve-3d } .on { display: flex; background: lime; float: left; text-decoration: underline } .hl { all: inherit }
         .on > span { background: inherit; width: inherit } p { border: inherit; opacity: var(--none, inherit) } b { background: unset; margin: inherit } i { transform: inherit; animation: k 1s infinite alternate }
         p::before { content: 'x'; background: inherit } span span { float: inherit; overflow: inherit } @keyframes k { from { width: inherit; background-color: inherit } to { width: 9px } } li { display: inherit; position: inherit }</style>
         <div class=a><p>one <span>two <span>three</span></span></p><b>four</b></div><div class=b><span>five <i>six <b>seven</b></i></span><p>eight</p></div><div><ul class=on><li>nine <span class=hl>ten</span></li></ul></div>",
    ),
    (
        "writing modes",
        "<style>.a { writing-mode: vertical-rl } .b { writing-mode: horizontal-tb; color: green } .on { text-combine-upright: all } .hl { cursor: pointer; color: red } div:hover { writing-mode: sideways-lr }
         td, th, caption { border: 1px solid } i { text-emphasis: dot } p:hover td { color: blue }</style>
         <div class=a><table><caption class=b>one</caption><tr><th class=b>two</th><td>three <i>i</i></td></tr></table>four <span class=on>12</span></div>
         <div><table><caption>five</caption><tr><td class=a>six <b class=on>34</b></td><td>seven</td></tr></table><p class=a>eight <span class=b>nine</span></p></div>",
    ),
    (
        "functions in the values",
        "<style>@property --r { syntax: '<length>'; inherits: true; initial-value: 1px } @function --f(--p <length>: attr(data-x px, 4px)) returns <length> { --q: attr(width px, 2px); result: calc(var(--p) + var(--q)) }
         @function --g(--p) { @media (min-width: 200px) { result: if(style(--k > 2): var(--p); else: attr(title)) } } div { --k: attr(data-x type(<number>), 1); --r: attr(size type(<length>), 3px) }
         .a { width: attr(data-x px, 50px); padding-left: --f() } .b { margin-left: --f(var(--r)); transition: margin-left 200ms } .on > * { color: if(style(--k: 3): red; style(--k > 10): blue; else: green) }
         .hl { font-size: calc(10px + 2px * sibling-index()); width: calc(sibling-count() * 10px) } span::before { content: attr(title) --g('g') } p::after { content: attr(data-x, 'none'); margin-left: var(--r) }
         div:hover { --r: 9px } @container style(--k > 2) { b { font-weight: 400; letter-spacing: --f(1px) } } i { width: random(element-scoped, 10px, 90px); display: inline-block }</style>
         <div data-x=3 size=5><p class=a data-x=80>one <span title=t>two <b>three</b></span></p><p class=b width=7>four</p></div><div class=on><p class=hl>five <i>six</i></p><p class=hl title=x>seven <span>eight</span></p></div><p class=a>nine</p>",
    ),
    (
        "limits of the height and lines that share a baseline",
        "<style>body { width: 300px } .a { max-height: min-content; height: 60px } .b { display: flex; height: 70px } .b > * { max-height: max-content; min-height: calc-size(min-content, size / 2) } .on { baseline-source: last; display: inline-block; vertical-align: 3px }
         .hl { position: absolute; inset: 4px; max-height: fit-content } section { position: relative; height: 90px; display: grid } section > * { max-height: min-content } div:hover { min-height: max-content; height: 5px } .b > .a { align-items: last baseline; display: grid }</style>
         <div class=a>one<br>two</div><div class=b><p>three</p><p class=a>four<br>five</p><img width=20 height=30></div><section><p>six</p><div class=hl>seven</div></section><p>eight <span class=on>nine<br>ten</span> <span class='on a'>eleven</span></p>",
    ),
    (
        "scroll bars, shaped borders, and orders",
        "<style>section { width: 90px; height: 50px; overflow: auto } .a::-webkit-scrollbar { width: 9px; height: 5px } .a::-webkit-scrollbar-thumb { background: red; min-height: 10px } .on::-webkit-scrollbar { display: none } .hl::-webkit-scrollbar { width: attr(data-x px, 20px) }
         .b { corner-shape: bevel squircle; border-radius: 9px; border: 2px dashed; overflow: clip } .on { border-shape: circle(40%); box-shadow: 2px 2px 3px } div { display: flex; reading-flow: flex-visual; border-image: linear-gradient(red, blue) 2 / 3px } div > * { order: calc(3 - sibling-index()); reading-order: 1 }
         .hl { scrollbar-width: thin } .b.hl { scrollbar-color: red blue } p:hover { corner-shape: notch; border-radius: 4px }</style>
         <section class=a><p style='height:90px'>one</p></section><section class='a hl' style='overflow:scroll'><p>two</p><p class=b>three <b>four</b></p><p>five</p></section><div><p class=b>six</p><p class=on>seven</p><input><p>eight</p></div><section><p class=on style='width:200px'>nine</p></section>",
    ),
    (
        "style sheets in the tree",
        "<style>p { color: red }</style><style media='(min-width: 1000px)'>p { color: blue }</style>
         <div><p>one</p><p class=a>two</p></div><style>.a { font-size: 30px } @media (max-width: 500px) { .b { margin: 10px } }</style><p class=b>three</p>",
    ),
];

/// Pages with forms, controls with a `form` attribute, and ids that the attributes name.
const FORM_CASES: &[(&str, &str)] = &[
    (
        "form owners",
        "<style>form:invalid { color: red } form:valid { background: #eee } :invalid + b { margin: 2px } input:indeterminate { width: 30px }
         fieldset:invalid { border: 2px solid } form:invalid > p { padding-left: 4px }</style>
         <form id=x><input required><fieldset><input type=radio name=r required><b>b</b></fieldset><p>p</p></form><form id=y><input type=radio name=r form=x><input name=q></form>
         <div id=x>d</div><input form=y required><b>b</b><input type=radio name=r form=y><p><button form=x>go</button><span id=y>s</span></p>",
    ),
    (
        "nested forms and radio button groups",
        "<style>form:invalid { color: red } form:valid { color: green } input:invalid { margin-left: 3px } :indeterminate + b { color: blue }</style>
         <form id=x><div><input type=radio name=r required><b>b</b><input type=radio name=s><b>b</b></div></form><input type=radio name=r form=x><b>b</b>
         <section><input type=radio name=s form=y checked><input type=radio name=r required><b>b</b></section><form id=y><textarea required></textarea></form>",
    ),
];

/// Changes of the `form` attributes, of the ids, and of the tree.
#[test]
fn form_cases() {
    const OPS: [u32; 14] = [2, 2, 3, 5, 5, 6, 6, 7, 10, 10, 11, 19, 19, 19];
    for (seed, (name, html)) in FORM_CASES.iter().enumerate() {
        for round in 0..3 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate_with(name, (seed + round * 1000) as u64 + 700, 40, MUTATE, &OPS);
        }
    }
}

/// A radio button gives its validity to each button of its group, and a button of the group can be in another
/// `fieldset`. A form that loses its id loses the controls whose `form` attribute names it. No rule changes a
/// property that the elements inherit, so each element needs its own new style.
#[test]
fn the_groups_around_the_radio_buttons_of_a_group() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>fieldset:invalid { border: 2px solid } form:valid { margin: 3px }</style>
         <form id=x><fieldset><input type=radio name=r required></fieldset></form><div id=x></div><input type=radio name=r form=x checked>
         <form id=y><fieldset><input type=radio name=q required></fieldset><fieldset><input type=radio name=q id=q></fieldset></form>",
    );
    h.check("the load");
    for script in [
        // The other button of the group is in the first `fieldset` of its form.
        "document.getElementById('q').checked = true",
        "document.getElementById('q').checked = false",
        // The checked button with `form=x` leaves the group of the first form, and it comes back.
        "document.querySelector('form').removeAttribute('id')",
        "document.querySelector('form').id = 'x'",
        "document.querySelector('form').id = 'z'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
}

/// The value of a `textarea` is the text of its child text nodes only. The value of an `option` is the text of each
/// node below it, so a change of the text in an element of an `option` changes the validity of its `select`.
#[test]
fn the_text_below_a_textarea_and_below_an_option() {
    let mut h = common::harness("<!DOCTYPE html><style>:invalid { color: red }</style><textarea required id=t></textarea><select required><option id=o></option><option>two</select>");
    h.check("the load");
    for script in [
        "t.appendChild(document.createElement('b')).appendChild(document.createTextNode('text'))",
        "if (t.value !== '' || t.defaultValue !== '' || !t.matches(':invalid')) throw new Error('value ' + t.value)",
        "t.firstChild.firstChild.data = 'more'",
        "t.insertBefore(document.createTextNode('a'), t.firstChild); t.appendChild(document.createTextNode('b'))",
        "if (t.value !== 'ab' || t.defaultValue !== 'ab' || t.textContent !== 'amoreb') throw new Error('value ' + t.value)",
        "o.appendChild(document.createElement('b'))",
        "o.firstChild.appendChild(document.createTextNode('text'))",
        "o.firstChild.firstChild.data = ''",
        "o.firstChild.firstChild.data = 'x'",
        "o.firstChild.removeChild(o.firstChild.firstChild)",
        "o.firstChild.appendChild(document.createElement('i')).textContent = 'y'",
        "o.firstChild.removeChild(o.firstChild.firstChild)",
        "o.appendChild(document.createElement('i')).textContent = 'z'",
        "o.removeChild(o.lastChild)",
    ] {
        h.page.eval(&format!("var t = document.getElementById('t'), o = document.getElementById('o'); {script}")).unwrap();
        h.settle();
        h.check(script);
    }
}

/// The focus brings the caret of an empty `textarea` into view. The placeholder moves with that scroll offset in the
/// same paint.
#[test]
fn a_placeholder_follows_the_scroll_to_the_caret() {
    let mut h = common::harness("<!DOCTYPE html><style>textarea { width: 60px; height: 30px; font: 10px/40px monospace }</style><textarea placeholder='one\ntwo'></textarea>");
    h.check("the load");
    h.key("Tab");
    h.settle();
    h.check("the focus");
}

/// A form that loses its id loses the controls whose `form` attribute names it. The form is not in the table of
/// the ids after the change.
#[test]
fn a_form_loses_its_id() {
    let mut h = common::harness("<!DOCTYPE html><style>form:invalid { color: red }</style><form id=f>one</form><form id=g>two</form><input form=f required>");
    h.check("the load");
    for script in [
        "document.getElementById('f').removeAttribute('id')",
        "document.querySelector('form').id = 'f'",
        "document.getElementById('f').id = 'h'; document.getElementById('g').id = 'f'",
        "document.getElementById('f').id = ''",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
}

/// Pages for the kept box tree (`layout::tree::update`): each page has boxes that depend on other elements. The pages have
/// no counters at the load, so the page builds only the changed subtrees until a change adds a counter.
const BOX_CASES: &[(&str, &str)] = &[
    (
        "quotes and counters that come with a class",
        "<style>.on::before { content: open-quote } .a::after { content: counter(c) } .b { counter-increment: c } q { quotes: '<' '>' }
         .hl::after { content: close-quote }</style>
         <div><p>one <q>two <q>three</q></q></p><p>four</p><span>five</span></div><section><i>six</i><b>seven</b></section>",
    ),
    (
        "first letters and first lines",
        "<style>.on::first-letter { font-size: 30px; float: left } div::first-line { color: red } .a::first-line { font-weight: bold }
         .b::first-letter { color: blue }</style>
         <div><p>one <b>two</b></p><p>three <span>four</span></p></div><section><p>five <i>six</i></p><span>seven</span></section>",
    ),
    (
        "anonymous table boxes",
        "<style>.on { display: table-cell } .a { display: table-row } .b { display: table } .hl { display: table-caption }</style>
         <div><span>one</span><span style='display:table-cell'>two</span><span>three</span></div>
         <table><caption>c</caption><tr><td>four<td>five</tr></table><div><p>six</p><p>seven</p></div>",
    ),
    (
        "blocks in inline boxes",
        "<style>.on { display: block } .a { display: inline } .b { display: inline-block } .hl { float: left }</style>
         <p><span>one <b>two <i>three</i></b> four</span> five</p><div><em>six<div>seven</div>eight</em></div><section>nine <a>ten</a></section>",
    ),
    (
        "ruby",
        "<style>.on { display: ruby-text } .a { display: ruby } .b { display: ruby-base }</style>
         <p><ruby>base<rt>top</rt>more<rp>(</rp><rt>top2</rt><rp>)</rp></ruby> after <span>x</span></p><div><span>y</span><b>z</b></div>",
    ),
    (
        "the top layer",
        "<style>.on { position: fixed } dialog { color: red }</style>
         <dialog id=x>dialog <b>bold</b></dialog><div popover id=y>popover <i>i</i></div><p>text <button popovertarget=y>open</button></p><div>more</div>",
    ),
    (
        "display contents",
        "<style>.on { display: contents } .a { display: contents } .b { display: flex }</style>
         <div class=a><p>one</p><span>two</span></div><ul><li>three</li><li class=a><b>four</b> five</li></ul><section><div>six <i>seven</i></div></section>",
    ),
    (
        "shadow trees and slots",
        "<style>.on { display: none } .a { color: red }</style>
         <div id=h><span slot=s>one</span><b>two</b><i>three</i></div><p>four</p>
         <script>var r = document.getElementById('h').attachShadow({ mode: 'open' });
         r.innerHTML = '<p>head</p><slot name=s></slot><div><slot></slot></div><span>tail</span>';</script>",
    ),
    (
        "details",
        "<style>.on { display: block } summary { color: blue }</style>
         <details><summary>s <b>b</b></summary><p>one</p><div>two</div></details><details open><summary>t</summary>three<p>four</p></details>",
    ),
    (
        "form controls with inner boxes",
        "<style>.on { appearance: none } .a { display: block }</style>
         <select><option>a<option selected>b</select><select size=3><option>c<option>d<optgroup label=g><option>e</optgroup></select>
         <button>press <b>me</b></button><input type=file><input type=range><input type=checkbox><input value=v placeholder=p>
         <textarea>t</textarea><progress value=.5></progress><meter value=.3></meter><input type=button value=go>",
    ),
    (
        "list markers",
        "<style>.on { list-style-type: square } .a { list-style-position: inside } .b::marker { color: red } .hl { list-style: none }</style>
         <ul><li>one<li>two<li>three <ul><li>four</ul></ul><div style='display:list-item'>five</div><p>six</p>",
    ),
    (
        "column spans",
        "<style>.cols { columns: 2 } .on { column-span: all } .a { break-before: column }</style>
         <div class=cols><p>one</p><h2>two</h2><p>three</p><div><p>four</p><span>five</span></div></div><p>six</p>",
    ),
];

/// Random changes in the pages of `BOX_CASES`: the kept box tree must be the tree of a new build after each update.
#[test]
fn the_kept_box_tree() {
    for (seed, (name, html)) in BOX_CASES.iter().enumerate() {
        for round in 0..3 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate(name, (seed + round * 1000) as u64 + 1300, 40);
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate_with(name, (seed + round * 1000) as u64 + 1301, 30, MUTATE, &[0, 3, 4, 5, 6, 7, 10, 20, 20]);
        }
    }
}

/// Changes of the root element and of the body: the page builds the box tree from nothing for the root element.
#[test]
fn the_kept_box_tree_and_the_root() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.on { overflow: hidden } .a { display: flex } html.b { writing-mode: vertical-rl } .c { display: none }
         .d::before { content: 'x' }</style><div>one</div><p>two <b>three</b></p>",
    );
    h.check("the load");
    for script in [
        "document.body.className = 'on'",
        "document.querySelector('p').className = 'a'",
        "document.documentElement.className = 'a'",
        "document.documentElement.className = 'b'",
        "document.querySelector('div').textContent = 'four'",
        "document.documentElement.className = ''",
        "document.body.className = 'a d'",
        "document.querySelector('b').className = 'c'",
        "document.body.className = 'c'",
        "document.body.className = ''",
        "document.documentElement.className = 'd'",
        "document.querySelector('p').remove()",
        "document.body.appendChild(document.createElement('p')).textContent = 'five'",
        "document.documentElement.lang = 'zh'",
        "document.body.append('\u{4e2d}\u{6587}')",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
}

/// The walk for a changed element takes the boxes of its children that did not change from the old tree. Each script
/// changes the element around children whose boxes can depend on it: a first letter and a first line in a child, a
/// table, a flex container, a shadow host, a `details` element, a moved child, a child in a new subtree, and a text in an
/// option without a box (a `select` reads it).
#[test]
fn the_kept_boxes_of_children() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.f::first-letter { font-size: 30px } .l::first-line { color: red; font-size: 20px } .t { display: table }
         .x { display: flex } .r { display: ruby } .n { display: none } .s { display: contents } .h { height: 30px }</style>
         <div id=a><div><p>x one</p></div><p>two</p></div><ul id=b><li>one</li><li>two</li><li>three</li></ul>
         <div id=c><span>s</span><div>d</div><span>t</span></div><details id=d open><summary>s</summary><p>p</p></details>
         <div id=e><b>b</b><div><i>i</i></div></div><select id=f><option style=display:none>1<b>a long text</b></option><option selected>2</option></select>",
    );
    h.check("the load");
    for script in [
        "a.className = 'f'",
        "a.className = ''",
        "a.className = 'l'",
        "a.firstChild.className = 'h'",
        "a.className = ''",
        "b.className = 't'",
        "b.className = 'x'",
        "b.className = 'r'",
        "b.className = ''",
        "b.append(b.firstElementChild)",
        "b.children[1].className = 'n'",
        "b.className = 'f'",
        "b.children[1].className = 's'",
        "c.className = 'x'",
        "c.className = ''",
        "c.attachShadow({ mode: 'open' }).innerHTML = '<p>p</p><slot></slot>'",
        "c.shadowRoot.firstChild.className = 'h'",
        "d.removeAttribute('open')",
        "d.setAttribute('open', '')",
        "e.lastChild.append(e.firstChild)",
        "e.prepend(e.lastChild.lastChild)",
        "e.className = 's'",
        "e.className = 'n'",
        "e.className = ''",
        "e.replaceChildren(document.createElement('div')); e.firstChild.innerHTML = '<p>new</p>'",
        "f.querySelector('b').textContent = ''",
        "f.querySelector('b').textContent = 'more text'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
}

/// Pages with `:focus-within`, `:hover`, and `:focus` at the left of combinators, with the changes of the focus and of
/// the tree around it.
const FOCUS_CASES: &[(&str, &str)] = &[
    (
        "focus-within and hover at the left of combinators",
        "<style>.group:focus-within .label { color: red } form:focus-within > p { margin-left: 4px } :focus-within > b { color: green }
         .card:hover .title { font-size: 20px } div:hover + p { color: blue } :hover > .x { text-decoration: underline } input:focus ~ span { color: purple }
         section:not(:focus-within) i { color: gray } :is(.group, .card):focus-within .b { padding-left: 3px } li:has(:focus-within) { color: teal }
         .card:hover::after { content: '!' } #x:focus-within .on { color: orange }</style>
         <form><div class=group><b class=label>l</b><input><span>s</span></div><p>p <i>i</i></p></form>
         <div class=card style='height:40px'><span class=title>t</span><button class=b>go</button></div><p class=x>x</p>
         <section id=x><ul><li><a href=#>one</a></li><li><input class=on></li></ul><textarea></textarea><b class=b>b</b></section>",
    ),
    (
        "focus in nested groups",
        "<style>div:focus-within { border: 1px solid } div:focus-within div { color: red } .on:focus-within ~ * { color: blue } *:focus-within > .a { margin: 2px }</style>
         <div class=on><div><div class=a><input></div><button>b</button></div><p tabindex=0 class=a>p</p></div><div><a href=#>a</a><span class=a>s</span></div>",
    ),
];

/// The focus moves, and the tree around the element with the focus changes.
#[test]
fn focus_cases() {
    const OPS: [u32; 16] = [0, 0, 1, 3, 4, 5, 6, 7, 16, 16, 16, 17, 17, 17, 17, 8];
    for (seed, (name, html)) in FOCUS_CASES.iter().enumerate() {
        for round in 0..3 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate_with(name, (seed + round * 1000) as u64 + 500, 40, MUTATE, &OPS);
        }
    }
}

#[test]
fn selector_cases() {
    for (seed, (name, html)) in CASES.iter().enumerate() {
        for round in 0..2 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate(name, (seed + round * 1000) as u64 + 100, 30);
        }
    }
}

/// Many changes of the tree in one update, in the pages of each kind of selector and with forms.
#[test]
fn batched_tree_changes() {
    const OPS: [u32; 10] = [0, 3, 5, 6, 7, 10, 19, 20, 20, 20];
    for (seed, (name, html)) in CASES.iter().chain(FORM_CASES).enumerate() {
        for round in 0..rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate_with(name, (seed + round * 1000) as u64 + 900, 30, MUTATE, &OPS);
        }
    }
}

/// A document in quirks mode: classes and ids match without case.
#[test]
fn attributes_with_a_namespace() {
    // An attribute with a namespace changes the selectors with `*|`, and not the selectors without a namespace.
    const OPS: [u32; 10] = [0, 2, 3, 3, 12, 12, 12, 12, 5, 7];
    let html = "<!DOCTYPE html><style>[title] { color: red } [*|title] { background: lime } [*|href='x'] { margin: 3px } [*|width] p { padding: 2px }
                [class~=a][*|hidden] { display: none } [href] { border: 1px solid }</style>
                <div class=a><p title=t>one</p><a href=x>two</a></div><p>three</p><div><span class=b>four</span></div>";
    for round in 0..3 * rounds() {
        let mut h = common::harness(html);
        h.mutate_with("attributes with a namespace", round as u64 + 500, 60, MUTATE, &OPS);
    }
}

#[test]
fn quirks_mode() {
    const QUIRKS: &str =
        "<style>.A p { color: red } #X + div { margin: 5px } .b:hover { background: lime }</style><div class=a><p>one</p></div><p id=x class=B>two</p><div>three</div>";
    for round in 0..rounds() {
        let mut h = common::harness(QUIRKS);
        h.mutate("quirks mode", 7 + round as u64, 40);
    }
    // The margins, the heights, and the tables read the mode. The body gets new styles (the change 15).
    const OPS: [u32; 15] = [0, 0, 2, 3, 4, 4, 5, 6, 7, 8, 9, 10, 15, 15, 15];
    const LOGIN: &str = "<style>.a { height: 50% } .b { margin: 10px } .on { color: red } .hl { line-height: 30px }</style><body text=blue>
        <center class=on><table height='100%' border=1><tr><td height=60><p>Log in</p><form class=a><input name=u><input type=password></form><ul><li>a</ul>
        <td class=hl><div class=a><img src=no.png width=20 height=10></div><table><tr><td>x<pre>y</pre></table></table></center><p class=b>text</p>";
    for round in 0..3 * rounds() {
        let mut h = common::harness(LOGIN);
        h.mutate_with("a login page in quirks mode", 700 + round as u64, 60, MUTATE, &OPS);
    }
}

/// Changes that scripts of a login page make: a class on the body, an error message, a disabled button.
#[test]
fn known_changes() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.busy button { opacity: 0.5 } .err { display: none; color: red } .failed .err { display: block } input:focus { outline: 2px solid blue }
         button:disabled { color: gray } li:nth-child(2) { color: green }</style>
         <body><form><input id=user><input id=pass type=password><button id=go>Go</button><p class=err id=msg>Wrong password</p></form><ul id=list><li>a</li><li>b</li></ul>",
    );
    h.check("the load");
    for script in [
        "document.body.className = 'busy'",
        "document.getElementById('go').disabled = true",
        "document.body.className = 'failed'",
        "document.getElementById('msg').textContent = 'Try again'",
        "document.getElementById('go').disabled = false",
        "document.getElementById('user').focus()",
        "document.getElementById('list').insertBefore(document.createElement('li'), document.getElementById('list').firstChild)",
        "document.getElementById('list').removeChild(document.getElementById('list').lastChild)",
        "document.body.className = ''",
        "document.documentElement.style.fontSize = '24px'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        eprintln!("{:?}", h.page.eval("[].map.call(document.querySelectorAll('fieldset'), function (f) { return getComputedStyle(f).borderTopStyle + f.matches(':invalid'); }).join()"));
        h.check(script);
    }
}

/// The page keeps the boxes of the elements, the list of the controls, and the list of the frames between updates
/// (`Page::boxes`, `ElementList`). A transform, a scroll, a new value, and a change of the tree must give the results
/// of a new walk.
#[test]
fn the_kept_boxes_and_elements_follow_the_changes() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>#w { transform: rotate(10deg) } .far { transform: translate(30px, 5px) scale(1.5) } #s { overflow: auto; height: 60px }
         #k { position: sticky; top: 0 } #f { position: fixed; top: 5px; right: 5px } .space { perspective: 100px } body { height: 2000px }</style>
         <body><div id=w><input id=a></div><div id=s><p id=k>sticky<p>1<p>2<p>3<input id=b><p>4</div><input id=f><div id=h></div>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('w').className = 'far'",
        "document.getElementById('w').style.color = 'red'",
        "document.getElementById('w').className = 'far space'",
        "document.getElementById('w').className = ''",
        "document.getElementById('s').scrollTop = 30",
        "window.scrollTo(0, 50)",
        "document.getElementById('b').focus()",
        "document.getElementById('h').appendChild(document.createElement('textarea'))",
        "document.getElementById('h').attachShadow({ mode: 'open' }).innerHTML = '<progress value=1></progress><slot></slot>'",
        "document.getElementById('h').shadowRoot.appendChild(document.createElement('iframe'))",
        "document.getElementById('a').remove()",
        "document.getElementById('s').scrollTop = 0",
        "document.getElementById('w').style.transform = 'rotate(20deg)'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
    h.text("typed");
    h.settle();
    h.check("the text in a control");
}

/// A box keeps what the paint read from its style and from its element for one build of the display list only: a change
/// without layout gives the box a new stacking context, a new clip, or a new scroll offset.
#[test]
fn the_facts_of_the_paint_follow_the_changes() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>#s { overflow: auto; height: 60px } #r { position: relative; background: lime } #z { position: absolute; top: 0; background: red }</style>
         <div id=s><p id=r>a<p>1<p>2<p>3<p>4</div><div id=z>z</div>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('s').scrollTop = 30",
        "document.getElementById('r').style.opacity = '0.5'",
        "document.getElementById('s').scrollTop = 10",
        "document.getElementById('r').style.opacity = ''",
        "document.getElementById('s').style.isolation = 'isolate'",
        "document.getElementById('z').style.zIndex = '-1'",
        "document.getElementById('s').style.overflow = 'clip'",
        "document.getElementById('s').style.overflow = 'auto'",
        "document.getElementById('s').scrollTop = 0",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        eprintln!("{:?}", h.page.eval("[].map.call(document.querySelectorAll('fieldset'), function (f) { return getComputedStyle(f).borderTopStyle + f.matches(':invalid'); }).join()"));
        h.check(script);
    }
}

/// The columns do not break a box with a transform, so a transform that comes or goes in a multi-column container
/// needs a layout: from the style, from an animation, and for a pseudo-element.
#[test]
fn a_transform_in_columns() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>body { margin: 0; font: 20px/20px monospace } .m { columns: 2; width: 400px } p { margin: 0 }
         .t::before { content: 'aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk'; display: block } .on::before { transform: rotate(10deg) }
         @keyframes k { from { transform: none } to { transform: rotate(40deg) } } .run::before { animation: k 100ms 50ms }</style>
         <div class=m><p>aaaa bbbb cccc</p><section id=s><p>dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn</p></section></div>
         <div class=m><div id=t class=t></div><p>aaaa</p></div>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('s').style.transform = 'rotate(10deg)'",
        "document.getElementById('s').style.transform = ''",
        "document.getElementById('s').style.perspective = '100px'",
        "document.getElementById('s').style.perspective = ''",
        "document.getElementById('t').className = 't on'",
        "document.getElementById('t').className = 't'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
    for script in ["document.getElementById('t').className = 't run'", "document.getElementById('s').animate({ transform: ['none', 'rotate(40deg)'] }, { duration: 100, delay: 50 })"] {
        h.page.eval(script).unwrap();
        for _ in 0..4 {
            h.settle();
            h.check(script);
            h.clock.advance(60.0);
        }
    }
}

/// A transform moves the scrollable overflow of a scroll container without a layout. A scroll bar with a style of the
/// page takes space, so the layout runs if the bar comes or goes: from the style and from an animation.
#[test]
fn a_transform_in_a_box_with_scroll_bars_that_take_space() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>body { margin: 0; font: 16px/16px monospace } section { width: 90px; height: 50px; overflow: auto } p { margin: 0 }
         section::-webkit-scrollbar { width: 9px; height: 5px }</style>
         <section><p id=p>one</p></section><section><p id=q style='transform: translateY(1px)'>two</p></section>",
    );
    h.check("the load");
    let width = |h: &mut Harness| h.page.eval("document.getElementById('p').getBoundingClientRect().width").unwrap();
    assert_eq!(width(&mut h), "90");
    for (script, wanted) in [
        ("document.getElementById('p').style.transform = 'translateY(10px)'", "90"),
        ("document.getElementById('p').style.transform = 'translateY(40px)'", "81"),
        ("document.getElementById('p').style.transform = 'translateY(10px)'", "90"),
        ("document.getElementById('p').style.transform = 'translateY(40px)'", "81"),
        ("document.getElementById('p').style.transform = ''", "90"),
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        assert_eq!(width(&mut h), wanted, "{script}");
        h.check(script);
    }
    let script = "document.getElementById('q').animate({ transform: ['translateY(1px)', 'translateY(81px)'] }, { duration: 100, delay: 50 })";
    h.page.eval(script).unwrap();
    for _ in 0..4 {
        h.settle();
        h.check(script);
        h.clock.advance(60.0);
    }
}

/// The paint finds the `mask`, `clipPath`, and `filter` elements of a box, and the elements that a drawing uses
/// from another place of the document, by their ids. An id changes no style here, and the display list still changes.
#[test]
fn the_paint_follows_the_ids() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.box { width: 48px; height: 48px; background: blue }</style><p id=first>text</p>
         <svg width=0 height=0><mask id=m><circle cx=24 cy=24 r=12 fill=white /></mask><clipPath id=c><path d='M0 0H48L0 48z'/></clipPath>
         <filter id=f><feOffset dx=8 dy=8 /></filter><symbol id=s viewBox='0 0 4 4'><rect width=2 height=2 /></symbol></svg>
         <div class=box style='mask: url(#m)'></div><div class=box style='clip-path: url(#c)'></div><div class=box style='filter: url(#f)'></div>
         <svg width=48 height=48><use href='#s'/></svg>",
    );
    h.check("the load");
    for id in ["m", "c", "f", "s"] {
        // The first element with the id is not the element of the drawing now.
        for script in [format!("document.getElementById('first').id = '{id}'"), format!("document.getElementById('{id}').id = 'first'")] {
            h.page.eval(&script).unwrap();
            h.settle();
            h.check(&script);
        }
    }
}

/// The document of a drawing does not depend on the drawings that the paint made before it. The symbol here has no
/// style of the cascade, and a `use` element of another drawing gives it one for the paint. The drawing around the
/// symbol must read the same style in each paint.
#[test]
fn a_drawing_around_the_symbol_of_another_drawing() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.icon path { fill: blue }</style>
         <svg id=hidden style='display:none'><symbol id=plus viewBox='0 0 12 12'><path d='M4 0h4v12h-4z'/></symbol></svg>
         <svg id=rule class=icon width=48 height=48><path id=p d='M8 8h32v32h-32z'/></svg>
         <svg width=48 height=48><use href='#plus'/></svg>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('p').appendChild(document.getElementById('hidden'))",
        "document.getElementById('rule').appendChild(document.getElementById('hidden'))",
        "document.body.appendChild(document.getElementById('hidden'))",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
}

/// A cell with another writing mode than its table has two boxes without an element: they get the new style too.
#[test]
fn a_vertical_cell() {
    let mut h = common::harness("<!DOCTYPE html><table><tr><td id=c style='writing-mode: vertical-rl'>cell<td>x</table>");
    h.check("the load");
    for change in ["cursor = 'pointer'", "color = 'red'"] {
        h.page.eval(&format!("document.getElementById('c').style.{change}")).unwrap();
        h.settle();
        h.check(change);
    }
}

/// The table has the colors of its collapsed borders, and the layout reads `visibility: collapse`.
#[test]
fn a_table_with_collapsed_borders() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>table { border-collapse: collapse } td { border: 1px solid }</style>
         <table id=t><caption>a</caption><col id=k><tr id=r><td id=c>a<td>b<tr><td>c<td>d</table>",
    );
    h.check("the load");
    for (id, change) in [
        ("c", "color = 'red'"),
        ("c", "borderColor = 'blue'"),
        ("r", "borderBottom = '4px solid lime'"),
        ("r", "borderBottomColor = 'red'"),
        ("r", "visibility = 'collapse'"),
        ("r", "visibility = 'hidden'"),
        ("r", "visibility = ''"),
        ("k", "visibility = 'collapse'"),
        ("k", "visibility = ''"),
        ("k", "backgroundColor = 'red'"),
        ("t", "color = 'green'"),
        ("t", "borderCollapse = 'separate'"),
        ("c", "borderColor = 'lime'"),
    ] {
        h.page.eval(&format!("document.getElementById('{id}').style.{change}")).unwrap();
        h.settle();
        h.check(change);
    }
}

/// A change of a property that is not inherited gives no new styles to the children, except to a child that reads it.
#[test]
fn a_change_for_one_element_does_not_reach_its_children() {
    let children = "<rect width=5 height=5 />".repeat(500);
    let mut h = common::harness(&format!(
        "<!DOCTYPE html><style>.in {{ opacity: inherit }}</style><svg><g id=g>{children}<g class=in id=in></g></g></svg><div id=d>{}<p class=in></p></div>",
        "<p>x</p>".repeat(500)
    ));
    h.check("the load");
    for (change, few) in [
        ("g.setAttribute('transform', 'scale(2)')", true),
        ("g.style.opacity = 0.5", true),
        ("d.style.width = '90px'", true),
        ("d.style.opacity = 0.25", true),
        ("d.style.color = 'red'", false),
        ("g.setAttribute('fill', 'red')", false),
        ("d.style.display = 'flex'", false),
    ] {
        let before = gloria::work::styles();
        h.page.eval(&format!("{{ const g = document.getElementById('g'), d = document.getElementById('d'); {change} }}")).unwrap();
        h.settle();
        let made = gloria::work::styles() - before;
        assert_eq!(made < 10, few, "{change}: {made}");
        h.check(change);
    }
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('in')).opacity + getComputedStyle(document.querySelector('p.in')).opacity"), Ok("0.50.25".to_string()));
}

/// The script that makes one change of a document with shadow trees. The elements `e` and `f` are elements of the
/// document or of a shadow tree.
const SHADOW_MUTATE: &str = r#"
(function (op, a, b, c) {
    var pick = function (list, n) { return list[n % list.length]; };
    var all = [];
    var collect = function (root, depth) {
        var list = root.querySelectorAll('*');
        for (var i = 0; i < list.length; i++) {
            all.push(list[i]);
            if (list[i].shadowRoot && depth < 6) collect(list[i].shadowRoot, depth + 1);
        }
    };
    collect(document.body, 0);
    if (!all.length) { document.body.appendChild(document.createElement('div')); return; }
    var e = pick(all, a), f = pick(all, b);
    // True if `n` is `m`, or in the tree below `m`, or in a shadow tree below `m`.
    var inside = function (m, n) {
        for (; n; n = n.parentNode || n.host) if (n === m) return true;
        return false;
    };
    var classes = ['a', 'b', 'on', 'hl', 'dark', 'item'];
    var slots = ['', 'title', 'foot', 'none'];
    var parts = ['', 'label', 'label box', 'box'];
    var sheets = [
        ':host { display: block; border: 1px solid; } :host(.on) { background: yellow } ::slotted(.a) { color: red } slot[name=title]::slotted(*) { font-weight: bold }',
        ':host(.hl) span { margin-left: 9px } ::slotted(*) { margin-left: 4px } .on { color: green } :host-context(.dark) { color: gray }',
        'span + span { padding-left: 3px } :host(:hover) { opacity: .8 } ::slotted(.item)::before { content: "-" } :focus { outline: 2px solid }',
        '.a ::slotted(p) { text-decoration: underline } x-box::part(label) { color: purple } :host { --gap: 6px } div { margin-top: var(--gap) }',
        ''
    ];
    var trees = [
        '<style></style><span part=label>label</span><slot name=title>no title</slot><div class=a><slot></slot></div><slot name=foot></slot>',
        '<style></style><p><slot></slot></p><span class=on part=box>end</span>',
        '<style></style><x-box class=b exportparts="label: box"><span slot=title>inner title</span><slot></slot></x-box><input>',
        '<slot name=title></slot><slot name=title>second</slot>'
    ];
    var names = ['div', 'span', 'p', 'slot', 'x-box', 'b', 'input', 'style'];
    var hosts = ['DIV', 'SPAN', 'P', 'SECTION', 'X-BOX'];
    var roots = all.filter(function (n) { return n.shadowRoot; }).map(function (n) { return n.shadowRoot; });
    switch (op) {
    case 0: e.setAttribute('class', pick(classes, c) + (c % 3 ? '' : ' ' + pick(classes, c >> 4))); break;
    case 1: if (c % 4) e.setAttribute('slot', pick(slots, c)); else e.removeAttribute('slot'); break;
    case 2:
        var list = all.filter(function (n) { return n.localName === 'slot'; });
        if (list.length) { if (c % 5) pick(list, a).setAttribute('name', pick(slots, c)); else pick(list, a).removeAttribute('name'); }
        break;
    case 3: if (c % 4) e.setAttribute('part', pick(parts, c)); else e.removeAttribute('part'); break;
    case 4:
        if (hosts.indexOf(e.tagName) >= 0 && !e.shadowRoot) {
            var root = e.attachShadow({ mode: 'open', slotAssignment: c % 9 ? 'named' : 'manual' });
            root.innerHTML = pick(trees, c);
            var st = root.querySelector('style');
            if (st) st.textContent = pick(sheets, c >> 3);
        }
        break;
    case 5:
        if (inside(e, f)) break;
        var to = c % 3 ? f : (f.shadowRoot || f);
        if (c % 2 && f.parentNode) f.parentNode.insertBefore(e, f); else to.appendChild(e);
        break;
    case 6: if (e.querySelectorAll('*').length < 4 && !e.shadowRoot) e.parentNode.removeChild(e); else e.setAttribute('class', pick(classes, c)); break;
    case 7:
        var n = document.createElement(pick(names, c));
        n.setAttribute('class', pick(classes, c >> 3));
        if (n.localName === 'style') n.textContent = pick(sheets, c >> 2);
        else if (n.localName === 'slot') { if (c % 2) n.setAttribute('name', pick(slots, c >> 2)); }
        else if (c % 2) n.appendChild(document.createTextNode('new ' + c % 7));
        if (c % 3 === 0) n.setAttribute('slot', pick(slots, c >> 5));
        var parent = c % 4 ? f : (f.shadowRoot || f);
        if (c % 5 < 2 && f.parentNode) f.parentNode.insertBefore(n, f); else parent.appendChild(n);
        break;
    case 8:
        var styles = [];
        for (var i = 0; i < roots.length; i++) { var q = roots[i].querySelectorAll('style'); for (var j = 0; j < q.length; j++) styles.push(q[j]); }
        if (styles.length) pick(styles, a).textContent = pick(sheets, c);
        break;
    case 9: if (e.querySelectorAll('*').length < 8 && f.parentNode && !inside(e, f)) f.parentNode.insertBefore(e.cloneNode(true), f); break;
    case 10: e.setAttribute('style', pick(['', 'color:red', 'display:none', 'display:block', 'font-size:20px', 'display:contents', 'float:left', '--gap:2px'], c)); break;
    case 11: if (c % 3) e.setAttribute('exportparts', pick(['label', 'label: box', 'box, label'], c)); else e.removeAttribute('exportparts'); break;
    case 12:
        var manual = all.filter(function (n) { return n.localName === 'slot' && n.getRootNode().slotAssignment === 'manual'; });
        if (manual.length) {
            var slot = pick(manual, a), host = slot.getRootNode().host;
            var kids = []; for (var k = host.firstChild; k; k = k.nextSibling) if (k.nodeType === 1 || k.nodeType === 3) kids.push(k);
            if (kids.length && c % 4) slot.assign(pick(kids, c), pick(kids, c >> 3)); else slot.assign();
        }
        break;
    case 13:
        var texts = [];
        for (var t = e.firstChild; t; t = t.nextSibling) if (t.nodeType === 3) texts.push(t);
        if (e.localName === 'style') break;
        if (texts.length) pick(texts, c).data = pick(['', 'x', 'some words here'], c >> 3);
        else e.appendChild(document.createTextNode('text'));
        break;
    case 14: if (roots.length && c % 2) pick(roots, a).innerHTML = pick(trees, c); break;
    case 15:
        // The sheets of a script: two sheets that the document and the shadow roots adopt, change, and drop.
        if (!window.__sheets) window.__sheets = [new CSSStyleSheet(), new CSSStyleSheet()];
        var sheet = pick(window.__sheets, a), owner = c % 5 ? pick(roots.concat([document]), b) : document;
        if (c % 4 === 0) sheet.replaceSync(pick(sheets, c >> 2));
        else if (c % 4 === 1) owner.adoptedStyleSheets = c % 3 ? [sheet] : [];
        else if (c % 4 === 2) owner.adoptedStyleSheets.push(sheet);
        else sheet.insertRule(pick(['.a { color: maroon }', ':host { margin-top: 3px }', '::slotted(*) { opacity: .9 }', 'span { display: block }',
            ':host(:focus-within) span { color: teal }', 'div:focus-within > slot::slotted(*) { color: olive }'], c >> 2), 0);
        break;
    case 16:
        var focusable = all.filter(function (n) { return n.localName === 'input' || n.localName === 'button'; });
        if (focusable.length && c % 5) pick(focusable, a).focus(); else if (document.activeElement) document.activeElement.blur();
        break;
    case 17:
        // The element with the focus, also in a shadow tree, or one of its ancestors goes away or moves.
        var active = document.activeElement;
        while (active && active.shadowRoot && active.shadowRoot.activeElement) active = active.shadowRoot.activeElement;
        if (!active || active === document.body) break;
        var up = active;
        for (var u = c % 3; u > 0 && up.parentNode && up.parentNode.nodeType === 1 && up.parentNode !== document.body; u--) up = up.parentNode;
        if (!up.parentNode) break;
        if (c % 2) up.parentNode.removeChild(up); else if (!inside(up, f)) f.appendChild(up);
        break;
    }
})"#;

/// Pages with shadow trees: slots, `:host`, `::slotted()`, `::part()`, and a shadow tree in a shadow tree.
const SHADOW_CASES: &[(&str, &str)] = &[
    (
        "slots and the host",
        "<style>.a { color: navy } #host > .on { text-decoration: underline } .dark p { background: silver } x-box::part(label) { font-style: italic }</style>
         <section class=dark><div id=host class=on><b slot=title class=a>title</b><p class=item>one</p>text<p class=a>two</p><i slot=foot>foot</i><u slot=none>none</u></div></section>
         <p class=b>after</p><x-box id=box><span class=item>in the box</span></x-box>
         <script>
           const r = document.getElementById('host').attachShadow({ mode: 'open' });
           r.innerHTML = '<style>:host { display: block; padding: 2px } :host(.on) header { color: green } ::slotted(.item) { margin-left: 8px } ::slotted(.a) { font-size: 20px }' +
             'header ::slotted(*) { letter-spacing: 1px } .hl { background: yellow }</style><header><slot name=title>no title</slot></header><div class=a><slot></slot></div><footer><slot name=foot>no foot</slot></footer>';
           const b = document.getElementById('box').attachShadow({ mode: 'open' });
           b.innerHTML = '<style>:host { display: block } span { color: teal }</style><span part=label class=on>label</span><slot></slot>';
         </script>",
    ),
    (
        "functions in the values of a shadow tree",
        "<style>@function --f(--p) { result: calc(var(--p) * 2) } #host { --k: attr(class type(*), 1); width: --f(50px) } x-box::part(label) { padding-left: --f(2px); --k: attr(part) }</style>
         <div id=host class=on><b slot=title class=a>title</b><p class=item>one</p><i>two</i></div><x-box id=box class=item><span class=hl>three</span></x-box>
         <script>
           const r = document.getElementById('host').attachShadow({ mode: 'open' });
           r.innerHTML = '<style>@function --f(--p) { result: var(--p) } :host { display: block; content: attr(class) } ::slotted(*) { margin-left: if(style(--k: attr(class type(*))): 3px; else: --f(6px)) } ::slotted(.a)::after { content: attr(class) attr(slot) }' +
             'span { letter-spacing: calc(sibling-index() * 1px) } span::before { content: attr(part) } div { --k: attr(class type(*)) }</style><span part=label class=a>label</span><slot name=title></slot><div class=on><slot></slot></div>';
           const b = document.getElementById('box').attachShadow({ mode: 'open' });
           b.innerHTML = '<style>:host { display: block; width: --f(40px) } span { color: if(style(--k: label): red; else: blue) }</style><span part=label class=on>label</span><span class=b>b</span><slot></slot>';
         </script>",
    ),
    (
        "a declarative shadow tree in a shadow tree",
        "<style>x-box::part(box) { border: 1px solid red } div:focus-within { background: lime } .hl ::part(label) { color: red }</style>
         <div class=a><x-box class=on><template shadowrootmode=open><style>:host { display: block } :host(.on) ::slotted(span) { color: blue } :host-context(.hl) p { margin-left: 5px }
           x-box::part(label) { font-weight: bold }</style><p part=box>shadow <slot></slot></p>
           <x-box exportparts='label'><template shadowrootmode=open><style>:host { display: inline-block } ::slotted(*) { padding: 1px }</style><span part=label>inner</span><slot name=title></slot><slot></slot><input></template><b slot=title>t</b><i>i</i></x-box>
         </template><span class=item>light</span><span slot=none>hidden</span></x-box></div><div class=b><input><p>end</p></div>",
    ),
];

#[test]
fn shadow_trees() {
    // The changes of a class and of a slot are the most frequent changes.
    const OPS: [u32; 31] = [0, 0, 0, 0, 1, 1, 1, 2, 2, 3, 4, 4, 5, 5, 6, 7, 7, 7, 8, 8, 9, 10, 11, 12, 13, 14, 15, 15, 16, 16, 17];
    for (seed, (name, html)) in SHADOW_CASES.iter().enumerate() {
        for round in 0..3 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate_with(name, (seed + round * 1000) as u64 + 300, 60, SHADOW_MUTATE, &OPS);
        }
    }
}

/// The animations of scripts, with transitions and animations of CSS on the same elements.
#[test]
fn animations_of_scripts() {
    const OPS: [u32; 22] = [0, 0, 0, 0, 1, 4, 4, 5, 6, 7, 8, 9, 13, 13, 13, 13, 13, 14, 14, 14, 14, 14];
    let html = "<!DOCTYPE html><style>@keyframes k { from { opacity: 0.3; margin-left: 30px } to { color: red } } @keyframes m { 50% { width: 80px } }
        div { transition: width 1s, color 500ms } .a { width: 150px; color: blue } .b { animation: k 1s 2 alternate } .on { animation: m 400ms both, k 2s } .hl span { transition: font-size 300ms; font-size: 20px }
        </style><div class=a>one <span>two</span></div><div class=b><p>three <b>four</b></p></div><div id=x class=on>five</div><ul><li>six</li><li class=hl><span>seven</span></li></ul>";
    for round in 0..3 * rounds() {
        let mut h = common::harness(html);
        h.mutate_with("animations of scripts", round as u64 + 900, 60, MUTATE, &OPS);
    }
}

/// A transition waits while an animation changes its property. The pass that ends the animation ends the transition
/// too, if its end value is not the value of the style: no later pass does it. The transition has its effect on
/// another element here, so the styles show if it runs.
#[test]
fn a_transition_after_the_animation_of_its_property() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>@keyframes k { to { color: red } } div { transition: color 500ms } .a { color: blue } .on { animation: k 2s }</style>
         <div id=x>one</div><b id=n class=a>two</b>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('x').className = 'a'",
        "document.getAnimations()[0].effect.target = document.getElementById('n')",
        "document.getElementById('x').className = 'on'",
        "document.getElementById('x').className = ''",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
    assert_eq!(h.page.eval("document.getAnimations().length + ' ' + getComputedStyle(document.getElementById('n')).color").unwrap(), "0 rgb(0, 0, 255)");
}

/// The same when the animation ends with the time: no change of the document gives the element a cascade pass then.
#[test]
fn a_transition_after_the_end_of_the_animation_of_its_property() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>@keyframes k { to { color: red } } div { transition: color 500ms, width 500ms; width: 100px } .a { color: blue } .on { animation: k 100ms; width: 200px }</style>
         <div id=x>one</div><b id=n class=a>two</b>",
    );
    h.check("the load");
    for script in [
        "document.getElementById('x').className = 'a'",
        "document.getAnimations()[0].effect.target = document.getElementById('n')",
        "document.getElementById('x').className = 'on'",
    ] {
        h.page.eval(script).unwrap();
        h.settle();
        h.check(script);
    }
    for _ in 0..4 {
        h.clock.advance(60.0);
        h.settle();
        h.check("60 ms");
    }
    // The transition of the color ended with a `transitioncancel` event, and a new one started at the value of that time.
    assert_eq!(h.page.eval("document.getAnimations().map(a => a.transitionProperty + ' ' + a.effect.target.id).join()").unwrap(), "width x,color x");
}

/// A change of a canvas: a draw, a new size, a style, or a new canvas.
const CANVAS_MUTATE: &str = r#"((op, a, b, c) => {
    const pick = (list, n) => list[n % list.length];
    const all = document.querySelectorAll('canvas');
    const e = pick(all, a), x = e.getContext('2d');
    switch (op) {
    case 0: x.fillStyle = pick(['red', 'rgba(0,0,255,0.5)', '#0a0'], b); x.fillRect(a % 40, b % 40, 5 + c % 30, 5 + b % 30); break;
    case 1: x.beginPath(); x.arc(a % 60, b % 60, 3 + c % 20, 0, 7); x.stroke(); break;
    case 2: if (c % 2) e.width = 20 + b % 100; else e.setAttribute('height', 20 + b % 100); break;
    case 3: e.style.cssText = pick(['', 'width:50px', 'display:none', 'border:3px solid', 'object-fit:contain;width:80px;height:20px', 'display:block'], b); break;
    case 4: x.clearRect(0, 0, e.width, e.height); break;
    case 5: if (all.length < 6) e.parentNode.insertBefore(document.createElement('canvas'), e); else if (e.id !== 'keep') e.remove(); break;
    case 6: x.reset(); break;
    case 7: x.font = '12px sans-serif'; x.fillText('ab', a % 30, 10 + b % 30); break;
    }
})"#;

#[test]
fn canvases() {
    const OPS: [u32; 14] = [0, 0, 0, 0, 1, 1, 2, 3, 3, 4, 5, 6, 7, 7];
    let html = "<!DOCTYPE html><style>canvas { background: #eee } p { margin: 4px }</style><p>text <canvas id=keep width=60 height=40></canvas> more</p><div style='display:flex'><canvas width=30 height=30></canvas><canvas></canvas></div>";
    for round in 0..3 * rounds() {
        let mut h = common::harness(html);
        h.mutate_with("canvases", round as u64 + 700, 60, CANVAS_MUTATE, &OPS);
    }
}

/// A new size of the viewport keeps the rules and their index while no media query has a new answer. Each kind of
/// rule that a media query can contain follows the size, and so do the lengths of the viewport units.
#[test]
fn the_rules_follow_the_viewport() {
    const HTML: &str = "<!DOCTYPE html><style>body { margin: 0 } #v { width: 50vw } #m { width: 10px } #k { width: 1px }
        @layer a, b; @layer b { #l { width: 5px } } @layer a { #l { width: 6px } }
        @media (min-width: 500px) {
            #m { width: 20px } #m { height: 3px }
            @keyframes w { from, to { width: 30px } }
        }
        @media (max-height: 250px) { @layer c { #l { width: 7px } } }
        #k { animation: w 100s infinite }
        </style><div id=v></div><div id=m></div><div id=k></div><div id=l></div>";
    let mut h = common::harness(HTML);
    for (width, height) in [(400.0, 300.0), (401.0, 300.0), (499.0, 300.0), (500.0, 300.0), (640.0, 200.0), (640.0, 300.0), (450.0, 200.0), (400.0, 300.0)] {
        h.page.set_viewport(gloria::page::Viewport { width, height, device_pixel_ratio: 1.0 });
        h.settle();
        let wide = width >= 500.0;
        let seen = ["v", "m", "k", "l"].map(|id| h.rect(id).width);
        let want = [width / 2.0, if wide { 20.0 } else { 10.0 }, if wide { 30.0 } else { 1.0 }, if height <= 250.0 { 7.0 } else { 5.0 }];
        assert_eq!(seen, want, "{width} x {height}");
        h.page.check_incremental().unwrap_or_else(|e| panic!("{width} x {height}: {e}"));
    }
}

/// The selected option of a `select` follows random changes of the options, of their places, and of the attributes.
#[test]
fn the_options_of_a_select() {
    let steps = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 100 } else { 1500 };
    let mut h = common::harness("<form><select id=a></select><select id=b size=3></select><select id=c multiple></select><div id=d></div></form>");
    let code = r#"
        var seed = 7, log = [];
        var below = (n) => (seed = (seed * 48271) % 2147483647) % n;
        var any = (list) => list[below(list.length)];
        var form = document.forms[0];
        var selects = () => [...document.querySelectorAll('select')], options = () => [...document.querySelectorAll('option, optgroup')];
        var places = () => [...selects(), document.getElementById('d') ?? form, ...document.querySelectorAll('optgroup, select div')];
        var flag = (e, name) => e && e.toggleAttribute(name);
        var steps = [
            () => any(places()).append(new Option('n', 'n', below(2) === 1, below(3) === 1)),
            () => any(places()).prepend(new Option('n', 'n', below(2) === 1, below(3) === 1)),
            () => { const g = document.createElement(any(['optgroup', 'div'])); g.append(new Option('x'), new Option('y', 'y', false, below(2) === 1)); any(places()).append(g); },
            () => any(options())?.remove(),
            () => { const o = any(options()), p = any(places()); if (o && !o.contains(p)) p.insertBefore(o, p.firstChild); },
            () => { const o = any(options()); if (o && o.localName === 'option') o.selected = below(2) === 1; },
            () => flag(any(options()), 'selected'),
            () => flag(any(options()), 'disabled'),
            () => flag(any(selects()), 'multiple'),
            () => { any(selects()).size = below(3); },
            () => { const s = any(selects()); s.selectedIndex = below(s.length + 2) - 1; },
            () => { any(selects()).value = 'n'; },
            () => form.reset(),
            () => { const s = any(selects()), p = any(places()); if (selects().length < 6) p.append(s.cloneNode(true)); },
            () => { const s = any(selects()), p = any(places()); if (!s.contains(p)) p.append(s); },
            () => { const s = any(selects()); if (below(6) === 0) s.replaceChildren(); },
            () => { const s = any(selects()); if (below(6) === 0) s.innerHTML = '<option selected>1<option selected>2<optgroup><option disabled>3</optgroup>'; },
        ];
        function step() {
            any(steps)();
            for (const s of selects()) {
                const list = [...s.options];
                if (s.selectedIndex !== list.findIndex((o) => o.selected)) throw 'the index ' + s.selectedIndex;
                if (list.some((o, i) => o.index !== i)) throw 'an index of an option';
                if ([...s.selectedOptions].some((o) => !o.selected) || !s.multiple && s.selectedOptions.length > 1) throw 'the selected options';
            }
        }
        0"#;
    h.page.eval(code).unwrap();
    for i in 0..steps {
        h.page.eval("step(); 0").unwrap_or_else(|e| panic!("step {i}: {e}"));
        h.page.check_incremental().unwrap_or_else(|e| panic!("step {i}: {e}"));
    }
}

/// The viewport takes the `overflow` of the root element or of the first body. The boxes and the scroll offsets follow each
/// change of the two elements.
#[test]
fn the_overflow_of_the_viewport() {
    let steps = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 60 } else { 800 };
    for doctype in ["<!DOCTYPE html>", ""] {
        let mut h = common::harness(&format!("{doctype}<style>div {{ height: 150px; width: 700px }}</style><body><div></div><div id=a><div></div><div></div></div>"));
        let code = r#"
            var seed = 11;
            var below = (n) => (seed = (seed * 48271) % 2147483647) % n;
            var any = (list) => list[below(list.length)];
            var root = document.documentElement, bodies = () => [...root.querySelectorAll('body')];
            var boxes = () => [root, ...bodies(), a];
            var steps = [
                () => { any(boxes()).style.overflow = any(['', 'hidden', 'scroll', 'auto', 'clip', 'hidden auto']); },
                () => { any(boxes()).style.contain = any(['', '', 'paint', 'size', 'style']); },
                () => { any(boxes()).style.display = any(['', '', '', 'flex', 'contents', 'none', 'inline']); },
                () => { any(boxes()).style.height = any(['', '100px', '40px', '0']); },
                () => { any(boxes()).scrollTo(below(80), below(80)); },
                () => scrollTo(below(80), below(80)),
                () => { const b = document.createElement('body'); b.style.overflow = 'hidden'; b.append('new'); if (bodies().length < 4) root.insertBefore(b, any([null, ...root.childNodes])); },
                () => { const list = bodies(); if (list.length > 1 && !list[0].contains(a)) list[0].remove(); },
                () => { const list = bodies(); root.insertBefore(any(list), any(list)); },
                () => { any(bodies()).append(a); },
            ];
            0"#;
        h.page.eval(code).unwrap();
        for i in 0..steps {
            h.page.eval("any(steps)(); 0").unwrap_or_else(|e| panic!("step {i}: {e}"));
            h.page.check_incremental().unwrap_or_else(|e| panic!("{doctype} step {i}: {e}"));
        }
    }
}

/// A key press in a text field whose size does not depend on its value runs no layout of the document: the page lays
/// out the content of the field again (docs/browser-design.md, section 5, "The incremental update"). A field with
/// `field-sizing: content` gets its size from its value, so the full layout runs.
#[test]
fn typing_keeps_the_layout() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.c { field-sizing: content } .w { width: 50%; text-overflow: ellipsis } .r { direction: rtl } .f { display: flex } .f > input { flex: 1 }</style>
         <p>text <input id=a> <input id=b class=c> <textarea id=t></textarea> <input id=w class=w placeholder='a long placeholder text'> <input id=p type=password></p>
         <div class=f><input id=x class=r value='שלום'><span>after</span></div><textarea id=tc class=c></textarea><input id=n type=number><input id=e type=email size=4>",
    );
    h.check("the load");
    for (id, keeps) in [("a", true), ("w", true), ("p", true), ("t", true), ("x", true), ("n", true), ("e", true), ("b", false), ("tc", false)] {
        h.page.eval(&format!("document.getElementById('{id}').focus()")).unwrap();
        h.settle();
        // A line break changes only the value of a `textarea`.
        let line = if id.starts_with('t') { "\n" } else { "y" };
        for text in ["x", " some more words that do not fit", "\u{4e2d}\u{6587}", line] {
            let before = gloria::work::layouts();
            h.text(text);
            let layouts = gloria::work::layouts() - before;
            assert_eq!(layouts == 0, keeps, "{id}: {text:?} made {layouts} layouts");
            h.check(&format!("{text:?} in {id}"));
        }
        // The text of the field scrolls with the caret.
        if id == "a" {
            let left: f64 = h.page.eval("document.getElementById('a').scrollLeft").unwrap().parse().unwrap();
            assert!(left > 0.0, "scrollLeft {left}");
        }
        h.key("Backspace");
        h.check(&format!("Backspace in {id}"));
        let before = gloria::work::layouts();
        h.page.eval(&format!("document.getElementById('{id}').value = 'set by a script'")).unwrap();
        h.settle();
        assert_eq!(gloria::work::layouts() == before, keeps, "{id}: a value of a script");
        h.check(&format!("a value of a script in {id}"));
    }
}

/// A selector with `:has()` makes a pass of the cascade for all elements. If no style changed in a property of the
/// layout, the fragment tree stays (`Core::update_pass`, `keep`).
#[test]
fn a_full_style_pass_keeps_the_layout() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>div:has(.on) p { color: red } div:has(.wide) p { width: 100px } ul:has(.on) li { background: yellow; color: blue }</style>
         <div><p>first</p><p id=x>second</p><span id=s>text</span></div><ul><li>one</li><li id=i>two</li></ul>",
    );
    h.check("the load");
    for (script, keeps) in [
        ("document.getElementById('s').className = 'on'", true),
        ("document.getElementById('i').className = 'on'", true),
        ("document.getElementById('s').className = ''", true),
        ("document.getElementById('s').className = 'wide'", false),
        ("document.getElementById('x').style.color = 'blue'", true),
        ("document.getElementById('x').append(' more')", false),
    ] {
        let before = gloria::work::layouts();
        h.page.eval(script).unwrap();
        h.settle();
        let layouts = gloria::work::layouts() - before;
        assert_eq!(layouts == 0, keeps, "{script}: {layouts} layouts");
        h.check(script);
    }
}

/// Pages whose layout asks for the intrinsic widths of boxes: the page keeps them between the layout passes
/// (`layout::kept`). Each case has an input of the widths that is not in the boxes below the element.
const KEPT_CASES: &[(&str, &str)] = &[
    (
        "tables",
        "<style>table { border-collapse: collapse } .on td { padding: 9px } .a { width: 40% } .b { white-space: nowrap }</style>
         <table class=a><tr><td>one<td class=b>two words<td><table><tr><td>inner cell<td>x</table></tr>
         <tr><td colspan=2>a long cell with words<td><span style='display: inline-block'>block</span></table>
         <table style='table-layout: fixed; width: 300px'><tr><td style='width: 20%'>fixed<td>auto</table>",
    ),
    (
        "flex and grid",
        "<style>.f { display: flex } .f > * { flex: 1 1 auto } .g { display: grid; grid-template-columns: auto 1fr min-content } .on { font-size: 30px }
         .s { display: grid; grid-template-columns: subgrid; grid-column: span 3 }</style>
         <div class=f><p>first item</p><div class=g><span>a</span><span>bb cc</span><span>ddd</span></div><p class=b>last</p></div>
         <div class=g><div class=s><span>sub one</span><span>two</span><span>three words</span></div><b>x</b><i>yy</i><u>z</u></div>
         <div style='display: inline-flex; flex-direction: column'><span>column</span><span class=a>other text</span></div>",
    ),
    (
        "inline blocks and floats",
        "<style>.ib { display: inline-block } .fl { float: left; width: 30% } .on { margin: 5px; width: auto } img { width: 20px }</style>
         <div class=ib><p>inline block</p><div class=ib>nested <b>bold</b></div></div>
         <div class=fl>float</div><div style='float: right'>right float <span class=ib>x</span></div>
         <div style='position: absolute'>absolute <i>text</i></div><p>after the floats</p>",
    ),
    (
        "first lines and first letters",
        "<style>.l::first-line { font-size: 30px } .t::first-letter { font-size: 40px; float: left } .on { letter-spacing: 3px }</style>
         <div style='display: inline-block' class=l><div>first line text</div><p>more</p></div>
         <table><tr><td class=t>Letter cell<td><div class=l>line in a cell</div></table>
         <div style='display: flex'><p class=t>Flex item</p><p class=l>item</p></div>",
    ),
    (
        "counters and quotes",
        "<style>body { counter-reset: n } .c::before { counter-increment: n; content: counter(n) '. ' } q { quotes: '<<' '>>' }
         ol { list-style-type: upper-roman } .on { counter-reset: n 1000 }</style>
         <table><tr><td><div class=c>a</div><div class=c>b</div><td><ol><li>one<li>two</ol></table>
         <div style='display: flex'><span class=c>x</span><q>quote <q>inner</q></q><span class=c>y</span></div>",
    ),
    (
        "container queries",
        "<style>.q { container-type: inline-size; width: 50% } @container (min-width: 150px) { .w { padding-left: 40px } }
         .u { width: 30cqw } .on { width: 90% }</style>
         <div class=q><table><tr><td class=w>cell<td><span class=u style='display: inline-block'>units</span></table></div>
         <div class=q style='display: flex'><p class=w>item</p><p>other</p></div>",
    ),
    (
        "percentages and sizes",
        "<style>.p { width: 50% } .h { height: 40px } .on { height: 50% } img { height: 100% }</style>
         <div style='display: flex; height: 100px'><div class=h><img src='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'></div><p class=p>half</p></div>
         <div style='display: grid; grid-template-columns: auto auto; height: 80px'><div style='aspect-ratio: 2'>ratio</div><span>x</span></div>",
    ),
    (
        "shadow trees and contents",
        "<div id=h style='display: flex'><span>light</span><b slot=s>slotted</b></div><div style='display: contents' class=a><p style='display: inline-block'>in contents</p></div>
         <script>document.getElementById('h').attachShadow({ mode: 'open' }).innerHTML = '<style>:host(.on) slot { font-size: 30px }</style><p><slot></slot></p><div style=\"display: inline-block\"><slot name=s></slot></div>'</script>",
    ),
    (
        "anchors",
        "<style>.a { anchor-name: --a } .on { padding: 9px } .p { position: absolute; position-anchor: --a; left: anchor(right); top: anchor(bottom); width: anchor-size(width) }
         .t { position: absolute; position-anchor: --a; position-area: bottom; position-try-fallbacks: flip-block, top }</style>
         <div style='display: flex'><p class=a>anchor text</p><div style='position: relative; display: inline-block'><span class=p>placed</span><b>x</b></div></div>
         <table><tr><td><div class=t>tried <i>box</i></div>cell<td class=b>other</table>",
    ),
    (
        "vertical and orthogonal",
        "<style>.v { writing-mode: vertical-rl } .on { padding: 4px }</style>
         <table><tr><td class=v>vertical cell<td>horizontal</table>
         <div style='display: flex'><div class=v>orthogonal item</div><p>x</p></div>",
    ),
];

#[test]
fn kept_intrinsic_widths() {
    for (seed, (name, html)) in KEPT_CASES.iter().enumerate() {
        for round in 0..2 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate(name, (seed + round * 1000) as u64 + 3000, 30);
        }
    }
}

/// A change in one box computes only the intrinsic widths of that box and of the boxes around it again.
#[test]
fn a_change_keeps_the_other_intrinsic_widths() {
    let mut cells = String::new();
    for i in 0..40 {
        cells.push_str(&format!("<tr><td>row {i}<td><div style='display: inline-flex'><span>a</span><span>b {i}</span></div><td id=c{i}>text {i}</tr>"));
    }
    let mut h = common::harness(&format!("<!DOCTYPE html><table>{cells}</table><div style='display: flex'><p id=f>item</p><p>other</p></div>"));
    h.check("the load");
    let first = {
        let before = gloria::work::intrinsics();
        h.page.eval("document.body.style.fontSize = '17px'").unwrap();
        h.settle();
        gloria::work::intrinsics() - before
    };
    h.check("a new font size");
    for (script, what) in [
        ("document.getElementById('c7').textContent = 'other words'", "a new text"),
        ("document.getElementById('c9').style.paddingLeft = '9px'", "a new padding"),
        ("document.getElementById('f').append(' more')", "a text in a flex item"),
    ] {
        let before = gloria::work::intrinsics();
        h.page.eval(script).unwrap();
        h.settle();
        let count = gloria::work::intrinsics() - before;
        assert!(count * 10 < first, "{what}: {count} intrinsic widths, the full layout has {first}");
        h.check(what);
    }
    // A change of a paint property keeps all of them.
    let before = gloria::work::intrinsics();
    h.page.eval("document.getElementById('c3').style.color = 'red'").unwrap();
    h.settle();
    assert_eq!(gloria::work::intrinsics(), before);
    h.check("a color");
}

/// A font and an image that arrive change the widths of the boxes in which they are.
#[test]
fn kept_intrinsic_widths_and_resources() {
    use gloria::host::{FixedText, ManualClock, ScriptedNetwork, TestEntropy};
    use gloria::page::{Hosts, Page, Viewport};
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(FixedText::with_web_fonts()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let mut h = Harness { page, net, clock };
    h.net.respond("GET", &format!("{ORIGIN}/f.ttf"), ScriptedResponse::new(200, "font/ttf", &[0, 1, 0, 0, 0xAA, 0xBB]));
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='120' height='10'></svg>";
    h.net.respond("GET", &format!("{ORIGIN}/i.svg"), ScriptedResponse::new(200, "image/svg+xml", svg.as_bytes()));
    h.net.hold("GET", &format!("{ORIGIN}/f.ttf"));
    h.net.hold("GET", &format!("{ORIGIN}/i.svg"));
    h.page.load_html(
        "<!DOCTYPE html><style>@font-face { font-family: Web; src: url(f.ttf) } .w { font-family: Web }</style>
         <table><tr><td class=w>web font<td>other</table><div style='display: flex'><span><img src=i.svg></span><p>text</p></div>
         <div style='display: inline-block'><ul style='list-style-image: url(i.svg)'><li>item</ul></div>",
        &format!("{ORIGIN}/"),
    );
    h.page.pump();
    h.check("the load");
    h.net.release("GET", &format!("{ORIGIN}/f.ttf"));
    h.settle();
    h.check("the font");
    h.net.release("GET", &format!("{ORIGIN}/i.svg"));
    h.settle();
    h.check("the image");
    h.page.eval("document.querySelector('td').textContent = 'other text'").unwrap();
    h.settle();
    h.check("a text after the resources");
}

/// The intrinsic widths of a table in a flex item read that it is in an item (`table::outward`). A box around it that
/// stops to shrink to fit asks for them only from the layout of the flex container: the kept widths of the first
/// state must not come back.
#[test]
fn kept_intrinsic_widths_that_read_the_state_around_the_box() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>.fixed { width: 300px }</style>
         <div id=w style='display: inline-block'><div style='display: flex'><div><table style='width: 50%'><tr><td style='width: 70%'>some words in a cell<td>x</table></div></div></div>",
    );
    h.check("the load");
    for script in ["w.className = 'fixed'", "w.className = ''", "w.className = 'fixed'"] {
        h.page.eval(script).unwrap();
        h.settle();
        eprintln!("{:?}", h.page.eval("[].map.call(document.querySelectorAll('fieldset'), function (f) { return getComputedStyle(f).borderTopStyle + f.matches(':invalid'); }).join()"));
        h.check(script);
    }
}

/// A script holds the transitions of an element (`getAnimations`), and the element loses its box while they run. After
/// they end, a new style of the element starts no transition from its starting style: the element has no box. The
/// update from nothing found the held transitions and started them (`selector_cases`, seed 3122, with
/// `GLORIA_INCREMENTAL_ROUNDS=10`).
#[test]
fn held_transitions_of_an_element_without_a_box() {
    let mut h = common::harness(
        "<!DOCTYPE html><style>p { transition: all 400ms allow-discrete; width: 100px } @starting-style { p { opacity: 0; width: 50px } }</style><div><p>one</p></div>",
    );
    h.check("the load");
    for (script, ms) in [
        ("window.held = document.getAnimations(); document.querySelector('p').style.setProperty('display', 'none', 'important')", 0.0),
        ("0", 450.0),
        ("document.querySelector('p').className = 'x'", 0.0),
    ] {
        h.page.eval(script).unwrap();
        h.clock.advance(ms);
        h.settle();
        h.check(&format!("{script}, {ms} ms"));
    }
    let state = h.page.eval("getComputedStyle(document.querySelector('p')).opacity + ' ' + document.getAnimations().length").unwrap();
    assert_eq!(state, "1 0");
}

/// An option in an option is an option of the `select`. The `select` forgets it when the outer option goes away.
#[test]
fn an_option_in_an_option_goes_away() {
    let mut h = common::harness("<!DOCTYPE html><select id=s size=3><option id=o>a</select><select><option id=b selected>b</select>");
    h.settle();
    let state = h.page.eval("o.append(b); const was = s.selectedIndex; o.remove(); was + ' ' + s.selectedIndex + ' ' + s.options.length").unwrap();
    h.check("the removal of the outer option");
    assert_eq!(state, "1 -1 0");
}
