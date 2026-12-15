//! The CSS Font Loading API: `FontFace`, `document.fonts` (`FontFaceSet`), and `FontFaceSetLoadEvent`.
//!
//! The host is `FixedText::with_web_fonts`: a character that a web font draws is 1 em wide, and each other
//! character is 0.5 em wide. The font size is 20px, so a letter is 10px wide in the fallback font and 20px wide
//! in a web font. The font file is "Gloria Blocks" (`crates/gloria-ref/pages/blocks.ttf`); `FixedText` takes
//! each file that starts with the tag of a TrueType file.

mod common;

use common::{Harness, ORIGIN, PLAIN};
use gloria::host::{FixedText, ManualClock, ResourceKind, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, LogLevel, Page, Viewport};

const BLOCKS: &[u8] = include_bytes!("../../gloria-ref/pages/blocks.ttf");

/// A page with a host that adds fonts. The second value is a clone of the host: it reads the fonts.
fn start() -> (Harness, FixedText) {
    let text = FixedText::with_web_fonts();
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let hosts = Hosts { text: Box::new(text.clone()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    net.respond("GET", &format!("{ORIGIN}/blocks.ttf"), ScriptedResponse::new(200, "font/ttf", BLOCKS));
    (Harness { page, net, clock }, text)
}

fn load(h: &mut Harness, html: &str) {
    h.page.load_html(&format!("{PLAIN}{html}"), &format!("{ORIGIN}/"));
    h.settle();
}

/// Runs the body of a function and gives its result as JSON. The page then settles.
fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

/// The lines that the scripts of the page put into `out`.
fn out(h: &mut Harness) -> String {
    h.settle();
    h.page.eval("JSON.stringify(globalThis.out)").unwrap()
}

fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|e| e.level == LogLevel::Error).map(|e| e.text).collect()
}

/// Bytes that `FixedText` takes as a TrueType font.
const TTF_JS: &str = "new Uint8Array([0, 1, 0, 0, 0xAA, 0xBB])";

#[test]
fn a_face_from_bytes_is_loaded_at_once() {
    let (mut h, text) = start();
    load(&mut h, "<span id=t style='font-family: Blocks'>abcd</span><script>globalThis.out = [];</script>");
    eval(
        &mut h,
        "fetch('/blocks.ttf').then((r) => r.arrayBuffer()).then((bytes) => {
           const face = new FontFace('Blocks', bytes);
           out.push(face.status, face.family);
           face.loaded.then((f) => out.push('loaded ' + (f === face)));
           globalThis.face = face;
         })",
    );
    assert_eq!(out(&mut h), r#"["loaded","Blocks","loaded true"]"#);
    // The host has the font, but no document uses it: the face is not in the set of the document.
    assert_eq!(text.web_fonts().len(), 1);
    assert_eq!(text.web_fonts()[0].bytes, BLOCKS.len());
    assert_eq!(h.rect("t").width, 40.0);
    // The face goes into the set: the text has the font.
    assert_eq!(eval(&mut h, "document.fonts.add(face); return [document.fonts.has(face), document.fonts.size, document.getElementById('t').getBoundingClientRect().width]"), "[true,1,80]");
    assert_eq!(h.rect("t").width, 80.0);
    h.page.check_incremental().unwrap();
    // The face leaves the set: the text has the fallback font again.
    assert_eq!(eval(&mut h, "return [document.fonts.delete(face), document.fonts.delete(face), document.fonts.size, document.getElementById('t').getBoundingClientRect().width]"), "[true,false,0,40]");
    // A view of a buffer is a source too.
    assert_eq!(eval(&mut h, &format!("const v = new FontFace('V', new DataView({TTF_JS}.buffer)); return v.status")), r#""loaded""#);
    assert!(errors(&mut h).is_empty());
}

#[test]
fn a_face_from_a_url_loads_with_load() {
    let (mut h, text) = start();
    load(&mut h, "<span id=t style='font-family: U'>ab</span><script>globalThis.out = [];</script>");
    let first = eval(
        &mut h,
        "const face = new FontFace('U', 'url(blocks.ttf) format(\"truetype\")', { weight: '700', style: 'italic', display: 'swap' });
         globalThis.face = face;
         const before = face.status;
         const p = face.load();
         face.loaded.then((f) => out.push('loaded ' + f.status));
         return [before, face.status, p === face.loaded, face.weight, face.style, face.display, face.stretch, face.unicodeRange, face.featureSettings]",
    );
    assert_eq!(first, r#"["unloaded","loading",true,"700","italic","swap","normal","U+0-10FFFF","normal"]"#);
    assert_eq!(out(&mut h), r#"["loaded loaded"]"#);
    let requests: Vec<_> = h.net.take_requests().into_iter().filter(|r| r.kind == ResourceKind::Font).map(|r| r.url).collect();
    assert_eq!(requests, [format!("{ORIGIN}/blocks.ttf")]);
    let fonts = text.web_fonts();
    assert_eq!((fonts[0].family.as_str(), fonts[0].weight, fonts[0].italic), ("U", (700, 700), true));
    // A face of another weight is a better fit than nothing: the text is normal and gets the bold face.
    assert_eq!(eval(&mut h, "document.fonts.add(face); return document.getElementById('t').offsetWidth"), "40");
    // A second call of load() gives the same promise and asks for nothing.
    assert_eq!(eval(&mut h, "return face.load() === face.loaded"), "true");
    assert!(h.net.take_requests().is_empty());
}

#[test]
fn a_face_with_bad_data_or_bad_descriptors_fails() {
    let (mut h, _text) = start();
    load(&mut h, "<script>globalThis.out = [];</script>");
    eval(
        &mut h,
        "const note = (name, face) => face.loaded.then(() => out.push(name + ' resolved'), (e) => out.push(name + ' ' + face.status + ' ' + e.name));
         const bad = new FontFace('X', new Uint8Array([1, 2, 3]));
         out.push('bad ' + bad.status);
         note('bad', bad);
         const desc = new FontFace('Y', 'url(blocks.ttf)', { weight: 'heavy' });
         out.push('desc ' + desc.status + ' [' + desc.family + '] [' + desc.weight + '] [' + desc.style + ']');
         note('desc', desc);
         const src = new FontFace('Z', 'nonsense(1)');
         note('src', src);
         const missing = new FontFace('M', 'url(missing.ttf)');
         note('missing', missing);
         missing.load();",
    );
    assert_eq!(
        out(&mut h),
        r#"["bad error","desc error [] [] []","bad error SyntaxError","desc error SyntaxError","src error SyntaxError","missing error NetworkError"]"#
    );
}

#[test]
fn a_setter_parses_its_value() {
    let (mut h, _text) = start();
    load(&mut h, "");
    let out = eval(
        &mut h,
        "const face = new FontFace('S', 'url(a.ttf)');
         const tries = [['weight', 'bold'], ['weight', '300 500'], ['weight', 'heavy'], ['style', 'oblique 10deg'], ['style', 'sideways'],
           ['stretch', '50%'], ['stretch', 'condensed expanded'], ['stretch', 'wide'], ['unicodeRange', 'U+0-7F, U+4??'], ['unicodeRange', 'latin'],
           ['featureSettings', '\"liga\" 1, \"kern\" off'], ['featureSettings', '\"lig\" 1'], ['variationSettings', '\"wght\" 650'],
           ['variationSettings', '\"wght\"'], ['display', 'swap'], ['display', 'later'], ['ascentOverride', '90%'], ['ascentOverride', '-1%'],
           ['descentOverride', 'normal'], ['lineGapOverride', '10px'], ['family', 'Any Name 1']];
         const result = [];
         for (const [name, value] of tries) {
           try { face[name] = value; result.push(name + '=' + face[name]); } catch (e) { result.push(name + ' ' + e.name + ' ' + face[name]); }
         }
         return result",
    );
    assert_eq!(
        out,
        r#"["weight=bold","weight=300 500","weight SyntaxError 300 500","style=oblique 10deg","style SyntaxError oblique 10deg","stretch=50%","stretch=condensed expanded","stretch SyntaxError condensed expanded","unicodeRange=U+0-7F, U+4??","unicodeRange SyntaxError U+0-7F, U+4??","featureSettings=\"liga\" 1, \"kern\" off","featureSettings SyntaxError \"liga\" 1, \"kern\" off","variationSettings=\"wght\" 650","variationSettings SyntaxError \"wght\" 650","display=swap","display SyntaxError swap","ascentOverride=90%","ascentOverride SyntaxError 90%","descentOverride=normal","lineGapOverride SyntaxError normal","family=Any Name 1"]"#
    );
}

#[test]
fn a_change_of_a_descriptor_changes_the_font_matching() {
    let (mut h, _text) = start();
    load(&mut h, &format!("<span id=t style='font-family: W; font-weight: 700'>ab</span><script>const face = new FontFace('Other', {TTF_JS}); document.fonts.add(face);</script>"));
    assert_eq!(h.rect("t").width, 20.0);
    // The family of the face is now the family of the text.
    assert_eq!(eval(&mut h, "face.family = 'W'; return document.getElementById('t').offsetWidth"), "40");
    // A face of the weight of the text is a better fit: it draws the text; the first face does not.
    eval(&mut h, &format!("const bold = new FontFace('W', {TTF_JS}, {{ weight: 'bold', unicodeRange: 'U+62' }}); document.fonts.add(bold);"));
    assert_eq!(h.rect("t").width, 30.0);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_faces_of_the_rules_are_in_the_set() {
    let (mut h, text) = start();
    load(
        &mut h,
        "<style>@font-face { font-family: R; src: url(blocks.ttf); font-weight: 300 500; unicode-range: U+0-FF; font-display: swap }
         @font-face { font-family: Q; src: url(blocks.ttf); font-style: italic }</style><span id=t>ab</span>",
    );
    let out = eval(
        &mut h,
        "const faces = [...document.fonts];
         const r = faces[0];
         let error = '';
         try { document.fonts.add(r); } catch (e) { error = e.name; }
         const keys = [...document.fonts.keys()].length, values = [...document.fonts.values()].length, entries = [...document.fonts.entries()].map(([a, b]) => a === b);
         let each = 0;
         document.fonts.forEach(function (a, b, set) { each += (a === b && set === document.fonts && this == 7) ? 1 : 0; }, 7);
         return [document.fonts.size, faces.map((f) => f.family), r.weight, r.style, faces[1].style, r.unicodeRange, r.display, r.status,
           document.fonts.delete(r), document.fonts.has(r), error, keys, values, entries, each, [...document.fonts][0] === r]",
    );
    assert_eq!(out, r#"[2,["R","Q"],"300 500","normal","italic","U+0-FF","swap","unloaded",false,true,"InvalidModificationError",2,2,[true,true],2,true]"#);
    // clear() keeps the faces of the rules.
    assert_eq!(eval(&mut h, "document.fonts.clear(); return document.fonts.size"), "2");
    // The text uses the face: it loads, and the object of the face shows the state.
    eval(&mut h, "document.getElementById('t').style.fontFamily = 'R'; globalThis.r = [...document.fonts][0]");
    assert_eq!(eval(&mut h, "return [r.status, [...document.fonts][0] === r, document.fonts.status]"), r#"["loaded",true,"loaded"]"#);
    assert_eq!(text.web_fonts().len(), 1);
    // load() of a face of a rule starts the load without text.
    assert_eq!(eval(&mut h, "const q = [...document.fonts][1]; q.load(); return q.status"), r#""loading""#);
    assert_eq!(eval(&mut h, "return [...document.fonts][1].status"), r#""loaded""#);
    // A rule that goes away leaves the set.
    assert_eq!(eval(&mut h, "document.querySelectorAll('style')[1].remove(); return [document.fonts.size, r.status, document.fonts.has(r)]"), r#"[0,"loaded",false]"#);
}

#[test]
fn ready_and_the_events_follow_the_loads() {
    let (mut h, _text) = start();
    load(
        &mut h,
        "<style>@font-face { font-family: R; src: url(blocks.ttf) } @font-face { font-family: F; src: url(missing.ttf) }</style>
         <span id=t>ab</span>
         <script>
           globalThis.out = [];
           const fonts = document.fonts;
           out.push('start ' + fonts.status);
           fonts.ready.then((set) => out.push('ready ' + (set === fonts) + ' ' + fonts.status));
           fonts.onloading = (e) => out.push(e.type + ' ' + e.fontfaces.length + ' ' + (e instanceof FontFaceSetLoadEvent));
           fonts.addEventListener('loadingdone', (e) => out.push(e.type + ' ' + e.fontfaces.map((f) => f.family)));
           fonts.onloadingerror = (e) => out.push(e.type + ' ' + e.fontfaces.map((f) => f.family + ' ' + f.status));
         </script>",
    );
    // The document is complete, and no face loads: the set is ready.
    assert_eq!(out(&mut h), r#"["start loading","ready true loaded"]"#);
    eval(&mut h, "globalThis.ready1 = document.fonts.ready; document.getElementById('t').style.fontFamily = 'R, F'; out.length = 0;");
    // Text uses the two faces: the set loads, then it is ready again.
    let got = out(&mut h);
    assert_eq!(got, r#"["loading 0 true","loadingdone R","loadingerror F error"]"#);
    assert_eq!(eval(&mut h, "return [document.fonts.status, document.fonts.ready !== ready1]"), "[\"loaded\",true]");
    eval(&mut h, "document.fonts.ready.then(() => out.push('ready again'))");
    assert_eq!(out(&mut h), r#"["loading 0 true","loadingdone R","loadingerror F error","ready again"]"#);
}

#[test]
fn a_face_that_a_script_adds_and_loads_changes_the_state_of_the_set() {
    let (mut h, _text) = start();
    load(&mut h, "<span id=t style='font-family: U'>ab</span><script>globalThis.out = [];</script>");
    eval(
        &mut h,
        "const face = new FontFace('U', 'url(blocks.ttf)');
         document.fonts.add(face);
         document.fonts.onloading = () => {
           out.push('loading ' + face.status + ' ' + document.fonts.status);
           document.fonts.ready.then(() => out.push('ready ' + document.getElementById('t').offsetWidth));
         };
         document.fonts.onloadingdone = (e) => out.push('done ' + e.fontfaces.length + ' ' + (e.fontfaces[0] === face));",
    );
    // The text uses the face: the page loads it without a call of load().
    assert_eq!(out(&mut h), r#"["loading loading loading","done 1 true","ready 40"]"#);
}

#[test]
fn check_and_load_find_the_faces_of_a_font() {
    let (mut h, _text) = start();
    load(
        &mut h,
        "<style>@font-face { font-family: R; src: url(blocks.ttf); unicode-range: U+61-7A } @font-face { font-family: R; src: url(missing.ttf); unicode-range: U+30-39 }</style>
         <script>globalThis.out = [];</script>",
    );
    let first = eval(
        &mut h,
        "const syntax = (f) => { try { document.fonts.check(f); return 'no error'; } catch (e) { return e.name; } };
         return [document.fonts.check('20px R', 'a'), document.fonts.check('20px R', '1'), document.fonts.check('20px R'), document.fonts.check('20px NoSuch', 'a'),
           document.fonts.check('bold 12px/2 serif'), document.fonts.check('20px R', '\\u4e2d'), syntax('R'), syntax('20px'), syntax('inherit'), syntax('20px R !important')]",
    );
    // The text of `check` is a space if the call gives none: no range of the faces of R has it.
    assert_eq!(first, r#"[false,false,true,true,true,true,"SyntaxError","SyntaxError","SyntaxError","SyntaxError"]"#);
    eval(
        &mut h,
        "document.fonts.load('italic 20px R', 'abc').then((faces) => out.push('loaded ' + faces.length + ' ' + faces[0].status + ' ' + faces[0].unicodeRange));
         document.fonts.load('20px R', '9').then(() => out.push('digits resolved'), (e) => out.push('digits ' + e.name));
         document.fonts.load('20px Nothing').then((faces) => out.push('nothing ' + faces.length));
         document.fonts.load('nope').catch((e) => out.push('syntax ' + e.name));",
    );
    assert_eq!(eval(&mut h, "return out.sort()"), r#"["digits NetworkError","loaded 1 loaded U+61-7A","nothing 0","syntax SyntaxError"]"#);
    assert_eq!(eval(&mut h, "return [document.fonts.check('20px R'), document.fonts.check('20px R', 'a'), document.fonts.check('20px R', '1')]"), "[true,true,false]");
}

#[test]
fn the_load_event_class_and_the_interfaces() {
    let (mut h, _text) = start();
    load(&mut h, "");
    let out = eval(
        &mut h,
        &format!(
            "const face = new FontFace('E', {TTF_JS});
             const e = new FontFaceSetLoadEvent('loadingdone', {{ fontfaces: [face] }});
             const empty = new FontFaceSetLoadEvent('x');
             const errors = [];
             for (const f of [() => new FontFaceSetLoadEvent('x', {{ fontfaces: [1] }}), () => FontFaceSet.prototype.add.call({{}}, face), () => new FontFaceSet([]),
               () => document.fonts.add({{}}), () => Object.getOwnPropertyDescriptor(FontFace.prototype, 'status').get.call({{}}), () => new FontFace('a')]) {{
               try {{ f(); errors.push('none'); }} catch (x) {{ errors.push(x.name); }}
             }}
             return [e.type, e.fontfaces.length, e.fontfaces[0] === face, Object.isFrozen(e.fontfaces), empty.fontfaces.length, errors,
               Object.prototype.toString.call(document.fonts), Object.prototype.toString.call(face), document.fonts instanceof EventTarget,
               document.fonts === document.fonts, typeof document.fonts[Symbol.iterator]]"
        ),
    );
    assert_eq!(
        out,
        r#"["loadingdone",1,true,true,0,["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError"],"[object FontFaceSet]","[object FontFace]",true,true,"function"]"#
    );
}

#[test]
fn a_document_that_a_script_made_has_its_own_set() {
    let (mut h, _text) = start();
    load(&mut h, "<style>@font-face { font-family: R; src: url(blocks.ttf) }</style>");
    let out = eval(
        &mut h,
        &format!(
            "const other = document.implementation.createHTMLDocument('');
             const face = new FontFace('O', {TTF_JS});
             other.fonts.add(face);
             return [other.fonts === document.fonts, other.fonts.size, document.fonts.size, other.fonts.status, other.fonts.has(face), document.fonts.has(face)]"
        ),
    );
    assert_eq!(out, r#"[false,1,1,"loaded",true,false]"#);
}

// ---- Attacks ----

#[test]
fn a_face_of_another_origin_needs_cors() {
    let (mut h, text) = start();
    h.net.respond("GET", "http://fonts.test/closed.ttf", ScriptedResponse::new(200, "font/ttf", BLOCKS));
    h.net.respond("GET", "http://fonts.test/open.ttf", ScriptedResponse::new(200, "font/ttf", BLOCKS).header("Access-Control-Allow-Origin", "*"));
    load(&mut h, "<script>globalThis.out = []; document.cookie = 'session=1';</script>");
    eval(
        &mut h,
        "for (const name of ['closed', 'open']) {
           new FontFace(name, `url(http://fonts.test/${name}.ttf)`).load().then((f) => out.push(name + ' ' + f.status), (e) => out.push(name + ' ' + e.name));
         }",
    );
    assert_eq!(out(&mut h), r#"["closed NetworkError","open loaded"]"#);
    let requests: Vec<_> = h.net.take_requests().into_iter().filter(|r| r.kind == ResourceKind::Font).collect();
    assert_eq!(requests.len(), 2);
    for r in &requests {
        let header = |name: &str| r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        assert_eq!(header("Origin").as_deref(), Some(ORIGIN));
        assert_eq!(header("Cookie"), None);
    }
    assert_eq!(text.web_fonts().iter().map(|f| f.family.clone()).collect::<Vec<_>>(), ["open"]);
}

#[test]
fn a_face_belongs_to_the_document_that_made_it() {
    let (mut h, _text) = start();
    h.net.respond("GET", &format!("{ORIGIN}/frame"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}<span id=f style='font-family: Shared'>ab</span>")));
    load(
        &mut h,
        &format!("<span id=t style='font-family: Shared'>ab</span><iframe src=/frame></iframe><script>const face = new FontFace('Shared', {TTF_JS}); document.fonts.add(face);</script>"),
    );
    // The face of the page does not draw the text of the frame, and the frame cannot take it into its set.
    let out = eval(
        &mut h,
        "const w = frames[0];
         let error = '';
         try { w.document.fonts.add(face); } catch (e) { error = e.name; }
         return [document.getElementById('t').offsetWidth, w.document.getElementById('f').offsetWidth, error, w.document.fonts.size,
           w.FontFace === FontFace]",
    );
    assert_eq!(out, r#"[40,20,"TypeError",0,false]"#);
}

#[test]
fn the_bytes_of_a_face_count_in_the_blob_budget() {
    let (mut h, text) = start();
    load(&mut h, "");
    h.page.set_blob_limit(4096);
    let before = h.page.blob_memory();
    let out = eval(
        &mut h,
        "const bytes = new Uint8Array(1500); bytes.set([0, 1, 0, 0]);
         const kept = [];
         let error = '';
         try { for (let i = 0; i < 4; i++) kept.push(new FontFace('B' + i, bytes)); } catch (e) { error = e.name; }
         globalThis.kept = kept;
         return [kept.length, error]",
    );
    assert_eq!(out, r#"[2,"RangeError"]"#);
    assert_eq!(h.page.blob_memory() - before, 3000);
    assert_eq!(text.web_fonts().len(), 2);
    // The faces that no script holds give their bytes back, and the host loses their fonts.
    eval(&mut h, "globalThis.kept = null;");
    h.page.gc();
    assert_eq!(h.page.blob_memory(), before);
    eval(&mut h, &format!("new FontFace('C', {TTF_JS});"));
    h.page.gc();
    eval(&mut h, "new FontFace('D', new Uint8Array([9]));");
    assert!(text.web_fonts().is_empty(), "{:?}", text.web_fonts());
    // A file larger than the limit of one font file is an error, and it takes no memory.
    let large = eval(&mut h, &format!("const b = new Uint8Array({} + 1); b.set([0, 1, 0, 0]); return new FontFace('L', b).status", gloria::font::MAX_FONT_FILE_BYTES));
    assert_eq!(large, r#""error""#);
}

#[test]
fn the_bindings_read_no_member_of_a_script() {
    let (mut h, _text) = start();
    load(&mut h, "<script>globalThis.out = [];</script>");
    // A face with own members and a set with own members: the bindings read the private state.
    let out = eval(
        &mut h,
        &format!(
            "const face = new FontFace('P', {TTF_JS});
             for (const k of ['status', 'family', 'loaded', 'load', 'weight']) Object.defineProperty(face, k, {{ get() {{ throw new Error('read ' + k); }} }});
             for (const k of ['has', 'size', 'status', 'add']) Object.defineProperty(document.fonts, k, {{ get() {{ throw new Error('read ' + k); }} }});
             FontFaceSet.prototype.add.call(document.fonts, face);
             const size = Object.getOwnPropertyDescriptor(FontFaceSet.prototype, 'size').get.call(document.fonts);
             const found = FontFaceSet.prototype.check.call(document.fonts, '20px P', 'a');
             return [size, found]"
        ),
    );
    assert_eq!(out, "[1,true]");
}
