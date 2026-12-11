//! The loading of sub-resources that a script starts or reads: style sheets and images that a script inserts,
//! the `Image` constructor, `img.complete`, `noscript`, `base`, `template`, modules, and the `load` event of an `iframe`.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::page::LogLevel;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn log(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|e| format!("{}{}", if e.level == LogLevel::Error { "ERROR " } else { "" }, e.text)).collect()
}

/// A PNG image of 2 by 1 pixels.
fn png() -> Vec<u8> {
    include_bytes!("pages/dot.png").to_vec()
}

fn js(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", text.as_bytes())
}

#[test]
fn a_script_inserts_a_style_sheet_and_an_image() {
    let mut h = empty();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(
            "<!doctype html><body><p id=p>text</p><script>
               var log = [];
               const link = document.createElement('link');
               link.rel = 'stylesheet'; link.href = '/late.css';
               link.onload = () => log.push('css load ' + getComputedStyle(document.getElementById('p')).marginLeft);
               document.head.append(link);
               const missing = document.createElement('link');
               missing.rel = 'stylesheet'; missing.href = '/missing.css';
               missing.onerror = () => log.push('css error');
               document.head.append(missing);
               const img = document.createElement('img');
               img.onload = () => log.push('img load ' + img.naturalWidth + 'x' + img.naturalHeight + ' ' + img.complete);
               img.src = '/dot.png';
               log.push('img before ' + img.complete + ' ' + img.naturalWidth);
               document.body.append(img);
               const broken = new Image();
               broken.onerror = () => log.push('image error ' + broken.complete + ' ' + broken.naturalWidth);
               broken.src = '/broken.png';
               const free = new Image(5, 6);
               free.addEventListener('load', () => log.push('image load ' + free.width + ' ' + free.naturalWidth));
               free.src = '/dot.png?2';
               addEventListener('load', () => log.push('window load'));
             </script></body>",
        ),
    );
    h.net.respond("GET", &url("/late.css"), ScriptedResponse::new(200, "text/css", b"#p { margin-left: 30px }"));
    h.net.respond("GET", &url("/missing.css"), ScriptedResponse::new(404, "text/plain", b"no"));
    h.net.respond("GET", &url("/dot.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &url("/dot.png?2"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &url("/broken.png"), ScriptedResponse::new(200, "image/png", b"not an image"));
    h.page.navigate(&url("/page"));
    h.settle();
    let mut seen: Vec<String> = serde_free(&eval(&mut h, "return log;"));
    let last = seen.pop();
    seen.sort();
    assert_eq!(seen, ["css error", "css load 30px", "image error true 0", "image load 5 2", "img before false 0", "img load 2x1 true"]);
    // The `load` event of the window waits for the sub-resources that the script started.
    assert_eq!(last.as_deref(), Some("window load"));
    let _ = log(&mut h);
}

/// Reads a JSON array of strings without a JSON library.
fn serde_free(text: &str) -> Vec<String> {
    text.trim_matches(['[', ']']).split("\",\"").map(|s| s.trim_matches('"').to_string()).filter(|s| !s.is_empty()).collect()
}

#[test]
fn the_document_reads_noscript_base_and_template() {
    let mut h = empty();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond(
        "GET",
        &url("/dir/page"),
        ScriptedResponse::html(
            "<!doctype html><head><base href='/assets/'><noscript><link rel=stylesheet href='/noscript.css'></noscript></head>
             <body><noscript><p id=no>Turn scripts on.</p></noscript>
             <template id=t><p class=row>row <b>bold</b></p><script>window.ranInTemplate = true;</script></template>
             <a id=a href='next'>next</a><img id=i src='dot.png'>
             <script src='app.js'></script></body>",
        ),
    );
    h.net.respond("GET", &url("/assets/app.js"), js("var fromBase = document.currentScript.src;"));
    h.net.respond("GET", &url("/assets/dot.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.page.navigate(&url("/dir/page"));
    h.settle();
    let out = eval(
        &mut h,
        "const t = document.getElementById('t');
         const before = typeof ranInTemplate;
         const copy = t.content.cloneNode(true);
         document.body.append(copy);
         const no = document.body.querySelector('noscript');
         return [fromBase, document.baseURI, document.getElementById('a').href, document.getElementById('i').naturalWidth, location.href,
                 document.getElementById('no'), no.textContent.includes('Turn scripts on.'), no.firstElementChild, getComputedStyle(no).display,
                 t.childNodes.length, t.content.nodeType, t.content.querySelectorAll('p, b').length, document.querySelectorAll('p.row').length, before, typeof ranInTemplate, t.innerHTML.includes('<b>bold</b>')];",
    );
    assert_eq!(
        out,
        format!(r#"["{ORIGIN}/assets/app.js","{ORIGIN}/assets/","{ORIGIN}/assets/next",2,"{ORIGIN}/dir/page",null,true,null,"none",0,11,2,1,"undefined","boolean",true]"#)
    );
    // The page did not ask for the style sheet in `noscript`.
    assert!(!h.net.take_requests().iter().any(|r| r.url.contains("noscript.css")));
    // A script in the content of a template does not run. Its copy runs when a script puts it in the document.
    let shown = h.texts().join(" ");
    assert!(!shown.contains("Turn scripts on."), "{shown}");
}

#[test]
fn a_module_script_loads_its_imports() {
    let mut h = empty();
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(
            "<!doctype html><body>
             <script type=module src='/js/main.js'></script>
             <script type=module>import { twice } from './js/math.js'; console.log('inline module', twice(4), import.meta.url);</script>
             <script>console.log('classic first');</script>
             <script type=module>
               const m = await import('./js/late.js');
               console.log('dynamic', m.default, m.where);
               try { await import('./js/none.js'); } catch (e) { console.log('dynamic error', e.name); }
             </script>
             <script nomodule>console.log('nomodule must not run');</script></body>",
        ),
    );
    h.net.respond("GET", &url("/js/main.js"), js("import { twice } from './math.js'; import data from './data.json' with { type: 'json' }; console.log('main', twice(data.n), import.meta.url);"));
    h.net.respond("GET", &url("/js/math.js"), js("console.log('math runs one time'); export const twice = (n) => n * 2;"));
    h.net.respond("GET", &url("/js/data.json"), ScriptedResponse::new(200, "application/json", br#"{"n": 21}"#));
    h.net.respond("GET", &url("/js/late.js"), js("export default 'late'; export const where = import.meta.url;"));
    h.page.navigate(&url("/page"));
    h.settle();
    assert_eq!(
        log(&mut h),
        [
            "classic first".to_string(),
            "math runs one time".to_string(),
            format!("main 42 {ORIGIN}/js/main.js"),
            format!("inline module 8 {ORIGIN}/page"),
            format!("dynamic late {ORIGIN}/js/late.js"),
            "dynamic error TypeError".to_string(),
        ]
    );
    let requests: Vec<String> = h.net.take_requests().into_iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).collect();
    assert_eq!(requests.iter().filter(|u| u.as_str() == "/js/math.js").count(), 1, "{requests:?}");
}

#[test]
fn an_iframe_gets_a_load_event_and_the_window_waits_for_it() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/inner"), ScriptedResponse::html("<!doctype html><title>inner</title>"));
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/page"),
        ScriptedResponse::html(
            "<!doctype html><body><iframe id=f src='/inner' width=200 height=100 onload=\"log.push('frame load')\"></iframe><script>
               var log = [];
               addEventListener('load', () => {
                 log.push('window load');
                 const late = document.createElement('iframe');
                 late.onload = () => log.push('late frame load');
                 document.body.append(late);
               });
             </script></body>",
        ),
    );
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h.settle();
    let out = eval(&mut h, "const f = document.getElementById('f'); return [log, f.getBoundingClientRect().width, f.contentDocument.title, f.contentWindow.parent === window];");
    assert_eq!(out, r#"[["frame load","window load","late frame load"],204,"inner",true]"#);
    // The page asks for the document of the frame one time. The other tests of frames are in `frames.rs`.
    assert_eq!(h.net.take_requests().iter().filter(|r| r.url.ends_with("/inner")).count(), 1);
}

#[test]
fn set_attribute_loads_an_image_that_is_not_in_the_document() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/dot.png"), ScriptedResponse::new(200, "image/png", &png()));
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html("<!doctype html><body><script>
        var log = [];
        const a = document.createElement('img');
        a.onload = () => log.push('a ' + a.naturalWidth + 'x' + a.naturalHeight + ' ' + a.complete);
        a.setAttribute('src', '/dot.png');
        const b = document.createElement('img');
        b.onerror = () => log.push('b error');
        b.setAttribute('src', '/none.png');
        const c = new Image();
        c.onload = () => log.push('c load');
        c.src = '/dot.png';
    </script></body>"));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    let mut got: Vec<String> = serde_free(&eval(&mut h, "return log"));
    got.sort();
    assert_eq!(got, ["a 2x1 true", "b error", "c load"]);
}

/// The acceptance run found this with a real page. The GC freed an `Image` that a script made and did not keep:
/// the element was not a root in the task that set its `src`, and the list of the `load` events was not a root
/// while the first event ran.
#[test]
fn the_gc_keeps_an_image_that_waits_for_its_load_event() {
    let mut h = empty();
    h.page.set_engine_setup(Box::new(|engine| engine.set_gc_stress(1)));
    let url = |path: &str| format!("{ORIGIN}{path}");
    h.net.respond(
        "GET",
        &url("/page"),
        ScriptedResponse::html(
            "<!doctype html><body><script>
               var count = 0;
               for (let i = 0; i < 4; i++) {
                 const image = new Image();
                 image.onload = () => { count += 1; const junk = []; for (let j = 0; j < 2000; j++) junk.push({ j }); };
                 image.src = '/dot.png?' + i;
               }
             </script></body>",
        ),
    );
    for i in 0..4 {
        h.net.respond("GET", &url(&format!("/dot.png?{i}")), ScriptedResponse::new(200, "image/png", &png()));
    }
    h.page.navigate(&url("/page"));
    h.settle();
    assert_eq!(eval(&mut h, "return count"), "4");
}
