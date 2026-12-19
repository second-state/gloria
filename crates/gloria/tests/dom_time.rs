//! The work of the operations of the DOM tree that a script does in a loop (docs/performance.md, "The DOM
//! tree"). Each operation must have an amount of work for one call that does not grow with the size of the
//! document. A test runs a loop of N operations and a loop of 4 N operations on a document with 4 times the
//! nodes, and it compares the two amounts: a linear loop has 4 times the work, a quadratic loop has 16 times.
//!
//! The tests do not measure time: a time depends on the load of the machine. The work of a script is the number
//! of the steps of the engine (the interpreter, and the native functions that count their loops as steps) plus
//! the number of the reads of a node of the tree (`gloria::work::nodes`). The two numbers are counts, so a result
//! does not change from one run to the next. A loop of Rust code that reads no node and counts no steps is not
//! in the work.
//!
//! The second part of the file has the tests of the tables that make the operations fast: the tables must give
//! the same answers as a walk of the tree.

mod common;

use common::{harness, Harness};

/// The quotient of the two amounts of work that a test accepts. A linear loop has 4, a quadratic loop has 16.
const QUOTIENT: u64 = 6;

/// `GLORIA_GC_STRESS` is set: each safepoint collects, and the time of a collection grows with the heap. The time
/// of each loop is then quadratic, so the tests run small loops and do not compare the work.
fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn page() -> Harness {
    harness("<!doctype html><body></body>")
}

/// The work of `body` after `setup`, with the number `n` in the variable `N`.
fn work(n: usize, setup: &str, body: &str) -> u64 {
    let mut h = page();
    h.page.eval(&format!("var N = {n}; var b = document.body; {setup}; 0")).unwrap_or_else(|e| panic!("{setup}: {e}"));
    let nodes = gloria::work::nodes();
    h.page.eval(&format!("{body}; 0")).unwrap_or_else(|e| panic!("{body}: {e}"));
    // The engine starts the count of the steps at the start of each task.
    h.page.dom().steps + (gloria::work::nodes() - nodes)
}

/// The loop `body` is linear in `N`.
fn linear(n: usize, setup: &str, body: &str) {
    // The stress mode makes each loop slow: a small number shows that the script is correct.
    let n = if stress() { 50 } else { n };
    let small = work(n, setup, body);
    let large = work(4 * n, setup, body);
    if !stress() {
        assert!(large < small * QUOTIENT, "{body}\nthe work of {n} operations: {small}, of {} operations: {large}", 4 * n);
    }
}

/// Makes `N` `div` elements with the ids `x0`, `x1`, ... in the body.
const FILL: &str = "var t0 = document.createElement('div'); for (var i = 0; i < N; i++) { var e = t0.cloneNode(false); e.id = 'x' + i; b.appendChild(e); }";

#[test]
fn a_read_of_a_property_of_the_document_does_not_walk_the_document() {
    linear(3000, "", "for (var i = 0; i < N; i++) b.appendChild(document.createElement('div'))");
    // The document has a form with a name: the table of the names is not empty.
    linear(3000, "b.innerHTML = '<form name=login></form>'", "for (var i = 0; i < N; i++) b.appendChild(document.createElement('div'))");
    // Each row comes into the document with children.
    linear(
        2000,
        "b.innerHTML = '<form name=login></form>'",
        "for (var i = 0; i < N; i++) { var r = document.createElement('p'); r.appendChild(document.createElement('b')); b.appendChild(r); }",
    );
}

#[test]
fn the_insertions_and_the_removals_are_linear() {
    let clone = "var t = document.createElement('div')";
    linear(4000, clone, "for (var i = 0; i < N; i++) b.appendChild(t.cloneNode(false))");
    linear(4000, clone, "for (var i = 0; i < N; i++) b.insertBefore(t.cloneNode(false), b.firstChild)");
    linear(4000, FILL, "while (b.lastChild) b.removeChild(b.lastChild)");
    linear(4000, FILL, "while (b.firstChild) b.firstChild.remove()");
    linear(4000, FILL, "b.replaceChildren()");
    linear(4000, FILL, "b.textContent = 'x'");
    linear(4000, FILL, "var c = b.cloneNode(true)");
    linear(2000, "var s = ''; for (var i = 0; i < N; i++) s += '<div>a</div>'", "b.innerHTML = s");
}

#[test]
fn the_form_associated_custom_elements_keep_the_insertions_linear() {
    // Each insertion checks the form owner of the elements that came, not of all form-associated custom elements.
    // The elements go into a `div` of the form: a read of a property of a form looks for a control with that name.
    let define = "customElements.define('x-f', class extends HTMLElement { static formAssociated = true; formAssociatedCallback() {} }); var f = document.createElement('div'); b.appendChild(document.createElement('form')).appendChild(f)";
    linear(1500, define, "for (var i = 0; i < N; i++) f.appendChild(document.createElement('x-f'))");
    // A new id checks only the elements with a `form` attribute.
    linear(1500, define, "for (var i = 0; i < N; i++) { var e = document.createElement('x-f'); f.appendChild(e); e.id = 'i' + i; }");
}

#[test]
fn a_checked_radio_button_with_a_form_attribute_keeps_the_changes_of_ids_linear() {
    // A new id, and an element with an id that comes or goes, check only the controls whose `form` attribute names
    // the id. The document has checked radio buttons, and one of them has a `form` attribute.
    let radios = "b.innerHTML = '<form id=f><input type=radio name=g checked></form><input type=radio name=g form=f checked><input type=radio name=h checked>'";
    linear(3000, radios, "for (var i = 0; i < N; i++) { var e = document.createElement('div'); b.appendChild(e); e.id = 'x' + i; }");
    linear(3000, radios, "var t = document.createElement('div'); for (var i = 0; i < N; i++) { var e = t.cloneNode(false); e.id = 'x' + i; b.appendChild(e); }");
    linear(3000, &format!("{radios}; {FILL}"), "while (b.lastChild) b.removeChild(b.lastChild)");
    // Each change of the id `f` gives the button a new form owner. The new elements go between the form and the
    // button and after the button: the rule must not compare the tree positions of the buttons of the group.
    linear(
        3000,
        radios,
        "var f = document.getElementById('f'), r = f.nextSibling; for (var i = 0; i < N; i++) { f.id = i % 2 ? 'f' : 'o'; b.insertBefore(document.createElement('div'), r); b.appendChild(document.createElement('div')); }",
    );
}

#[test]
fn a_tree_with_many_ids_keeps_a_short_list_of_names() {
    // A tree that comes or goes in a document with a `form` attribute gives its ids to the change (`dom::form_names`).
    // The list has a limit, so the walk for the names stops early, and a script cannot make the list of the changes
    // large. The other parts of a removal read each node one more time in such a document; the walk for the names
    // read each node two times.
    let tree = "var box = document.createElement('div'); for (var i = 0; i < N; i++) { var e = document.createElement('i'); e.id = 'x' + i; box.appendChild(e); } b.appendChild(box)";
    let reference = format!("b.innerHTML = '<input form=nope>'; {tree}");
    let n = 8000;
    let (plain, named) = (work(n, tree, "box.remove()"), work(n, &reference, "box.remove()"));
    if !stress() {
        assert!(named < plain + n as u64 * 3 / 2, "the removal of {n} ids: {plain} without a `form` attribute, {named} with one");
    }
    linear(2000, &reference, "for (var i = 0; i < 8; i++) { box.remove(); b.appendChild(box); }");
}

#[test]
fn a_form_with_many_controls_keeps_the_insertions_linear() {
    // Each read of a property of a form (`f.appendChild`) looks for a control with that name or id.
    let form = "var f = b.appendChild(document.createElement('form'))";
    linear(2000, form, "for (var i = 0; i < N; i++) { var e = document.createElement('input'); e.name = 'n' + i; f.appendChild(e); }");
    linear(2000, form, "for (var i = 0; i < N; i++) { var e = document.createElement('input'); e.id = 'n' + i; f.appendChild(e); }");
    // A read of the new control by its name or its id after each insertion.
    linear(2000, form, "for (var i = 0; i < N; i++) { var e = document.createElement('input'); e.name = 'n' + i; f.appendChild(e); if (f['n' + i] !== e) throw new Error('name'); }");
    linear(2000, form, "for (var i = 0; i < N; i++) { var e = document.createElement('input'); e.id = 'n' + i; f.appendChild(e); if (f['n' + i] !== e) throw new Error('id'); }");
    // Many controls have the same name: a removal takes one control out of the table of the names.
    let group = format!("{form}; for (var i = 0; i < N; i++) {{ var e = document.createElement('input'); e.type = 'radio'; e.name = 'r'; f.appendChild(e); }}");
    linear(4000, &group, "while (f.firstChild) f.firstChild.remove()");
    linear(4000, &group, "f.remove()");
    // `form.elements` after a change walks the form, not the document.
    linear(
        2000,
        &format!("{FILL}; {form}"),
        "for (var i = 0; i < N; i++) { var e = f.appendChild(document.createElement('input')); if (f.elements.length !== 1 || f.length !== 1 || f.elements[0] !== e) throw new Error('length'); e.remove(); }",
    );
}

#[test]
fn a_loop_over_a_live_collection_is_linear() {
    linear(3000, &format!("{FILL}; var c = b.children"), "var s = 0; for (var i = 0; i < c.length; i++) s += c[i].nodeType");
    linear(3000, &format!("{FILL}; var c = b.childNodes"), "var s = 0; for (var i = 0; i < c.length; i++) s += c[i].nodeType");
    linear(3000, &format!("{FILL}; var c = document.getElementsByTagName('div')"), "var s = 0; for (var i = 0; i < c.length; i++) s += c[i].nodeType");
    // A change of an attribute in the loop does not make the collection of a tag name walk the tree again.
    linear(3000, &format!("{FILL}; var c = document.getElementsByTagName('div')"), "for (var i = 0; i < c.length; i++) c[i].title = 't'");
    linear(3000, &format!("{FILL}; var c = b.children"), "for (var i = 0; i < c.length; i++) c[i].style.color = 'red'");
    // The first node of a collection after a change of the tree.
    linear(3000, &format!("{FILL}; var c = b.children"), "while (c[0]) c[0].remove()");
    linear(3000, FILL, "var s = 0; for (var e = b.firstChild; e; e = e.nextSibling) s++; for (var e = b.lastChild; e; e = e.previousSibling) s++");
}

#[test]
fn the_index_and_the_state_of_an_option_or_of_a_row_need_no_walk() {
    let options = "b.innerHTML = '<select>' + '<option>a</option>'.repeat(N) + '</select>'; var s = b.firstChild, o = s.options";
    for body in [
        "for (var i = 0; i < N; i++) o[i].selected",
        "for (var i = 0; i < N; i++) if (o[i].index !== i) throw i",
        "for (var i = 0; i < N; i++) s.selectedIndex",
        "for (var i = 0; i < N; i++) { s.selectedIndex = i; if (s.value !== 'a') throw i }",
        "for (var i = 0; i < N; i++) { o[i].selected = true; if (s.selectedIndex !== i) throw i }",
        "for (var i = 0; i < N; i++) if (o[i].selected) s.value",
        "while (s.lastChild) s.lastChild.remove()",
    ] {
        linear(2000, options, body);
    }
    linear(2000, "b.innerHTML = '<select></select>'; var s = b.firstChild", "for (var i = 0; i < N; i++) s.add(new Option('a', i))");
    linear(2000, "b.innerHTML = '<select></select>'; var s = b.firstChild", "for (var i = 0; i < N; i++) { var o = new Option('a', i); o.disabled = true; s.appendChild(o) }");
    let rows = "b.innerHTML = '<table><tbody>' + '<tr><td></td></tr>'.repeat(N) + '</tbody></table>'; var r = b.firstChild.rows";
    linear(2000, rows, "for (var i = 0; i < N; i++) if (r[i].rowIndex !== i || r[i].sectionRowIndex !== i) throw i");
    linear(2000, "b.innerHTML = '<table><tr>' + '<td></td>'.repeat(N) + '</tr></table>'; var c = b.firstChild.rows[0].cells", "for (var i = 0; i < N; i++) if (c[i].cellIndex !== i) throw i");
}

#[test]
fn a_script_can_fill_a_long_list() {
    let n = if stress() { 50 } else { 8000 };
    for body in [
        "for (var i = 0; i < N; i++) s.options[s.options.length] = new Option(i, i)",
        "for (var i = 0; i < N; i++) s.options.add(new Option(i, i))",
        "for (var i = 0; i < N; i++) s.options[i] = new Option(i, i)",
        "for (var i = 0; i < N; i++) t.insertRow(-1).insertCell(-1).textContent = i",
        "for (var i = 0; i < N; i++) t.insertRow(0)",
    ] {
        work(n, "b.innerHTML = '<select></select><table></table>'; var s = b.firstChild, t = b.lastChild", body);
    }
}

#[test]
fn a_search_after_a_change_does_not_walk_the_document() {
    let ids = format!("{FILL}; var f = b.firstChild");
    linear(3000, &ids, "for (var i = 0; i < N; i++) { f.title = 'c' + i; if (document.getElementById('x' + (N - 1)) !== b.lastChild) throw new Error('id'); }");
    linear(
        3000,
        "var t = document.createElement('div')",
        "for (var i = 0; i < N; i++) { var e = t.cloneNode(false); e.id = 'y' + i; b.appendChild(e); if (document.getElementById('y' + i) !== e) throw new Error('id'); }",
    );
    // `querySelector` stops at the first element that matches.
    linear(3000, &ids, "for (var i = 0; i < N; i++) { f.className = 'c' + i; if (b.querySelector('div') !== f) throw new Error('first'); }");
}

#[test]
fn a_read_of_a_name_of_the_window_does_not_walk_the_document() {
    linear(3000, FILL, "for (var i = 0; i < N; i++) { e = window['x' + i]; e.title = 'a'; }");
    linear(3000, FILL, "for (var i = 0; i < N; i++) { e = typeof window['y' + i]; b.appendChild(t0.cloneNode(false)); }");
    // A global variable that no object has, and a method that is behind the names on the prototype chain.
    linear(3000, FILL, "for (var i = 0; i < N; i++) { e = typeof x1; e = typeof nothing; dispatchEvent; b.appendChild(t0.cloneNode(false)); }");
    linear(2000, FILL, "for (var i = 0; i < N; i++) { e = t0.cloneNode(false); e.id = 'two' + (i >> 1); b.appendChild(e); e = window['two' + (i >> 1)]; }");
}

#[test]
fn an_insertion_into_a_deep_tree_does_not_walk_the_ancestors() {
    let clone = "var t = document.createElement('div'); var cur = b";
    linear(3000, clone, "for (var i = 0; i < N; i++) cur = cur.appendChild(t.cloneNode(false))");
    let deep = format!("{clone}; for (var i = 0; i < N; i++) cur = cur.appendChild(t.cloneNode(false))");
    // The number of insertions is the same for the two depths: the two amounts of work are almost the same.
    let body = "for (var i = 0; i < 3000; i++) cur.appendChild(t.cloneNode(false)); if (!cur.isConnected) throw new Error('connected')";
    let (small, large) = (work(if stress() { 50 } else { 2000 }, &deep, body), work(if stress() { 200 } else { 8000 }, &deep, body));
    if !stress() {
        assert!(large < small * 2, "the work of 3000 insertions at the depth 2000: {small}, at the depth 8000: {large}");
    }
}

/// A script that puts a tree into the deepest element again and again reads the ancestors for the check of the
/// DOM Standard. The walk counts as steps, so the step budget ends the task before the walks read many nodes.
/// If the walk does not count, the task reads more than 1000 nodes for each step of the budget.
#[test]
fn the_geometry_of_a_shape_does_not_walk_the_drawing() {
    let fill = "b.innerHTML = '<svg><g>' + '<rect width=3 height=4 />'.repeat(N) + '</g><path id=p /></svg>'; var all = [...document.querySelectorAll('rect')], p = document.getElementById('p'); all[0].getBBox()";
    linear(100, fill, "for (const r of all) { r.getBBox(); r.getCTM(); r.width.baseVal.value; r.getTotalLength() }");
    linear(100, &format!("{fill}; p.setAttribute('d', 'M0 0' + 'L1 1L2 0'.repeat(N))"), "for (var i = 0; i < N; i++) p.getPointAtLength(i)");
}

/// A page with a sticky box reads the boxes of its elements in a loop. The offsets of the sticky boxes come from a
/// walk of the fragment tree (`Core::update_sticky`): the walk runs again only after a change of the layout or of a
/// scroll offset.
#[test]
fn a_read_of_a_box_beside_a_sticky_box_does_not_walk_the_document() {
    // Each element has a line: the walk reads the node of each box with children.
    let fill = "b.innerHTML = '<div style=\"position:sticky;top:0\">s</div>'; for (var i = 0; i < N; i++) { var e = document.createElement('div'); e.id = 'x' + i; e.textContent = 'a'; b.appendChild(e); } b.offsetWidth";
    linear(2000, fill, "for (var i = 0; i < N; i++) document.getElementById('x' + i).getBoundingClientRect()");
    // A scroll of an element between the reads gives a new walk, and the offsets follow it.
    let mut h = harness(
        "<!doctype html><div id=s style='overflow:auto;height:100px'><div style='height:50px'></div>\
         <div id=k style='position:sticky;top:0;height:10px'></div><div style='height:300px'></div></div>",
    );
    let read = "var s = document.getElementById('s'), k = document.getElementById('k'); var a = k.getBoundingClientRect().top;\
                s.scrollTop = 120; var c = k.getBoundingClientRect().top; s.scrollTop = 0";
    assert_eq!(eval(&mut h, &format!("{read}; return [a, c, k.getBoundingClientRect().top]")), "[58,8,58]");
}

#[test]
fn the_step_budget_ends_a_script_that_moves_a_tree_into_a_deep_tree() {
    const BUDGET: u64 = 2_000_000;
    let mut h = page();
    h.page.set_step_budget(BUDGET);
    let nodes = gloria::work::nodes();
    let result = h.page.eval(
        "var t = document.createElement('div'); var cur = document.body;
         for (;;) { var d = t.cloneNode(false); d.appendChild(t.cloneNode(false)); cur.appendChild(d); cur = d; }",
    );
    assert_eq!(result, Err("the task stopped".to_string()));
    let nodes = gloria::work::nodes() - nodes;
    assert!(nodes < BUDGET * 8, "the task read {nodes} nodes with a budget of {BUDGET} steps");
}

/// One change of a class in a page without frames and without form controls. The page walks the tree to find the
/// frames, the controls, and the largest content (`metrics.rs`), and each walk reads each node one time. The paint also
/// reads the nodes of the boxes.
#[test]
fn a_change_of_a_class_reads_each_node_a_few_times() {
    const N: u64 = 2000;
    let mut h = harness("<!doctype html><style>.k { color: red }</style><body></body>");
    h.page.eval(&format!("document.body.innerHTML = '<p>text</p>'.repeat({N}); 0")).unwrap();
    h.settle();
    h.page.eval("var p = document.querySelectorAll('p')[1000]; 0").unwrap();
    h.settle();
    let nodes = gloria::work::nodes();
    h.page.eval("p.className = 'k'; 0").unwrap();
    h.settle();
    let nodes = gloria::work::nodes() - nodes;
    // A paragraph and its text are two nodes.
    assert!(nodes < 2 * N * 6, "the change read {nodes} nodes of {}", 2 * N);
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn a_live_collection_follows_each_change() {
    let mut h = harness("<!doctype html><body><p id=a class=k>a</p><p id=b>b</p><div id=d><p id=c>c</p></div></body>");
    assert_eq!(
        eval(
            &mut h,
            "const body = document.body, d = document.getElementById('d');
             const ps = document.getElementsByTagName('p'), kids = body.children, nodes = d.childNodes;
             const ks = document.getElementsByClassName('k'), named = document.getElementsByName('n'), links = document.links;
             const out = [];
             const state = () => out.push([ps.length, kids.length, nodes.length, ks.length, named.length, links.length, ps[0] && ps[0].id, ps[ps.length - 1] && ps[ps.length - 1].id]);
             state();
             // A read of one index, then a change, then a read of a larger index.
             const first = ps[0]; d.appendChild(document.createElement('p')).id = 'e'; out.push([first.id, ps[3].id, ps[4]]);
             state();
             body.insertBefore(document.createElement('p'), body.firstChild).id = 'z'; out.push([ps[0].id, kids[0].id]);
             state();
             document.getElementById('b').className = 'k x'; out.push(ks[1].id);
             document.getElementById('a').className = ''; out.push([ks.length, ks[0].id]);
             document.getElementById('c').setAttribute('name', 'n'); out.push([named.length, named[0].id]);
             const a = body.appendChild(document.createElement('a')); out.push(links.length); a.href = '/x'; out.push([links.length, links[0] === a]);
             d.remove(); state();
             out.push([nodes.length, nodes[0].id]);
             d.textContent = ''; out.push([nodes.length, nodes[0]]);
             body.replaceChildren(); state();
             return out;"
        ),
        r#"[[3,3,1,1,0,0,"a","c"],["a","e",null],[4,3,2,1,0,0,"a","e"],["z","z"],[5,4,2,1,0,0,"z","e"],"b",[1,"b"],[1,"c"],0,[1,true],[3,4,2,1,0,1,"z","b"],[2,"c"],[0,null],[0,0,0,0,0,0,null,null]]"#
    );
}

#[test]
fn get_element_by_id_follows_the_tree_and_the_attribute() {
    let mut h = harness("<!doctype html><body><p id=a>1</p><div id=d><p id=a>2</p><span id=s></span></div></body>");
    assert_eq!(
        eval(
            &mut h,
            "const id = (x) => { const e = document.getElementById(x); return e && e.textContent; };
             const out = [id('a'), id('s'), id('none')];
             const first = document.body.firstChild, d = document.getElementById('d'), s = document.getElementById('s');
             first.remove(); out.push(id('a'));                 // The second element with the id is the first one now.
             document.body.appendChild(first); out.push(id('a'));  // The tree order decides, not the order of the insertions.
             d.remove(); out.push(id('a'), id('s'), id('d'));    // The tree that went has no element of the document.
             s.id = 't'; document.body.appendChild(d); out.push(id('s'), id('t') === '', id('d') !== null);
             s.removeAttribute('id'); out.push(id('t'));
             s.setAttribute('id', 'u'); out.push(id('u') === '');
             // An element that is not in the document is not found; a fragment searches its own tree.
             const f = document.createDocumentFragment(), p = document.createElement('p'); p.id = 'f'; p.textContent = 'f'; f.appendChild(p);
             out.push(id('f'), f.getElementById('f').textContent);
             document.body.appendChild(f); out.push(id('f'), f.getElementById('f'));
             // Another document has its own table.
             const other = document.implementation.createHTMLDocument('');
             other.body.appendChild(p); out.push(id('f'), other.getElementById('f').textContent, other.getElementById('a'));
             document.body.appendChild(other.body.firstChild); out.push(id('f'), other.getElementById('f'));
             // An element of a shadow tree is not an element of the document.
             const host = document.body.appendChild(document.createElement('div')), root = host.attachShadow({ mode: 'open' });
             root.innerHTML = '<i id=sh>sh</i>'; out.push(id('sh'), root.getElementById('sh').textContent);
             // A tree that comes with ids below its root.
             const box = document.createElement('div'); box.innerHTML = '<b id=deep><i id=deeper>x</i></b>';
             out.push(id('deeper')); document.body.appendChild(box); out.push(id('deep'), id('deeper'));
             document.body.innerHTML = ''; out.push(id('deep'), id('a'), id('u'));
             return out;"
        ),
        r#"["1","","null","2","2","1",null,null,null,true,true,null,true,null,"f","f",null,null,"f",null,"f",null,null,"sh",null,"x","x",null,null,null]"#
            .replace("\"null\"", "null")
    );
}

#[test]
fn a_named_property_of_the_document_follows_the_tree() {
    let mut h = harness("<!doctype html><body><p id=p></p></body>");
    assert_eq!(
        eval(
            &mut h,
            "const out = [typeof document.login];
             const form = document.createElement('form'); form.setAttribute('name', 'login');
             out.push(typeof document.login);                         // The form is not in the document.
             const box = document.createElement('div'); box.appendChild(form);
             document.body.appendChild(box); out.push(document.login === form);   // The form came below another node.
             form.setAttribute('name', 'other'); out.push(typeof document.login, document.other === form);
             form.removeAttribute('name'); out.push(typeof document.other);
             form.setAttribute('name', 'login'); box.remove(); out.push(typeof document.login);
             document.body.appendChild(box); out.push(document.login === form);
             const img = document.body.appendChild(document.createElement('img')); img.setAttribute('name', 'pic'); out.push(document.pic === img);
             document.body.innerHTML = '<img name=late>'; out.push(typeof document.login, typeof document.pic, document.late === document.body.firstChild);
             out.push(typeof document.createElement);
             return out;"
        ),
        r#"["undefined","undefined",true,"undefined",true,"undefined","undefined",true,true,"undefined","undefined",true,"function"]"#
    );
}

/// The named properties of a form and `form.elements` read the tables of the names, of the ids, and of the `form`
/// attributes of the document. After random changes of a tree with forms and controls, they must give the same
/// answers as a walk of the tree.
#[test]
fn a_named_property_of_a_form_follows_the_tree() {
    let mut h = harness("<!doctype html><body></body>");
    h.page
        .eval(
            "var seed = 7;
             var rnd = (n) => { seed = (seed * 48271) % 2147483647; return seed % n; };
             var names = ['a', 'b', 'f1', 'f2'];
             var tags = ['form', 'input', 'div', 'button', 'img', 'fieldset', 'output', 'select', 'textarea', 'object', 'form'];
             var listed = ['BUTTON', 'FIELDSET', 'INPUT', 'OBJECT', 'OUTPUT', 'SELECT', 'TEXTAREA'];
             var outside = document.createElement('div');
             var roots = [document.body, outside];
             var all = (root) => [root].concat(Array.from(root.querySelectorAll('*')));
             // The reference: a walk of the tree of the form in tree order, with the form owner of each element. The
             // `form` attribute applies only to a connected element.
             var owner = (e) => {
                 var id = e.getAttribute('form');
                 if (id !== null && e.isConnected) { var t = document.getElementById(id); return t && t.tagName === 'FORM' ? t : null; }
                 for (var p = e.parentElement; p; p = p.parentElement) if (p.tagName === 'FORM') return p;
                 return null;
             };
             var owned = (f, root) => Array.from((root === outside ? outside : document).querySelectorAll('*')).filter((e) => listed.includes(e.tagName) && owner(e) === f);
             var check = (step) => {
                 roots.forEach((root) => all(root).filter((e) => e.tagName === 'FORM').forEach((f) => {
                     var list = owned(f, root);
                     names.forEach((n) => {
                         // An image button is not in the list, and two elements with one name give a `RadioNodeList`.
                         var found = list.filter((e) => !(e.tagName === 'INPUT' && e.type === 'image') && (e.getAttribute('name') === n || e.id === n));
                         // An image gives its name only if no control has it.
                         var near = (e) => { for (var p = e.parentElement; p; p = p.parentElement) if (p.tagName === 'FORM') return p; };
                         var images = Array.from(f.querySelectorAll('img')).filter((e) => near(e) === f && (e.getAttribute('name') === n || e.id === n));
                         var want = found[0] ?? images[0], got = f[n];
                         if (found.length > 1 && got instanceof RadioNodeList && got === f.elements[n] && got.length === found.length && found.every((e, i) => got[i] === e)) return;
                         if (got !== want) throw new Error(step + ': the name ' + n + ' of a form gives ' + f[n] + ', not ' + want);
                     });
                     var elements = list.filter((e) => !(e.tagName === 'INPUT' && e.type === 'image'));
                     if (f.elements.length !== elements.length || elements.some((e, i) => f.elements[i] !== e))
                         throw new Error(step + ': form.elements has ' + f.elements.length + ' elements, not ' + elements.length);
                 }));
             };
             var change = (step) => {
                 var root = roots[rnd(2)], nodes = all(root), e = nodes[rnd(nodes.length)];
                 switch (rnd(8)) {
                 case 0: case 1: if (nodes.length < 40) e.appendChild(document.createElement(tags[rnd(tags.length)])); break;
                 case 2: if (e !== root) roots[rnd(2)].appendChild(e); break;
                 case 3: if (e !== root) e.remove(); break;
                 case 4: if (rnd(3)) e.setAttribute('name', names[rnd(names.length)]); else e.removeAttribute('name'); break;
                 case 5: if (rnd(3)) e.id = names[rnd(names.length)]; else e.removeAttribute('id'); break;
                 case 6: if (rnd(3)) e.setAttribute('form', names[rnd(names.length)]); else e.removeAttribute('form'); break;
                 case 7: if (e.tagName === 'INPUT') e.type = rnd(2) ? 'image' : 'text'; break;
                 }
                 check(step);
             };
             0",
        )
        .unwrap();
    for round in 0..20 {
        h.page.eval(&format!("for (var i = 0; i < 50; i++) change({round} * 50 + i); 0")).unwrap_or_else(|e| panic!("{e}"));
        h.page.check_incremental().unwrap_or_else(|e| panic!("round {round}: {e}"));
    }
}
