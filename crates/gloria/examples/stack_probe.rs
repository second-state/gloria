//! Runs one deep input on a thread with a small stack. A stack overflow stops the process with a signal, so the
//! caller starts one process for each case: `cargo run --release -p gloria --example stack_probe -- CASE KILOBYTES`.
//! `list` prints the names of the cases.

use gloria::host::{FixedText, ManualClock, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::page::{Hosts, InputEvent, Page, PointerButton, Viewport};

/// The stack that the start code of a thread uses before the closure runs. The number is an upper limit.
const THREAD_START: usize = 4096;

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
        ("call-wasm-recursion", js("var i,n=0,m=new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,96,0,0,2,7,1,1,109,1,102,0,0,3,2,1,0,7,5,1,1,114,0,1,10,6,1,4,0,16,0,11]));i=new WebAssembly.Instance(m,{m:{f(){n++;i.exports.r()}}});try{i.exports.r()}catch(e){e.name+(n>5)}".to_string())),
        ("wasm-deep-blocks", js("var u=(n,w)=>Array.from({length:w},(_,i)=>(n>>7*i)&127|(i<w-1?128:0)),d=200000,b=[0];for(var k=0;k<d;k++)b.push(2,64);for(var k=0;k<=d;k++)b.push(11);b=[1].concat(u(b.length,4),b);new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,96,0,0,3,2,1,0,7,5,1,1,114,0,0,10].concat(u(b.length,4),b)))).exports.r()+''".to_string())),
        ("data-proto-chain", js("var o={};for(var i=0;i<200000;i++)o=Object.create(o); try{o.nothing}catch(e){e.name}".to_string())),
        ("data-nested-array-join", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{String(a).length}catch(e){e.name}".to_string())),
        ("data-nested-array-flat", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{a.flat(Infinity).length}catch(e){e.name}".to_string())),
        ("data-json-stringify", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{JSON.stringify(a).length}catch(e){e.name}".to_string())),
        ("data-json-parse", js(format!("try{{JSON.parse('{}{}').length}}catch(e){{e.name}}", rep("[", 100000), rep("]", 100000)))),
        ("data-structured-clone", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{structuredClone(a).length}catch(e){e.name}".to_string())),
        ("data-database-key", js("var a=[];for(var i=0;i<2000;i++)a=[a]; var b=a;for(var i=0;i<100000;i++)b=[b]; var r=indexedDB.cmp([1],2); for(var k of [a,b]) try{indexedDB.cmp(k,1);r+='ok'}catch(e){r+=e.name} r".to_string())),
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
        ("html-deep-preserve-3d", format!("html:{}x", rep("<div style='transform-style:preserve-3d;transform:rotateX(1deg)'>", 5000))),
        ("html-deep-perspective", format!("html:{}x", rep("<div style='perspective:100px;transform:rotateX(1deg)'>", 5000))),
        ("html-deep-abs", format!("html:{}x", rep("<div style='position:absolute;overflow:auto'>", 5000))),
        ("html-deep-list", format!("html:{}x", rep("<ul><li>", 5000))),
        ("html-deep-transform", format!("html:{}x", rep("<div style='transform:rotate(1deg);opacity:.9'>", 5000))),
        ("html-deep-inline-block", format!("html:{}x", rep("<span style='display:inline-block'>", 5000))),
        ("css-deep-selector", format!("html:<style>{} i{{color:red}}</style>x", rep("div ", 20000))),
        ("css-deep-not", format!("html:<style>{}a{}{{color:red}}</style>x", rep(":not(", 5000), rep(")", 5000))),
        ("css-deep-calc-size", format!("html:<div style='width:calc-size(auto, {}size{})'>x", rep("(1px + ", 5000), rep(")", 5000))),
        ("css-deep-calc", format!("html:<div style='width:{}1px{}'>x", rep("calc(", 5000), rep(")", 5000))),
        ("css-deep-math", format!("html:<div style='width:{}1px{}'>x", rep("round(abs(hypot(", 2000), rep(")), 1px)", 2000))),
        ("css-math-at-limit", js(format!("document.body.style.cssText='width:{o}1px{c}';[document.body.style.width.length,getComputedStyle(document.body).width]", o = rep("max(1px, 1em * (1px / ", 15), c = rep("))", 15)))),
        ("css-deep-color", js(format!("[5000,30].map(function(n){{document.body.style.cssText='color:'+'color-mix(in lab, red, '.repeat(n)+'rgb(from red r g b)'+')'.repeat(n);return document.body.style.color.length+getComputedStyle(document.body).color}}).join()"))),
        // The formula stays in the style: the layout, the animation, the text, and the drop read its tree.
        ("css-formula-at-limit", js(format!("var b=document.body;b.style.cssText='width:{o}1px{c}';var w=b.offsetWidth;var f=b.animate([{{width:'50%'}},{{width:'{o}9%{c}'}}],1000);f.currentTime=500;var t=getComputedStyle(b).maxWidth+b.offsetWidth;b.style.cssText='';f.cancel();[w,t,getComputedStyle(b).width]", o = rep("abs(1% - max(1px, 0.5 * ", 9), c = rep("))", 9)))),
        ("css-long-calc", js(format!("document.body.style.cssText='width:calc(1em{})';[document.body.style.width,getComputedStyle(document.body).width]", rep(" + 1em", 50000)))),
        ("css-deep-if", format!("html:<style>b{{--a:{}x{};width:var(--a)}}i{{--a:if({}style(--b){}: 1px)}}</style><b><i>x", rep("if(style(--b): ", 5000), rep(")", 5000), rep("(", 5000), rep(")", 5000))),
        ("css-deep-function", format!("html:<style>@function --f(--x){{result:{}1px{}}}@function --g(--x){{result:--g({{--g(1)}})}}{}b{{width:--f(1px);height:--g(1px)}}</style><b>x", rep("--f(", 5000), rep(")", 5000), rep("@function --h(){@media all{", 2000))),
        ("css-call-functions", format!("html:<style>@function --f0(){{result:1px}}{}b{{width:--f2000();height:--f20()}}</style><b>x", (1..=2000).map(|i| format!("@function --f{i}(){{--a:--f{0}();result:var(--a)}}", i - 1)).collect::<String>())),
        ("css-function-locals", format!("html:<style>@function --f(){{{}--a9000:5px;result:var(--a0)}}@function --g({},--a9000:5px){{result:var(--a0)}}b{{width:--f();height:--g()}}</style><b>x", (0..9000).map(|i| format!("--a{i}:var(--a{});", i + 1)).collect::<String>(), (0..9000).map(|i| format!("--a{i}:var(--a{})", i + 1)).collect::<Vec<_>>().join(","))),
        ("css-deep-attr", js(format!("var b=document.body;for(var i=0;i<3000;i++)b.setAttribute('d'+i,'attr(d'+(i+1)+' type(*))');b.setAttribute('u',{:?}+'url(x)');b.style.cssText='--a:attr(d0 type(*));width:attr(d2900 type(*));background:attr(u type(*))';getComputedStyle(b).width", rep("f(", 5000)))),
        ("css-deep-sibling", format!("html:<div style='width:{}sibling-index(){}'>x", rep("calc(1px * ", 5000), rep(")", 5000))),
        ("css-deep-blocks", format!("html:<style>{}a{{color:red}}{}</style>x", rep("@media all{", 5000), rep("}", 5000))),
        ("css-deep-scope", format!("html:<style>{}a{{color:red}}{}</style><a>x", rep("@scope (:scope, *) to (.x) {", 5000), rep("}", 5000))),
        ("css-deep-container", format!("html:<style>b{{container-type:inline-size;display:block}}@container {}(width>1px){}{{i{{color:red}}}}</style><b><i>x", rep("(", 5000), rep(")", 5000))),
        ("css-deep-container-rules", format!("html:<style>b{{container-type:inline-size;display:block}}{}i{{color:red}}{}</style><b><i>x", rep("@container (width>1px){", 5000), rep("}", 5000))),
        ("css-nested-containers", format!("html:<style>b{{container-type:size;display:block}}@container (width>1px){{b{{display:flex}}}}</style>{}<i>x", rep("<b>", 3000))),
        ("css-deep-property", format!("html:<style>@property --a{{syntax:'<length>';inherits:false;initial-value:calc({}1px{})}}b{{--a:calc({}1em{});width:var(--a)}}</style><b>x", rep("(", 5000), rep(")", 5000), rep("(", 5000), rep(")", 5000))),
        // ---- More cases of the parser and the compiler ----
        ("parse-unary", js(format!("{}1", rep("!", 1900)))),
        ("parse-new", js(format!("try{{{}Object}}catch(e){{e.name}}", rep("new ", 1900)))),
        ("parse-labels", js(format!("{};", rep("a:", 1900)))),
        ("parse-pattern", js(format!("var {}a{}=[];1", rep("[", 1900), rep("]", 1900)))),
        ("parse-object", js(format!("({}1{})", rep("{a:", 900), rep("}", 900)))),
        ("parse-class", js(format!("{}{}", rep("class C{static{", 600), rep("}}", 600)))),
        ("parse-calls", js(format!("var f=()=>f;f{}", rep("()", 20000)))),
        ("parse-call-args", js(format!("var f=x=>x;{}1{}", rep("f(", 1900), rep(")", 1900)))),
        ("parse-optional", js(format!("var a={{}};a.b=a;a{}", rep("?.b", 20000)))),
        ("parse-exponent", js(format!("{}1", rep("1**", 1900)))),
        ("parse-assign", js(format!("var a;{}1", rep("a=", 1900)))),
        // Chains of assignments and of `**`: the parser, the scope analysis, and the compiler read them with a loop.
        // The chains have fewer than 10000 links (`MAX_CHAIN`): they run on the stack of 8192 KB, and the chain
        // limit (`CHAIN_LINK_STACK`) stops them on the small stacks.
        ("parse-assign-chain", js(format!("var a,b={{}};{}7", rep("a=b.c=", 4900)))),
        ("parse-compound-chain", js(format!("var a=0,o={{}};{}1", rep("a+=o.p??=a||=", 3200)))),
        ("parse-pattern-chain", js(format!("var a,b;{}[b]=[7];a", rep("[a]=", 9000)))),
        ("parse-exponent-chain", js(format!("{}1", rep("1**", 9900)))),
        ("parse-exponent-chain-mixed", js(format!("var x=1;{}x", rep("x**(-x)**x++**", 3200)))),
        ("parse-assign-chain-over-limit", js(format!("try{{eval('var a;{}1')}}catch(e){{e.name}}", rep("a=", 50000)))),
        ("parse-exponent-chain-over-limit", js(format!("try{{eval('{}1')}}catch(e){{e.name}}", rep("1**", 50000)))),
        ("parse-comma-in-parens", js(format!("{}1{}", rep("(1,", 1900), rep(")", 1900)))),
        ("parse-try-finally", js(format!("{}{}", rep("try{", 600), rep("}finally{}", 600)))),
        ("parse-finally-chain", js(format!("L:{{{}break L;{}}}", rep("try{", 300), rep("}finally{1+1+1+1}", 300)))),
        ("parse-switch", js(format!("{}{}", rep("switch(1){case 1:", 600), rep("}", 600)))),
        ("parse-generators", js(format!("{}1{}", rep("(function*(){yield ", 600), rep("})", 600)))),
        // Nested loops, functions, methods, and classes: one level goes through the frames of the parser functions
        // of the statement or the function, and of Compiler::function.
        ("parse-for", js(format!("var c=0;{}c++;c", rep("for(let i=0;i<1;i++)", 1900)))),
        ("parse-for-of", js(format!("var c=0;{}c++;c", rep("for(var k of [1])", 1900)))),
        ("parse-function-decls", js(format!("{}return 1}}{}f()", rep("function f(){", 600), rep("return f()}", 599)))),
        ("parse-arrow-blocks", js(format!("{}1{}", rep("(()=>{return ", 600), rep("})()", 600)))),
        ("parse-methods", js(format!("{}1{}", rep("({m(){return ", 600), rep("}}).m()", 600)))),
        ("parse-class-methods", js(format!("{}1{}", rep("new (class{m(){return ", 600), rep("}})().m()", 600)))),
        ("parse-class-fields", js(format!("typeof {}1{}", rep("(class{f=", 600), rep("})", 600)))),
        ("parse-async-arrows", js(format!("{}1", rep("async x=>", 1900)))),
        ("parse-regexp-literal", js(format!("try{{/{}a{}/.test('a')}}catch(e){{e.name}}", rep("(", 240), rep(")", 240)))),
        ("parse-function-ctor", js(format!("try{{new Function('{}1{}')}}catch(e){{e.name}}", rep("(", 50000), rep(")", 50000)))),
        ("parse-over-limit-uncaught", js(format!("{}1{}", rep("(", 50000), rep(")", 50000)))),
        ("parse-functions-over-limit", js(format!("{}1{}", rep("(function(){", 50000), rep("})", 50000)))),
        ("parse-html-inline-script", format!("html:<script>{}1{}</script>x", rep("[", 50000), rep("]", 50000))),
        ("parse-html-handler", format!("html:<body onload='{}1{}'>x", rep("(", 50000), rep(")", 50000))),
        // A chain of 9600 member accesses and calls, and a comma sequence of 50000 items: the compiler reads them with a loop.
        ("compile-access-chain", js(format!("var o={{m(){{return o}}}};o.c=o;o[0]=o;o{}===o", rep(".m(1).c[0]", 2400)))),
        ("compile-comma", js(format!("var x=({}1);x", rep("1,", 50000)))),
        // Nested statements of each kind, and nested classes with each kind of member: one level goes through the
        // frames of Compiler::stmt_inner and Compiler::class_inner and of the functions that they call.
        ("compile-statements", js(format!("var x=0;L:{{{}1;{}}}", rep("if(x){while(x){for(;x;){for(var k in x){try{switch(x){case 1:with(x)do ", 100), rep(" while(x)}}catch(e){}finally{}}}}}", 100)))),
        ("compile-classes", js(format!("var C={}1{};typeof C", rep("(class extends Object{#p=1;static s=1;accessor a=1;get g(){return 1}set g(v){}static{}[1+1](){}f=", 600), rep(";m(){}})", 600)))),
        // ---- More cases of calls ----
        // In the cases with the name `in-recursion`, a function calls itself through a native function until the
        // stack has only its reserve. Then each level tries the work again, so the work runs at each small
        // amount of free stack.
        ("call-toprimitive-recursion", js("var o={[Symbol.toPrimitive](){return +this}}; try{+o}catch(e){e.name}".to_string())),
        ("call-valueof-compare", js("var o={valueOf(){return o<1}}; try{o<1}catch(e){e.name}".to_string())),
        ("call-setter-recursion", js("var o={set x(v){this.x=v}}; try{o.x=1}catch(e){e.name}".to_string())),
        ("call-proxy-trap-recursion", js("var p=new Proxy({},{get(t,k,r){return r[k]}}); try{p.x}catch(e){e.name}".to_string())),
        ("call-proxy-has-chain", js("var p={};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{'x' in p}catch(e){e.name}".to_string())),
        ("call-proxy-proto-chain", js("var p={};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{Object.getPrototypeOf(p)===Object.prototype}catch(e){e.name}".to_string())),
        ("call-proxy-keys-chain", js("var p={};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{Object.keys(p).length}catch(e){e.name}".to_string())),
        ("call-proxy-function-chain", js("var p=function(){};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{p()}catch(e){e.name}".to_string())),
        ("call-proxy-construct-chain", js("var p=function(){};for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{typeof new p()}catch(e){e.name}".to_string())),
        ("call-proxy-isarray-chain", js("var p=[];for(var i=0;i<100000;i++)p=new Proxy(p,{}); try{Array.isArray(p)}catch(e){e.name}".to_string())),
        ("call-bound-construct-chain", js("var f=function(){};for(var i=0;i<100000;i++)f=f.bind(null); try{typeof new f()}catch(e){e.name}".to_string())),
        ("call-bound-instanceof", js("var f=function(){};for(var i=0;i<100000;i++)f=f.bind(null); try{({}) instanceof f}catch(e){e.name}".to_string())),
        ("call-call-chain", js("var f=function(){return 1};for(var i=0;i<100000;i++)f=Function.prototype.call.bind(f); try{f()}catch(e){e.name}".to_string())),
        ("call-iterator-helper-chain", js("var it=[1,2].values();for(var i=0;i<100000;i++)it=it.map(x=>x); try{[...it].length}catch(e){e.name}".to_string())),
        ("call-iterator-recursion", js("var o={[Symbol.iterator](){return [...o]}}; try{[...o]}catch(e){e.name}".to_string())),
        ("call-foreach-recursion", js("function f(){[1].forEach(f)} try{f()}catch(e){e.name}".to_string())),
        ("call-reduce-recursion", js("function f(){return [1,2].reduce(f)} try{f()}catch(e){e.name}".to_string())),
        ("call-from-recursion", js("function f(){return Array.from([1],f)} try{f()}catch(e){e.name}".to_string())),
        ("call-tojson-recursion", js("var o={toJSON(){return JSON.stringify(o)}}; try{JSON.stringify(o)}catch(e){e.name}".to_string())),
        ("call-replacer-recursion", js("function f(k,v){return JSON.stringify([1],f)} try{f()}catch(e){e.name}".to_string())),
        ("call-regexp-exec-recursion", js("var r=/a/;r.exec=function(){return r.test('a')}; try{r.test('a')}catch(e){e.name}".to_string())),
        ("call-species-recursion", js("class A extends Array{static get [Symbol.species](){return function(){return new A(1).map(x=>x)}}} try{new A(1).map(x=>x).length}catch(e){e.name}".to_string())),
        ("call-then-recursion", js("var o={then(r){return Promise.resolve(o)}}; try{Promise.resolve(o);1}catch(e){e.name}".to_string())),
        ("call-new-function-recursion", js("function f(){return new Function('return f()')()} try{f()}catch(e){e.name}".to_string())),
        ("call-indirect-eval-recursion", js("function f(){return (0,eval)('f()')} try{f()}catch(e){e.name}".to_string())),
        ("call-shadowrealm-recursion", js("function f(){return new ShadowRealm().evaluate('('+f+')()')} try{typeof ShadowRealm=='function'?f():0}catch(e){e.name}".to_string())),
        ("call-class-field-recursion", js("class A{x=new A()} try{new A()}catch(e){e.name}".to_string())),
        ("call-super-chain", js("var C=class{};for(var i=0;i<5000;i++)C=class extends C{}; try{typeof new C()}catch(e){e.name}".to_string())),
        ("call-async-generator-recursion", js("async function* g(){yield* g()} try{g().next();1}catch(e){e.name}".to_string())),
        ("call-dynamic-import-recursion", js("var n=0;function f(){n++;return n<3000?import('data:text/javascript,1').then(f,f):0} try{f();1}catch(e){e.name}".to_string())),
        ("call-click-recursion", js("var b=document.body;b.onclick=function(){b.click()}; try{b.click();1}catch(e){e.name}".to_string())),
        ("call-dispatch-recursion", js("var b=document.body;b.addEventListener('x',function(){b.dispatchEvent(new Event('x'))}); try{b.dispatchEvent(new Event('x'))}catch(e){e.name}".to_string())),
        ("call-focus-recursion", js("var a=document.createElement('input'),b=document.createElement('input');document.body.append(a,b);a.onfocus=function(){b.focus()};b.onfocus=function(){a.focus()}; try{a.focus();1}catch(e){e.name}".to_string())),
        ("call-insert-script-recursion", js("function f(){var s=document.createElement('script');s.text='f()';document.body.append(s)} try{f();1}catch(e){e.name}".to_string())),
        ("call-text-of-script-recursion", js("function f(){var s=document.createElement('script');document.body.append(s);s.text='f()'} try{f();1}catch(e){e.name}".to_string())),
        ("many-data-scripts", js("for(var i=0;i<2000;i++){var s=document.createElement('script');s.async=i%2==0;s.src='data:text/javascript,1';document.body.append(s)} 1".to_string())),
        ("call-write-recursion", js("function f(){document.write('<script>f()<\\/script>')} try{f();1}catch(e){e.name}".to_string())),
        ("call-innerhtml-custom-recursion", js("class E extends HTMLElement{connectedCallback(){this.innerHTML='<x-e></x-e>'}} try{customElements.define('x-e',E);document.body.innerHTML='<x-e></x-e>';1}catch(e){e.name}".to_string())),
        ("call-custom-ctor-recursion", js("class E extends HTMLElement{constructor(){super();document.createElement('x-f')}} try{customElements.define('x-f',E);document.createElement('x-f');1}catch(e){e.name}".to_string())),
        ("call-layout-in-recursion", js("var d=document.body;for(var i=0;i<300;i++){var c=document.createElement('div');d.appendChild(c);d=c} d.textContent='x'; function f(){try{return [0].map(f)[0]}catch(e){return d.getBoundingClientRect().width+document.body.innerText.length+document.elementFromPoint(1,1).nodeName.length}} try{f()}catch(e){e.name}".to_string())),
        ("call-getter-layout", js("var n=0;var o={get x(){try{return this.x}catch(e){n++;document.body.innerHTML='<p style=\"width:calc(1px + 2px)\">a<b>b</b></p>';return document.body.firstChild.offsetWidth}}}; try{o.x+n}catch(e){e.name}".to_string())),
        ("call-natives-in-recursion", js("function f(){try{return [0].map(f)[0]}catch(e){return /(a|b)*c/.test('ababababc')+JSON.stringify({a:[1,{b:2}]})+new Intl.NumberFormat('en').format(1234.5)+new Date(0).toISOString()+'x'.normalize('NFD')+encodeURIComponent('é')+[3,1,2].sort()+(10n**40n)+parseFloat('1e21')+(0.1).toFixed(20)+new Intl.DateTimeFormat('en',{dateStyle:'full'}).format(0)}} try{f()}catch(e){e.name}".to_string())),
        ("call-css-limit-in-recursion", js(format!("function f(){{try{{return [0].map(f)[0]}}catch(e){{try{{var d=document.body;d.innerHTML='<p><a>x</a></p>';d.style.setProperty('width','{c}1px{e}');var st=document.createElement('style');st.textContent='{n}a{e}{{color:red}}';document.head.appendChild(st);return [document.querySelectorAll('{n}b{e}').length,d.firstChild.matches('{n}a{e}'),CSS.supports('width','{c}1px{e}'),getComputedStyle(d).width,d.offsetWidth]}}catch(e2){{throw e2}}}}}} try{{String(f())}}catch(e){{e.name}}", n = rep(":not(", 32), c = rep("calc(", 32), e = rep(")", 32)))),
        (
            "call-restyle-in-recursion",
            format!(
                "html:<style>:root{{--v0:1px;{vars}}} p{n}p{e}{{margin-left:{c}1px{e};width:var(--v30)}} {n}p{e} i{{color:red}} .x p{{padding:{c}2px{e}}}</style><p id=p><i>x</i></p><script>var p=document.getElementById('p'),k=0;function f(){{try{{return [0].map(f)[0]}}catch(e){{document.body.className=(k++%2)?'x':'';var s=getComputedStyle(p);return [s.marginLeft,s.paddingLeft,s.width,p.offsetWidth,p.matches('p i, p'),getComputedStyle(p.firstChild).color].join()}}}} try{{document.title=f()}}catch(e){{document.title=e.name}}</script>",
                vars = (1..31).map(|i| format!("--v{i}:calc(1px + var(--v{}));", i - 1)).collect::<String>(),
                n = rep(":not(", 32),
                c = rep("calc(", 32),
                e = rep(")", 32)
            ),
        ),
        ("call-parse-in-recursion", js("function f(){try{return [0].map(f)[0]}catch(e){try{return eval('(function(){return [1,2,{a:`${1+2}`}]})()').length}catch(e2){throw e2}}} try{String(f())}catch(e){e.name}".to_string())),
        ("call-realm-in-recursion", js("function f(){try{return [0].map(f)[0]}catch(e){try{return typeof ShadowRealm=='function'?new ShadowRealm().evaluate('1+1'):0}catch(e2){throw e2}}} try{String(f())}catch(e){e.name}".to_string())),
        ("call-dom-in-recursion", js("function f(){try{return [0].map(f)[0]}catch(e){try{document.body.innerHTML='<table><tr><td>a<style>td{color:red}</style><input value=1><select><option>o</select>';var x=new XMLHttpRequest();x.open('GET','http://probe.test/none');x.send();fetch('http://probe.test/none').catch(()=>0);return getComputedStyle(document.querySelector('td')).color+new DOMParser().parseFromString('<a><b/></a>','application/xml').documentElement.nodeName+new URL('http://a/b?c#d').search+structuredClone({a:[1]}).a.length+crypto.randomUUID().length+btoa('a')+new TextEncoder().encode('é').length}catch(e2){throw e2}}} try{String(f())}catch(e){e.name}".to_string())),
        // ---- More cases of data ----
        ("data-nested-array-flatmap", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{a.flatMap(x=>x).length}catch(e){e.name}".to_string())),
        ("data-nested-array-tolocale", js("var a=[1];for(var i=0;i<100000;i++)a=[a]; try{a.toLocaleString().length}catch(e){e.name}".to_string())),
        ("data-nested-array-concat", js("var a=[1];for(var i=0;i<100000;i++)a=[a]; try{[].concat(a).length}catch(e){e.name}".to_string())),
        ("data-nested-object-json", js("var a={};for(var i=0;i<100000;i++)a={a:a}; try{JSON.stringify(a).length}catch(e){e.name}".to_string())),
        ("data-json-parse-objects", js(format!("try{{typeof JSON.parse('{}1{}')}}catch(e){{e.name}}", rep("{\"a\":", 100000), rep("}", 100000)))),
        ("data-json-reviver-deep", js(format!("try{{typeof JSON.parse('{}1{}',(k,v)=>v)}}catch(e){{e.name}}", rep("[", 400), rep("]", 400)))),
        ("data-json-indent", js("var a=[];for(var i=0;i<400;i++)a=[a]; try{JSON.stringify(a,null,10).length>0}catch(e){e.name}".to_string())),
        ("data-post-message", js("var a=[];for(var i=0;i<100000;i++)a=[a]; try{var c=new MessageChannel();c.port1.postMessage(a);1}catch(e){e.name}".to_string())),
        ("data-history-state", js("var a={};for(var i=0;i<100000;i++)a={a:a}; try{history.pushState(a,'');1}catch(e){e.name}".to_string())),
        ("data-map-chain-gc", js("var m=new Map();for(var i=0;i<300000;i++){var n=new Map();n.set(1,m);m=n} 1".to_string())),
        ("data-weakmap-chain-gc", js("var w=new WeakMap();var k={};var k0=k;for(var i=0;i<20000;i++){var n={};w.set(k,n);k=n} 1".to_string())),
        ("data-promise-chain-gc", js("var p=new Promise(()=>{});for(var i=0;i<300000;i++)p=p.then(x=>x); 1".to_string())),
        ("data-generator-chain-gc", js("function* g(x){yield x} var it=g(null);for(var i=0;i<300000;i++)it=g(it); 1".to_string())),
        ("data-bound-chain-gc", js("var f=function(){};for(var i=0;i<5000;i++)f=f.bind(f); 1".to_string())),
        ("data-proxy-chain-gc", js("var p={};for(var i=0;i<300000;i++)p=new Proxy(p,{}); 1".to_string())),
        ("data-nested-functions-drop", js(format!("var f={}1{};f=null;1", rep("(function(){return ", 300), rep("})", 300)))),
        ("data-error-stack-deep", js("function f(n){return n?f(n-1):new Error('x').stack.length} try{f(5000)>0}catch(e){e.name}".to_string())),
        ("data-inspect-object", js("var a={};for(var i=0;i<100000;i++)a={a:a}; try{console.log(a);console.dir(a);String(a)}catch(e){e.name}".to_string())),
        ("data-aggregate-error", js("var e=new Error('x');for(var i=0;i<100000;i++)e=new AggregateError([e],'x'); try{String(e).length>0}catch(x){x.name}".to_string())),
        ("data-rope-compare", js("var s='';for(var i=0;i<300000;i++)s+='ab'; var t=s+'c'; [s<t, s.indexOf('c'), t.at(-1), s.localeCompare(t), JSON.stringify(t).length, new RegExp(t.slice(0,10)).test(t)].join()".to_string())),
        // ---- More cases of regular expressions ----
        ("regexp-nested-lookahead", js(format!("try{{new RegExp('{}a{}').test('a')}}catch(e){{e.name}}", rep("(?=", 240), rep(")", 240)))),
        ("regexp-nested-noncapture-star", js(format!("try{{new RegExp('{}a{}').test('a')}}catch(e){{e.name}}", rep("(?:", 240), rep(")*", 240)))),
        ("regexp-nested-class-v", js(format!("try{{new RegExp('{}a{}','v').test('a')}}catch(e){{e.name}}", rep("[", 240), rep("]", 240)))),
        ("regexp-class-v-over-limit", js(format!("try{{new RegExp('{}a{}','v').test('a')}}catch(e){{e.name}}", rep("[", 50000), rep("]", 50000)))),
        ("regexp-long-alternation", js(format!("try{{new RegExp('{}a').test('a')}}catch(e){{e.name}}", rep("a|", 100000)))),
        ("regexp-long-sequence", js(format!("try{{new RegExp('{}').test('a')}}catch(e){{e.name}}", rep("a?", 20000)))),
        ("regexp-backref-deep", js("try{/(?:(a)|b)*\\1+$/.test('ab'.repeat(100000))}catch(e){e.name}".to_string())),
        // ---- DOM operations on a deep tree that a script builds ----
        ("dom-deep-serialize", js(deep("div", "", "[document.body.outerHTML.length, new XMLSerializer().serializeToString(document.body).length]"))),
        ("dom-deep-innertext", js(deep("div", "", "try{document.body.innerText.length}catch(e){e.name}"))),
        ("dom-deep-clone", js(deep("div", "", "var c=document.body.cloneNode(true);var n=0;while(c.firstChild){c=c.firstChild;n++} var i=document.importNode(document.body,true); var f=document.createDocumentFragment();f.append(document.body.firstChild.cloneNode(true)); n+f.cloneNode(true).childNodes.length+i.childNodes.length"))),
        ("dom-deep-adopt", js(deep("div", "", "var o=document.implementation.createHTMLDocument('');o.body.appendChild(document.body.firstChild);[d.ownerDocument===o, o.body.contains(d), document.body.contains(d)]"))),
        ("dom-deep-compare", js(deep("div", "", "[d.compareDocumentPosition(document.body), document.body.contains(d), d.closest('body')===document.body, d.isConnected, d.getRootNode()===document, document.body.isEqualNode(document.body.cloneNode(true)), d.matches('body div div'), d.parentNode.parentNode!==null]"))),
        ("dom-deep-normalize", js(deep("div", "", "d.append('a','b');document.body.normalize();d.childNodes.length"))),
        ("dom-deep-query", js(deep("div", "", "[document.querySelectorAll('div div div').length, document.querySelectorAll('body > div > div div:last-child').length, document.querySelector('div:not(:has(div))')===d, document.getElementsByTagName('div').length, d.matches(':is(div div) :where(div) > div')]"))),
        ("dom-deep-events", js(deep("div", "", "var n=0;document.body.addEventListener('x',()=>n++,true);document.addEventListener('x',()=>n++);d.dispatchEvent(new Event('x',{bubbles:true,composed:true}));var e=new Event('y',{bubbles:true});d.addEventListener('y',ev=>n+=ev.composedPath().length);d.dispatchEvent(e);n"))),
        ("dom-deep-observer", js(deep("div", "", "var n=0;new MutationObserver(r=>n+=r.length).observe(document.body,{subtree:true,childList:true,attributes:true,characterData:true});d.setAttribute('a','b');d.textContent='y';d.remove();n"))),
        ("dom-deep-range", js(deep("div", "", "var r=document.createRange();r.setStart(document.body,0);r.setEnd(d,0);var a=r.commonAncestorContainer===document.body;var f=r.cloneContents();var s=getSelection();s.selectAllChildren(document.body);[a,f.childNodes.length,String(s).length,r.toString().length]"))),
        ("dom-deep-walker", js(deep("div", "", "var w=document.createTreeWalker(document.body);var n=0;while(w.nextNode())n++;var it=document.createNodeIterator(document.body);while(it.nextNode())n++;n"))),
        ("dom-deep-style", js(deep("div", "", "[getComputedStyle(d).display, d.offsetWidth, d.offsetParent===document.body, d.getClientRects().length, d.scrollHeight, document.elementFromPoint(2,2)!==null]"))),
        ("dom-deep-replace", js(deep("div", "", "document.body.firstChild.firstChild.replaceWith(document.createElement('p'));document.body.replaceChildren();document.body.innerHTML='<p>x</p>';document.body.textContent.length"))),
        ("dom-deep-innerhtml-set", js(format!("document.body.innerHTML='{}x';var n=0,c=document.body;while(c.firstElementChild){{c=c.firstElementChild;n++}} [n, document.body.innerHTML.length>0]", rep("<div>", 20000)))),
        ("dom-deep-template", js(format!("document.body.innerHTML='{}x';var n=0,c=document.body.firstChild;while(c&&c.content&&c.content.firstChild){{c=c.content.firstChild;n++}} [n, document.body.cloneNode(true).childNodes.length, document.body.innerHTML.length>0]", rep("<template>", 20000)))),
        ("dom-deep-template-script", js("var t=document.createElement('template');var top=t;for(var i=0;i<20000;i++){var c=document.createElement('template');t.content.appendChild(c);t=c} document.body.appendChild(top);var o=document.implementation.createHTMLDocument('');[document.body.innerHTML.length>0, document.body.cloneNode(true).childNodes.length, o.adoptNode(top)===top, document.importNode(top,true)!==top]".to_string())),
        ("dom-deep-xml", js(format!("var x=new DOMParser().parseFromString('{}{}','application/xml');var n=0,c=x.documentElement;while(c.firstChild){{c=c.firstChild;n++}} [n,new XMLSerializer().serializeToString(x).length,x.documentElement.outerHTML.length,x.documentElement.cloneNode(true).nodeName,x.documentElement.textContent.length]", rep("<a>", 20000), rep("</a>", 20000)))),
        ("dom-deep-xml-fragment", js(format!("var x=new DOMParser().parseFromString('<r xmlns=\\'urn:r\\'/>','application/xml'),r=x.documentElement;r.innerHTML='{}x{}';var n=0,c=r;while(c.firstElementChild){{c=c.firstElementChild;n++}}r.firstChild.outerHTML='{}{}';r.insertAdjacentHTML('beforeend','{}{}');var g=x.createRange();g.selectNodeContents(r);[n,c.namespaceURI,r.childNodes.length,g.createContextualFragment('{}{}').childNodes.length,r.innerHTML.length]", rep("<a>", 20000), rep("</a>", 20000), rep("<b>", 20000), rep("</b>", 20000), rep("<c>", 20000), rep("</c>", 20000), rep("<d>", 20000), rep("</d>", 20000)))),
        ("dom-deep-domparser", js(format!("var x=new DOMParser().parseFromString('{}x','text/html');var n=0,c=x.body;while(c.firstElementChild){{c=c.firstElementChild;n++}} n", rep("<div>", 20000)))),
        ("dom-deep-write", js(format!("document.write('{}x');var n=0,c=document.body;while(c&&c.firstElementChild){{c=c.firstElementChild;n++}} n", rep("<div>", 20000)))),
        ("dom-deep-custom", js("var n=0;class E extends HTMLElement{connectedCallback(){n++}disconnectedCallback(){n++}} customElements.define('x-d',E);var d=document.body;for(var i=0;i<20000;i++){var c=document.createElement('x-d');d.appendChild(c);d=c} document.body.firstChild.remove();n".to_string())),
        ("dom-deep-form", js("var f=document.createElement('form');var d=f;for(var i=0;i<5000;i++){var c=document.createElement('fieldset');d.appendChild(c);d=c} var inp=document.createElement('input');inp.name='a';inp.value='b';inp.required=true;d.appendChild(inp);document.body.appendChild(f);var l=document.createElement('label');d.appendChild(l);l.appendChild(document.createElement('select')).appendChild(document.createElement('option')).textContent='o';[f.elements.length, inp.form===f, f.checkValidity(), new FormData(f).get('a'), inp.labels.length, l.control!==null, inp.matches(':enabled')]".to_string())),
        ("dom-deep-click", js(deep("div", "", "var n=0;document.body.onclick=()=>n++;d.click();var a=document.createElement('a');a.href='#x';d.appendChild(a);a.appendChild(document.createElement('span')).click();var l=document.createElement('label');d.appendChild(l);var i=document.createElement('input');i.type='checkbox';l.appendChild(i);l.click();[n,i.checked]"))),
        // ---- Layout and paint of a deep tree that a script builds ----
        ("layout-deep-block", js(deep("div", "", "d.getBoundingClientRect().width"))),
        ("layout-deep-block-margins", js(deep("div", "margin:1px 0", "d.getBoundingClientRect().width"))),
        ("layout-deep-inline", js(deep("span", "", "d.getBoundingClientRect().width"))),
        ("layout-deep-inline-ellipsis", js(deep("span", "", "document.body.style.cssText='width:20px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis';d.getBoundingClientRect().width"))),
        ("layout-deep-inline-block", js(deep("span", "display:inline-block", "d.getBoundingClientRect().width"))),
        ("layout-deep-flex", js(deep("div", "display:flex", "d.getBoundingClientRect().width"))),
        ("layout-deep-flex-column", js(deep("div", "display:flex;flex-direction:column", "d.getBoundingClientRect().width"))),
        ("layout-deep-flex-stretch", js(deep("div", "display:flex;min-height:9px", "d.getBoundingClientRect().width"))),
        ("layout-deep-inline-flex", js(deep("div", "display:inline-flex", "d.getBoundingClientRect().width"))),
        ("layout-deep-grid", js(deep("div", "display:grid;grid-template-columns:auto 1fr", "d.getBoundingClientRect().width"))),
        ("layout-deep-flex-ratio", js(deep("div", "display:flex;aspect-ratio:2;height:50%", "d.getBoundingClientRect().width"))),
        ("layout-deep-grid-ratio", js(deep("div", "display:grid;aspect-ratio:2", "d.getBoundingClientRect().width"))),
        ("layout-deep-percent-height", js(deep("div", "height:100%", "document.body.style.cssText='display:flex;height:99px';d.getBoundingClientRect().width"))),
        ("layout-deep-reads-height", js(deep("div", "", "document.body.style.cssText='display:flex';d.getBoundingClientRect().width"))),
        ("layout-deep-subgrid", js(deep("div", "display:grid;grid-template:subgrid / subgrid;grid-area:1 / 1 / 3 / 3;gap:1px;padding:1px", "document.body.style.cssText='display:grid;grid-template:auto auto / auto 1fr';d.getBoundingClientRect().width"))),
        ("layout-deep-subgrid-columns", js(deep("div", "display:grid;grid-template-columns:subgrid [a] [b] [c]", "document.body.style.cssText='display:grid;grid-template-columns:auto 1fr';d.getBoundingClientRect().width"))),
        ("layout-deep-subgrid-rows", js(deep("div", "display:grid;grid-template-rows:subgrid;grid-row:span 2", "document.body.style.cssText='display:inline-grid;grid-template-rows:auto 1fr';d.getBoundingClientRect().width"))),
        ("layout-deep-vertical", js(deep("div", "writing-mode:vertical-rl;padding:1px", "d.getBoundingClientRect().width"))),
        ("layout-deep-vertical-inline", js(deep("span", "text-combine-upright:all", "document.body.style.writingMode='vertical-rl';d.getBoundingClientRect().width"))),
        ("layout-deep-ruby", format!("html:{}x", rep("<ruby>x", 1000))),
        ("layout-deep-ruby-base", format!("html:{}x{}", rep("<span style='display:ruby'><span style='display:ruby-base'>", 1000), rep("</span><span style='display:ruby-text'>y</span></span>", 1000))),
        ("layout-deep-ruby-text", format!("html:{}x", rep("<ruby>x<rt>", 1000))),
        ("layout-deep-ruby-span", format!("html:{}x{}", rep("<span style='display:ruby'><span style='display:ruby-base'>z</span><span style='display:ruby-base'>", 1000), rep("</span><span style='display:ruby-text-container'>y</span></span>", 1000))),
        ("layout-deep-orthogonal", js("var d=document.body;for(var i=0;i<5000;i++){var c=document.createElement('div');c.style.writingMode=['vertical-rl','horizontal-tb','vertical-lr','sideways-lr'][i%4];d.appendChild(c);d=c} d.textContent='x';var r=d.getBoundingClientRect().width;getSelection().selectAllChildren(document.body);[r, document.elementFromPoint(2,2)!==null]".to_string())),
        ("layout-deep-multicol", js(deep("div", "columns:2;column-rule:1px solid", "d.getBoundingClientRect().width"))),
        ("layout-deep-fieldset", js(deep("fieldset", "", "d.querySelectorAll('fieldset').forEach((f) => f.prepend(document.createElement('legend')));d.getBoundingClientRect().width"))),
        ("layout-deep-fieldset-flex", js(deep("fieldset", "display:flex;min-height:3px", "d.querySelectorAll('fieldset').forEach((f) => f.prepend(document.createElement('legend')));d.getBoundingClientRect().width"))),
        ("layout-deep-legend", js(deep("legend", "", "d.querySelectorAll('legend').forEach((l) => { const f = document.createElement('fieldset'); l.replaceWith(f); f.append(l); });d.getBoundingClientRect().width"))),
        ("layout-deep-multicol-blocks", js(deep("div", "padding:1px 0;border-top:1px solid", "document.body.style.cssText='columns:3;column-fill:auto;height:40px';d.getBoundingClientRect().width"))),
        ("layout-deep-multicol-balance", js(deep("div", "margin:1px 0;break-after:column", "document.body.style.cssText='columns:3';d.getBoundingClientRect().width"))),
        ("layout-deep-multicol-span", js(deep("div", "column-span:all;padding:1px", "document.body.style.cssText='columns:2';d.getBoundingClientRect().width"))),
        ("layout-deep-table", js(deep("div", "display:table", "d.getBoundingClientRect().width"))),
        ("layout-deep-table-cell", js(deep("div", "display:table-cell", "d.getBoundingClientRect().width"))),
        ("layout-deep-float", js(deep("div", "float:left", "d.getBoundingClientRect().width"))),
        ("layout-deep-abs", js(deep("div", "position:absolute;overflow:auto", "d.getBoundingClientRect().width"))),
        ("css-deep-hidden-style", js(deep("div", "", "document.body.style.display='none';getComputedStyle(d,'::before').color+getComputedStyle(d).fontSize"))),
        ("layout-deep-highlight", js(deep("div", "", "d.append('x');var s=document.createElement('style');s.textContent='::highlight(h){color:red}';document.head.append(s);var r=new Range();r.selectNodeContents(document.body);CSS.highlights.set('h',new Highlight(r));getComputedStyle(d,'::highlight(h)').color+CSS.highlights.highlightsFromPoint(1,1).length"))),
        ("layout-deep-anchor", js(deep("div", "position:absolute;anchor-name:--a;position-area:bottom right;position-try-fallbacks:flip-block,flip-start;overflow:auto", "d.getBoundingClientRect().width"))),
        ("layout-deep-anchor-function", js(deep("div", "position:absolute;anchor-name:--a;left:calc(anchor(--a right, 1px) + 1px);width:anchor-size(width)", "getComputedStyle(d).left"))),
        ("css-deep-anchor", format!("html:<div style='position:absolute;top:{}1px{}'>x", rep("anchor(top, ", 5000), rep(")", 5000))),
        ("layout-deep-relative", js(deep("div", "position:relative;left:1px;z-index:1", "d.getBoundingClientRect().width"))),
        ("layout-deep-fixed", js(deep("div", "position:fixed", "d.getBoundingClientRect().width"))),
        ("layout-deep-sticky", js(deep("div", "position:sticky;top:0;overflow:auto;height:50px", "scrollTo(0,10);d.getBoundingClientRect().width"))),
        ("layout-deep-list", js(deep("li", "display:list-item;counter-increment:c", "d.getBoundingClientRect().width"))),
        ("layout-deep-transform", js(deep("div", "transform:rotate(1deg);opacity:.9;clip-path:inset(0)", "d.getBoundingClientRect().width"))),
        ("layout-deep-scroll", js(deep("div", "overflow:scroll;height:20px;border-radius:3px", "d.scrollTop=5;d.getBoundingClientRect().width"))),
        ("layout-deep-shrink", js(deep("div", "width:fit-content;min-width:min-content", "d.getBoundingClientRect().width"))),
        ("layout-deep-first-letter", format!("html:<style>div::first-letter{{color:red}}div::before{{content:counters(c,\".\")}}div{{counter-increment:c}}</style><script>{}</script>", deep("div", "", "1"))),
        ("layout-deep-mixed", js("var d=document.body;var s=['display:flex','display:grid','display:table','float:left','display:inline-block','position:absolute','','display:table-cell','display:inline'];for(var i=0;i<9000;i++){var c=document.createElement(i%9==8?'span':'div');c.style.cssText=s[i%9];d.appendChild(c);d=c} d.textContent='x';d.getBoundingClientRect().width".to_string())),
        ("layout-deep-restyle", js(deep("div", "", "d.getBoundingClientRect();document.body.firstChild.style.color='red';document.body.firstChild.className='a';var st=document.createElement('style');st.textContent='.a div{color:blue} div div div{margin:0}';document.head.appendChild(st);getComputedStyle(d).color.length"))),
        ("layout-deep-transition", js(deep("div", "transition:opacity 1s", "d.getBoundingClientRect();document.body.firstChild.style.opacity='.5';d.style.opacity='.5';getComputedStyle(d).opacity.length"))),
        ("selection-deep-inline", js(deep("span", "", "getSelection().selectAllChildren(document.body);getSelection().toString().length"))),
        ("selection-deep-block", js(deep("div", "user-select:text", "getSelection().selectAllChildren(document.body);getSelection().toString().length"))),
        ("edit-deep-inline", js(deep("span", "", "document.body.contentEditable='true';getSelection().collapse(d.firstChild,1);document.execCommand('insertText',false,'a b');document.execCommand('bold');getSelection().setBaseAndExtent(d.firstChild,0,d.firstChild,2);document.execCommand('bold');document.execCommand('italic');document.execCommand('bold');document.execCommand('insertParagraph');document.execCommand('delete');document.execCommand('insertHTML',false,'<p>x</p>');getSelection().selectAllChildren(document.body);document.execCommand('delete');document.execCommand('undo');document.execCommand('undo');document.execCommand('redo');document.body.textContent.length"))),
        ("edit-deep-block", js(deep("div", "", "document.designMode='on';getSelection().collapse(d.firstChild,1);document.execCommand('insertText',false,'a b');document.execCommand('bold');getSelection().setBaseAndExtent(d.firstChild,0,d.firstChild,2);document.execCommand('bold');document.execCommand('italic');document.execCommand('bold');document.execCommand('insertParagraph');document.execCommand('delete');document.execCommand('insertHTML',false,'<p>x</p>');getSelection().selectAllChildren(document.body);document.execCommand('delete');document.execCommand('undo');document.execCommand('undo');document.execCommand('redo');document.body.textContent.length"))),
        ("edit-deep-format", js(deep("b", "", "document.body.contentEditable='true';getSelection().collapse(d.firstChild,1);document.execCommand('insertText',false,'a b');document.execCommand('bold');getSelection().setBaseAndExtent(d.firstChild,0,d.firstChild,2);document.execCommand('bold');document.execCommand('italic');document.execCommand('bold');document.execCommand('insertParagraph');document.execCommand('delete');document.execCommand('insertHTML',false,'<p>x</p>');getSelection().selectAllChildren(document.body);document.execCommand('delete');document.execCommand('undo');document.execCommand('undo');document.execCommand('redo');document.body.textContent.length"))),
        ("layout-deep-table-html", format!("html:{}x", rep("<table><tbody><tr><td>", 300))),
        ("layout-deep-table-heights", format!("html:{}x", rep("<table style='border-collapse:collapse;height:100%'><col style='background:red'><tr style='height:50%'><td style='height:100%;border:1px solid'>", 300))),
        ("layout-deep-table-caption", format!("html:{}x", rep("<table style='background:red'><tr><td>a<caption>", 300))),
        ("layout-deep-select-html", format!("html:{}x", rep("<select><option><optgroup>", 5000))),
        ("layout-deep-button-html", format!("html:{}x", rep("<button><fieldset><legend><details><summary>", 2000))),
        ("layout-deep-svg-html", format!("html:{}x", rep("<svg><g><foreignObject><math><mi>", 2000))),
        ("layout-deep-font-html", format!("html:{}x", rep("<font><i><u><a href=x><nobr>", 2000))),
        ("layout-deep-template-html", format!("html:{}x", rep("<template>", 20000))),
        ("layout-deep-frameset-html", format!("html:{}", rep("<frameset>", 20000))),
        ("layout-wide-and-deep", js("var d=document.body;for(var i=0;i<400;i++){var c=document.createElement('div');d.appendChild(document.createElement('p')).textContent='a';d.appendChild(c);d.appendChild(document.createElement('p')).textContent='b';d=c} d.getBoundingClientRect().width".to_string())),
        // ---- More cases of CSS ----
        ("css-nesting-at-limit", format!("html:<style>{}a{}{{color:red}}</style><div style='width:{}1px{}'><a>x</a>", rep(":not(", 32), rep(")", 32), rep("calc(", 32), rep(")", 32))),
        ("css-deep-is", format!("html:<style>{}a{}{{color:red}}</style><a>x</a>", rep(":is(", 5000), rep(")", 5000))),
        ("css-deep-has", format!("html:<style>{}a{}{{color:red}}</style><a>x</a>", rep(":has(", 5000), rep(")", 5000))),
        ("css-deep-attr-brackets", format!("html:<style>a{}{}{{color:red}}</style><a>x</a>", rep("[", 5000), rep("]", 5000))),
        ("css-deep-minmax", format!("html:<div style='width:{}1px{}'>x", rep("min(max(", 2500), rep("))", 2500))),
        ("css-deep-var-fallback", format!("html:<div style='width:{}1px{}'>x", rep("var(--a,", 5000), rep(")", 5000))),
        ("css-deep-var-calc", format!("html:<style>:root{{--v0:1px;{}}}</style><div style='width:var(--v99)'>x", (1..100).map(|i| format!("--v{i}:calc(1px + var(--v{}));", i - 1)).collect::<String>())),
        ("css-deep-custom-braces", format!("html:<div style='--a:{}1{};width:var(--a)'>x", rep("{[(", 3000), rep(")]}", 3000))),
        ("css-deep-supports", format!("html:<style>@supports {}(color:red){}{{a{{color:red}}}}</style>x", rep("(", 5000), rep(")", 5000))),
        ("css-deep-supports-nest", format!("html:<style>{}a{{color:red}}{}</style>x", rep("@supports (color:red){", 5000), rep("}", 5000))),
        ("css-deep-media-query", format!("html:<style>@media {}(min-width:1px){}{{a{{color:red}}}}</style>x", rep("(", 5000), rep(")", 5000))),
        ("css-deep-layer", format!("html:<style>{}a{{color:red}}{}</style>x", rep("@layer a{", 5000), rep("}", 5000))),
        ("css-nesting-rules-at-limit", format!("html:<style>b{{{}color:red{}}}</style>{}x", rep(":is(& b,&):not(& i){", 64), rep("}", 64), rep("<b>", 200))),
        ("css-nesting-groups-at-limit", format!("html:<style>b{{{}color:red{}}}</style>{}x", rep("@media all{@scope(& b){b{", 60), rep("}}}", 60), rep("<b>", 200))),
        ("css-rule-objects", js(format!("const s=document.head.appendChild(document.createElement('style'));const out=[];const read=(t)=>{{s.textContent=t;try{{let r=s.sheet.cssRules[0],n=0;for(let x=r;x;x=(x.cssRules||[])[0])n++;out.push(n,r?r.cssText.length:0)}}catch(e){{out.push(e.name)}}}};for(const n of [30,5000]){{const w=(a,b)=>a.repeat(n)+b;read(w(':is(A ','A')+')'.repeat(n)+'{{}}');read('@media '+w('(','min-width:1px')+')'.repeat(n)+'{{}}');read(w('a{{','top:0'));read(w('@media all{{@scope(A){{','top:0'));read('@supports '+w('(','top:0')+')'.repeat(n)+'{{}}');read('@font-face{{font-family:x;src:'+w('url(a) format(','')+'}}')}}out.join()"))),
        ("css-deep-nesting-rules", format!("html:<style>{}color:red{}</style><a>x</a>", rep("a{", 5000), rep("}", 5000))),
        ("css-deep-gradient", format!("html:<div style='background:{}red{}'>x", rep("linear-gradient(", 5000), rep(")", 5000))),
        ("css-deep-grid-repeat", format!("html:<div style='display:grid;grid-template-columns:{}1px{}'>x", rep("repeat(2,", 5000), rep(")", 5000))),
        ("css-deep-color", format!("html:<div style='color:{}red{}'>x", rep("color-mix(in srgb,", 5000), rep(",blue)", 5000))),
        ("css-deep-relative-color", format!("html:<div style='color:{}red{}'>x", rep("rgb(from ", 5000), rep(" r g b)", 5000))),
        ("css-relative-color-at-limit", format!("html:<div style='border:1px solid {}currentColor{}'>x", rep("rgb(from ", 30), rep(" r g b)", 30))),
        ("css-deep-color-calc", format!("html:<div style='color:rgb(from red {}r{} g b)'>x", rep("calc(1 + ", 5000), rep(")", 5000))),
        ("canvas-deep-color", js(format!("var x=document.createElement('canvas').getContext('2d'); x.fillStyle='{}currentColor{}'; x.fillStyle='rgb(from red {}r{} g b)'; x.fillRect(0,0,1,1); x.fillStyle", rep("oklch(from ", 5000), rep(" l c h)", 5000), rep("calc(1 + ", 5000), rep(")", 5000)))),
        ("css-deep-transform-fn", format!("html:<div style='transform:{}1{}'>x", rep("matrix(", 5000), rep(")", 5000))),
        ("css-deep-url", format!("html:<div style='background:{}a{}'>x", rep("url(", 5000), rep(")", 5000))),
        ("css-deep-unclosed", format!("html:<style>a{{width:{}</style><div style='width:{}'>x", rep("calc(", 50000), rep("((", 50000))),
        ("css-deep-set-property", js(format!("try{{document.body.style.setProperty('width','{}1px{}');document.body.style.cssText='height:{}1px{}';[document.body.style.width.length,CSS.supports('width','{}1px{}'),CSS.supports('{}width:1px{}'),matchMedia('{}min-width:1px{}').matches]}}catch(e){{e.name}}", rep("calc(", 5000), rep(")", 5000), rep("calc(", 5000), rep(")", 5000), rep("calc(", 5000), rep(")", 5000), rep("(", 5000), rep(")", 5000), rep("(", 5000), rep(")", 5000)))),
        ("css-deep-style-block", js(format!("var s=document.body.style;s.cssText='--a:{o}1{c};background:{g}red{e};margin:var(--b,{o}1px{c});transform:{m}1px{e}';var t=document.createElement('style');t.textContent='b{{width:{m}1px{e}}}';document.head.appendChild(t);var r=t.sheet.cssRules[0].style;r.height='{m}2px{e}';[s.length,s.background.length,s.margin.length,r.cssText.length,getComputedStyle(document.body).background.length]", o = rep("(", 5000), c = rep(")", 5000), g = rep("linear-gradient(", 5000), e = rep(")", 5000), m = rep("calc(", 5000)))),
        ("css-deep-query-selector", js(format!("try{{document.querySelector('{}a{}')}}catch(e){{e.name}}", rep(":not(", 5000), rep(")", 5000)))),
        ("css-long-descendant-match", format!("html:<style>{}{{color:red}} {}{{color:blue}} {}{{color:green}}</style>{}<i>x</i>", rep("div ", 500), rep("div>", 499) + "div", rep("div~", 400) + "i", rep("<div>", 505))),
        ("css-long-sibling-match", format!("html:<style>{}i{{color:red}} {}i{{color:blue}}</style>{}<i>x</i>", rep("b+", 5000), rep("b~", 5000), rep("<b></b>", 5001))),
        ("css-long-descendant-query", js(deep("div", "", &format!("[document.querySelectorAll('{}').length, d.matches('{}'), d.closest('{}')!==null]", rep("div ", 5000) + "div", rep("div>", 5000) + "div", rep("div ", 300) + "div")))),
        ("css-long-has-match", js(deep("div", "", "[document.querySelectorAll('body:has(div div div div)').length, document.querySelectorAll('div:has(> div > div)').length>0, document.body.matches(':has(p)')]"))),
        ("css-long-selector-list", format!("html:<style>{}a{{color:red}}</style><a>x</a>", rep("a:not(b),", 20000))),
        ("css-var-cycle-long", format!("html:<style>:root{{{}--v999:var(--v0)}}</style><div style='width:var(--v0)'>x", (0..999).map(|i| format!("--v{i}:var(--v{});", i + 1)).collect::<String>())),
        ("css-import-chain", "net:import".to_string()),
        ("module-chain", "net:module".to_string()),
        ("module-star-chain", "net:star".to_string()),
        ("module-cycle", "net:cycle".to_string()),
        ("module-async-chain", "net:tla".to_string()),
        ("xpath-deep-parens", js(format!("try{{document.evaluate('{}1{}',document).numberValue}}catch(e){{e.name}}", rep("(", 127), rep(")", 127)))),
        ("xpath-deep-predicates", js(format!("document.body.append('x');try{{document.evaluate('{}1{}',document).resultType}}catch(e){{e.name}}", rep("//node()[", 127), rep("]", 127)))),
        ("xpath-deep-calls", js(format!("try{{document.evaluate('{}1{}',document).resultType}}catch(e){{e.name}}", rep("concat(1,string(", 60), rep("))", 60)))),
        ("xpath-over-limit", js(format!("try{{document.evaluate('{}1{}',document)}}catch(e){{e.name}}", rep("(", 30000), rep(")", 30000)))),
        ("xpath-deep-tree", "js:var e=document.body;for(var i=0;i<20000;i++){var c=document.createElement('b');e.append(c);e=c}try{document.evaluate('count(//b[ancestor::body]/..)',e).numberValue}catch(e){e.name}".to_string()),
        ("svg-deep-groups", format!("html:<svg width=20 height=20>{}<rect width=9 height=9 />{}</svg>", rep("<g opacity=.9>", 5000), rep("</g>", 5000))),
        ("svg-deep-fill-box", format!("html:<style>g{{rotate:1deg;transform-origin:center;transform-box:fill-box}}</style><svg width=20 height=20>{}<rect width=9 height=9 />{}</svg>", rep("<g>", 5000), rep("</g>", 5000))),
        ("svg-deep-outlines", format!("html:<style>g,tspan{{outline:1px solid red}}</style><svg width=20 height=20>{}<rect width=9 height=9 /><text y=9>{}x{}</text>{}</svg>", rep("<g>", 2500), rep("<tspan x=1>", 2500), rep("</tspan>", 2500), rep("</g>", 2500))),
        ("svg-deep-text", format!("html:<svg width=20 height=20><text y=9>{}x{}</text></svg>", rep("<tspan x=1>", 5000), rep("</tspan>", 5000))),
        ("svg-deep-svg", format!("html:<svg width=20 height=20>{}<rect width=9 height=9 />{}</svg>", rep("<svg viewBox='0 0 9 9'>", 5000), rep("</svg>", 5000))),
        ("svg-use-chain", format!("html:<svg width=20 height=20>{}<rect id=u3000 width=9 height=9 /><use href='%23u0' /></svg>", (0..3000).map(|i| format!("<g id=u{i}><use href='%23u{}' /></g>", i + 1)).collect::<String>()).replace("%23", "#")),
        ("svg-clip-chain", format!("html:<svg width=20 height=20>{}<rect clip-path='url(%23c0)' mask='url(%23m0)' width=9 height=9 /></svg>", (0..3000).map(|i| format!("<clipPath id=c{i} clip-path='url(%23c{})'><rect width=9 height=9 /></clipPath><mask id=m{i} mask='url(%23m{})'><rect width=9 height=9 fill=white /></mask>", i + 1, i + 1)).collect::<String>()).replace("%23", "#")),
        ("svg-server-chain", format!("html:<svg width=20 height=20>{}<path d='M0 0H9V9' fill='url(%23p0)' marker-end='url(%23k0)' /></svg>", (0..3000).map(|i| format!("<pattern id=p{i} width=1 height=1><rect width=9 height=9 fill='url(%23p{})' /></pattern><marker id=k{i}><path d='M0 0H9V9' marker-end='url(%23k{})' /></marker>", i + 1, i + 1)).collect::<String>()).replace("%23", "#")),
        ("svg-deep-filters", format!("html:<svg width=20 height=20><filter id=f filter='url(%23f)'><feOffset dx=1 filter='url(%23f)' /></filter>{}<rect width=9 height=9 />{}</svg>", rep("<g filter='url(%23f)'>", 5000), rep("</g>", 5000)).replace("%23", "#")),
        ("svg-cover-chain", format!("html:<svg width=20 height=20>{}</svg><p style='mask:url(%23m0);clip-path:url(%23c0);filter:url(%23f)'>x", (0..3000).map(|i| format!("<clipPath id=c{i} clip-path='url(%23c{})'><rect width=9 height=9 /></clipPath><mask id=m{i} mask='url(%23m{})'><rect mask='url(%23m{})' width=9 height=9 fill=white /></mask>", i + 1, i + 1, i + 1)).collect::<String>()).replace("%23", "#")),
        ("svg-dom-deep", js(format!("document.body.innerHTML='<svg id=s width=90 height=90>{}<rect id=r width=90 height=90 clip-path=\"url(#k)\" /><use href=\"#u0\" />{}{}<clipPath id=k clip-path=\"url(#k)\"><use href=\"#r\" /></clipPath></svg>';var s=document.getElementById('s'),r=document.getElementById('r');[s.getBBox().width,s.firstChild.getBBox().width,r.getCTM().a,r.getScreenCTM().a,r.getBoundingClientRect().width,document.elementFromPoint(9,9).nodeName,r.farthestViewportElement.nodeName,r.isPointInFill({{x:1,y:1}})]", rep("<g transform='scale(1)' clip-path='url(#k)'><svg>", 3000).replace('\'', "\\'"), rep("</svg></g>", 3000), (0..3000).map(|i| format!("<g id=u{i}><use href=\"#u{}\" /></g>", i + 1)).collect::<String>()))),
        ("svg-dom-deep-text", js(format!("document.body.innerHTML='<svg width=90 height=90><text id=t y=20>{}<tspan id=r>ab</tspan>{}</text></svg>';var t=document.getElementById('t'),r=document.getElementById('r');[t.getBBox().width,t.getNumberOfChars(),r.getComputedTextLength(),r.getCTM().a,document.elementFromPoint(3,20).nodeName]", rep("<tspan x=1>", 5000), rep("</tspan>", 5000)))),
        ("svg-gradient-chain", format!("html:<svg width=20 height=20>{}<rect fill='url(%23g0)' width=9 height=9 /></svg>", (0..3000).map(|i| format!("<linearGradient id=g{i} href='%23g{}' />", (i + 1) % 3000)).collect::<String>()).replace("%23", "#")),
        ("svg-file-deep-groups", format!("html:<img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>{}<rect width='9' height='9'/>{}</svg>\">", rep("<g opacity='.9'>", 500), rep("</g>", 500))),
        ("svg-file-over-limit", format!("html:<img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>{}<rect width='9' height='9'/>{}</svg>\">", rep("<g>", 50000), rep("</g>", 50000))),
        ("svg-file-use-chain", format!("html:<img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>{}<rect id='u3000' width='9' height='9'/><use href='%23u0'/></svg>\">", (0..3000).map(|i| format!("<g id='u{i}'><use href='%23u{}'/></g>", i + 1)).collect::<String>())),
        ("svg-file-deep-style", format!("html:<img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><style>{} rect{{fill:red}}</style>{}<rect width='9' height='9' transform='{}'/>{}</svg>\">", rep("g ", 5000), rep("<g>", 400), rep("scale(1 ", 5000), rep("</g>", 400))),
        // Shadow trees. Each host of `shadow_chain` has a shadow tree with the next host, and the slot of each
        // shadow tree is a child of the next host: the chain nests the hosts and the slots.
        ("shadow-nested-hosts", js(shadow_chain("[n, document.body.innerText.length, getComputedStyle(d).color, d.getRootNode({composed:true})===document, d.isConnected, document.querySelectorAll('div').length, document.elementFromPoint(3,3)===document.body.firstChild]"))),
        ("shadow-nested-slots", js(shadow_chain("var s=document.body.firstChild.shadowRoot.querySelector('slot');[s.assignedNodes({flatten:true}).length, s.assignedElements({flatten:true}).length, s.assignedNodes().length, document.body.firstChild.firstChild.assignedSlot!==null]"))),
        ("shadow-nested-events", js(shadow_chain("var k=0,p=0;document.body.addEventListener('x',e=>{k++;p=e.composedPath().length});d.dispatchEvent(new Event('x',{bubbles:true,composed:true}));d.dispatchEvent(new Event('x',{bubbles:true}));d.tabIndex=0;d.focus();[k,p>5000,document.activeElement===document.body.firstChild]"))),
        ("shadow-nested-focus", js(shadow_chain("d.tabIndex=0;document.body.firstChild.focus();var a=document.activeElement;document.body.firstChild.click();[a===document.body.firstChild, document.body.firstChild.shadowRoot.activeElement!==null]"))),
        ("shadow-nested-html", js(shadow_chain("var h=document.body.getHTML({serializableShadowRoots:true});var c=document.body.firstChild.cloneNode(true);document.body.firstChild.remove();[h.length>100000, c.shadowRoot!==null, d.isConnected, document.body.innerText.length]"))),
        ("shadow-nested-style", js(shadow_chain("document.body.className='dark';var a=getComputedStyle(d).color;document.body.firstChild.className='on';document.body.firstChild.shadowRoot.querySelector('slot').name='t';[a, getComputedStyle(d).color, d.offsetWidth>=0]"))),
        ("shadow-declarative-deep", format!("html:{}<b>x</b>", rep("<div><template shadowrootmode=open shadowrootdelegatesfocus><style>:host{color:red}::slotted(*){margin:0}</style><slot></slot>", 5000))),
        ("shadow-declarative-unsafe", js(format!("document.body.setHTMLUnsafe('{}<b>x</b>');var n=0,c=document.body.firstChild;while(c&&c.shadowRoot){{c=c.shadowRoot.lastChild;n++}} var o=Document.parseHTMLUnsafe(document.body.getHTML({{serializableShadowRoots:true}}));[n, o.body.childNodes.length]", rep("<div><template shadowrootmode=open shadowrootserializable>", 5000)))),
        ("shadow-slot-chain-fallback", js(format!("var h=document.createElement('div');document.body.appendChild(h);h.attachShadow({{mode:'open'}}).innerHTML='{}x{}';var s=h.shadowRoot.firstChild;[s.assignedNodes({{flatten:true}}).length, document.body.innerText]", rep("<slot>", 5000), rep("</slot>", 5000)))),
        ("css-deep-host", js(format!("var h=document.createElement('div');document.body.appendChild(h);var r=h.attachShadow({{mode:'open'}});r.innerHTML='<style>{}div{}{{color:red}} :host({}div{}){{color:blue}} {}b{}{{color:green}} {}div{}{{color:red}}</style><b>x</b>';getComputedStyle(h).color", rep(":host(:is(", 3000), rep("))", 3000), rep(":not(", 3000), rep(")", 3000), rep("::slotted(:is(", 3000), rep("))", 3000), rep(":host-context(", 3000), rep(")", 3000)))),
        // ---- Streams ----
        // A chunk goes through 2000 transform streams: each stream gives it to the next one in one chain of calls.
        ("streams-pipe-chain", js("var s=new Blob([new Uint8Array(70000)]).stream();for(var i=0;i<2000;i++)s=s.pipeThrough(new TransformStream());s=s.pipeThrough(new CompressionStream('gzip')).pipeThrough(new DecompressionStream('gzip'));var n=0;(async()=>{for await(var c of s)n+=c.length})().catch(e=>{n=e.name});n".to_string())),
        ("streams-in-recursion", js("function f(){try{return [0].map(f)[0]}catch(e){try{var c=new CompressionStream('deflate'),w=c.writable.getWriter(),r=c.readable.getReader();r.read().catch(()=>{});w.write(new Uint8Array(5000)).catch(()=>{});w.close().catch(()=>{});var d=new DecompressionStream('deflate');d.writable.getWriter().write(Uint8Array.of(120,156,3,0,0,0,0,1)).catch(()=>{});d.readable.getReader().read().catch(()=>{});var t=new ReadableStream({start(x){x.enqueue(1)}}).tee();new Response(new Blob(['x']).stream()).text().catch(()=>{});return t.length}catch(e2){return e2.name}}} try{f()}catch(e){e.name}".to_string())),
        // A navigation to a fragment gives `popstate` in the call: a listener that navigates again calls itself.
        ("fragment-popstate", js("var n=0;addEventListener('popstate',()=>{n++;location.hash='#p'+n});try{location.hash='#a'}catch(e){} n>2".to_string())),
        ("css-deep-var", format!("html:<style>:root{{--v0:1px;{}}}</style><div style='width:var(--v999)'>x", (1..1000).map(|i| format!("--v{i}:var(--v{});", i - 1)).collect::<String>())),
    ]
}

/// A script that makes 5000 nested elements below the body. `d` is the deepest one, and it holds the text `x`.
/// The script ends with the expression `then`.
fn deep(tag: &str, style: &str, then: &str) -> String {
    format!(
        "var d=document.body;for(var i=0;i<5000;i++){{var c=document.createElement('{tag}');c.style.cssText='{style}';d.appendChild(c);d=c}} d.textContent='x'; {then}"
    )
}

/// A script that makes 5000 nested shadow hosts below the body. The shadow tree of each host has a style sheet,
/// and the next host with the slot of the shadow tree as its child. `d` is the light child of the first host: it
/// goes through each slot. `n` is the number of hosts. The script ends with the expression `then`.
fn shadow_chain(then: &str) -> String {
    format!(
        "var d=document.createElement('b');d.textContent='x';var h=document.createElement('div');document.body.appendChild(h);h.appendChild(d);var n=0;\
         for(var i=0;i<5000;i++){{var r=h.attachShadow({{mode:i%2?'closed':'open',delegatesFocus:true,serializable:true,clonable:true}});\
         r.innerHTML=i%50?'<div><slot></slot></div>':'<style>:host{{color:red}} :host(.on) ::slotted(*){{color:blue}} :host-context(.dark) div{{color:green}} ::slotted(b){{margin:0}} div::part(p){{color:red}}</style><div part=p exportparts=p><slot></slot></div>';\
         h=r.lastChild;n++}} {then}"
    )
}

/// The files of a case that loads a chain of files from the network: the document and the other files.
fn files(kind: &str) -> (String, Vec<(String, &'static str, String)>) {
    const N: usize = 3000;
    let js = "text/javascript";
    let url = |i: usize, ext: &str| format!("http://probe.test/f{i}.{ext}");
    let mut out = Vec::new();
    let html = match kind {
        "import" => {
            for i in 0..N {
                let next = if i + 1 < N { format!("@import url(f{}.css);", i + 1) } else { String::new() };
                out.push((url(i, "css"), "text/css", format!("{next} body{{color:red}}")));
            }
            "<link rel=stylesheet href=f0.css>x".to_string()
        }
        "module" => {
            for i in 0..N {
                let body = if i + 1 < N { format!("import {{v}} from './f{}.js'; export {{v}};", i + 1) } else { "export var v=1;".to_string() };
                out.push((url(i, "js"), js, body));
            }
            "<script type=module>import {v} from './f0.js'; document.title='v'+v;</script>x".to_string()
        }
        "star" => {
            for i in 0..N {
                let body = if i + 1 < N { format!("export * from './f{}.js';", i + 1) } else { "export var v=1;".to_string() };
                out.push((url(i, "js"), js, body));
            }
            "<script type=module>import * as ns from './f0.js'; import {v} from './f0.js'; document.title='v'+v+Object.keys(ns).length;</script>x".to_string()
        }
        "cycle" => {
            for i in 0..N {
                out.push((url(i, "js"), js, format!("import './f{}.js'; export var v{i}=1;", (i + 1) % N)));
            }
            "<script type=module>import './f0.js'; document.title='done';</script>x".to_string()
        }
        _ => {
            for i in 0..N {
                let body = if i + 1 < N { format!("import {{v}} from './f{}.js'; await 0; export {{v}};", i + 1) } else { "await 0; export var v=1;".to_string() };
                out.push((url(i, "js"), js, body));
            }
            "<script type=module>import {v} from './f0.js'; document.title='v'+v;</script>x".to_string()
        }
    };
    (html, out)
}

fn run(input: &str) -> String {
    let network = ScriptedNetwork::new();
    let hosts = Hosts {
        text: Box::new(FixedText::new()),
        network: Box::new(network.clone()),
        clock: Box::new(ManualClock::new()),
        entropy: Box::new(TestEntropy::new()),
    };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let net_html;
    let (html, script) = match input.split_once(':') {
        Some(("js", s)) => ("<body></body>", Some(s)),
        Some(("net", kind)) => {
            let (html, list) = files(kind);
            for (url, content_type, body) in list {
                network.respond("GET", &url, ScriptedResponse::new(200, content_type, body.as_bytes()));
            }
            net_html = html;
            (net_html.as_str(), None)
        }
        Some((_, h)) => (h, None),
        None => unreachable!(),
    };
    page.load_html(html, "http://probe.test/");
    let mut pumps = 0;
    while pumps < 20000 && (pumps < 10 || page.is_loading()) {
        page.pump();
        pumps += 1;
    }
    let mut out = match script {
        Some(s) => format!("{:?}", page.eval(s)),
        None => format!("{} items, title {:?}", page.display_list().items.len(), page.title()),
    };
    out.truncate(60);
    for _ in 0..10 {
        page.pump();
    }
    // The functions that a host calls for each frame and for each input event.
    let _ = page.display_list().items.len();
    let _ = page.hit_test(5.0, 5.0);
    let _ = page.cursor_at(5.0, 5.0);
    let _ = page.dump_layout().len();
    let _ = page.content_size();
    page.handle_event(InputEvent::PointerMove { x: 5.0, y: 5.0 });
    page.handle_event(InputEvent::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Primary });
    page.handle_event(InputEvent::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Primary });
    // The selection of the document and the edits of an editing host.
    let shift = gloria::page::Modifiers { shift: true, ..Default::default() };
    page.handle_event(InputEvent::Text("x".to_string()));
    page.handle_event(InputEvent::KeyDown { key: gloria::page::Key::Backspace, modifiers: Default::default() });
    page.handle_event(InputEvent::KeyDown { key: gloria::page::Key::ArrowRight, modifiers: shift });
    page.handle_event(InputEvent::KeyDown { key: gloria::page::Key::ArrowDown, modifiers: shift });
    page.select_all();
    let _ = page.selected_text().len() + page.selected_html().len();
    page.copy();
    let _ = page.text_input_state();
    page.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: 10.0 });
    page.scroll_to(0.0, 20.0);
    page.set_viewport(Viewport { width: 300.0, height: 300.0, device_pixel_ratio: 1.0 });
    for _ in 0..3 {
        page.pump();
    }
    let _ = page.display_list().items.len();
    page.gc();
    drop(page);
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
    let thread = std::thread::Builder::new()
        .stack_size(kilobytes * 1024)
        .spawn(move || {
            // The host states the stack of its thread. The start of the thread used a part of it.
            // `STACK_PROBE_SLACK` is a number of bytes that the probe states more than the thread has. It makes the
            // reserve of the guard smaller: this measures how much of the reserve the code needs.
            let slack = std::env::var("STACK_PROBE_SLACK").ok().and_then(|s| s.parse().ok()).unwrap_or(0usize);
            gloria::guard::set_stack_budget(kilobytes * 1024 - THREAD_START + slack);
            run(&input)
        })
        .expect("a thread");
    match thread.join() {
        Ok(out) => println!("ok {out}"),
        Err(_) => println!("panic"),
    }
}
