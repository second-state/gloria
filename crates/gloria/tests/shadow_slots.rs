//! Shadow trees, item 2: slots, the assigned nodes, `slotchange`, and the flat tree in the layout.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A host with the id `host` and a shadow tree with two named slots and a default slot.
const HOST: &str = "<body><div id=host><b id=b slot=title>T</b>text<i id=i>I</i><u id=u slot=none>U</u><em id=e slot=foot>F</em></div>
    <script>
      const host = document.getElementById('host');
      const root = host.attachShadow({ mode: 'open' });
      root.innerHTML = '<header><slot id=st name=title>no title</slot></header><slot id=sd><p id=fb>fallback</p></slot><footer><slot id=sf name=foot></slot></footer>';
      const $ = (id) => root.getElementById(id) || document.getElementById(id);
      const names = (list) => list.map((n) => n.id || n.nodeName).join(',');
    </script>";

#[test]
fn nodes_go_to_the_slot_with_their_name() {
    let mut h = harness(HOST);
    let out = eval(
        &mut h,
        "return [
           names($('st').assignedNodes()), names($('sd').assignedNodes()), names($('sf').assignedNodes()),
           names($('sd').assignedElements()), $('b').assignedSlot === $('st'), $('i').assignedSlot === $('sd'),
           host.childNodes[1].assignedSlot === $('sd'), $('u').assignedSlot, $('fb').assignedSlot,
           $('st').name, $('sd').name, $('st') instanceof HTMLSlotElement, document.createElement('slot').assignedNodes().length,
         ];",
    );
    assert_eq!(out, r##"["b","#text,i","e","i",true,true,true,null,null,"title","",true,0]"##);
}

#[test]
fn a_change_of_a_name_or_of_a_child_assigns_again() {
    let mut h = harness(HOST);
    let out = eval(
        &mut h,
        "const log = [];
         const st = $('st'), sd = $('sd'), sf = $('sf');
         const state = () => [names(st.assignedNodes()), names(sd.assignedNodes()), names(sf.assignedNodes())].join('|');
         $('u').slot = 'title'; log.push(state());
         $('b').removeAttribute('slot'); log.push(state());
         $('sf').name = 'none'; log.push(state());
         $('e').remove(); $('i').remove(); log.push(state());
         $('st').remove(); log.push(state());
         const second = document.createElement('slot'); second.id = 's2';
         root.insertBefore(second, root.firstChild); log.push(state() + '/' + names(second.assignedNodes()));
         host.textContent = ''; log.push(names(second.assignedNodes()) + '/' + names(second.assignedNodes({ flatten: true })));
         return log;",
    );
    assert_eq!(
        out,
        r##"["b,u|#text,i|e","u|b,#text,i|e","u|b,#text,i|","u|b,#text|","|b,#text|","||/b,#text","/"]"##
    );
}

#[test]
fn assigned_nodes_with_flatten_gives_the_fallback_and_the_nodes_of_inner_slots() {
    let mut h = harness(
        "<body><div id=outer><span id=a>A</span><span id=named slot=n>N</span></div>
         <script>
           const outer = document.getElementById('outer');
           const r1 = outer.attachShadow({ mode: 'open' });
           r1.innerHTML = '<div id=inner><slot id=pass></slot><slot id=empty name=zzz slot=x><q id=fb1>f</q></slot></div>';
           const inner = r1.getElementById('inner');
           const r2 = inner.attachShadow({ mode: 'open' });
           r2.innerHTML = '<slot id=last></slot><slot id=x name=x><q id=fb2>g</q></slot>';
           window.names = (list) => list.map((n) => n.id || n.nodeName).join(',');
         </script>",
    );
    let out = eval(
        &mut h,
        "const last = r2.getElementById('last'), x = r2.getElementById('x'), pass = r1.getElementById('pass');
         return [
           names(last.assignedNodes()), names(last.assignedNodes({ flatten: true })), names(last.assignedElements({ flatten: true })),
           names(x.assignedNodes()), names(x.assignedNodes({ flatten: true })), names(pass.assignedNodes({ flatten: true })),
           names(r1.getElementById('empty').assignedNodes({ flatten: true })),
           document.getElementById('a').assignedSlot === pass, pass.assignedSlot === last,
         ];",
    );
    assert_eq!(out, r#"["pass","a","a","empty","fb1","a","fb1",true,true]"#);
}

#[test]
fn slotchange_runs_for_each_slot_that_changed() {
    let mut h = harness(HOST);
    let out = eval(
        &mut h,
        "window.log = [];
         root.addEventListener('slotchange', (e) => log.push(e.target.id + ':' + e.bubbles + ':' + e.composed));
         host.addEventListener('slotchange', () => log.push('host'));
         $('b').slot = 'foot'; $('b').slot = 'title'; $('i').remove();
         return log.length;",
    );
    assert_eq!(out, "0", "the events run in a microtask, not in the call");
    h.settle();
    assert_eq!(eval(&mut h, "return log.splice(0).sort();"), r#"["sd:true:false","sf:true:false","st:true:false"]"#);
    eval(&mut h, "const u = document.createElement('u'); u.slot = 'none'; host.appendChild(u); return 0;");
    h.settle();
    assert_eq!(eval(&mut h, "return log;"), "[]", "a node without a slot changes no slot");
}

#[test]
fn slot_assign_sets_the_nodes_of_a_manual_slot() {
    let mut h = harness(
        "<body><div id=host><b id=b slot=s>B</b><i id=i>I</i>text</div>
         <script>
           const host = document.getElementById('host');
           const root = host.attachShadow({ mode: 'open', slotAssignment: 'manual' });
           root.innerHTML = '<slot id=one name=s></slot>|<slot id=two></slot>';
           window.names = (list) => list.map((n) => n.id || n.nodeName).join(',');
         </script>",
    );
    let out = eval(
        &mut h,
        "const one = root.getElementById('one'), two = root.getElementById('two'), b = document.getElementById('b'), i = document.getElementById('i');
         const log = [names(one.assignedNodes()) + '/' + names(two.assignedNodes())];
         one.assign(i, host.lastChild);
         log.push(names(one.assignedNodes()) + '/' + names(two.assignedNodes()), i.assignedSlot === one, b.assignedSlot);
         two.assign(i, b);
         log.push(names(one.assignedNodes()) + '/' + names(two.assignedNodes()));
         two.assign();
         log.push(names(one.assignedNodes()) + '/' + names(two.assignedNodes()));
         let error = 'no error';
         try { one.assign(document); } catch (e) { error = e.name; }
         log.push(error, host.innerText);
         return log;",
    );
    assert_eq!(out, r##"["/","i,#text/",true,null,"#text/i,b","#text/","TypeError","text"]"##);
}

#[test]
fn the_layout_uses_the_flat_tree() {
    let mut h = harness(HOST);
    let out = eval(
        &mut h,
        "const top = (el) => Math.round(el.getBoundingClientRect().top);
         const shown = (el) => el.getBoundingClientRect().height > 0;
         return [
           top($('b')) < top($('i')), top($('i')) < top($('e')), shown($('u')), shown($('fb')), shown($('b')),
           host.innerText, getComputedStyle($('st')).display, getComputedStyle($('u')).display,
           document.elementFromPoint(10, top($('b')) + 3) === $('b'), root.elementFromPoint(10, top($('b')) + 3) === $('b'),
         ];",
    );
    assert_eq!(out, r#"[true,true,false,false,true,"T\ntextI\nF","contents","",true,true]"#);
    // The fallback content shows when the slot has no nodes. It is text of the shadow tree: `innerText` of the
    // host does not have it, and the child without a slot (`u`) has no box.
    let out = eval(
        &mut h,
        "$('i').remove(); host.childNodes[1].remove();
         const fb = $('fb').getBoundingClientRect();
         return [fb.height > 0, host.innerText, document.elementFromPoint(10, fb.top + 3) === host, root.elementFromPoint(10, fb.top + 3) === $('fb')];",
    );
    assert_eq!(out, r#"[true,"T\nF",true,true]"#);
    h.page.check_incremental().unwrap();
}
