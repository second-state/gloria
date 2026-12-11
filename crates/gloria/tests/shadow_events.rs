//! Shadow trees, item 5: the path of an event, the target that each tree sees, and the focus.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A light tree `body > section#sec > div#host > b#light`, and in the host an open shadow tree
/// `div#wrap > (slot#slot, div#inner > button#btn)`. `div#inner` has a closed shadow tree `p#deep > slot`.
/// `listen(type)` writes to `log` one line for each node of the path that gets the event.
const PAGE: &str = "<body><section id=sec><div id=host><b id=light>light</b></div></section><input id=other>
    <script>
      const host = document.getElementById('host'), light = document.getElementById('light');
      const root = host.attachShadow({ mode: 'open' });
      root.innerHTML = '<div id=wrap><slot id=slot></slot><div id=inner><button id=btn>b</button></div></div>';
      const inner = root.getElementById('inner'), btn = root.getElementById('btn');
      const closed = inner.attachShadow({ mode: 'closed' });
      closed.innerHTML = '<p id=deep><slot></slot></p>';
      const deep = closed.firstChild;
      const name = (n) => n === window ? 'window' : n === document ? 'document' : n === root ? 'root' : n === closed ? 'closed' : n === null ? 'null' : n.id || n.localName;
      const nodes = [window, document, document.body, document.getElementById('sec'), host, root, root.getElementById('wrap'), root.getElementById('slot'), inner, closed, deep, deep.firstChild, btn, light];
      window.log = [];
      const listen = (type, extra) => {
        for (const n of nodes) {
          n.addEventListener(type, (e) => log.push(name(n) + ':' + name(e.target) + ':' + e.eventPhase + (extra ? ':' + extra(e) : '')));
        }
      };
      const path = (e) => e.composedPath().map(name).join('>');
    </script>";

#[test]
fn a_composed_event_goes_through_the_slots_and_the_hosts() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "listen('ping');
         const e = new Event('ping', { bubbles: true, composed: true });
         btn.dispatchEvent(e);
         return [log.splice(0), name(e.target), e.composedPath().length, e.eventPhase, e.currentTarget];",
    );
    // The button is in the slot of the closed tree: the path goes through that tree. The listeners of the closed
    // tree and of the open tree see the button, and the listeners of the document see the host.
    assert_eq!(
        out,
        r#"[["btn:btn:2","slot:btn:3","deep:btn:3","closed:btn:3","inner:btn:3","wrap:btn:3","root:btn:3","host:host:2","sec:host:3","body:host:3","document:host:3","window:host:3"],"host",0,0,null]"#
    );
    let out = eval(
        &mut h,
        "light.dispatchEvent(new Event('ping', { bubbles: true, composed: true })); const a = log.splice(0);
         light.dispatchEvent(new Event('ping', { bubbles: true })); const b = log.splice(0);
         light.dispatchEvent(new Event('ping', { composed: true })); const c = log.splice(0);
         return [a, b, c];",
    );
    // A node of the light tree: its listeners and the listeners of the shadow tree of its slot see the same target.
    assert_eq!(
        out,
        r#"[["light:light:2","slot:light:3","wrap:light:3","root:light:3","host:light:3","sec:light:3","body:light:3","document:light:3","window:light:3"],["light:light:2","slot:light:3","wrap:light:3","root:light:3","host:light:3","sec:light:3","body:light:3","document:light:3","window:light:3"],["light:light:2"]]"#
    );
}

#[test]
fn an_event_that_is_not_composed_stays_in_its_tree() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "listen('ping');
         const e = new Event('ping', { bubbles: true });
         btn.dispatchEvent(e); const a = log.splice(0);
         const after = [name(e.target), e.composed];
         deep.dispatchEvent(new Event('ping', { bubbles: true })); const b = log.splice(0);
         // An event that does not bubble runs at each host as at a target.
         btn.dispatchEvent(new Event('ping', { composed: true })); const c = log.splice(0);
         return [a, after, b, c];",
    );
    assert_eq!(
        out,
        r#"[["btn:btn:2","slot:btn:3","deep:btn:3","closed:btn:3","inner:btn:3","wrap:btn:3","root:btn:3"],["null",false],["deep:deep:2","closed:deep:3"],["btn:btn:2","host:host:2"]]"#
    );
}

#[test]
fn capture_listeners_run_from_the_window_to_the_target() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "for (const n of [window, host, root, inner, btn]) {
           n.addEventListener('ping', (e) => log.push('capture ' + name(n) + ':' + name(e.target) + ':' + e.eventPhase), true);
           n.addEventListener('ping', (e) => log.push('bubble ' + name(n) + ':' + name(e.target) + ':' + e.eventPhase));
         }
         btn.dispatchEvent(new Event('ping', { bubbles: true, composed: true }));
         const all = log.splice(0);
         root.addEventListener('ping', (e) => e.stopPropagation());
         btn.dispatchEvent(new Event('ping', { bubbles: true, composed: true }));
         return [all, log.splice(0)];",
    );
    assert_eq!(
        out,
        r#"[["capture window:host:1","capture host:host:2","capture root:btn:1","capture inner:btn:1","capture btn:btn:2","bubble btn:btn:2","bubble inner:btn:3","bubble root:btn:3","bubble host:host:2","bubble window:host:3"],["capture window:host:1","capture host:host:2","capture root:btn:1","capture inner:btn:1","capture btn:btn:2","bubble btn:btn:2","bubble inner:btn:3","bubble root:btn:3"]]"#
    );
}

#[test]
fn composed_path_hides_the_nodes_of_closed_trees() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const seen = {};
         for (const n of [btn, deep, closed, inner, root, host, document]) n.addEventListener('ping', (e) => { seen[name(n)] = path(e); });
         btn.dispatchEvent(new Event('ping', { bubbles: true, composed: true }));
         const fromButton = { ...seen };
         for (const k of Object.keys(seen)) delete seen[k];
         deep.dispatchEvent(new Event('ping', { bubbles: true, composed: true }));
         return [fromButton, seen];",
    );
    // A listener outside of the closed tree does not see its nodes. A listener in the closed tree sees all.
    let outside = "btn>inner>wrap>root>host>sec>body>html>document>window";
    let inside = "btn>slot>deep>closed>inner>wrap>root>host>sec>body>html>document>window";
    let from_deep_outside = "inner>wrap>root>host>sec>body>html>document>window";
    let from_deep_inside = "deep>closed>inner>wrap>root>host>sec>body>html>document>window";
    assert_eq!(
        out,
        format!(
            r#"[{{"btn":"{outside}","deep":"{inside}","closed":"{inside}","inner":"{outside}","root":"{outside}","host":"{outside}","document":"{outside}"}},{{"deep":"{from_deep_inside}","closed":"{from_deep_inside}","inner":"{from_deep_outside}","root":"{from_deep_outside}","host":"{from_deep_outside}","document":"{from_deep_outside}"}}]"#
        )
    );
}

#[test]
fn related_target_is_the_node_that_the_listener_can_see() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const rel = (e) => name(e.relatedTarget);
         listen('mouseover', rel);
         const fire = (target, relatedTarget) => {
           const e = new MouseEvent('mouseover', { bubbles: true, composed: true, relatedTarget });
           target.dispatchEvent(e);
           return [log.splice(0).join(' '), name(e.relatedTarget)];
         };
         return [
           fire(btn, document.getElementById('other')), fire(document.getElementById('other'), btn),
           fire(btn, root.getElementById('wrap')), fire(btn, deep), fire(host, btn), fire(light, btn),
         ];",
    );
    assert_eq!(
        out,
        r#"[["btn:btn:2:other slot:btn:3:other deep:btn:3:other closed:btn:3:other inner:btn:3:other wrap:btn:3:other root:btn:3:other host:host:2:other sec:host:3:other body:host:3:other document:host:3:other window:host:3:other","other"],["body:other:3:host document:other:3:host window:other:3:host","host"],["btn:btn:2:wrap slot:btn:3:wrap deep:btn:3:wrap closed:btn:3:wrap inner:btn:3:wrap wrap:btn:3:wrap root:btn:3:wrap","null"],["btn:btn:2:inner slot:btn:3:deep deep:btn:3:deep closed:btn:3:deep inner:btn:3:inner wrap:btn:3:inner root:btn:3:inner","null"],["","btn"],["light:light:2:host slot:light:3:btn wrap:light:3:btn root:light:3:btn host:light:3:host sec:light:3:host body:light:3:host document:light:3:host window:light:3:host","host"]]"#
    );
}

#[test]
fn a_click_of_the_user_reaches_the_document_with_the_host_as_the_target() {
    let mut h = harness(PAGE);
    eval(
        &mut h,
        "const info = (e) => e.composed + ':' + e.isTrusted;
         listen('click', info); listen('mousedown', info); listen('change'); listen('input');
         root.getElementById('wrap').insertAdjacentHTML('beforeend', '<input id=field>');
         window.field = root.getElementById('field'); field.addEventListener('input', (e) => log.push('input ' + e.composed)); field.addEventListener('change', (e) => log.push('change ' + e.composed));
         document.addEventListener('input', (e) => log.push('document input ' + name(e.target)));
         document.addEventListener('change', (e) => log.push('document change'));
         window.box = (el) => { const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; };
         return 0;",
    );
    h.settle();
    let at: Vec<f32> = eval(&mut h, "return box(btn);").trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect();
    assert_eq!(eval(&mut h, &format!("return [name(document.elementFromPoint({}, {})), name(root.elementFromPoint({}, {}))];", at[0], at[1], at[0], at[1])), r#"["host","btn"]"#);
    h.click(at[0], at[1]);
    let out = eval(&mut h, "return [log.filter((l) => l.includes(':click') || l.startsWith('btn') || l.startsWith('document')).join(' '), name(document.activeElement), name(root.activeElement), log.splice(0).length > 0];");
    assert!(out.contains("btn:btn:2:true:true"), "{out}");
    assert!(out.contains("document:host:3:true:true"), "{out}");
    assert!(out.ends_with(r#""host","btn",true]"#), "{out}");
    // The text that the user types: `input` is composed, and `change` is not.
    let at: Vec<f32> = eval(&mut h, "return box(field);").trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect();
    h.click(at[0], at[1]);
    eval(&mut h, "log.splice(0); return 0;");
    h.text("ab");
    h.key("Tab");
    let out = eval(&mut h, "return [log.filter((l) => l.includes('input') || l.includes('change')), field.value];");
    assert_eq!(out, r#"[["input true","document input host","change false"],"ab"]"#);
}

#[test]
fn the_focus_is_the_host_for_the_document() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const rel = (e) => name(e.relatedTarget);
         for (const t of ['focus', 'blur', 'focusin', 'focusout']) {
           for (const n of [document, host, root, btn]) n.addEventListener(t, (e) => log.push(t + ' ' + name(n) + ':' + name(e.target) + ':' + rel(e) + ':' + e.composed), true);
         }
         const other = document.getElementById('other');
         other.focus(); log.splice(0);
         btn.focus();
         const into = log.splice(0);
         const active = [name(document.activeElement), name(root.activeElement), name(closed.activeElement), host.matches(':focus'), btn.matches(':focus'), host.matches(':focus-within'), document.getElementById('sec').matches(':focus-within'), inner.matches(':focus')];
         other.focus();
         const out = log.splice(0);
         return [into, active, out, name(document.activeElement), root.activeElement, host.matches(':focus')];",
    );
    assert_eq!(
        out,
        r#"[["blur document:other:host:true","focusout document:other:host:true","focus document:host:other:true","focus host:host:other:true","focus root:btn:other:true","focus btn:btn:other:true","focusin document:host:other:true","focusin host:host:other:true","focusin root:btn:other:true","focusin btn:btn:other:true"],["host","btn","null",true,true,true,true,false],["blur document:host:other:true","blur host:host:other:true","blur root:btn:other:true","blur btn:btn:other:true","focusout document:host:other:true","focusout host:host:other:true","focusout root:btn:other:true","focusout btn:btn:other:true","focus document:other:host:true","focusin document:other:host:true"],"other",null,false]"#
    );
}

#[test]
fn delegates_focus_gives_the_focus_to_the_first_element_of_the_shadow_tree() {
    let mut h = harness(
        "<body><div id=plain></div><div id=host></div><input id=after>
         <script>
           const host = document.getElementById('host');
           const root = host.attachShadow({ mode: 'open', delegatesFocus: true });
           root.innerHTML = '<p id=text>some text</p><input id=first><input id=second autofocus>';
           document.getElementById('plain').attachShadow({ mode: 'open' }).innerHTML = '<input id=in>';
         </script>",
    );
    let out = eval(
        &mut h,
        "const log = [];
         host.focus(); log.push(root.activeElement.id, document.activeElement.id, host.matches(':focus'));
         root.getElementById('first').focus(); host.focus(); log.push(root.activeElement.id);
         document.getElementById('plain').focus(); log.push(document.activeElement.id);
         const r = root.getElementById('text').getBoundingClientRect();
         return [log, r.left + 2, r.top + 2];",
    );
    assert!(out.starts_with(r#"[["second","host",true,"first","host"],"#), "{out}");
    // A click on text of the shadow tree gives the focus to the first element that can have it.
    eval(&mut h, "document.getElementById('after').focus(); return 0;");
    let at: Vec<f32> = out.rsplit("],").next().unwrap().trim_end_matches(']').split(',').map(|v| v.parse().unwrap()).collect();
    h.click(at[0], at[1]);
    assert_eq!(eval(&mut h, "return [document.activeElement.id, root.activeElement && root.activeElement.id];"), r#"["host","second"]"#);
    // The Tab key visits the elements of the shadow trees in the order of the flat tree.
    eval(&mut h, "document.activeElement.blur(); root.activeElement && root.activeElement.blur(); return 0;");
    let mut order = Vec::new();
    for _ in 0..5 {
        h.key("Tab");
        order.push(eval(&mut h, "const a = document.activeElement, r = a.shadowRoot; return a.id + '/' + (r && r.activeElement ? r.activeElement.id : '');"));
    }
    assert_eq!(order.join(" "), r#""plain/in" "host/first" "host/second" "after/" "plain/in""#);
}
