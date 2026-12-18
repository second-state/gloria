//! Scripts in a page: the order of the scripts, of the timers, and of the listeners of an event; live collections;
//! the GC with nodes; and the step budget of a task.

mod common;

use common::{empty, harness, limit, Harness, ORIGIN};
use gloria::host::{Clock, ScriptedResponse};
use gloria::page::{DomEvent, LogLevel};

fn log(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|e| format!("{}{}", if e.level == LogLevel::Error { "ERROR " } else { "" }, e.text)).collect()
}

fn run(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn script(text: &str) -> ScriptedResponse {
    ScriptedResponse::html(text).header("Content-Type", "text/javascript")
}

#[test]
fn the_scripts_run_in_the_order_of_the_standard() {
    let mut h = empty();
    let url = |name: &str| format!("{ORIGIN}/{name}");
    h.net.respond(
        "GET",
        &url("page"),
        ScriptedResponse::html(
            r#"<!doctype html><body>
            <script src="defer.js" defer></script>
            <script type=module>import { name } from './dep.js'; console.log('module', name, document.readyState);</script>
            <script>console.log('inline 1', document.readyState, document.currentScript !== null);</script>
            <script src="block.js"></script>
            <script>console.log('inline 2', typeof fromBlock, document.getElementById('late') === null);</script>
            <script src="missing.js" onerror="console.log('error event')"></script>
            <script>
              document.addEventListener('DOMContentLoaded', () => console.log('DOMContentLoaded'));
              addEventListener('load', () => console.log('load'));
              const s = document.createElement('script');
              s.textContent = "console.log('made by a script')";
              document.body.append(s);
              console.log('after append');
              document.write('<p id=written>written</p>');
              console.log('written', document.getElementById('written') !== null);
            </script>
            <p id=late></p>"#,
        ),
    );
    h.net.respond("GET", &url("defer.js"), script("console.log('defer', document.readyState, document.getElementById('late') !== null);"));
    h.net.respond("GET", &url("block.js"), script("var fromBlock = 1; console.log('block', document.currentScript.src.endsWith('block.js'));"));
    h.net.respond("GET", &url("dep.js"), script("export const name = 'dep';"));
    h.page.navigate(&url("page"));
    h.settle();
    assert_eq!(
        log(&mut h),
        [
            "inline 1 loading true",
            "block true",
            "inline 2 number true",
            "ERROR The script http://portal.test/missing.js did not load.",
            "error event",
            "made by a script",
            "after append",
            "written true",
            "defer interactive true",
            "module dep interactive",
            "DOMContentLoaded",
            "load",
        ]
    );
}

/// A script that a script made runs when its file is there. With `async = false` the scripts run in the order in which
/// they came into the document.
#[test]
fn the_async_property_decides_the_order_of_the_scripts_of_a_script() {
    let add = |value: &str| {
        let mut h = empty();
        let url = |name: &str| format!("{ORIGIN}/{name}");
        for name in ["1.js", "2.js", "3.js"] {
            h.net.respond("GET", &url(name), script(&format!("console.log('{name}');")));
        }
        h.net.respond("GET", &url("page"), ScriptedResponse::html("<!doctype html><body>"));
        h.page.navigate(&url("page"));
        h.settle();
        h.net.hold("GET", &url("1.js"));
        h.page
            .eval(&format!("for (const n of ['1.js', '2.js', '3.js', 'missing.js']) {{ const s = document.createElement('script'); s.src = n; {value} s.onload = () => console.log('load', n); s.onerror = () => console.log('error', n); document.body.append(s); }}"))
            .unwrap();
        h.settle();
        let before = log(&mut h);
        h.net.release("GET", &url("1.js"));
        h.settle();
        (before, log(&mut h))
    };
    let missing = ["ERROR The script http://portal.test/missing.js did not load.", "error missing.js"];
    let (before, after) = add("");
    assert_eq!(before, [&["2.js", "load 2.js", "3.js", "load 3.js"][..], &missing].concat());
    assert_eq!(after, ["1.js", "load 1.js"]);
    let (before, after) = add("s.async = false;");
    assert_eq!(before, [""; 0]);
    assert_eq!(after, [&["1.js", "load 1.js", "2.js", "load 2.js", "3.js", "load 3.js"][..], &missing].concat());
}

#[test]
fn the_timers_and_the_microtasks_run_in_order() {
    let mut h = harness(
        r#"<script>
          setTimeout(() => console.log('b 10'), 10);
          setTimeout(() => { console.log('a 0'); Promise.resolve().then(() => console.log('micro of a')); }, 0);
          setTimeout(() => console.log('c 10'), 10);
          const gone = setTimeout(() => console.log('never'), 5);
          clearTimeout(gone);
          let n = 0;
          const every = setInterval(() => { console.log('interval', ++n); if (n === 2) clearInterval(every); }, 20);
          requestAnimationFrame((t) => console.log('frame', typeof t));
          queueMicrotask(() => console.log('micro'));
          console.log('sync');
        </script>"#,
    );
    assert_eq!(log(&mut h), ["sync", "micro", "a 0", "micro of a", "frame number"]);
    h.clock.advance(10.0);
    assert!(h.page.pump().next_timer.is_some());
    assert_eq!(log(&mut h), ["b 10", "c 10"]);
    h.clock.advance(100.0);
    h.settle();
    h.clock.advance(100.0);
    h.settle();
    assert_eq!(log(&mut h), ["interval 1", "interval 2"]);
    assert_eq!(h.page.pump().next_timer, None);
}

#[test]
fn an_event_goes_down_and_up_the_tree() {
    let mut h = harness(
        r#"<div id=outer><p id=inner onclick="console.log('attribute', event.type, this.id)">x</p></div>
        <script>
          const outer = document.getElementById('outer'), inner = document.getElementById('inner');
          const say = (name) => (e) => console.log(name, e.eventPhase, e.target.id, e.currentTarget === window ? 'window' : e.currentTarget.nodeName);
          window.addEventListener('click', say('window capture'), true);
          outer.addEventListener('click', say('outer capture'), { capture: true });
          inner.addEventListener('click', say('inner'));
          inner.addEventListener('click', say('once'), { once: true });
          outer.addEventListener('click', say('outer bubble'));
          document.addEventListener('click', (e) => { console.log('document stops'); e.stopPropagation(); });
          window.addEventListener('click', say('window bubble'));
          outer.addEventListener('ping', (e) => { console.log('ping', e.detail, e.cancelable); e.preventDefault(); });
          console.log('result', inner.dispatchEvent(new CustomEvent('ping', { bubbles: true, cancelable: true, detail: 7 })));
        </script>"#,
    );
    assert_eq!(log(&mut h), ["ping 7 true", "result false"]);
    let inner = h.id("inner");
    for _ in 0..2 {
        assert!(h.page.dispatch_event(inner, DomEvent::new("click", true, true)));
    }
    let first = ["window capture 1 inner window", "outer capture 1 inner DIV", "attribute click inner", "inner 2 inner P", "once 2 inner P", "outer bubble 3 inner DIV", "document stops"];
    let second = first.iter().copied().filter(|l| !l.starts_with("once"));
    assert_eq!(log(&mut h), first.iter().copied().chain(second).collect::<Vec<_>>());
}

#[test]
fn collections_are_live_and_nodes_keep_their_identity() {
    let mut h = harness("<ul id=list><li class=a>1</li><li>2</li></ul><form id=f><input name=q></form>");
    let r = h.page.eval(
        r#"const list = document.getElementById('list');
        const kids = list.children, all = list.childNodes, byTag = document.getElementsByTagName('li'), byClass = document.getElementsByClassName('a');
        const fixed = document.querySelectorAll('li');
        const before = [kids.length, all.length, byTag.length, byClass.length, fixed.length].join();
        const li = document.createElement('li');
        li.className = 'a';
        li.mark = 'kept';
        list.append(li);
        list.firstElementChild.remove();
        [before, kids.length, byTag.length, byClass.length, fixed.length, kids[1] === li, list.lastChild.mark, list.children === kids,
          document.forms[0].elements.q === document.querySelector('input'), list.classList === list.classList].join()"#,
    );
    assert_eq!(r.as_deref(), Ok("2,2,2,1,2,2,2,1,2,true,kept,true,true,true"));
}

#[test]
fn the_gc_collects_the_nodes_that_nothing_holds() {
    let mut h = harness("<div id=keep></div>");
    h.page.gc();
    let run = |h: &mut Harness, code: &str| h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    // 500 trees that only a local variable held. Each has a listener that holds its node (a cycle).
    run(
        &mut h,
        r#"globalThis.refs = [];
        for (let i = 0; i < 500; i++) {
          const d = document.createElement('div');
          d.innerHTML = '<span><b>x</b></span>';
          d.addEventListener('click', () => d.remove());
          refs.push(new WeakRef(d), new WeakRef(d.firstChild.firstChild));
        }
        globalThis.held = document.createElement('section');
        held.expando = { n: 42 };
        held.append(document.createElement('i'));
        let child = document.createElement('em');
        child.mark = 'in the tree';
        document.getElementById('keep').append(child);
        refs.push(new WeakRef(held), new WeakRef(child));
        child = null;
        0"#,
    );
    h.page.gc();
    assert_eq!(h.page.gc(), 0);
    assert_eq!(run(&mut h, "refs.filter((r) => r.deref() === undefined).length + ' of ' + refs.length"), "1000 of 1002");
    // A node that a variable holds stays, with its children. A node in the document keeps its wrapper.
    assert_eq!(run(&mut h, "[held.expando.n, held.firstChild.localName, document.getElementById('keep').firstChild.mark].join()"), "42,i,in the tree");
    // A node that leaves the document and that nothing holds goes away.
    run(&mut h, "document.getElementById('keep').firstChild.remove(); held = null; 0");
    h.page.gc();
    assert_eq!(run(&mut h, "refs.filter((r) => r.deref() === undefined).length"), "1002");
}

#[test]
fn a_task_that_is_too_long_stops() {
    let mut h = harness("<p id=p>before</p><script>setTimeout(() => { for (;;) {} }, 0); setTimeout(() => { document.getElementById('p').textContent = 'after'; console.log('next task'); }, 1);</script>");
    h.page.set_step_budget(100_000);
    h.clock.advance(5.0);
    h.settle();
    assert_eq!(log(&mut h), ["ERROR A script used more steps than the budget of a task. The page stopped it.", "next task"]);
    assert!(h.texts().contains(&"after".to_string()));
}

/// One `pump` runs at most 1000 timer callbacks. The other timers stay due: `next_timer` is the current time, and the
/// next calls run them in the order of their times.
#[test]
fn one_pump_runs_a_limited_number_of_timers() {
    let mut h = harness("<p>timers</p>");
    run(&mut h, "var ran = []; for (let i = 0; i < 2500; i++) setTimeout(() => ran.push(i), 0); 0");
    let mut counts = Vec::new();
    for _ in 0..3 {
        let pump = h.page.pump();
        counts.push(run(&mut h, "ran.length"));
        if counts.len() < 3 {
            assert_eq!(pump.next_timer, Some(h.clock.now()));
        }
    }
    assert_eq!(counts, ["1000", "2000", "2500"]);
    assert_eq!(run(&mut h, "ran.every((n, i) => n === i)"), "true");
}

/// The timers of one `pump` use at most the steps of one task. A timer that starts below that number can use a full
/// budget, so the timers of a pump use less than two budgets.
#[test]
fn the_timers_of_one_pump_use_at_most_the_budget_of_one_task() {
    let mut h = harness("<p>timers</p>");
    h.page.set_step_budget(100_000);
    run(&mut h, "var ran = 0; for (let i = 0; i < 6; i++) setTimeout(() => { ran++; for (;;) {} }, 0); 0");
    let mut counts = Vec::new();
    for _ in 0..6 {
        h.page.pump();
        counts.push(run(&mut h, "ran"));
    }
    assert_eq!(counts, ["1", "2", "3", "4", "5", "6"]);
    h.page.take_log();
}

#[test]
fn the_form_owner_of_each_element_comes_from_one_walk() {
    // The `form` attribute, a form in a form (only a script can make it), and an element outside of each form.
    let mut h = harness(
        "<form id=f><input name=a><fieldset><input name=b form=g><input name=c form=none></fieldset><div id=d></div></form>
         <form id=g><input name=e></form><input name=h form=f><input name=i>",
    );
    let r = h.page.eval(
        r#"const inner = document.createElement('form'); inner.id = 'inner';
        inner.innerHTML = '<input name=j><input name=k form=f>';
        document.getElementById('d').append(inner);
        const names = (f) => [...f.elements].map((e) => e.name || e.localName).join('');
        const f = document.getElementById('f'), g = document.getElementById('g');
        [names(f), names(g), names(inner), f.elements.h === document.getElementsByName('h')[0], f.elements.j, new FormData(f).has('k'),
         [...document.querySelectorAll('input')].map((e) => e.form ? e.form.id : '-').join()].join(' ')"#,
    )
    .expect("the script");
    assert_eq!(r, "afieldsetkh be j true  true f,g,-,inner,f,g,f,-");
}

#[test]
fn a_form_with_deep_fieldsets_is_not_slow() {
    // Each access of `form.elements` made a new list, and each element of the list walked to its form: the time
    // was the third power of the depth (2000 levels: 130 s).
    let start = std::time::Instant::now();
    let mut h = harness("<body>");
    let r = h.page.eval(
        r#"var f = document.createElement('form'); var d = f;
        for (var i = 0; i < 2000; i++) { var c = document.createElement('fieldset'); d.appendChild(c); d = c; }
        var inp = document.createElement('input'); inp.name = 'a'; inp.value = 'b'; inp.required = true; d.appendChild(inp);
        document.body.appendChild(f);
        [f.elements.length, inp.form === f, f.checkValidity(), new FormData(f).get('a'), inp.matches(':enabled')].join()"#,
    )
    .expect("the script");
    assert_eq!(r, "2001,true,true,b,true");
    assert!(start.elapsed() < limit(30), "{:?}", start.elapsed());
}
