//! The attack tests of an independent review of `ElementInternals` and the form-associated custom elements: the
//! reactions that change the tree in an algorithm of a form, the validation anchor, the form owner, the limits,
//! and the incremental style with `:state()`.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};
use gloria::dom::DomTree;
use gloria::forms;
use std::time::{Duration, Instant};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A form-associated custom element that writes each reaction to `log`.
const FIELD: &str = "<script>
  window.log = [];
  class XField extends HTMLElement {
    static formAssociated = true;
    constructor() { super(); this.internals = this.attachInternals(); }
    formAssociatedCallback(form) { log.push(this.id + ' form ' + (form && form.id)); }
    formDisabledCallback(disabled) { log.push(this.id + ' disabled ' + disabled); }
    formResetCallback() { log.push(this.id + ' reset'); }
  }
  customElements.define('x-field', XField);
</script>";

fn page(body: &str) -> Harness {
    let h = harness(&format!("{PLAIN}{FIELD}{body}"));
    h.net.take_requests();
    h
}

/// A reaction that changes the disabled state again and again. Each change queues a new reaction, and the boundary
/// after the setter runs it: the recursion stops at the limit of the stack, and the script continues.
#[test]
fn a_disabled_callback_that_toggles_the_fieldset_stops() {
    let mut h = page("<fieldset id=set><x-loop id=a></x-loop></fieldset>");
    let out = eval(
        &mut h,
        "window.n = 0;
         class XLoop extends HTMLElement {
           static formAssociated = true;
           formDisabledCallback() { n++; const s = document.getElementById('set'); s.disabled = !s.disabled; }
         }
         customElements.define('x-loop', XLoop);
         document.getElementById('set').disabled = true;
         return [n > 1, n < 10000, 'continues'];",
    );
    assert_eq!(out, r#"[true,true,"continues"]"#);
    // The page works after it.
    assert_eq!(eval(&mut h, "return document.getElementById('a').localName;"), r#""x-loop""#);
}

/// A reaction throws after a reflected setter. The error goes to the error handler of the window, and the
/// instruction of the script after the setter runs.
#[test]
fn a_reaction_that_throws_after_a_setter() {
    let mut h = page("<fieldset id=set><x-throw></x-throw></fieldset>");
    let out = eval(
        &mut h,
        "const seen = [];
         window.addEventListener('error', (e) => seen.push('error ' + e.message));
         class XThrow extends HTMLElement {
           static formAssociated = true;
           formDisabledCallback(d) { seen.push('callback ' + d); throw new Error('from the callback'); }
         }
         customElements.define('x-throw', XThrow);
         try { document.getElementById('set').disabled = true; seen.push('next'); } catch (e) { seen.push('caught'); }
         return seen;",
    );
    assert_eq!(out, r#"["callback true","error Uncaught Error: from the callback","next"]"#);
}

/// A reset callback that resets the form again: each call queues more reactions. The recursion must stop.
#[test]
fn a_reset_callback_that_resets_the_form_again_stops() {
    let mut h = page("<form id=f><x-again id=a></x-again><x-again id=b></x-again><x-again id=c></x-again></form>");
    let started = Instant::now();
    // The limit of the call stack or the step budget ends the calls: the size of a frame of the build decides which one.
    let out = h.page.eval(
        "window.n = 0;
         class XAgain extends HTMLElement {
           static formAssociated = true;
           formResetCallback() { n++; document.getElementById('f').reset(); }
         }
         customElements.define('x-again', XAgain);
         document.getElementById('f').reset();
         'continues'",
    );
    if let Err(e) = &out {
        assert!(e.to_string().contains("the task stopped"), "{e}");
    }
    assert_eq!(eval(&mut h, "return n > 1"), "true");
    let limit = if cfg!(debug_assertions) { 400 } else { 20 };
    assert!(started.elapsed() < Duration::from_secs(limit), "{:?}", started.elapsed());
}

/// A callback that moves the element between two forms in its `formAssociatedCallback`.
#[test]
fn a_form_associated_callback_that_moves_the_element_back_stops() {
    let mut h = page("<form id=one></form><form id=two></form>");
    let out = eval(
        &mut h,
        "window.n = 0;
         class XPing extends HTMLElement {
           static formAssociated = true;
           formAssociatedCallback(form) { n++; if (form) document.getElementById(form.id === 'one' ? 'two' : 'one').appendChild(this); }
         }
         customElements.define('x-ping', XPing);
         document.getElementById('one').appendChild(document.createElement('x-ping'));
         return [n > 1, 'continues'];",
    );
    assert_eq!(out, r#"[true,"continues"]"#);
}

/// The anchor of `setValidity` must be a shadow-including descendant of the element.
#[test]
fn the_anchor_must_be_a_descendant_of_the_element() {
    let mut h = page("<x-field id=a><span id=child></span></x-field><x-field id=b></x-field><template id=t><span></span></template>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const name = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
         const a = $('a').internals;
         const inShadow = $('a').attachShadow({ mode: 'closed' }).appendChild(document.createElement('i'));
         const otherShadow = $('b').attachShadow({ mode: 'open' }).appendChild(document.createElement('i'));
         const parsed = new DOMParser().parseFromString('<p id=x>x</p>', 'text/html').getElementById('x');
         const set = (anchor) => name(() => a.setValidity({ customError: true }, 'm', anchor));
         return [set($('a')), set($('b')), set(otherShadow), set(parsed), set($('t').content.firstChild),
           set(document.createElementNS('http://www.w3.org/2000/svg', 'g')), set($('child')), set(inShadow)];",
    );
    assert_eq!(out, r#"["NotFoundError","NotFoundError","NotFoundError","NotFoundError","NotFoundError","TypeError","ok","ok"]"#);
}

/// The anchor leaves the element after `setValidity`, and goes into the document of a frame. The report must
/// not give the focus of the page to a node of another document.
#[test]
fn an_anchor_that_left_the_element_does_not_get_the_focus() {
    let mut h = page("<form id=f action=/go><x-field id=a name=a><input id=inner></x-field><button id=go>Go</button></form><iframe id=fr srcdoc='<p>frame</p>'></iframe>");
    h.settle();
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const inner = window.inner = $('inner');
         $('a').internals.setValidity({ customError: true }, 'Bad', inner);
         $('fr').contentDocument.body.appendChild(inner);
         return [inner.ownerDocument === document, $('f').reportValidity()];",
    );
    assert_eq!(out, "[false,false]");
    h.settle();
    let out = eval(&mut h, "return [document.activeElement === inner, document.activeElement && document.activeElement.ownerDocument === document];");
    assert_eq!(out, "[false,true]");
    // The submission reports the problem on the element.
    h.click_id("go");
    assert!(h.net.take_requests().is_empty());
    assert_eq!(h.page.validation_message().map(|(n, m)| (n, m.to_string())), Some((h.id("a"), "Bad".to_string())));
    assert_eq!(eval(&mut h, "return inner.matches(':focus');"), "false");
}

/// An `invalid` listener changes the tree while `form.checkValidity()` and `form.reportValidity()` run: it removes
/// the next elements, and it moves the form into another document.
#[test]
fn an_invalid_listener_that_changes_the_tree_during_check_validity() {
    let mut h = page("<form id=f><x-field id=a></x-field><x-field id=b></x-field><input id=c required></form>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         for (const id of ['a', 'b']) $(id).internals.setValidity({ valueMissing: true }, 'Fill ' + id);
         const other = document.implementation.createHTMLDocument('');
         let calls = 0;
         $('a').addEventListener('invalid', () => { calls++; $('b').remove(); $('c').remove(); other.body.appendChild($('f')); });
         const form = $('f') || document.querySelector('form');
         const first = form.checkValidity();
         const second = form.reportValidity();
         return [first, second, calls, form.ownerDocument === other, form.elements.length];",
    );
    assert_eq!(out, "[false,false,2,true,1]");
    h.settle();
    // The page does not crash, and it reports no node of another document.
    assert!(h.page.validation_message().is_none_or(|(n, _)| h.page.dom().is_connected(n)));
}

/// A `formResetCallback` removes the form and moves the other elements while `form.reset()` and a reset button
/// run. The page must not use the nodes that left.
#[test]
fn a_reset_callback_that_moves_the_elements() {
    let mut h = page(
        "<form id=f><x-field id=a></x-field><x-field id=b></x-field><input type=reset id=r></form><form id=g></form>
         <script>
           class XMove extends HTMLElement {
             static formAssociated = true;
             formResetCallback() { log.push('move ' + this.id); document.getElementById('g').append(...document.querySelectorAll('x-field')); document.getElementById('f').remove(); }
           }
           customElements.define('x-move', XMove);
         </script>",
    );
    eval(&mut h, "const m = document.createElement('x-move'); m.id = 'm'; document.getElementById('f').prepend(m); log.length = 0; return 0;");
    h.click_id("r");
    h.settle();
    assert_eq!(eval(&mut h, "return [log[0], document.getElementById('f'), document.getElementById('g').elements.length];"), r#"["move m",null,2]"#);
    eval(&mut h, "const f = document.createElement('form'); f.id = 'f'; f.append(document.createElement('x-move'), document.createElement('x-field')); document.body.append(f); f.reset(); return 0;");
    h.settle();
}

/// A `form` attribute names a form of the tree of the element: an element in a shadow tree has no form of the
/// document, and `labels` has only the labels of its tree.
#[test]
fn the_form_owner_and_the_labels_stay_in_the_tree_of_the_element() {
    let mut h = page("<form id=doc></form><label id=outer for=inside>outer</label><div id=host></div>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const root = $('host').attachShadow({ mode: 'open' });
         root.innerHTML = '<form id=doc></form><label id=inner for=inside>inner</label>';
         const el = document.createElement('x-field');
         el.id = 'inside';
         el.setAttribute('form', 'doc');
         root.appendChild(el);
         const shadowForm = root.querySelector('form');
         return [el.internals.form === shadowForm, el.internals.form === $('doc'), [...el.internals.labels].map((l) => l.id), $('doc').elements.length,
           shadowForm.elements.length, $('outer').control];",
    );
    // The page has no form owner from a `form` attribute in a shadow tree (`forms::form_owner`).
    assert_eq!(out, r#"[false,false,["inner"],0,0,null]"#);
}

/// An element that goes into another document keeps its state. The forms of that document see it, and the form of
/// the page does not.
#[test]
fn an_element_in_another_document() {
    let mut h = page("<form id=f action=/go><x-field id=a name=a></x-field><button id=go>Go</button></form>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const el = $('a');
         el.internals.setFormValue('v');
         el.internals.states.add('s');
         const other = new DOMParser().parseFromString('<form id=o></form>', 'text/html');
         other.getElementById('o').appendChild(el);
         const inOther = [el.internals.form === other.getElementById('o'), [...new FormData(other.getElementById('o'))].join(), el.matches(':state(s)'),
           $('f').elements.length];
         const t = document.createElement('template');
         t.content.appendChild(el);
         const inTemplate = [el.internals.form, [...new FormData($('f'))].length];
         $('f').prepend(el);
         return [inOther, inTemplate, [...new FormData($('f'))].join()];",
    );
    assert_eq!(out, r#"[[true,"a,v",true,1],[null,0],"a,v"]"#);
}

/// `labels` and `control` read the tree with the functions of the start: a script that gives the nodes its own
/// `getRootNode`, `querySelectorAll`, `nodeType`, `localName`, or `control` does not change the result, and the
/// bindings do not call its functions.
#[test]
fn labels_do_not_read_the_properties_of_a_script() {
    let mut h = page("<form id=f><label id=l1 for=a>A</label><label id=l2>B <x-field id=a name=a></x-field></label><label id=l3><input id=i></label></form>");
    let out = eval(
        &mut h,
        "const nodes = {};
         for (const id of ['a', 'i', 'l1', 'l2', 'l3']) nodes[id] = document.getElementById(id);
         const $ = (id) => nodes[id];
         let ran = 0;
         const trap = (o, k, v) => Object.defineProperty(o, k, { get() { ran++; return v; }, configurable: true });
         $('a').getRootNode = () => { ran++; return document.implementation.createHTMLDocument(''); };
         $('i').getRootNode = $('a').getRootNode;
         document.querySelectorAll = () => { ran++; return []; };
         document.getElementById = () => { ran++; return null; };
         trap(document, 'nodeType', 1);
         trap($('l1'), 'control', null);
         trap($('l2'), 'control', null);
         trap($('a'), 'localName', 'div');
         $('l2').querySelector = () => { ran++; return null; };
         $('l2').querySelectorAll = () => { ran++; return []; };
         const out = [[...$('a').internals.labels].map((l) => l.id), [...$('i').labels].map((l) => l.id),
           HTMLLabelElement.prototype.__lookupGetter__('control').call($('l1')) === $('a'),
           HTMLLabelElement.prototype.__lookupGetter__('control').call($('l2')) === $('a')];
         return [out, ran];",
    );
    assert_eq!(out, r#"[[["l1","l2"],["l3"],true,true],0]"#);
}

/// An upgrade reads the name and the namespace of the element from Rust: a `div` with an own `localName` of a
/// script does not become a form-associated custom element, and an own `localName` does not turn off
/// `disabledFeatures`.
#[test]
fn an_own_local_name_does_not_upgrade_an_element() {
    let mut h = page("<form id=f></form>");
    let out = eval(
        &mut h,
        "const d = document.createElement('div');
         Object.defineProperty(d, 'localName', { value: 'x-late' });
         const g = document.createElementNS('http://www.w3.org/2000/svg', 'x-late');
         Object.defineProperty(g, 'namespaceURI', { value: 'http://www.w3.org/1999/xhtml' });
         document.getElementById('f').append(d, g);
         class XLate extends HTMLElement { static formAssociated = true; }
         customElements.define('x-late', XLate);
         // `disabledFeatures` with 'shadow' holds for an element with an own `localName`.
         class XClosed extends HTMLElement { static disabledFeatures = ['shadow']; }
         customElements.define('x-closed', XClosed);
         const c = new XClosed();
         Object.defineProperty(c, 'localName', { value: 'div' });
         let shadow;
         try { c.attachShadow({ mode: 'open' }); shadow = 'attached'; } catch (e) { shadow = e.name; }
         return [d instanceof XLate, g instanceof XLate, document.getElementById('f').elements.length, d.matches(':enabled'), shadow];",
    );
    assert_eq!(out, r#"[false,false,0,false,"NotSupportedError"]"#);
}

/// The reaction hook runs in an algorithm of the tree. It must not call a getter of a script on the node that
/// changed (`isConnected`, `ownerDocument`): such a getter changes the tree in the middle of the algorithm.
#[test]
fn the_reaction_hook_runs_no_getter_of_a_script() {
    let mut h = page("<div id=d><b>1</b><b>2</b></div><div id=other></div>");
    let out = eval(
        &mut h,
        "const d = document.getElementById('d'), other = document.getElementById('other');
         let ran = 0;
         const evil = (v) => ({ get() { ran++; if (d.firstChild) other.append(d.firstChild); other.prepend(d); return v; }, configurable: true });
         Object.defineProperty(d, 'isConnected', evil(true));
         Object.defineProperty(d, 'ownerDocument', evil(document));
         d.replaceChildren(document.createElement('x-field'), document.createElement('i'));
         d.innerHTML = '<x-field></x-field><b>3</b>';
         d.textContent = 'z';
         d.append(document.createElement('x-field'));
         return [ran, d.parentNode.id, d.childNodes.length];",
    );
    assert_eq!(out, r#"[0,"",2]"#);
}

/// The work of the loop with `N` operations, after `setup`: the steps of the engine and the reads of a node of the
/// tree (`tests/dom_time.rs`).
fn work(n: usize, setup: &str, body: &str) -> u64 {
    let mut h = page("");
    h.page.eval(&format!("var N = {n}; var b = document.body; {setup}; 0")).unwrap_or_else(|e| panic!("{setup}: {e}"));
    let nodes = gloria::work::nodes();
    h.page.eval(&format!("{body}; 0")).unwrap_or_else(|e| panic!("{body}: {e}"));
    h.page.dom().steps + (gloria::work::nodes() - nodes)
}

/// The loop is linear in `N`: 4 times the operations need 4 times the work, and a quadratic loop needs 16 times.
fn linear(n: usize, setup: &str, body: &str) {
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        work(20, setup, body);
        return;
    }
    let small = work(n, setup, body);
    let large = work(4 * n, setup, body);
    assert!(large < small * 6, "{body}\nthe work of {n} operations: {small}, of {} operations: {large}", 4 * n);
}

/// The check of the form owner of an element with a `form` attribute runs for each change of the tree. It must not
/// walk the document. (The class reads no property of the form: a read of a property of a form looks for a
/// control with that name.)
#[test]
fn the_form_attribute_does_not_make_the_changes_quadratic() {
    let fill = "customElements.define('x-q', class extends HTMLElement { static formAssociated = true; formAssociatedCallback() {} });
        for (var i = 0; i < N; i++) b.appendChild(document.createElement('div')); b.appendChild(document.createElement('form')).id = 'f'";
    linear(1500, fill, "for (var i = 0; i < N; i++) { var e = document.createElement('x-q'); e.setAttribute('form', 'f'); b.appendChild(e); }");
    let many = format!("{fill}; for (var i = 0; i < 200; i++) {{ var e = document.createElement('x-q'); e.setAttribute('form', 'f'); b.appendChild(e); }}");
    // Each change of the id checks the 200 elements: a smaller number keeps the time of the debug build short.
    linear(500, &many, "for (var i = 0; i < N; i++) b.firstChild.id = 'i' + i");
    // The getter of the form of a control with a `form` attribute.
    linear(1500, &format!("{fill}; var c = b.appendChild(document.createElement('input')); c.setAttribute('form', 'f')"), "for (var i = 0; i < N; i++) c.form");
    // Two elements have the id: the search walks the document, and the walk counts as steps. Each change of the
    // id makes 200 walks of 6400 nodes: the loop comes to the step limit of the task after 14 changes. Without
    // the count, the loop makes 175 changes.
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let mut h = page("");
    h.page.set_step_budget(20_000_000);
    h.page.eval(&format!("var N = 6000; var b = document.body; {many}; b.appendChild(document.createElement('p')).id = 'f'; 0")).unwrap();
    let out = h.page.eval("for (var i = 0; i < 1000; i++) b.firstChild.id = i % 2 ? 'f' : 'g'; 'done'");
    assert!(out.is_err(), "{out:?}");
    let changes: usize = h.page.eval("i").unwrap().parse().unwrap();
    assert!(changes < 50, "the loop stopped after {changes} changes");
}

/// Rust holds the submission values and the custom states of the elements. The heap limit counts them: a loop
/// that gives many elements a large value comes to the limit, and the page does not hold much more.
#[test]
fn large_values_come_to_the_heap_limit() {
    let mut h = page("");
    h.page.set_heap_limit(64 << 20);
    let out = h.page.eval(
        "const big = 'x'.repeat(4 << 20); const data = new FormData(); data.append('k', big); const file = new File([big], 'f');
         window.kept = [];
         for (let i = 0; i < 200; i++) {
           const el = document.createElement('x-field');
           el.internals.setFormValue(i % 3 === 0 ? big : i % 3 === 1 ? data : file);
           el.internals.states.add(big + i);
           kept.push(el);
         }
         'done'",
    );
    assert!(out.is_err(), "{out:?}");
    let memory = h.page.heap_memory();
    assert!(memory.peak < 2 * memory.limit, "{} {}", memory.peak, memory.limit);
}

/// Many custom states and many `:state()` rules: a restyle of the element must not need the product of the two
/// numbers (`:state()` is not a part of the steps of a script).
#[test]
fn many_custom_states_and_many_state_rules() {
    let rules: String = (0..2000).map(|i| format!("x-field:state(r{i}) {{ color: rgb(0, 0, {}) }}\n", i % 256)).collect();
    // The time of 20 updates of the style of an element with `states` custom states.
    let restyles = |&states: &usize| {
        let mut h = page(&format!("<style>{rules}</style><x-field id=a></x-field>"));
        eval(&mut h, &format!("const s = document.getElementById('a').internals.states; for (let i = 0; i < {states}; i++) s.add('s' + i); return 0;"));
        let start = Instant::now();
        eval(&mut h, "const a = document.getElementById('a'); const s = a.internals.states; for (let i = 0; i < 20; i++) { s.add('t' + i); getComputedStyle(a).color; } return 0;");
        start.elapsed()
    };
    // With a set, the time does not grow with the number of the states. Before the set, the time grew with the
    // product of the two numbers: 20000 states took 1.13 s (release build), and 8 times the states took 5 to 8
    // times the time.
    common::assert_times("the restyles with 2500 and with 20000 states", 2500, 20000, 3, restyles);
}

/// The custom states, the form association, and the disabled state change at random. The incremental update gives
/// the same styles as an update from nothing.
#[test]
fn random_changes_of_the_custom_states() {
    let style = "<style>
      x-s, x-f { display: block; color: rgb(0, 0, 0) }
      x-s:state(a) { color: rgb(0, 128, 0) }
      x-s:state(a) + p { color: rgb(1, 2, 3) }
      x-s:state(b) ~ div { background: rgb(4, 5, 6) }
      x-s:not(:state(b)) span { font-size: 30px }
      :is(x-s:state(c)) > span { color: rgb(7, 8, 9) }
      x-f:disabled { outline: 2px solid red }
      x-f:enabled:state(a) { margin-left: 5px }
      fieldset:disabled x-f:state(c) { width: 50px }
    </style>";
    let body = "<fieldset id=set><x-s id=s0><span>a</span></x-s><p>p</p><x-f id=f0><span>b</span></x-f><div>d</div></fieldset>
      <div id=box><x-s id=s1></x-s><p>q</p><x-f id=f1></x-f><x-h id=h0></x-h><x-h id=h1><b>slotted</b></x-h></div>
      <script>
        class XS extends HTMLElement { constructor() { super(); this.i = this.attachInternals(); } }
        customElements.define('x-s', XS);
        class XH extends HTMLElement {
          static formAssociated = true;
          constructor() {
            super();
            this.i = this.attachInternals();
            this.attachShadow({ mode: 'open' }).innerHTML = '<style>:host { display: block } :host(:state(a)) span { color: rgb(0, 200, 0) } :host(:state(b)) { color: rgb(10, 20, 30) } ::slotted(*) { color: rgb(1, 1, 1) } :host(:disabled) span { font-size: 25px }</style><span>in</span><slot></slot>';
          }
        }
        customElements.define('x-h', XH);
        // `x-f` becomes a form-associated custom element at a random time.
        window.defineLater = () => customElements.define('x-f', class extends XS { static formAssociated = true; });
      </script>";
    let script = "(function (op, a, b) {
        const all = [...document.querySelectorAll('x-s, x-f, x-h')];
        const el = all[a % all.length];
        const names = ['a', 'b', 'c'];
        const states = el.i ? el.i.states : null;
        switch (op) {
          case 0: case 7: if (states) states.add(names[b % 3]); break;
          case 1: if (states) states.delete(names[b % 3]); break;
          case 2: if (states) states.clear(); break;
          case 3: document.getElementById('set').disabled = !document.getElementById('set').disabled; break;
          case 4: { const to = [document.getElementById('set'), document.getElementById('box')][b % 2]; to.insertBefore(el, to.children[b % to.children.length] || null); break; }
          case 5: if (!customElements.get('x-f')) defineLater(); break;
          case 6: if (b % 2) el.setAttribute('disabled', ''); else el.removeAttribute('disabled'); break;
        }
      })";
    // A `:has()` rule makes each change restyle all elements: only the rounds without it test the invalidation.
    let has = "<style>div:has(> x-s:state(a)) { color: rgb(9, 9, 9) }</style>";
    for round in 0..8u64 {
        let mut h = harness(&format!("{PLAIN}{style}{}{body}", if round == 7 { has } else { "" }));
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D ^ (round + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed >> 11
        };
        h.settle();
        h.page.check_incremental().unwrap_or_else(|e| panic!("the load: {e}"));
        for i in 0..300 {
            let call = format!("{script}({}, {}, {})", next() % 8, next() % 1000, next() % 1000);
            h.page.eval(&call).unwrap_or_else(|e| panic!("{call}: {e}"));
            h.settle();
            // A check after each second change: then a change starts from a state that an incremental update made.
            if i % 2 == 1 {
                if let Err(e) = h.page.check_incremental() {
                    panic!("round {round}, change {i}: {call}: {e}");
                }
            }
        }
    }
}

#[test]
fn the_submission_reads_the_entries_of_the_element() {
    let mut h = page("<form id=f action=/go><x-field id=a name=a></x-field><button id=go>Go</button></form>");
    eval(&mut h, "document.getElementById('a').internals.setFormValue('x'); return 0;");
    let entries = forms::entry_list(h.page.dom(), h.id("f"), None, (0, 0));
    assert_eq!(entries.len(), 1);
    h.click_id("go");
    assert_eq!(h.net.take_requests()[0].url, format!("{ORIGIN}/go?a=x"));
}


// ---- The boundary after a getter or a setter of trusted code (`Vm::run_nested`) ----

mod engine {
    use gloria_js::{Engine, RunState, Value, Vm};

    fn ask(vm: &mut Vm, _: Value, _: &[Value]) -> Result<Value, Value> {
        vm.request_boundary();
        Ok(Value::UNDEFINED)
    }

    /// The hook makes garbage if `heavy` is true, so that the collector runs while the result of the getter is only
    /// in Rust. Then a script of the hook sets `v` of `box` again if `depth` is more than 0: the setter asks for a
    /// new boundary in the hook, as a reaction of a custom element can.
    fn boundary(vm: &mut Vm) {
        let _ = vm.eval_trusted_script("order.push('hook'); if (heavy) for (let i = 0; i < 20000; i++) junk = { i, more: [i, i] };", "");
        let _ = vm.eval_script_at("if (depth > 0) { depth--; box.v = 0; }", "hook", 1, 1);
    }

    /// An engine with a trusted `box`: its setter asks for a boundary, then throws if `x` is `'throw'`. Its getter
    /// asks, then returns a new object.
    fn engine() -> Engine {
        let mut e = Engine::new();
        let f = e.vm().make_native("ask", 0, ask, false);
        let vm = e.vm();
        let (key, global) = (vm.key("ask"), vm.realm.global);
        vm.set(global, key, Value::obj(f), Value::obj(global)).map_err(|_| "failed").unwrap();
        e.vm()
            .eval_trusted_script(
                "globalThis.order = []; globalThis.junk = null; globalThis.depth = 0; globalThis.heavy = false;
                 globalThis.box = {
                   set v(x) { ask(); if (x === 'throw') throw new TypeError('from the setter'); },
                   get fresh() { ask(); const list = []; for (let i = 0; i < 1000; i++) list.push({ i }); return { list }; },
                 };",
                "",
            )
            .map_err(|_| "failed")
            .unwrap();
        e.vm().guard_realm();
        e.vm().set_boundary_hook(Some(boundary));
        e
    }

    #[test]
    fn the_hook_runs_when_the_setter_throws() {
        let mut e = engine();
        let out = e.eval_script("try { box.v = 'throw'; } catch (error) { order.push('caught ' + error.message); } order.join()").unwrap();
        assert_eq!(out, "hook,caught from the setter");
    }

    #[test]
    fn the_result_of_the_getter_lives_while_the_hook_runs() {
        let mut e = engine();
        let out = e.eval_script("heavy = true; let sum = 0; for (let k = 0; k < 20; k++) { const o = box.fresh; for (const x of o.list) sum += x.i; } sum + ' ' + order.length").unwrap();
        assert_eq!(out, format!("{} 20", 20 * 999 * 1000 / 2));
    }

    /// The hook sets the value again: each setter asks for a new boundary. The recursion ends at the limit of the
    /// native calls, and the script continues.
    #[test]
    fn a_hook_that_asks_again_stops() {
        let mut e = engine();
        let out = e.eval_script("depth = 1e9; box.v = 1; (order.length > 1) + ' ' + (depth > 0)").unwrap();
        assert_eq!(out, "true true");
    }

    /// A run in slices: the hook runs in the run that continues. (A hook with many steps, as each callback of a
    /// native function with many steps, makes the run suspend less often: `RETRY_STEPS` in `slice.rs`.)
    #[test]
    fn the_hook_runs_in_a_run_in_slices() {
        // A run of the interpreter in the setter puts the next check of the slice 1024 steps later (`RETRY_STEPS`
        // in `slice.rs`): the loop does more steps than that between two calls of the setter.
        let source = "for (let k = 0; k < 20; k++) { box.v = k; let n = 0; for (let i = 0; i < 3000; i++) n += i; order.push('s' + k + ' ' + n); } order.join()";
        let want = engine().eval_script(source).unwrap();
        let mut e = engine();
        e.set_slice_budget(7);
        let mut state = e.eval_script_sliced(source).unwrap();
        let mut count = 0;
        let v = loop {
            match state {
                RunState::Done(v) => break v,
                RunState::Suspended => {
                    count += 1;
                    state = e.resume().unwrap();
                }
            }
        };
        assert!(count > 0);
        assert_eq!(e.vm().to_rust_string(v).unwrap(), want);
    }
}
