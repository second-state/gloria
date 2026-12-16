//! Attack tests of an independent review of the members that came with the survey of the interfaces
//! (`tests/interfaces.rs`): the order of the scripts that a script makes, the work of the collections, and the new members.

mod common;
use common::{harness, limit, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::page::Viewport;
use std::time::Instant;

/// Runs `code` as a block and returns the lines of the console log after the page did all work.
fn log(h: &mut Harness, code: &str) -> String {
    h.page.take_log();
    h.page.eval(&format!("{{ {code} }}")).unwrap();
    for _ in 0..40 {
        h.settle();
        h.clock.advance(5.0);
    }
    h.page.take_log().iter().map(|e| e.text.clone()).collect::<Vec<_>>().join("\n")
}

/// `add(name, options)` puts a script with a `data:` URL into the document.
const ADD: &str = "globalThis.add = (name, o = {}) => {
  const s = document.createElement('script');
  s.async = o.async ?? false;
  s.onload = () => console.log('load ' + name);
  s.onerror = () => console.log('error ' + name);
  s.src = o.src ?? `data:text/javascript,console.log('run ${name}');` + encodeURIComponent(o.code ?? '');
  (o.parent ?? document.body).append(s);
  return s;
}; 0";

fn scripts() -> Harness {
    let mut h = harness("<!doctype html><body></body>");
    h.page.eval(ADD).unwrap();
    h
}

/// Each script with a `data:` URL ran in the task of the script before it: the stack of the host overflowed.
#[test]
fn many_scripts_do_not_grow_the_stack() {
    let mut h = scripts();
    let out = log(&mut h, "globalThis.n = 0; for (let i = 0; i < 3000; i++) { const s = document.createElement('script'); s.async = i % 2 === 0; s.src = 'data:text/javascript,n++'; document.body.append(s); }");
    assert_eq!(out, "");
    assert_eq!(h.page.eval("n").unwrap(), "3000");
    // Each script adds the next one.
    for is_async in ["true", "false"] {
        h.page.eval(&format!("globalThis.n = 0; globalThis.next = () => {{ if (++n === 3000) return; const s = document.createElement('script'); s.async = {is_async}; s.src = 'data:text/javascript,next()'; document.body.append(s); }}; next()")).unwrap();
        for _ in 0..100 {
            h.settle();
        }
        assert_eq!(h.page.eval("n").unwrap(), "3000", "async = {is_async}");
    }
}

/// The first script of the list waits for the network, so the list is long when it starts.
#[test]
fn a_script_of_the_ordered_list_that_adds_a_script_does_not_run_the_list_again() {
    let mut h = harness("<!doctype html><body></body>");
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), ScriptedResponse::new(200, "text/javascript", b"console.log('run a')"));
    h.page.eval(ADD).unwrap();
    assert_eq!(
        log(&mut h, "add('a', { src: 'a.js' }); add('b', { code: \"add('d')\" }); add('c')"),
        "run a\nload a\nrun b\nload b\nrun c\nload c\nrun d\nload d"
    );
    h.page.eval("globalThis.n = 0; add('a', { src: 'a.js' }); for (let i = 0; i < 2000; i++) { const s = document.createElement('script'); s.async = false; s.src = \"data:text/javascript,n++;{const s=document.createElement('script');s.async=false;s.src='data:text/javascript,n++';document.body.append(s)}\"; document.body.append(s); }").unwrap();
    for _ in 0..100 {
        h.settle();
    }
    assert_eq!(h.page.eval("n").unwrap(), "4000");
}

/// The load of the document waits for a chain of scripts that is longer than the number of scripts of one call.
#[test]
fn the_load_event_waits_for_a_long_chain_of_scripts() {
    let mut h = harness("<!doctype html><script>globalThis.n = 0; onload = () => { globalThis.at = n; };
        const next = () => { if (++n === 500) return; const s = document.createElement('script'); s.src = 'data:text/javascript,next()'; document.head.append(s); }; next()</script>");
    h.settle();
    assert_eq!(h.page.eval("at + ' ' + n").unwrap(), "500 500");
}

/// The text of these results is the text of Chrome 159.
#[test]
fn a_script_is_prepared_when_it_comes_into_the_document() {
    let mut h = scripts();
    // A loader can remove its script in the same task. The element still gets its event.
    assert_eq!(log(&mut h, "add('a').remove(); add('b'); add('c', { code: 'document.currentScript.remove()' })"), "run a\nload a\nrun b\nload b\nrun c\nload c");
    // A script that goes to another document before it runs does not run, and no other document starts it.
    assert_eq!(log(&mut h, "document.implementation.createHTMLDocument('').body.append(add('a')); add('b')"), "run b\nload b");
    let frame = "const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.console = { log: (x) => console.log('frame ' + x) };";
    assert_eq!(log(&mut h, &format!("{frame} f.contentDocument.body.append(add('a')); add('b')")), "run b\nload b");
    // Also if its file comes after the move.
    h.net.respond("GET", &format!("{ORIGIN}/a.js"), ScriptedResponse::new(200, "text/javascript", b"console.log('run a')"));
    let code = "globalThis.late = add('a', { src: 'a.js' }); add('b', { async: true, code: \"document.implementation.createHTMLDocument('').body.append(late)\" })";
    assert_eq!(log(&mut h, code), "run b\nload b");
    // A copy is a script that started.
    assert_eq!(log(&mut h, "const s = add('a'); document.body.append(s.cloneNode(true))"), "run a\nload a");
    // The second place in the document does not start it again.
    assert_eq!(log(&mut h, "const s = add('a'); add('b'); document.head.append(s)"), "run a\nload a\nrun b\nload b");
}

#[test]
fn an_empty_script_runs_when_it_gets_its_text() {
    let mut h = scripts();
    assert_eq!(log(&mut h, "const s = document.createElement('script'); document.body.append(s); console.log('in'); s.text = \"console.log('text')\"; console.log('after')"), "in\ntext\nafter");
    assert_eq!(log(&mut h, "const s = document.createElement('script'); document.body.append(s); s.append('console.log(1)'); s.append('console.log(2)')"), "1");
    assert_eq!(log(&mut h, "const s = document.createElement('script'); s.type = 'text/plain'; s.text = 'console.log(1)'; document.body.append(s); s.type = ''; s.append(' ')"), "1");
}

/// A script that another document puts into a frame runs in the frame, also with a function of the other document.
/// It does not run if the sandbox of the frame forbids scripts.
#[test]
fn a_script_of_another_document_runs_in_its_frame() {
    let mut h = harness("<!doctype html><body><iframe id=a></iframe><iframe id=b sandbox=allow-same-origin></iframe></body>");
    h.page.eval("globalThis.who = 'top'; globalThis.out = []; globalThis.put = (id, what) => { const f = document.getElementById(id); f.contentWindow.who = id; f.contentWindow.say = (x) => out.push(x);
        const s = f.contentDocument.createElement('script'); what(s); Node.prototype.appendChild.call(f.contentDocument.body, s); const t = f.contentDocument.createElement('script'); what(t); f.contentDocument.body.append(t); }; globalThis.say = (x) => out.push(x); 0").unwrap();
    for id in ["a", "b"] {
        h.page.eval(&format!("put('{id}', (s) => {{ s.text = \"say('inline ' + who)\"; }}); put('{id}', (s) => {{ s.src = \"data:text/javascript,say('src ' + who)\"; }})")).unwrap();
    }
    h.settle();
    assert_eq!(h.page.eval("out.join()").unwrap(), "inline a,inline a,src a,src a");
}

/// `form.name` compared the order of each pair of controls, and it counted no step.
#[test]
fn the_controls_of_one_name_are_found_one_time() {
    let mut h = harness("<!doctype html><form id=f></form>");
    let t = Instant::now();
    let out = h.page.eval("f.innerHTML = '<input name=a>'.repeat(5000); let c = 0; for (let i = 0; i < 5000; i++) c += f.a.length + f.elements.a.length; c");
    assert_eq!(out.unwrap(), "50000000");
    // A change in each turn makes the search again. The steps of the task stop it.
    let _ = h.page.eval("for (let i = 0; i < 5000; i++) { f[i].id = 'b' + i; f.a.length; }");
    assert!(t.elapsed() < limit(60), "{:?}", t.elapsed());
    // An element in the two tables is one element, and the order is the order of the tree.
    assert_eq!(h.page.eval("f.innerHTML = '<input id=x name=x>'; String(f.x === f[0])").unwrap(), "true");
    assert_eq!(h.page.eval("f.innerHTML = '<input id=x><input name=x value=2>'; f.x[0].id + f.x[1].value + f.x.length").unwrap(), "x22");
    assert_eq!(h.page.eval("f[1].remove(); String(f.x === f[0])").unwrap(), "true");
}

/// The heap did not count the text that selects the elements of a collection.
#[test]
fn the_heap_counts_the_names_of_the_collections() {
    let mut h = harness("<!doctype html><p></p>");
    h.page.heap_parts();
    let before = h.page.heap_memory().bytes;
    h.page.eval("globalThis.kept = []; for (let i = 0; i < 20; i++) { const name = i + 'n'.repeat(1 << 20); kept.push(document.getElementsByClassName(name), document.getElementsByTagName(name)); } 0").unwrap();
    // This function makes a full collection.
    h.page.heap_parts();
    let grown = h.page.heap_memory().bytes - before;
    assert!(grown >= 40 << 20, "{grown}");
}

#[test]
fn the_conversions_of_small_members() {
    let mut h = harness("<!doctype html><table id=t><tr><td></table><input id=d type=date value=2026-01-02>");
    let names = "const out = []; for (const n of ['constructor', '__proto__', 'toString']) try { document.createEvent(n); out.push('made'); } catch (e) { out.push(e.name); } out.join()";
    assert_eq!(h.page.eval(names).unwrap(), "NotSupportedError,NotSupportedError,NotSupportedError");
    // The index is a `long`: 4294967295 is -1.
    assert_eq!(h.page.eval("t.insertRow(4294967295); t.deleteRow(4294967295); t.rows[0].insertCell(4294967295); t.rows.length + ' ' + t.rows[0].cells.length").unwrap(), "1 2");
    assert_eq!(h.page.eval("d.valueAsDate = undefined; d.value").unwrap(), "");
}

/// The first turn of the screen gave no `change` event.
#[test]
fn the_first_turn_of_the_screen_gives_an_event() {
    let mut h = harness("<!doctype html><p>a");
    h.page.eval("globalThis.out = []; screen.orientation.onchange = (e) => out.push(screen.orientation.type); 0").unwrap();
    for (width, height) in [(300.0, 400.0), (310.0, 400.0), (400.0, 300.0)] {
        h.page.set_viewport(Viewport { width, height, device_pixel_ratio: 1.0 });
        h.settle();
    }
    assert_eq!(h.page.eval("out.join()").unwrap(), "portrait-primary,landscape-primary");
}

/// These members read the public names of `this`.
#[test]
fn the_old_names_of_a_selection_check_the_object() {
    let mut h = harness("<!doctype html><p id=p>a");
    let code = "const out = []; getSelection().selectAllChildren(p); Object.defineProperty(getSelection(), 'anchorNode', { value: 5 });
        for (const [name, read] of [['baseNode', 'anchorNode'], ['baseOffset', 'anchorOffset'], ['extentNode', 'focusNode'], ['extentOffset', 'focusOffset']]) {
          const { get } = Object.getOwnPropertyDescriptor(Selection.prototype, name);
          try { out.push(get.call({ [read]: 5 })); } catch (e) { out.push(e.name); }
          const v = getSelection()[name]; out.push(v === p ? 'p' : v);
        } out.join()";
    assert_eq!(h.page.eval(code).unwrap(), "TypeError,p,TypeError,0,TypeError,p,TypeError,1");
}

/// The old child went away before the check of the new child failed: the document had no root element.
#[test]
fn a_replacement_that_fails_keeps_the_old_child() {
    let mut h = harness("<!doctype html><p>a");
    let code = "const out = []; const root = document.documentElement;
        for (const f of [() => { root.outerText = 'a'; }, () => document.replaceChild(document.createTextNode('a'), root), () => root.replaceWith('a', 'b')])
          try { f(); out.push('done'); } catch (e) { out.push(e.name); }
        out.push(document.documentElement === root, document.childNodes.length); out.join()";
    assert_eq!(h.page.eval(code).unwrap(), "HierarchyRequestError,HierarchyRequestError,HierarchyRequestError,true,2");
}

/// The page read the `base` element only before a script with `src` and before a layout.
#[test]
fn an_inline_script_of_the_parser_knows_the_base_element() {
    let mut h = harness("<!doctype html><base href='http://x.test/dir/'><a id=a href=q></a><script>globalThis.out = [a.href, a.origin, document.baseURI].join()</script>");
    assert_eq!(h.page.eval("out").unwrap(), "http://x.test/dir/q,http://x.test,http://x.test/dir/");
}

/// Each token was compared with each token before it, and a read of a token list counted no step.
#[test]
fn a_token_list_with_many_tokens_is_not_slow() {
    let mut h = harness("<!doctype html><p id=p></p>");
    let t = Instant::now();
    let code = "p.className = Array.from({ length: 200000 }, (_, i) => 't' + i).join(' ') + ' t0'; p.classList.length + p.classList[3] + p.classList.item(199999)";
    assert_eq!(h.page.eval(code).unwrap(), "200000t3t199999");
    let many = h.page.eval("let c = 0; for (let i = 0; i < 100000; i++) c += p.classList.length; c");
    assert!(many.is_err(), "the steps stop the loop: {many:?}");
    assert!(t.elapsed() < limit(60), "{:?}", t.elapsed());
}

/// The conversion of the value runs before the element reads its parent.
#[test]
fn a_conversion_that_removes_the_element() {
    let mut h = harness("<!doctype html><p id=p><b id=b>a</b>");
    let code = "let r; try { b.outerText = { toString() { p.textContent = ''; return 'x'; } }; } catch (e) { r = e.name; } r + p.outerHTML";
    assert_eq!(h.page.eval(code).unwrap(), "NoModificationAllowedError<p id=\"p\"></p>");
}
