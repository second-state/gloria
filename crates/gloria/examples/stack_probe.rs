//! Runs one deep input on a thread with a small stack. A stack overflow stops the process with a signal, so the
//! caller starts one process for each case: `cargo run --release -p gloria --example stack_probe -- CASE KILOBYTES`.
//! `list` prints the names of the cases.

use gloria::host::{FixedText, ManualClock, ScriptedNetwork, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};

fn rep(s: &str, n: usize) -> String {
    s.repeat(n)
}

/// The cases: a name, and a script (`js:`) or a document (`html:`).
fn cases() -> Vec<(&'static str, String)> {
    let js = |s: String| format!("js:{s}");
    vec![
        ("parse-parens", js(format!("{}1{}", rep("(", 1900), rep(")", 1900)))),
        ("parse-arrays", js(format!("{}1{}", rep("[", 1900), rep("]", 1900)))),
        ("parse-blocks", js(format!("{}1{}", rep("{", 1900), rep("}", 1900)))),
        ("parse-functions", js(format!("{}1{}", rep("(function(){", 600), rep("})", 600)))),
        ("parse-arrows", js(format!("{}1", rep("x=>", 1900)))),
        ("parse-sum", js(format!("1{}", rep("+1", 20000)))),
        ("parse-members", js(format!("var a={{}};a.b=a;a{}", rep(".b", 20000)))),
        ("parse-else-if", js(format!("var x=0;{}{{}}", rep("if(x==1){}else ", 1900)))),
        ("parse-ternary", js(format!("{}1", rep("0?1:", 1900)))),
        ("parse-template", js(format!("{}1{}", rep("`${", 900), rep("}`", 900)))),
        ("parse-over-limit", js(format!("try{{eval('{}1{}')}}catch(e){{e.name}}", rep("(", 50000), rep(")", 50000)))),
        ("call-recursion", js("function f(){return f()} try{f()}catch(e){e.name}".to_string())),
        ("call-native-recursion", js("function f(n){return [n].map(f)} try{f(0)}catch(e){e.name}".to_string())),
        ("call-getter-recursion", js("var o={get x(){return this.x}}; try{o.x}catch(e){e.name}".to_string())),
        ("call-tostring-recursion", js("var o={toString(){return ''+this}}; try{''+o}catch(e){e.name}".to_string())),
        ("call-proxy-chain", js("var p={};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{p.x}catch(e){e.name}".to_string())),
        ("call-bound-chain", js("var f=function(){return 1};for(var i=0;i<100000;i++)f=f.bind(null); try{f()}catch(e){e.name}".to_string())),
        ("call-construct-recursion", js("class A{constructor(){new A()}} try{new A()}catch(e){e.name}".to_string())),
        ("call-generator-recursion", js("function* g(){yield* g()} try{[...g()]}catch(e){e.name}".to_string())),
        ("call-async-recursion", js("async function f(){return await f()} try{f()}catch(e){e.name}".to_string())),
        ("call-eval-recursion", js("function f(){return eval('f()')} try{f()}catch(e){e.name}".to_string())),
        ("call-apply-recursion", js("function f(){return f.apply(null,[])} try{f()}catch(e){e.name}".to_string())),
        ("call-reflect-recursion", js("function f(){return Reflect.apply(f,null,[])} try{f()}catch(e){e.name}".to_string())),
        ("call-sort-recursion", js("function f(){return [2,1].sort(f)} try{f()}catch(e){e.name}".to_string())),
        ("call-replace-recursion", js("function f(){return 'a'.replace(/a/,f)} try{f()}catch(e){e.name}".to_string())),
        ("call-json-reviver-recursion", js("function f(){return JSON.parse('[1]',f)} try{f()}catch(e){e.name}".to_string())),
        ("call-promise-then-chain", js("var p=Promise.resolve(1);for(var i=0;i<100000;i++)p=p.then(x=>x);1".to_string())),
        ("data-proto-chain", js("var o={};for(var i=0;i<200000;i++)o=Object.create(o); try{o.nothing}catch(e){e.name}".to_string())),
        ("data-nested-array-join", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{String(a).length}catch(e){e.name}".to_string())),
        ("data-nested-array-flat", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{a.flat(Infinity).length}catch(e){e.name}".to_string())),
        ("data-json-stringify", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{JSON.stringify(a).length}catch(e){e.name}".to_string())),
        ("data-json-parse", js(format!("try{{JSON.parse('{}{}').length}}catch(e){{e.name}}", rep("[", 100000), rep("]", 100000)))),
        ("data-structured-clone", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{structuredClone(a).length}catch(e){e.name}".to_string())),
        ("data-rope", js("var s='';for(var i=0;i<300000;i++)s+='a'; var t='';for(var i=0;i<300000;i++)t='a'+t; s.length+t.length+(s==t)".to_string())),
        ("data-linked-list-gc", js("var h=null;for(var i=0;i<1000000;i++)h={n:h}; 1".to_string())),
        ("data-closure-chain-gc", js("var f=()=>0;for(var i=0;i<300000;i++){let g=f;f=()=>g} 1".to_string())),
        ("data-error-cause", js("var e=new Error('x');for(var i=0;i<100000;i++)e=new Error('x',{cause:e}); try{String(e.stack).length>0}catch(x){x.name}".to_string())),
        ("data-console-log", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{console.log(a)}catch(e){e.name}".to_string())),
        ("regexp-nested-groups", js(format!("try{{new RegExp('{}a{}').test('a')}}catch(e){{e.name}}", rep("(", 240), rep(")", 240)))),
        ("regexp-over-limit", js(format!("try{{new RegExp('{}a{}').test('a')}}catch(e){{e.name}}", rep("(", 50000), rep(")", 50000)))),
        ("regexp-backtrack", js("try{/(a|b)*c/.test('ab'.repeat(200000))}catch(e){e.name}".to_string())),
        ("regexp-star-long", js("try{/^(?:.|\\n)*?x/.test('a'.repeat(1000000))}catch(e){e.name}".to_string())),
        ("regexp-lazy-groups", js("try{/^(a+?)+$/.test('a'.repeat(100000))}catch(e){e.name}".to_string())),
        ("dom-deep-script", js("var d=document.body;for(var i=0;i<20000;i++){var c=document.createElement('div');d.appendChild(c);d=c} d.textContent='x'; document.body.innerHTML.length+document.body.textContent.length+document.querySelectorAll('div div').length+document.body.cloneNode(true).childNodes.length+d.getBoundingClientRect().width".to_string())),
        ("dom-deep-remove", js("var d=document.body;for(var i=0;i<20000;i++){var c=document.createElement('div');d.appendChild(c);d=c} document.body.firstChild.remove(); document.body.contains(d)".to_string())),
        ("html-deep-div", format!("html:{}x", rep("<div>", 20000))),
        ("html-deep-inline", format!("html:{}x", rep("<span>", 20000))),
        ("html-deep-b", format!("html:{}x", rep("<b>", 20000))),
        ("html-deep-flex", format!("html:{}x", rep("<div style='display:flex'>", 5000))),
        ("html-deep-grid", format!("html:{}x", rep("<div style='display:grid'>", 5000))),
        ("html-deep-table", format!("html:{}x", rep("<table><tr><td>", 2000))),
        ("html-deep-float", format!("html:{}x", rep("<div style='float:left'>", 5000))),
        ("html-deep-abs", format!("html:{}x", rep("<div style='position:absolute;overflow:auto'>", 5000))),
        ("html-deep-list", format!("html:{}x", rep("<ul><li>", 5000))),
        ("html-deep-transform", format!("html:{}x", rep("<div style='transform:rotate(1deg);opacity:.9'>", 5000))),
        ("html-deep-inline-block", format!("html:{}x", rep("<span style='display:inline-block'>", 5000))),
        ("css-deep-selector", format!("html:<style>{} i{{color:red}}</style>x", rep("div ", 20000))),
        ("css-deep-not", format!("html:<style>{}a{}{{color:red}}</style>x", rep(":not(", 5000), rep(")", 5000))),
        ("css-deep-calc", format!("html:<div style='width:{}1px{}'>x", rep("calc(", 5000), rep(")", 5000))),
        ("css-deep-blocks", format!("html:<style>{}a{{color:red}}{}</style>x", rep("@media all{", 5000), rep("}", 5000))),
        ("css-deep-var", format!("html:<style>:root{{--v0:1px;{}}}</style><div style='width:var(--v2999)'>x", (1..3000).map(|i| format!("--v{i}:var(--v{});", i - 1)).collect::<String>())),
    ]
}

fn run(input: &str) -> String {
    let hosts = Hosts {
        text: Box::new(FixedText::new()),
        network: Box::new(ScriptedNetwork::new()),
        clock: Box::new(ManualClock::new()),
        entropy: Box::new(TestEntropy::new()),
    };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let (html, script) = match input.split_once(':') {
        Some(("js", s)) => ("<body></body>", Some(s)),
        Some((_, h)) => (h, None),
        None => unreachable!(),
    };
    page.load_html(html, "http://probe.test/");
    for _ in 0..10 {
        page.pump();
    }
    let mut out = match script {
        Some(s) => format!("{:?}", page.eval(s)),
        None => format!("{} items", page.display_list().items.len()),
    };
    out.truncate(60);
    for _ in 0..10 {
        page.pump();
    }
    page.gc();
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = args.get(1).map(String::as_str).unwrap_or("list");
    if name == "list" {
        for (n, _) in cases() {
            println!("{n}");
        }
        return;
    }
    let kilobytes: usize = args.get(2).and_then(|k| k.parse().ok()).unwrap_or(128);
    let (_, input) = cases().into_iter().find(|(n, _)| *n == name).expect("the name of a case");
    let thread = std::thread::Builder::new().stack_size(kilobytes * 1024).spawn(move || run(&input)).expect("a thread");
    match thread.join() {
        Ok(out) => println!("ok {out}"),
        Err(_) => println!("panic"),
    }
}
