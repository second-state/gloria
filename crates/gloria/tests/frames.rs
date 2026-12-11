//! Frames: the documents of `iframe` elements. Each frame has its own realm and its own document in the heap of
//! the page, and a frame loads only a document with the origin of the page (docs/browser-design.md, section 9).
//! The tests of the origin check are in `frames_security.rs`.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::{InputEvent, LogLevel};
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Runs a script in the document of the frame with this index.
fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

/// Loads a page at `/` whose resources are the given paths.
fn page(html: &str, files: &[(&str, &str)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html(html));
    for (path, body) in files {
        h.net.respond("GET", &url(path), ScriptedResponse::html(body));
    }
    h.page.navigate(&url("/"));
    h.settle();
    h.settle();
    h
}

fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|e| e.level == LogLevel::Error).map(|e| e.text).collect()
}

fn texts(h: &Harness) -> Vec<(String, f32, f32)> {
    // The text items of the display list with the place that the transforms of the frames give them.
    let mut out = Vec::new();
    let mut offsets = vec![(0.0f32, 0.0f32)];
    for item in &h.page.display_list().items {
        match item {
            DisplayItem::PushTransform { matrix } => {
                let (x, y) = offsets[offsets.len() - 1];
                offsets.push((x + matrix[4], y + matrix[5]));
            }
            DisplayItem::PopTransform => {
                offsets.pop();
            }
            DisplayItem::Text { text, origin, .. } => {
                let (x, y) = offsets[offsets.len() - 1];
                out.push((text.to_string(), origin.x + x, origin.y + y));
            }
            _ => {}
        }
    }
    out
}

#[test]
fn a_frame_loads_a_document_of_the_same_origin() {
    let mut h = page(
        "<!doctype html><body><script>var log = [];</script>
         <iframe id=f src='/inner' onload=\"log.push('frame load')\"></iframe>
         <script>addEventListener('load', () => log.push('window load'));</script></body>",
        &[("/inner", "<!doctype html><title>Inner</title><body><p id=p>inner text</p><script>var answer = 42; parent.log.push('inner script');</script></body>")],
    );
    assert_eq!(errors(&mut h), Vec::<String>::new());
    assert_eq!(eval(&mut h, "return log"), r#"["inner script","frame load","window load"]"#);
    let out = eval(
        &mut h,
        "const f = document.getElementById('f'); const w = f.contentWindow, d = f.contentDocument;
         return [w.answer, d.getElementById('p').textContent, d.title, w.location.href, w.document === d, w !== window, w.parent === window, w.top === window,
                 w.frameElement === f, window.length, window[0] === w, frames[0] === w, w.self === w, w.length, parent === window, top === window, frameElement];",
    );
    assert_eq!(out, r#"[42,"inner text","Inner","http://portal.test/inner",true,true,true,true,true,1,true,true,true,0,true,true,null]"#);
    // The request of the frame has the cookies of the page and the URL of the page as its referrer.
    let requests = h.net.take_requests();
    let inner = requests.iter().find(|r| r.url == url("/inner")).expect("the page asks for the document of the frame");
    assert!(inner.headers.iter().any(|(n, v)| n == "Referer" && v == &url("/")));
    // The host gets the events of the document of the page only.
    let events = h.page.take_events();
    assert!(!events.iter().any(|e| matches!(e, PageEvent::NavigationCommitted { url, .. } if url.contains("inner"))), "{events:?}");
    assert_eq!(h.page.url(), url("/"));
}

#[test]
fn a_frame_has_its_own_globals() {
    let mut h = page(
        "<!doctype html><body><iframe id=f src='/inner'></iframe><script>var shared = 'outer';</script></body>",
        &[("/inner", "<!doctype html><body><script>var own = [1, 2]; var made = document.createElement('p');</script></body>")],
    );
    let out = eval(
        &mut h,
        "const w = document.getElementById('f').contentWindow;
         return [w.Array !== Array, w.own instanceof Array, w.own instanceof w.Array, w.shared === undefined, w.Object.getPrototypeOf(w.made) === w.HTMLParagraphElement.prototype,
                 w.made instanceof HTMLParagraphElement, w.document !== document, w.history !== history, w.setTimeout !== setTimeout, typeof w.fetch];",
    );
    assert_eq!(out, r#"[true,false,true,true,true,false,true,true,true,"function"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [parent.shared, typeof own, location.pathname, document.URL]"), r#"["outer","object","/inner","http://portal.test/inner"]"#);
}

#[test]
fn a_frame_without_src_and_a_frame_with_srcdoc() {
    let mut h = page(
        "<!doctype html><body><script>var log = [];</script>
         <iframe id=a onload=\"log.push('a')\"></iframe>
         <iframe id=b src='about:blank' onload=\"log.push('b')\"></iframe>
         <iframe id=c srcdoc=\"<p id=p>from srcdoc</p><script>parent.log.push('c script ' + document.URL)</script>\" onload=\"log.push('c')\"></iframe></body>",
        &[],
    );
    assert_eq!(errors(&mut h), Vec::<String>::new());
    let out = eval(
        &mut h,
        "const [a, b, c] = ['a', 'b', 'c'].map((id) => document.getElementById(id));
         return [log.slice().sort(), a.contentDocument.URL, a.contentDocument.body !== null, a.contentDocument.readyState, b.contentWindow.location.href,
                 c.contentDocument.getElementById('p').textContent, c.contentDocument.URL, c.contentDocument.baseURI, window.length];",
    );
    assert_eq!(out, r#"[["a","b","c","c script about:srcdoc"],"about:blank",true,"complete","about:blank","from srcdoc","about:srcdoc","http://portal.test/",3]"#);
    // No frame sent a request.
    assert_eq!(h.net.take_requests().iter().filter(|r| r.url != url("/")).count(), 0);
}

#[test]
fn a_script_makes_a_frame_and_writes_its_document() {
    let mut h = page("<!doctype html><body></body>", &[]);
    let out = eval(
        &mut h,
        "const f = document.createElement('iframe');
         const before = f.contentWindow;
         document.body.append(f);
         const w = f.contentWindow, d = f.contentDocument;
         d.body.innerHTML = '<p id=p>made</p>';
         w.value = 7;
         return [before, d.URL, d.getElementById('p').textContent, w.value, w.parent === window, f.contentWindow === w];",
    );
    assert_eq!(out, r#"[null,"about:blank","made",7,true,true]"#);
    h.settle();
    // The first document stays: the page does not load a second `about:blank`.
    assert_eq!(eval(&mut h, "return document.querySelector('iframe').contentWindow.value"), "7");
    assert!(texts(&h).iter().any(|t| t.0 == "made"), "{:?}", texts(&h));
}

#[test]
fn the_layout_of_a_frame_has_its_own_viewport() {
    let mut h = page(
        &format!("<!doctype html>{PLAIN}<body><div style='height:40px'></div><iframe id=f src='/inner' width=200 height=100 style='border:2px solid black;margin-left:30px;vertical-align:top'></iframe><iframe id=d src='/inner'></iframe></body>"),
        &[(
            "/inner",
            "<!doctype html><style>html,body{margin:0;font-size:20px;line-height:20px} #wide{display:none} @media (min-width: 250px){#wide{display:block}} #half{width:50vw;height:50vh}</style>
             <body><div id=half>half</div><div id=wide>wide</div><div style='height:400px'></div><p id=low>low</p></body>",
        )],
    );
    let f = h.rect("f");
    assert_eq!((f.x, f.y, f.width, f.height), (30.0, 40.0, 204.0, 104.0));
    // The default size is 300 by 150.
    let d = h.rect("d");
    assert_eq!((d.width, d.height), (304.0, 154.0));
    let read = "const r = document.getElementById('half').getBoundingClientRect(); return [innerWidth, innerHeight, r.left, r.top, r.width, r.height, getComputedStyle(document.getElementById('wide')).display, matchMedia('(min-width: 250px)').matches];";
    assert_eq!(eval_frame(&mut h, 0, read), r#"[200,100,0,0,100,50,"none",false]"#);
    assert_eq!(eval_frame(&mut h, 1, read), r#"[300,150,0,0,150,75,"block",true]"#);
    // The text of the frame is in the display list of the page, inside the content box of the element.
    let text = texts(&h);
    let half = text.iter().find(|t| t.0 == "half").expect("the list has the text of the frame");
    assert_eq!(half.1, 32.0);
    assert!(half.2 > 42.0 && half.2 < 62.0, "{half:?}");
    // A change of the size of the element is a `resize` of the frame.
    eval_frame(&mut h, 0, "window.sizes = []; addEventListener('resize', () => sizes.push(innerWidth)); return 0;");
    eval(&mut h, "document.getElementById('f').width = 260; return 0;");
    h.settle();
    assert_eq!(eval_frame(&mut h, 0, "return [sizes, getComputedStyle(document.getElementById('wide')).display]"), r#"[[260],"block"]"#);
    // The frame scrolls by itself.
    eval_frame(&mut h, 0, "scrollTo(0, 50); return 0;");
    h.settle();
    assert_eq!(eval_frame(&mut h, 0, "return [scrollY, document.getElementById('half').getBoundingClientRect().top]"), "[50,-50]");
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn the_pointer_and_the_keyboard_go_into_a_frame() {
    let mut h = page(
        &format!("<!doctype html>{PLAIN}<body><input id=before><br><iframe id=f src='/inner' width=300 height=100 style='border:0;margin-left:20px;vertical-align:top'></iframe><br><input id=after></body>"),
        &[(
            "/inner",
            "<!doctype html><style>html,body{margin:0;font-size:20px;line-height:20px} input,button{font:20px/20px monospace;border:0;padding:0;margin:0;vertical-align:top}</style>
             <body><input id=name><br><button id=go onclick=\"clicks.push(event.clientX + ',' + event.clientY)\">Go</button><div style='height:500px'></div>
             <script>var clicks = [], keys = []; addEventListener('keydown', (e) => keys.push(e.key));</script></body>",
        )],
    );
    // The frame is at (20, 20). The button is on its second line.
    h.clock.advance(1000.0);
    h.click(25.0, 45.0);
    assert_eq!(eval_frame(&mut h, 0, "return clicks"), r#"["5,25"]"#);
    assert_eq!(eval(&mut h, "return document.activeElement.id"), r#""f""#);
    // A click on the text field of the frame gives it the focus, and the text goes to it.
    h.clock.advance(1000.0);
    h.click(30.0, 25.0);
    h.text("abc");
    assert_eq!(eval_frame(&mut h, 0, "return [document.activeElement.id, document.getElementById('name').value]"), r#"["name","abc"]"#);
    assert_eq!(h.value("before"), "");
    // The host gets the place of the text field in the viewport of the page.
    let state = h.page.text_input_state().expect("a text control has the focus");
    assert_eq!((state.rect.x, state.rect.y, state.value.as_str()), (20.0, 20.0, "abc"));
    h.key("x");
    // The text came without a key, so it has the key of an on-screen keyboard.
    assert_eq!(eval_frame(&mut h, 0, "return keys"), r#"["Unidentified","x"]"#);
    // The wheel scrolls the frame. At the end of the frame it scrolls the page.
    h.page.handle_event(InputEvent::Wheel { x: 100.0, y: 60.0, dx: 0.0, dy: 40.0 });
    h.settle();
    assert_eq!(eval_frame(&mut h, 0, "return scrollY"), "40");
    assert_eq!(h.page.scroll_offset().y, 0.0);
    // The Tab key goes through the frame: from the field to the button, then to the field after the frame.
    h.key("Tab");
    assert_eq!(eval_frame(&mut h, 0, "return document.activeElement.id"), r#""go""#);
    h.key("Tab");
    assert_eq!(eval(&mut h, "return document.activeElement.id"), r#""after""#);
    h.key("Shift+Tab");
    assert_eq!(eval(&mut h, "return document.activeElement.id"), r#""f""#);
    assert_eq!(eval_frame(&mut h, 0, "return document.activeElement.id"), r#""go""#);
    h.key("Shift+Tab");
    h.key("Shift+Tab");
    assert_eq!(eval(&mut h, "return document.activeElement.id"), r#""before""#);
    // A click in the page takes the keyboard from the frame.
    h.clock.advance(1000.0);
    h.click_id("after");
    h.text("z");
    assert_eq!(h.value("after"), "z");
    assert_eq!(eval_frame(&mut h, 0, "return document.getElementById('name').value"), r#""abc""#);
}

#[test]
fn frames_send_messages() {
    let mut h = page(
        "<!doctype html><body><iframe id=f name=kid src='/inner'></iframe><script>
           var got = [];
           addEventListener('message', (e) => got.push([e.data, e.origin, e.source === document.getElementById('f').contentWindow]));
         </script></body>",
        &[(
            "/inner",
            "<!doctype html><body><script>
               var got = [];
               addEventListener('message', (e) => { got.push([e.data.n, e.origin, e.source === parent, e.data instanceof Object]); e.source.postMessage('answer ' + e.data.n, e.origin); });
             </script></body>",
        )],
    );
    eval(
        &mut h,
        "const w = document.getElementById('f').contentWindow;
         w.postMessage({ n: 1 }, '*');
         w.postMessage({ n: 2 }, 'http://portal.test');
         w.postMessage({ n: 3 }, 'http://other.test');
         w.postMessage({ n: 4 }, '/');
         return 0;",
    );
    h.settle();
    h.settle();
    // The data is a clone in the realm of the frame. A message for another origin does not come.
    assert_eq!(eval_frame(&mut h, 0, "return got"), r#"[[1,"http://portal.test",true,true],[2,"http://portal.test",true,true],[4,"http://portal.test",true,true]]"#);
    assert_eq!(eval(&mut h, "return got"), r#"[["answer 1","http://portal.test",true],["answer 2","http://portal.test",true],["answer 4","http://portal.test",true]]"#);
    // The window has a property for the name of the frame.
    assert_eq!(eval(&mut h, "return [kid === document.getElementById('f').contentWindow, frames.kid === frames[0]]"), "[true,true]");
}

#[test]
fn a_frame_loads_resources_and_runs_timers() {
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<!doctype html><body><iframe id=f src='/dir/inner'></iframe></body>").header("Set-Cookie", "sid=1; Path=/"));
    h.net.respond(
        "GET",
        &url("/dir/inner"),
        ScriptedResponse::html(
            "<!doctype html><link rel=stylesheet href='style.css'><body><p id=p>x</p><script src='code.js'></script><script>
               var ticks = 0; setInterval(() => ticks++, 10);
               var answer = null; fetch('data.json').then((r) => r.json()).then((j) => { answer = j.value; });
               var cookies = document.cookie;
               localStorage.setItem('from', 'frame');
             </script></body>",
        ),
    );
    h.net.respond("GET", &url("/dir/style.css"), ScriptedResponse::new(200, "text/css", b"#p { color: rgb(1, 2, 3) }"));
    h.net.respond("GET", &url("/dir/code.js"), ScriptedResponse::new(200, "text/javascript", b"var fromFile = document.currentScript.src;"));
    h.net.respond("GET", &url("/dir/data.json"), ScriptedResponse::new(200, "application/json", b"{\"value\": 5}"));
    h.page.navigate(&url("/"));
    h.settle();
    h.clock.advance(25.0);
    h.settle();
    assert_eq!(errors(&mut h), Vec::<String>::new());
    let out = eval_frame(&mut h, 0, "return [getComputedStyle(document.getElementById('p')).color, fromFile, ticks >= 1, answer, cookies]");
    assert_eq!(out, r#"["rgb(1, 2, 3)","http://portal.test/dir/code.js",true,5,"sid=1"]"#);
    assert_eq!(eval(&mut h, "return localStorage.getItem('from')"), r#""frame""#);
    let requests = h.net.take_requests();
    for path in ["/dir/inner", "/dir/style.css", "/dir/code.js", "/dir/data.json"] {
        let r = requests.iter().find(|r| r.url == url(path)).unwrap_or_else(|| panic!("no request for {path}"));
        assert!(r.headers.iter().any(|(n, v)| n == "Cookie" && v == "sid=1"), "{path}: {:?}", r.headers);
    }
}

#[test]
fn nested_frames_and_the_limits() {
    // A frame in a frame.
    let mut h = page(
        "<!doctype html><body><iframe id=f src='/a'></iframe></body>",
        &[("/a", "<!doctype html><body><iframe id=g src='/b'></iframe></body>"), ("/b", "<!doctype html><body><script>var depth = [parent !== top, parent.parent === top, top.location.pathname];</script></body>")],
    );
    assert_eq!(eval(&mut h, "return document.getElementById('f').contentWindow[0].depth"), r#"[true,true,"/"]"#);
    assert_eq!(h.page.frame_stats().frames, 2);

    // A document does not show itself, and it does not show a document of a frame around it.
    let mut h = page("<!doctype html><body><iframe src='/'></iframe><iframe src='/a'></iframe></body>", &[("/a", "<!doctype html><body><iframe src='/'></iframe><iframe src='/a#x'></iframe></body>")]);
    assert_eq!(h.page.frame_stats().frames, 1);
    let blocked: Vec<String> = h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FrameBlocked { url, .. } = e { Some(url) } else { None }).collect();
    assert_eq!(blocked, [url("/"), url("/"), url("/a#x")]);

    // The depth has a limit: a document that shows another document each time stops at 8 frames.
    let mut h = empty();
    h.net.respond("GET", &url("/"), ScriptedResponse::html("<!doctype html><body><iframe src='/deep?1'></iframe></body>"));
    for n in 1..20 {
        h.net.respond("GET", &url(&format!("/deep?{n}")), ScriptedResponse::html(&format!("<!doctype html><body><iframe src='/deep?{}'></iframe></body>", n + 1)));
    }
    h.page.navigate(&url("/"));
    for _ in 0..8 {
        h.settle();
    }
    assert_eq!(h.page.frame_stats().frames, 8);
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::FrameBlocked { url, .. } if url.ends_with("/deep?9"))));
}

#[test]
fn a_target_names_a_frame() {
    let mut h = page(
        &format!(
            "<!doctype html>{PLAIN}<body><a id=link href='/one' target=kid>one</a> <a id=blank href='/two' target=_blank>two</a>
             <form action='/three' target=kid><input name=q value=1><button id=send>Go</button></form>
             <iframe id=f name=kid src='/zero' width=300 height=60></iframe></body>"
        ),
        &[
            ("/zero", "<!doctype html><body>zero</body>"),
            ("/one", "<!doctype html><body>one</body>"),
            ("/two", "<!doctype html><body>two</body>"),
            ("/three?q=1", "<!doctype html><body>three <a id=up href='/four' target=_top>up</a><a id=par href='/five' target=_parent>par</a></body>"),
            ("/four", "<!doctype html><body>four</body>"),
            ("/six", "<!doctype html><body>six</body>"),
        ],
    );
    let inner = |h: &mut Harness| eval(h, "return document.getElementById('f').contentWindow.location.pathname");
    h.click_id("link");
    h.settle();
    assert_eq!(inner(&mut h), r#""/one""#);
    assert_eq!(h.page.url(), url("/"));
    h.click_id("send");
    h.settle();
    assert_eq!(inner(&mut h), r#""/three""#);
    // `window.open` with the name of a frame navigates the frame, and gives its window.
    assert_eq!(eval(&mut h, "const w = open('/six', 'kid'); return [w === document.getElementById('f').contentWindow, open('/x', 'nobody')];"), "[true,null]");
    h.settle();
    assert_eq!(inner(&mut h), r#""/six""#);
    assert!(h.page.take_events().contains(&PageEvent::OpenUrlRequest { url: url("/x") }));
    // `_top` from the frame navigates the page.
    eval(&mut h, "document.getElementById('f').contentWindow.location = '/three?q=1'; return 0;");
    h.settle();
    assert_eq!(inner(&mut h), r#""/three""#);
    h.page.eval_in_frame(0, "document.getElementById('up').click()").unwrap();
    h.settle();
    assert_eq!(h.page.url(), url("/four"));
    assert_eq!(h.page.frame_stats().frames, 0);
}

#[test]
fn a_frame_that_goes_away_is_collected() {
    let mut h = page(
        "<!doctype html><body><p id=p>text</p></body>",
        &[("/inner", "<!doctype html><body><div><p>a</p><p>b</p></div><iframe src='/leaf'></iframe><script>var n = 0; setInterval(() => n++, 5); fetch('/slow');</script></body>"), ("/leaf", "<!doctype html><body><p>leaf</p></body>")],
    );
    h.net.hold("GET", &url("/slow"));
    h.page.gc();
    let before = h.page.frame_stats();
    assert_eq!((before.realms, before.frames, before.timers), (1, 0, 0));
    eval(&mut h, "const f = document.createElement('iframe'); f.src = '/inner'; f.id = 'f'; document.body.append(f); return 0;");
    h.settle();
    h.settle();
    // The first document of each frame (`about:blank`) is not in use any more.
    h.page.gc();
    let with = h.page.frame_stats();
    assert_eq!((with.realms, with.frames, with.timers), (3, 2, 1));
    assert!(with.nodes > before.nodes + 8);
    assert!(h.page.is_loading());
    // The element leaves the document: the timers stop, the request ends, and the GC frees the realms.
    eval(&mut h, "document.getElementById('f').remove(); return 0;");
    h.settle();
    assert!(!h.page.is_loading());
    h.page.gc();
    let after = h.page.frame_stats();
    assert_eq!(after, before);

    // A navigation of the frame frees the old document. A navigation of the page frees all.
    eval(&mut h, "const f = document.createElement('iframe'); f.src = '/inner'; f.id = 'f'; document.body.append(f); return 0;");
    h.settle();
    h.settle();
    eval(&mut h, "document.getElementById('f').src = '/leaf'; return 0;");
    h.settle();
    h.settle();
    h.page.gc();
    let moved = h.page.frame_stats();
    assert_eq!((moved.realms, moved.frames, moved.timers), (2, 1, 0));
    h.page.navigate(&url("/leaf"));
    h.settle();
    h.page.gc();
    let end = h.page.frame_stats();
    assert_eq!((end.realms, end.frames, end.timers), (1, 0, 0));
}
