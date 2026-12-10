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
    case 11: if (c % 2) e.value = pick(['', 'abc'], c >> 1); else e.checked = !e.checked; break;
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
                4 => {
                    let ms = [16.0, 100.0, 450.0, 2000.0][rng.below(4) as usize];
                    self.clock.advance(ms);
                    format!("{ms} ms")
                }
                _ => {
                    // A change of a class is the most frequent change.
                    let op = [0, 0, 0, 0, 0, 0, 1, 2, 3, 3, 4, 4, 5, 6, 7, 7, 8, 9, 10, 11][rng.below(20) as usize];
                    let call = format!("({op}, {}, {}, {})", rng.below(1000), rng.below(1000), rng.below(1000));
                    if let Err(e) = self.page.eval(&format!("{MUTATE}{call}")) {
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
        "has",
        "<style>div:has(.a) { color: red } p:has(+ p) { background: yellow } li:has(input:checked) { font-weight: bold }</style>
         <div><p>one</p><p class=a>two</p></div><div><p>three</p></div><ul><li><input type=checkbox>x</li><li class=b>y</li></ul>",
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
        "tables and lists",
        "<style>td:hover { background: yellow } tr:nth-child(odd) td { color: red } table.a td { padding: 5px } .b { border-collapse: collapse } td.on { width: 80px } li.a { list-style: square } ul.b li { display: block }</style>
         <table border=1 cellpadding=2><caption>c</caption><tr><td>1</td><td colspan=2>2</td></tr><tr><td>3</td><td>4</td><td>5</td></tr></table>
         <ul><li>a</li><li>b <ol start=3><li>c</li><li>d</li></ol></li></ul>",
    ),
    (
        "flex, grid, and positions",
        "<style>.a { display: flex } .a > * { flex: 1 } .b { display: grid; grid-template-columns: 1fr 2fr } .on { position: absolute; top: 5px; right: 5px } .hl { order: -1; background: #ddd }
         div:hover > .on { top: 20px } .a:hover { gap: 10px } section > div:first-child { float: left; width: 50px }</style>
         <div class=a><p>one</p><p>two</p><p class=hl>three</p></div><div class=b><span>1</span><span>2</span><span class=on>3</span></div><section><div>f</div><div>g</div>text</section>",
    ),
    (
        "style sheets in the tree",
        "<style>p { color: red }</style><style media='(min-width: 1000px)'>p { color: blue }</style>
         <div><p>one</p><p class=a>two</p></div><style>.a { font-size: 30px } @media (max-width: 500px) { .b { margin: 10px } }</style><p class=b>three</p>",
    ),
];

#[test]
fn selector_cases() {
    for (seed, (name, html)) in CASES.iter().enumerate() {
        for round in 0..2 * rounds() {
            let mut h = common::harness(&format!("<!DOCTYPE html>{html}"));
            h.mutate(name, (seed + round * 1000) as u64 + 100, 30);
        }
    }
}

/// A document in quirks mode: classes and ids match without case.
#[test]
fn quirks_mode() {
    const QUIRKS: &str =
        "<style>.A p { color: red } #X + div { margin: 5px } .b:hover { background: lime }</style><div class=a><p>one</p></div><p id=x class=B>two</p><div>three</div>";
    for round in 0..rounds() {
        let mut h = common::harness(QUIRKS);
        h.mutate("quirks mode", 7 + round as u64, 40);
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
        h.check(script);
    }
}
