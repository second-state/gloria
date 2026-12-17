//! The functions in values: `attr()`, `if()`, `@function`, `random()`, and the functions that read the siblings
//! (docs/browser-design.md, section 5, "Functions in values"). The values of Chrome are in
//! `crates/gloria-ref/tests/chrome/functions*.html`. Here: the updates, the limits, and the attacks.

mod common;

use common::{harness, Harness};
use gloria::page::Viewport;
use gloria::work::items_done;

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn page(css: &str, body: &str) -> Harness {
    harness(&format!("<!DOCTYPE html><style id=st>{css}</style><body>{body}</body>"))
}

/// The computed value of a property of the element `#a`.
fn value(h: &mut Harness, name: &str) -> String {
    let text = eval(h, &format!("getComputedStyle(document.getElementById('a')).getPropertyValue('{name}')"));
    h.page.check_incremental().unwrap();
    text
}

#[test]
fn a_change_of_an_attribute_changes_the_value() {
    let css = "div{width:attr(data-w px, 1px)} #a{--z:attr(data-x type(*))} #a::before{content:attr(data-t)} p{height:var(--h)} .k{--h:attr(data-h px)}";
    let mut h = page(css, "<div id=a data-w=5 data-x='attr(data-y)' data-y=q data-t=one></div><div class=k data-h=3><p id=p>x</p></div>");
    assert_eq!([value(&mut h, "width"), value(&mut h, "--z")], ["5px", "\"q\""]);
    eval(&mut h, "a.dataset.w = 8; a.dataset.y = 'r'; a.dataset.t = 'two'; document.querySelector('.k').dataset.h = 9; 0");
    assert_eq!([value(&mut h, "width"), value(&mut h, "--z")], ["8px", "\"r\""]);
    assert_eq!(eval(&mut h, "getComputedStyle(a, '::before').content + getComputedStyle(p).height"), "\"two\"9px");
    eval(&mut h, "a.removeAttribute('data-w'); 0");
    assert_eq!(value(&mut h, "width"), "1px");
    // The name of an attribute has a case only outside of HTML.
    eval(&mut h, "a.innerHTML = '<svg viewBox=\"0 0 1 1\" id=s style=\"--v:attr(viewBox);--w:attr(viewbox)\"></svg>'; 0");
    assert_eq!(eval(&mut h, "getComputedStyle(a.firstChild).getPropertyValue('--v') + getComputedStyle(a.firstChild).getPropertyValue('--w')"), "\"0 0 1 1\"''");
}

#[test]
fn a_change_of_the_siblings_changes_the_place() {
    let mut h = page("li{width:calc(sibling-index() * 10px);height:calc(sibling-count() * 1px)}", "<ul id=u><li><li id=a><li></ul>");
    assert_eq!([value(&mut h, "width"), value(&mut h, "height")], ["20px", "3px"]);
    eval(&mut h, "u.prepend(document.createElement('li'), 'text', document.createComment('x')); 0");
    assert_eq!([value(&mut h, "width"), value(&mut h, "height")], ["30px", "4px"]);
    eval(&mut h, "u.lastElementChild.remove(); 0");
    assert_eq!([value(&mut h, "width"), value(&mut h, "height")], ["30px", "3px"]);
    eval(&mut h, "u.append(u.firstElementChild); 0");
    assert_eq!([value(&mut h, "width"), value(&mut h, "height")], ["20px", "3px"]);
}

#[test]
fn a_new_viewport_changes_the_answer_of_media() {
    let css = "@function --f(){result:1px;@media (width > 500px){result:2px}} #a{width:if(media(width > 500px): 7px; else: 8px);height:--f()}";
    let mut h = page(css, "<div id=a></div>");
    for (width, wanted) in [(400.0, ["8px", "1px"]), (600.0, ["7px", "2px"]), (401.0, ["8px", "1px"])] {
        h.page.set_viewport(Viewport { width, height: 300.0, device_pixel_ratio: 1.0 });
        assert_eq!([value(&mut h, "width"), value(&mut h, "height")], wanted);
    }
}

#[test]
fn a_random_number_stays_and_has_the_scope_of_its_key() {
    let css = "div{width:random(0px,1000px);height:random(--k,0px,1000px);margin-left:random(--k element-scoped,0px,1000px);margin-top:random(--k,0px,1000px);top:random(0px,10px,4px)}";
    let mut h = page(css, "<div id=a></div><div id=b></div>");
    let all = "JSON.stringify([a,b].map(e=>['width','height','marginLeft','marginTop','top'].map(p=>getComputedStyle(e)[p])))";
    let first = eval(&mut h, all);
    let js = format!("const [[w,h,l,t,s],[w2,h2,l2,t2]]={first};[w!==w2,h===h2,h===t,h===t2,l!==l2,l!==h,['0px','4px','8px'].includes(s),parseFloat(w)>=0&&parseFloat(w)<1000].join()");
    assert_eq!(eval(&mut h, &js), "true,true,true,true,true,true,true,true", "{first}");
    // A new style, a new rule, and a new viewport do not change the number.
    eval(&mut h, "a.style.color='red';document.styleSheets[0].insertRule('p{color:red}',0);0");
    h.page.set_viewport(Viewport { width: 500.0, height: 300.0, device_pixel_ratio: 1.0 });
    assert_eq!(eval(&mut h, all), first);
}

#[test]
fn a_function_belongs_to_its_tree() {
    let css = "@function --f(){result:1px} @function --g(){result:3px} #host{width:--f()}";
    let mut h = page(css, "<div id=host></div>");
    let js = "const r=host.attachShadow({mode:'open'});r.innerHTML='<style>@function --f(){result:2px} :host{height:--f()} p{width:--f();height:--g()}</style><p></p>';\
              const p=getComputedStyle(r.querySelector('p')),s=getComputedStyle(host);[p.width,p.height,s.height].join()";
    assert_eq!(eval(&mut h, js), "2px,3px,2px");
}

#[test]
fn a_keyframe_and_a_transition_can_have_a_function() {
    let css = "@keyframes k{from{width:attr(data-a px);--c:attr(data-a px)}to{width:calc(sibling-count() * 100px);--c:20px}} @property --c{syntax:'<length>';inherits:false;initial-value:0px} #a{animation:k 1s linear paused -0.5s}";
    let mut h = page(css, "<div id=a data-a=10></div>");
    assert_eq!([value(&mut h, "width"), value(&mut h, "--c")], ["55px", "15px"]);
}

// ---- The data of an attribute does not go into a URL ----

#[test]
fn no_url_has_data_of_an_attribute() {
    let css = "@property --s{syntax:'<string>';inherits:true;initial-value:''} @property --s2{syntax:'<string>+';inherits:true;initial-value:''}\
               @function --id(--x){result:var(--x)} @function --u(){result:url(attr(data-k))} @function --at(){result:attr(data-k)} @function --ty() returns <string>{result:attr(data-k)}\
               @keyframes k{from{--s:attr(data-k)}to{--s:attr(data-k)}} #in{--p:attr(data-k);--s:attr(data-k);--s2:'a' attr(data-k)}";
    let mut h = page(css, "<div id=in data-k=secret data-u='url(https://x.test/secret)' data-q='\"secret' data-open='url(https://x.test/'><div id=a data-k=secret data-u='url(https://x.test/secret)' data-q='\"secret' data-open='url(https://x.test/' data-brace='https://x.test/)'></div></div>");
    for text in [
        "attr(data-u type(*))",
        "image-set(attr(data-k) 1x)",
        "-webkit-image-set(attr(data-k) 1x)",
        "image-set(attr(data-k raw-string) 1x)",
        "IMAGE-SET(ATTR(DATA-K) 1x)",
        "image-set(var(--p) 1x)",
        "image-set(var(--s) 1x)",
        "image-set(var(--s2) 1x)",
        "image-set(--id(attr(data-k)) 1x)",
        "image-set(--at() 1x)",
        "image-set(--ty() 1x)",
        "--u()",
        "src(attr(data-k))",
        "src(var(--p))",
        "image(attr(data-k))",
        "cross-fade(url(a), attr(data-u type(*)))",
        "--id(attr(data-u type(*)))",
        "--id({attr(data-u type(*))})",
        "if(else: attr(data-u type(*)))",
        "if(style(--p: attr(data-k)): url(https://x.test/a))",
        "if(style(--p): url(https://x.test/a))",
        "if(not style(--p: 1): url(https://x.test/a))",
        // A string or a URL without an end takes the tokens after it.
        "url(a), attr(data-open type(*))",
        "attr(data-open type(*))secret)",
        "image-set(attr(data-q type(*))\" 1x)",
        "linear-gradient(red, blue), attr(data-open type(*))",
        "attr(data-none, attr(data-u type(*)))",
        "var(--none, attr(data-u type(*)))",
    ] {
        for (property, none) in [("background-image", "none"), ("list-style-image", "none"), ("cursor", "auto"), ("mask-image", "none"), ("content", "normal")] {
            let js = format!("a.style.cssText='';a.style.setProperty('{property}',{text:?});getComputedStyle(a).getPropertyValue('{property}')");
            let got = eval(&mut h, &js);
            assert!(got == none || !got.contains("secret") && !got.contains("x.test") && !got.contains("url("), "{property}: {text}: {got}");
        }
        // The same through a custom property, and through the custom property of the parent.
        for js in [format!("a.style.cssText='';a.style.setProperty('--i',{text:?});a.style.backgroundImage='var(--i)'"), format!("a.style.cssText='background-image:var(--i)';a.parentNode.style.setProperty('--i',{text:?})")] {
            let got = eval(&mut h, &format!("{js};getComputedStyle(a).backgroundImage"));
            assert_eq!(got, "none", "{text}");
        }
    }
    // An animation and a transition keep the mark of the data.
    let js = "a.style.cssText='animation:k 1s paused;background-image:image-set(var(--s) 1x)';getComputedStyle(a).backgroundImage";
    assert_eq!(eval(&mut h, js), "none");
    // A container query and a script see no mark.
    assert_eq!(eval(&mut h, "JSON.stringify(getComputedStyle(a).getPropertyValue('--p'))"), "\"\\\"secret\\\"\"");
}

/// A page cannot write the mark of the data, so it cannot end a marked part.
#[test]
fn a_page_cannot_write_the_mark() {
    let mut h = page("", "<div id=a></div>");
    let js = "a.setAttribute('data-k','x/*\\uffff>*/');a.style.setProperty('--p','attr(data-k type(*))');a.style.backgroundImage='image-set(\"a\" 1x) var(--p)';\
              a.style.setProperty('--q','/*\\uffff<*/');[a.style.getPropertyValue('--q'),getComputedStyle(a).getPropertyValue('--p').includes('\\uffff'),getComputedStyle(a).backgroundImage].join()";
    assert_eq!(eval(&mut h, js), ",false,none");
    let js = "a.setAttribute('data-k','url(https://x.test/*\\uffff>*/secret)');a.style.cssText='background-image:attr(data-k type(*))';getComputedStyle(a).backgroundImage";
    assert_eq!(eval(&mut h, js), "none");
}

// ---- The limits ----

#[test]
fn the_work_of_functions_has_a_limit() {
    let doubling = |n: usize, body: &str| (1..=n).map(|i| format!("@function --f{i}(--x){{result:{}}}", body.replace('#', &format!("--f{}", i - 1)))).collect::<String>();
    for css in [
        // The number of the calls doubles in each level. One has no text, and one has long text.
        format!("@function --f0(--x){{result:}}{}#a{{--z:--f28(1)}}", doubling(28, "#(1) #(1)")),
        format!("@function --f0(--x){{result:xxxxxxxxxx}}{}#a{{--z:--f28(1)}}", doubling(28, "#(1) #(1)")),
        format!("@function --f0(--x){{result:var(--x)}}{}#a{{--z:--f28(1)}}", doubling(28, "#(var(--x) var(--x))")),
        // A function that calls itself, and two that call each other.
        "@function --f0(--x){result:--f0(var(--x)) --f0(var(--x))} #a{--z:--f0(1)}".to_string(),
        "@function --f0(--x){--y:--f1(1);result:var(--y) --f1(2)} @function --f1(--x){result:--f0(var(--x)) --f0(1)} #a{--z:--f0(1)}".to_string(),
        // The locals of a function that read each other.
        format!("@function --f0(){{--a0:x;{}result:var(--a40)}} #a{{--z:--f0()}}", (1..=40).map(|i| format!("--a{i}:var(--a{0}) var(--a{0});", i - 1)).collect::<String>()),
        "@function --f0(){--a:var(--b);--b:var(--a);result:var(--a)} #a{--z:--f0()}".to_string(),
    ] {
        let before = items_done();
        let mut h = page(&css, "<div id=a></div>");
        assert_eq!(eval(&mut h, "String(getComputedStyle(a).getPropertyValue('--z').length <= 2097152)"), "true");
        let work = items_done() - before;
        assert!(work < 600 << 20, "{work}: {}", &css[..80]);
        let (_, peak) = h.page.layout_memory();
        assert!(peak < 32 << 20, "{peak}");
        // The page lives.
        assert_eq!(eval(&mut h, "a.style.width='5px';getComputedStyle(a).width"), "5px");
    }
}

#[test]
fn attributes_that_name_each_other_end() {
    let mut h = page("#a{--z:attr(data-a type(*),end);--y:attr(data-k0 type(*),end)}", "<div id=a data-a='attr(data-b type(*))' data-b='attr(data-a type(*))'></div>");
    eval(&mut h, "for(let i=0;i<1000;i++)a.setAttribute('data-k'+i,`attr(data-k${i+1} type(*)) attr(data-k${i+1} type(*))`);0");
    assert_eq!([value(&mut h, "--z"), value(&mut h, "--y")], ["", ""]);
    // Many different names: each attribute counts as read then.
    let many: String = (0..5000).map(|i| format!("--n{i}:attr(data-n{i});")).collect();
    let mut h = page(&format!("#a{{{many}}}"), "<div id=a data-n4999=x></div>");
    assert_eq!(value(&mut h, "--n4999"), "\"x\"");
    eval(&mut h, "a.setAttribute('data-n4999','y');0");
    assert_eq!(value(&mut h, "--n4999"), "\"y\"");
}

#[test]
fn many_siblings_make_no_quadratic_work() {
    let mut work = Vec::new();
    for n in [2000, 8000] {
        let before = items_done();
        let mut h = page("i{width:calc(sibling-index() * 1px);display:block}", &format!("{}<i id=a></i>", "<i></i>".repeat(n)));
        assert_eq!(value(&mut h, "width"), format!("{}px", n + 1));
        work.push(items_done() - before);
    }
    assert!(work[1] < work[0] * 6, "{work:?}");
}
