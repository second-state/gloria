//! Shadow trees, item 7: the other code that walks the tree uses the right tree.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A host `div#host` with the light children `b#light` and `input#lin`, in a `form#form`. The shadow tree has
/// `p#p`, `input#sin`, `label#lab`, a slot, and `a#anchor`.
const PAGE: &str = "<body><form id=form><div id=host><b id=light>light</b><input id=lin name=l></div><label id=outer for=sin>outer</label></form>
    <script>
      const host = document.getElementById('host');
      const root = host.attachShadow({ mode: 'open' });
      root.innerHTML = '<p id=p>shadow <i>text</i></p><input id=sin name=s><label id=lab for=sin>inner</label><label id=cross for=lin>cross</label><slot></slot><a id=anchor name=named>anchor</a>';
      const $ = (id) => root.getElementById(id) || document.getElementById(id);
    </script>";

#[test]
fn observers_and_walkers_do_not_cross_a_shadow_root() {
    let mut h = harness(PAGE);
    eval(
        &mut h,
        "window.records = [];
         const note = (who) => (list) => { for (const r of list) records.push(who + ':' + r.type + ':' + (r.target.id || r.target.nodeName)); };
         new MutationObserver(note('document')).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
         new MutationObserver(note('root')).observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
         $('p').setAttribute('title', 't'); $('p').firstChild.data = 'changed '; root.appendChild(document.createElement('hr'));
         $('light').setAttribute('title', 'l');
         return 0;",
    );
    h.settle();
    let out = eval(
        &mut h,
        "const walk = (rootNode) => { const w = document.createTreeWalker(rootNode, NodeFilter.SHOW_ELEMENT); const out = []; while (w.nextNode()) out.push(w.currentNode.id || w.currentNode.localName); return out.join(','); };
         const range = document.createRange(); range.selectNodeContents(host);
         const inner = document.createRange(); inner.selectNodeContents($('p'));
         let crossing = 'no error';
         try { const r = document.createRange(); r.setStart(host, 0); r.setEnd($('p'), 0); crossing = String(r.collapsed) + ':' + (r.startContainer === $('p')); } catch (e) { crossing = e.name; }
         return [
           records.sort(), walk(host), walk(root), range.toString(), inner.toString(), inner.commonAncestorContainer === $('p'), crossing,
           host.textContent, root.textContent, host.innerText,
         ];",
    );
    assert_eq!(
        out,
        r##"[["document:attributes:light","root:attributes:p","root:characterData:#text","root:childList:#document-fragment"],"light,lin","p,i,sin,lab,cross,slot,anchor,hr","light","changed text",true,"true:true","light","changed textinnercrossanchor","changed text\ninnercrosslightanchor"]"##
    );
}

#[test]
fn the_layout_observers_see_an_element_of_a_shadow_tree() {
    let mut h = harness(PAGE);
    eval(
        &mut h,
        "window.seen = [];
         new ResizeObserver((list) => { for (const e of list) seen.push('resize ' + e.target.id + ' ' + (e.contentRect.width > 0)); }).observe($('p'));
         new IntersectionObserver((list) => { for (const e of list) seen.push('intersect ' + e.target.id + ' ' + e.isIntersecting); }).observe($('sin'));
         return 0;",
    );
    h.settle();
    h.clock.advance(50.0);
    h.settle();
    assert_eq!(eval(&mut h, "return seen.sort();"), r#"["intersect sin true","resize p true"]"#);
}

#[test]
fn forms_and_labels_stay_in_their_tree() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const form = document.getElementById('form');
         return [
           [...form.elements].map((e) => e.id).join(','), $('sin').form, $('lin').form === form, $('lab').control === $('sin'), $('cross').control,
           document.getElementById('outer').control, [...$('sin').labels].map((l) => l.id).join(','), new FormData(form).has('s'), new FormData(form).has('l'),
         ];",
    );
    assert_eq!(out, r#"["lin",null,true,true,null,null,"lab",false,true]"#);
    // A click on a label of the shadow tree gives the focus to the control of that tree.
    let at: Vec<f32> = eval(&mut h, "const r = $('lab').getBoundingClientRect(); return [r.left + 3, r.top + 3];").trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect();
    h.click(at[0], at[1]);
    assert_eq!(eval(&mut h, "return [document.activeElement.id, root.activeElement.id];"), r#"["host","sin"]"#);
    // The label of the document names an id of the shadow tree: it has no control.
    let at: Vec<f32> =
        eval(&mut h, "root.activeElement.blur(); const r = document.getElementById('outer').getBoundingClientRect(); return [r.left + 3, r.top + 3];").trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect();
    h.click(at[0], at[1]);
    assert_eq!(eval(&mut h, "return [document.activeElement.localName, root.activeElement];"), r#"["body",null]"#);
}

#[test]
fn a_fragment_of_a_url_does_not_find_an_id_of_a_shadow_tree() {
    let mut h = empty();
    let page = format!("{PAGE}<p id=target>target</p>");
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(&page));
    h.page.navigate(&format!("{ORIGIN}/page#anchor"));
    h.settle();
    h.settle();
    assert_eq!(eval(&mut h, "return [document.querySelector(':target'), root.querySelector(':target')];"), "[null,null]");
    eval(&mut h, "location.hash = '#named'; return 0;");
    h.settle();
    assert_eq!(eval(&mut h, "return [document.querySelector(':target'), root.querySelector(':target')];"), "[null,null]");
    eval(&mut h, "location.hash = '#target'; return 0;");
    h.settle();
    assert_eq!(eval(&mut h, "return document.querySelector(':target').id;"), r#""target""#);
}

#[test]
fn autofocus_and_text_editing_work_in_a_shadow_tree() {
    let mut h = harness(
        "<body><div id=host></div><input id=later autofocus>
         <script>
           const root = document.getElementById('host').attachShadow({ mode: 'open' });
           root.innerHTML = '<input id=field autofocus><textarea id=area></textarea>';
         </script>",
    );
    h.settle();
    assert_eq!(eval(&mut h, "return [document.activeElement.id, root.activeElement.id];"), r#"["host","field"]"#);
    h.text("typed");
    assert_eq!(eval(&mut h, "return root.getElementById('field').value;"), r#""typed""#);
    // The page paints the text and the caret of a text control in a shadow tree.
    assert!(h.texts().iter().any(|t| t == "typed"), "{:?}", h.texts());
    assert!(h.caret().is_some());
}

#[test]
fn images_frames_and_svg_work_in_a_shadow_tree() {
    let mut h = empty();
    let url = |path: &str| format!("{ORIGIN}{path}");
    // A GIF file of 1 pixel.
    let gif: &[u8] = b"GIF89a\x28\0\x1e\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x28\0\x1e\0\0\x02\x02\x44\x01\0;";
    h.net.respond("GET", &url("/dot.gif"), ScriptedResponse::new(200, "image/gif", gif));
    h.net.respond("GET", &url("/shadow.css"), ScriptedResponse::new(200, "text/css", b"#styled { margin-left: 13px; }"));
    h.net.respond("GET", &url("/inner"), ScriptedResponse::html("<body><p id=in>frame text</p>"));
    h.net.respond(
        "GET",
        &url("/"),
        ScriptedResponse::html(
            "<body><div id=host><template shadowrootmode=open>
               <link rel=stylesheet href='/shadow.css'>
               <img id=img src='/dot.gif'><iframe id=frame src='/inner' width=120 height=40></iframe>
               <svg id=svg width=30 height=20><rect width=30 height=20 fill=red /></svg><p id=styled>styled</p>
             </template></div>
             <script>window.root = document.getElementById('host').shadowRoot; window.loads = [];
               for (const id of ['img', 'frame']) root.getElementById(id).addEventListener('load', () => loads.push(id));</script>",
        ),
    );
    h.page.navigate(&url("/"));
    h.settle();
    h.settle();
    let out = eval(
        &mut h,
        "const size = (id) => { const r = root.getElementById(id).getBoundingClientRect(); return r.width + 'x' + r.height; };
         const frame = root.getElementById('frame');
         return [
           size('img'), root.getElementById('img').naturalWidth, size('svg'), getComputedStyle(root.getElementById('styled')).marginLeft,
           frame.contentDocument.getElementById('in').textContent, frames.length, frames[0] === frame.contentWindow, loads.sort(),
         ];",
    );
    assert_eq!(out, r#"["40x30",40,"30x20","13px","frame text",1,true,["frame","img"]]"#);
    let items = &h.page.display_list().items;
    let images = items.iter().filter(|i| matches!(i, DisplayItem::Image { .. })).count();
    assert!(images >= 2, "the display list has the image and the drawing of the SVG: {images}");
    assert!(h.texts().iter().any(|t| t.contains("frame")), "{:?}", h.texts());
}
