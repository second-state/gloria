//! The stack guard in the page: deep input on a thread with a small stack does not overflow the stack.
//! A stack overflow stops the test process, so a test that ends passed this part.
//! `scripts/stack-probe.sh` runs more cases, each in its own process and with four stack sizes.

mod common;

use common::Harness;

/// A debug build needs approximately eight times as much stack for the same depth.
const SMALL: usize = if cfg!(debug_assertions) { 2 << 20 } else { 256 << 10 };

/// Load `html` on a thread with a stack of `stack` bytes, and give the page to `f`.
fn on_stack<T: Send + 'static>(stack: usize, html: String, f: impl FnOnce(&mut Harness) -> T + Send + 'static) -> T {
    let run = move || {
        let mut h = common::empty();
        // The host states the stack of its thread. The start of the thread used a part of it.
        h.page.set_stack_budget(stack - 4096);
        h.page.load_html(&html, &format!("{}/", common::ORIGIN));
        h.settle();
        let out = f(&mut h);
        // The host functions of a frame.
        let _ = h.page.display_list().items.len();
        let _ = h.page.hit_test(5.0, 5.0);
        h.page.gc();
        out
    };
    std::thread::Builder::new().stack_size(stack).spawn(run).expect("a thread").join().expect("the thread did not panic")
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| format!("error: {e}"))
}

/// A script that makes `n` nested elements below the body. `d` is the deepest one.
fn deep(n: usize, tag: &str, style: &str) -> String {
    format!("var d=document.body;for(var i=0;i<{n};i++){{var c=document.createElement('{tag}');c.style.cssText='{style}';d.appendChild(c);d=c}} d.textContent='x';")
}

#[test]
fn the_parser_limits_the_depth_of_the_open_elements() {
    let html = format!("{}x", "<div>".repeat(20_000));
    let r = on_stack(SMALL, html, |h| {
        let depth = eval(h, "var n=0,c=document.body;while(c.firstElementChild){c=c.firstElementChild;n++} n");
        let count = eval(h, "document.getElementsByTagName('div').length");
        let text = eval(h, "document.body.textContent");
        (depth, count, text)
    });
    // An element below the limit of 512 open elements is a child of the element at the limit.
    // The document, `html`, and `body` are above the first `div`.
    let depth: u32 = r.0.parse().expect("a number");
    assert!((gloria::html::MAX_DEPTH - 4..gloria::html::MAX_DEPTH).contains(&depth), "depth {depth}");
    assert_eq!(r.1, "20000");
    assert_eq!(r.2, "x");
}

#[test]
fn inner_html_has_the_same_limit() {
    let r = on_stack(SMALL, "<body>".to_string(), |h| {
        let set = format!("document.body.innerHTML='{}x';", "<span>".repeat(20_000));
        eval(h, &format!("{set} var n=0,c=document.body;while(c.firstElementChild){{c=c.firstElementChild;n++}} [n<{}, document.body.innerHTML.length>120000]", gloria::html::MAX_DEPTH))
    });
    assert_eq!(r, "true,true");
}

#[test]
fn dom_operations_work_on_a_deep_tree() {
    let r = on_stack(SMALL, "<body>".to_string(), |h| {
        let build = deep(5000, "div", "");
        let serialize = eval(h, &format!("{build} document.body.innerHTML.length"));
        let text = eval(h, "document.body.textContent");
        let clone = eval(h, "var c=document.body.cloneNode(true),n=0;while(c.firstChild){c=c.firstChild;n++} n");
        let query = eval(h, "[document.querySelectorAll('div').length, d.closest('body')===document.body, document.body.contains(d)]");
        let remove = eval(h, "document.body.firstChild.remove(); [document.body.childNodes.length, d.isConnected]");
        (serialize, text, clone, query, remove)
    });
    // `<div style="">` and `</div>` for each element, and the text.
    assert_eq!(r.0, (5000 * 20 + 1).to_string());
    assert_eq!(r.1, "x");
    assert_eq!(r.2, "5001");
    assert_eq!(r.3, "5000,true,true");
    assert_eq!(r.4, "0,false");
}

#[test]
fn a_deep_tree_is_rendered_to_the_depth_that_the_stack_permits() {
    for style in ["", "display:flex", "display:grid", "display:table", "float:left", "position:absolute", "display:inline-block"] {
        let r = on_stack(SMALL, "<body>".to_string(), move |h| {
            let build = deep(5000, "div", style);
            let first = eval(h, &format!("{build} document.body.firstChild.getBoundingClientRect().width > 0"));
            let deepest = eval(h, "[d.getBoundingClientRect().width, d.offsetWidth, d.getClientRects().length]");
            let items = h.page.display_list().items.len();
            (first, deepest, items)
        });
        // A box that takes its width from its content has no width, because the content at the end is not rendered.
        if matches!(style, "" | "display:flex" | "display:grid") {
            assert_eq!(r.0, "true", "{style}");
        }
        // The deepest element has no box: the page did not render the subtree below the limit of the stack.
        assert_eq!(r.1, "0,0,0", "{style}");
    }
    let r = on_stack(SMALL, "<body>".to_string(), |h| eval(h, &format!("{} d.getBoundingClientRect().width", deep(5000, "span", ""))));
    assert_eq!(r, "0");
}

/// A script that reads the layout starts the cascade and the layout below its own frames, and `pump` starts them
/// higher on the stack. The depth at which the stack guard stops a deep tree must be the same for the two callers:
/// the page keeps the result of the script, and an update from nothing must give the same styles and boxes.
#[test]
fn the_depth_of_a_rendered_tree_does_not_depend_on_the_caller() {
    for style in ["", "display:flex", "display:grid", "display:inline-block"] {
        let r = on_stack(SMALL, "<body>".to_string(), move |h| {
            eval(h, &format!("{} (function f(n) {{ return n ? f(n - 1) : document.body.offsetWidth }})(20)", deep(5000, "div", style)));
            h.page.check_incremental()
        });
        assert_eq!(r, Ok(()), "{style}");
    }
}

#[test]
fn a_tree_of_usual_depth_is_rendered_on_a_small_stack() {
    let html = format!("{}<style>html,body{{margin:0}}</style><p id=p>text</p>{}", "<div>".repeat(12), "</div>".repeat(12));
    let r = on_stack(SMALL, html, |h| {
        let width = eval(h, "document.getElementById('p').getBoundingClientRect().width");
        let hit = h.page.hit_test(5.0, 5.0).is_some();
        (width, hit, h.page.display_list().items.len())
    });
    assert_eq!(r.0, "400");
    assert!(r.1);
    assert!(r.2 >= 1);
}

#[test]
fn css_that_nests_too_deep_is_dropped() {
    let not = format!("{}a{}", ":not(".repeat(5000), ")".repeat(5000));
    let calc = format!("{}1px{}", "calc(".repeat(5000), ")".repeat(5000));
    let blocks = format!("{}{}", "@media all{".repeat(5000), "}".repeat(5000));
    let html = format!("<style>{not}{{color:rgb(1,1,1)}} p{{width:10px;width:{calc}}} {blocks} p{{height:7px}}</style><p id=p style='margin-left:{calc}'>x</p>");
    let r = on_stack(SMALL, html, move |h| {
        let style = eval(h, "var s=getComputedStyle(document.getElementById('p')); [s.width, s.height, s.marginLeft, s.color]");
        let query = eval(h, &format!("try{{document.querySelector('{not}')}}catch(e){{e.name}}"));
        let set = eval(h, &format!("var p=document.getElementById('p');p.style.setProperty('width','{calc}');p.style.width"));
        (style, query, set)
    });
    // The declarations and the rule that nest too deep are not valid. The rules around them apply.
    assert_eq!(r.0, "10px,7px,0px,rgb(0, 0, 0)");
    assert_eq!(r.1, "SyntaxError");
    assert_eq!(r.2, "");
}

#[test]
fn css_at_the_nesting_limit_applies() {
    let n = gloria::css::MAX_NESTING;
    let not = format!("{}b{}", ":not(".repeat(n), ")".repeat(n));
    let calc = format!("{}3px{}", "calc(".repeat(n), ")".repeat(n));
    let html = format!("<style>p{not}{{margin-left:{calc}}}</style><p id=p>x</p>");
    let r = on_stack(SMALL, html, move |h| eval(h, &format!("[getComputedStyle(document.getElementById('p')).marginLeft, document.querySelectorAll('p{not}').length]")));
    // An even number of `:not()` around `b` matches only a `b` element.
    assert_eq!(r, if n.is_multiple_of(2) { "0px,0" } else { "3px,1" });
}

#[test]
fn a_long_chain_of_custom_properties_is_not_a_crash() {
    let chain: String = (1..3000).map(|i| format!("--v{i}:var(--v{});", i - 1)).collect();
    let html = format!("<style>:root{{--v0:5px;{chain}}} p{{margin-left:var(--v2999);height:var(--v3)}}</style><p id=p>x</p>");
    let r = on_stack(SMALL, html, |h| eval(h, "var s=getComputedStyle(document.getElementById('p')); [s.marginLeft, s.height]"));
    // A chain that is too long for the stack is not valid at computed-value time: the margin is the initial value.
    assert!(r == "0px,5px" || r == "5px,5px", "{r}");
}

#[test]
fn script_recursion_in_a_page_is_a_range_error() {
    let r = on_stack(SMALL, "<body><p>a</p>".to_string(), |h| {
        let listener = eval(h, "var b=document.body;b.addEventListener('x',function(){b.dispatchEvent(new Event('x'))});try{b.dispatchEvent(new Event('x'));'done'}catch(e){e.name}");
        let click = eval(h, "b.onclick=function(){b.click()};try{b.click();'done'}catch(e){e.name}");
        let layout = eval(h, "function f(){try{return f()}catch(e){return document.body.firstChild.getBoundingClientRect().width>=0}} f()");
        let clone = eval(h, "var a=[];for(var i=0;i<100000;i++)a=[a];try{structuredClone(a);'done'}catch(e){e.name}");
        let after = eval(h, "document.body.firstChild.textContent");
        (listener, click, layout, clone, after)
    });
    // A listener that throws does not stop the dispatch: the error goes to the page.
    assert!(r.0 == "done" || r.0 == "true" || r.0 == "false" || r.0 == "RangeError", "{}", r.0);
    assert!(r.1 == "done" || r.1 == "RangeError", "{}", r.1);
    assert_eq!(r.2, "true");
    assert_eq!(r.3, "RangeError");
    assert_eq!(r.4, "a");
}

#[test]
fn deep_xml_is_not_a_crash() {
    let r = on_stack(SMALL, "<body>".to_string(), |h| {
        let xml = format!("{}{}", "<a>".repeat(20_000), "</a>".repeat(20_000));
        eval(h, &format!("var x=new DOMParser().parseFromString('{xml}','application/xml');var n=0,c=x.documentElement;while(c.firstChild){{c=c.firstChild;n++}} [n, new XMLSerializer().serializeToString(x).length]"))
    });
    // The deepest element is `<a/>`.
    assert_eq!(r, "19999,139997");
}
