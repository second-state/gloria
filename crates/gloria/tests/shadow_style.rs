//! Shadow trees, item 4: the scope of style sheets, `:host`, `::slotted()`, `::part()`, and the inheritance.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The function `css(el, property)` and the function `$` that finds an id in the document and in the shadow tree `root`.
const TOOLS: &str = "const css = (el, p, pseudo) => getComputedStyle(el, pseudo).getPropertyValue(p);
    const $ = (id) => (typeof root !== 'undefined' && root.getElementById(id)) || document.getElementById(id);";

#[test]
fn a_style_sheet_matches_only_the_elements_of_its_tree() {
    let mut h = harness(&format!(
        "<style>p {{ color: rgb(255, 0, 0); margin-left: 7px; }} .x {{ text-align: center; }} #host {{ font-style: italic; --gap: 4px; color: rgb(0, 0, 9); }}</style>
         <body><div id=host><p id=light class=x>light</p></div><p id=doc class=y>doc</p>
         <script>{TOOLS}
           const root = document.getElementById('host').attachShadow({{ mode: 'open' }});
           root.innerHTML = '<style>.y, .x {{ background-color: rgb(0, 128, 0); }} p {{ padding-left: var(--gap); }} #doc {{ opacity: 0.5; }}</style><p id=inner class=\"x y\">inner</p><slot></slot>';
         </script>"
    ));
    let out = eval(
        &mut h,
        "return [
           css($('inner'), 'color'), css($('inner'), 'margin-left'), css($('inner'), 'text-align'), css($('inner'), 'background-color'),
           css($('inner'), 'font-style'), css($('inner'), 'padding-left'), css($('inner'), '--gap'),
           css($('light'), 'color'), css($('light'), 'background-color'), css($('light'), 'padding-left'), css($('light'), 'text-align'),
           css($('doc'), 'background-color'), css($('doc'), 'opacity'),
         ];",
    );
    assert_eq!(
        out,
        r#"["rgb(0, 0, 9)","0px","start","rgb(0, 128, 0)","italic","4px","4px","rgb(255, 0, 0)","rgba(0, 0, 0, 0)","0px","center","rgba(0, 0, 0, 0)","1"]"#
    );
    h.page.check_incremental().unwrap();
}

#[test]
fn host_selectors_match_the_host() {
    let mut h = harness(&format!(
        "<style>#a {{ border-top-width: 3px; border-top-style: solid; }} :host {{ opacity: 0.1; }} .dark :host {{ opacity: 0.2; }}</style>
         <body><section class=dark><div id=a class='big on'></div></section><div id=b></div>
         <script>{TOOLS}
           const sheet = '<style>:host {{ display: block; margin-top: 5px; border-top-width: 9px; color: rgb(1, 1, 1); }}' +
             ':host(.big) {{ padding-top: 6px; }} :host(.small) {{ padding-top: 1px; }} :host(.big.on) span {{ letter-spacing: 2px; }}' +
             ':host-context(.dark) {{ margin-bottom: 8px; }} :host-context(.dark) span {{ word-spacing: 3px; }}' +
             'div:host, :host span:host {{ margin-left: 99px; }} :host(.big)::before {{ content: \"HOSTBEFORE\"; }} div:host::before {{ content: \"WRONG\"; }}' +
             ':host(:hover) {{ outline-width: 4px; }} :host {{ outline-style: solid; }}</style><span id=s>s</span>';
           for (const id of ['a', 'b']) document.getElementById(id).attachShadow({{ mode: 'open' }}).innerHTML = sheet;
           const span = (id) => document.getElementById(id).shadowRoot.firstElementChild.nextSibling;
         </script>"
    ));
    let out = eval(
        &mut h,
        "const a = $('a'), b = $('b');
         return [
           css(a, 'margin-top'), css(a, 'border-top-width'), css(a, 'padding-top'), css(a, 'margin-bottom'), css(a, 'margin-left'), css(a, 'opacity'),
           css(span('a'), 'letter-spacing'), css(span('a'), 'word-spacing'), css(span('a'), 'color'),
           css(b, 'margin-top'), css(b, 'padding-top'), css(b, 'margin-bottom'), css(span('b'), 'letter-spacing'), css(span('b'), 'word-spacing'),
           css(b, 'display'), css(span('b'), 'margin-left'),
         ];",
    );
    // A rule of the document wins over a rule with `:host`, whatever the specificity is.
    assert_eq!(
        out,
        r#"["5px","3px","6px","8px","0px","1","2px","3px","rgb(1, 1, 1)","5px","0px","0px","normal","0px","block","0px"]"#
    );
    let texts = h.texts().join("|");
    assert!(texts.contains("HOSTBEFORE") && !texts.contains("WRONG"), "{texts}");
    let out = eval(
        &mut h,
        "const a = $('a');
         a.classList.remove('on'); const off = css(span('a'), 'letter-spacing');
         a.className = 'small'; const small = css(a, 'padding-top');
         a.parentNode.className = ''; const light = [css(a, 'margin-bottom'), css(span('a'), 'word-spacing')];
         return [off, small, light];",
    );
    assert_eq!(out, r#"["normal","1px",["0px","0px"]]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn slotted_matches_the_nodes_of_a_slot() {
    let mut h = harness(&format!(
        "<style>.plain {{ color: rgb(9, 9, 9); }} #strong {{ letter-spacing: 1px; }}</style>
         <body><div id=host><b id=b class=item>b</b><i id=i class=plain><u id=deep class=item>u</u></i><em id=e slot=named class=item>e</em></div>
         <script>{TOOLS}
           const root = document.getElementById('host').attachShadow({{ mode: 'open' }});
           root.innerHTML = '<style>::slotted(*) {{ color: rgb(0, 0, 255); letter-spacing: 5px; }} ::slotted(.item) {{ margin-left: 3px; }}' +
             'slot[name=named]::slotted(em) {{ margin-top: 4px; display: block; }} ::slotted(b)::before {{ content: \"SLOTBEFORE\"; }}' +
             '.wrap ::slotted(.plain) {{ padding-left: 2px; }} ::slotted(i u) {{ margin-left: 77px; }} slot {{ font-size: 20px; }}</style>' +
             '<div class=wrap><slot id=sd></slot></div><slot name=named id=sn></slot><span id=in class=item>in</span>';
           const strong = document.createElement('b'); strong.id = 'strong'; document.getElementById('host').appendChild(strong);
         </script>"
    ));
    let out = eval(
        &mut h,
        "return [
           css($('b'), 'color'), css($('b'), 'margin-left'), css($('b'), 'font-size'),
           css($('i'), 'color'), css($('i'), 'padding-left'), css($('i'), 'margin-left'),
           css($('deep'), 'margin-left'), css($('deep'), 'color'),
           css($('e'), 'margin-top'), css($('e'), 'display'), css($('e'), 'margin-left'),
           css($('in'), 'margin-left'), css($('in'), 'color'), css($('strong'), 'letter-spacing'),
         ];",
    );
    assert!(h.texts().join("|").contains("SLOTBEFORE"));
    // A rule of the document wins over a rule with `::slotted()`: `.plain` and `#strong`.
    assert_eq!(
        out,
        r#"["rgb(0, 0, 255)","3px","20px","rgb(9, 9, 9)","2px","0px","0px","rgb(9, 9, 9)","4px","block","3px","0px","rgb(0, 0, 0)","1px"]"#
    );
    let out = eval(
        &mut h,
        "$('e').removeAttribute('slot'); const moved = [css($('e'), 'margin-top'), css($('e'), 'color')];
         $('i').className = 'item'; const named = [css($('i'), 'color'), css($('i'), 'margin-left'), css($('deep'), 'color')];
         $('sd').remove(); const gone = [css($('b'), 'color'), $('b').getBoundingClientRect().width];
         return [moved, named, gone];",
    );
    assert_eq!(out, r#"[["0px","rgb(0, 0, 255)"],["rgb(0, 0, 255)","3px","rgb(0, 0, 255)"],["",0]]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn part_matches_the_parts_of_a_shadow_tree() {
    let mut h = harness(&format!(
        "<style>x-card::part(title) {{ color: rgb(200, 0, 0); margin-left: 6px; }} #one::part(body):hover {{ opacity: 0.5; }}
           x-card::part(title)::before {{ content: 'PARTBEFORE'; }} x-outer::part(deep-title) {{ letter-spacing: 3px; }} x-outer::part(title) {{ word-spacing: 9px; }}
           ::part(body) {{ padding-left: 2px; }} [part=title] {{ padding-top: 50px; }}</style>
         <body><x-card id=one></x-card><x-outer id=outer></x-outer>
         <script>{TOOLS}
           const card = (host) => {{
             host.attachShadow({{ mode: 'open' }}).innerHTML = '<style>h2 {{ color: rgb(0, 0, 9); margin-left: 1px; margin-right: 4px !important; }}</style>' +
               '<h2 id=t part=\"title big\">t</h2><p id=p part=body>p</p><p id=q>q</p>';
             return host.shadowRoot;
           }};
           const one = card(document.getElementById('one'));
           const outerRoot = document.getElementById('outer').attachShadow({{ mode: 'open' }});
           outerRoot.innerHTML = '<style>x-card::part(body) {{ padding-right: 5px; }} x-card::part(title) {{ margin-right: 30px !important; }}</style><x-card id=in exportparts=\"title: deep-title, missing\"></x-card>';
           const inner = card(outerRoot.getElementById('in'));
         </script>"
    ));
    let out = eval(
        &mut h,
        "const t = one.getElementById('t'), p = one.getElementById('p'), q = one.getElementById('q');
         const it = inner.getElementById('t'), ip = inner.getElementById('p');
         return [
           css(t, 'color'), css(t, 'margin-left'), css(t, 'padding-top'), css(p, 'padding-left'), css(q, 'padding-left'),
           css(it, 'letter-spacing'), css(it, 'word-spacing'), css(it, 'color'), css(ip, 'padding-right'), css(ip, 'padding-left'), css(it, 'margin-right'),
           css(t, 'margin-right'),
         ];",
    );
    // A rule of the outer tree wins over a rule of the tree of the part. With `!important`, the inner tree wins.
    assert_eq!(
        out,
        r#"["rgb(200, 0, 0)","6px","0px","2px","0px","3px","0px","rgb(0, 0, 9)","5px","0px","4px","4px"]"#
    );
    assert!(h.texts().join("|").contains("PARTBEFORE"));
    let out = eval(
        &mut h,
        "const q = one.getElementById('q'), it = inner.getElementById('t');
         q.setAttribute('part', 'body'); const added = css(q, 'padding-left');
         one.getElementById('t').removeAttribute('part'); const removed = css(one.getElementById('t'), 'color');
         outerRoot.getElementById('in').setAttribute('exportparts', 'title'); const exported = [css(it, 'letter-spacing'), css(it, 'word-spacing')];
         return [added, removed, exported];",
    );
    assert_eq!(out, r#"["2px","rgb(0, 0, 9)",["normal","9px"]]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_values_inherit_through_the_flat_tree() {
    let mut h = harness(&format!(
        "<style>#host {{ color: rgb(10, 0, 0); --a: 1px; font-size: 10px; }} x-el:defined {{ margin-left: 2px; }}
           x-el:not(:defined) {{ margin-left: 7px; }}</style>
         <body><div id=host><span id=light>l</span></div><x-el id=x></x-el>
         <script>{TOOLS}
           const root = document.getElementById('host').attachShadow({{ mode: 'open' }});
           root.innerHTML = '<style>.box {{ color: rgb(0, 20, 0); --a: 2px; --b: 3px; font-size: 2em; }} span {{ margin-left: var(--a); margin-right: var(--b, 9px); }}' +
             '@keyframes k {{ from {{ opacity: 0.25; }} to {{ opacity: 0.25; }} }} #an {{ animation: k 100s; }}</style>' +
             '<div class=box><slot></slot><span id=in>i</span></div><span id=an>a</span>';
         </script>"
    ));
    let out = eval(
        &mut h,
        "const before = css($('x'), 'margin-left');
         customElements.define('x-el', class extends HTMLElement {});
         return [
           css($('light'), 'color'), css($('light'), '--a'), css($('light'), '--b'), css($('light'), 'font-size'),
           css($('in'), 'color'), css($('in'), 'margin-left'), css($('in'), 'margin-right'),
           css($('an'), 'color'), css($('an'), 'margin-left'), css($('an'), 'margin-right'), css($('an'), 'opacity'),
           before, css($('x'), 'margin-left'),
         ];",
    );
    assert_eq!(
        out,
        r#"["rgb(0, 20, 0)","2px","3px","20px","rgb(0, 20, 0)","2px","3px","rgb(10, 0, 0)","1px","9px","0.25","7px","2px"]"#
    );
    h.page.check_incremental().unwrap();
}

#[test]
fn a_change_of_a_sheet_of_a_shadow_tree_gives_new_styles() {
    let mut h = harness(&format!(
        "<body><div id=host><b id=l>l</b></div><div id=host2></div><p id=doc>d</p>
         <script>{TOOLS}
           const root = document.getElementById('host').attachShadow({{ mode: 'open' }});
           root.innerHTML = '<style id=st>p {{ margin-left: 3px; }}</style><p id=in>i</p><slot></slot>';
           const other = document.getElementById('host2').attachShadow({{ mode: 'open' }});
           other.innerHTML = '<style>p {{ margin-left: 3px; }}</style><p>o</p>';
         </script>"
    ));
    let out = eval(
        &mut h,
        "const st = $('st'), inner = $('in'), o = other.lastChild;
         const log = [[css(inner, 'margin-left'), css(o, 'margin-left'), css($('doc'), 'margin-left')]];
         st.textContent = 'p { margin-left: 8px; } ::slotted(b) { margin-left: 2px; } :host { margin-top: 1px; }';
         log.push([css(inner, 'margin-left'), css(o, 'margin-left'), css($('l'), 'margin-left'), css($('host'), 'margin-top')]);
         st.remove();
         log.push([css(inner, 'margin-left'), css($('l'), 'margin-left'), css($('host'), 'margin-top')]);
         const link = document.createElement('style'); link.textContent = '#in { margin-left: 11px; }'; root.appendChild(link);
         log.push(css(inner, 'margin-left'));
         link.sheet.insertRule('#in { margin-right: 12px; }', 0);
         log.push(css(inner, 'margin-right'));
         document.body.appendChild(link);
         log.push(css(inner, 'margin-left'));
         return log;",
    );
    assert_eq!(out, r#"[["3px","3px","0px"],["8px","3px","2px","1px"],["0px","0px","0px"],"11px","12px","0px"]"#);
    h.page.check_incremental().unwrap();
}
