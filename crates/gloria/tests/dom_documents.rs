//! More than one document in one engine: `document.implementation`, `DOMParser`, `XMLSerializer`, `importNode`,
//! `adoptNode`, the content of a `template`, `responseXML`, `Range`, `Selection`, and `document.write` that the
//! running script sees.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::dom::DomTree;
use gloria::host::ScriptedResponse;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn page(html: &str) -> Harness {
    harness(html)
}

#[test]
fn a_script_makes_documents() {
    let mut h = page("<body><p id=p>one</p>");
    let out = eval(
        &mut h,
        "const d = document.implementation.createHTMLDocument('T');
         const x = document.implementation.createDocument('urn:x', 'x:root', null);
         const t = document.implementation.createDocumentType('svg', 'pub', 'sys');
         return [d !== document, d instanceof Document, d.title, d.documentElement.outerHTML, d.doctype.name, d.defaultView, d.location, d.URL === 'about:blank',
                 d.readyState, d.contentType, d.body.ownerDocument === d, d.createElement('DIV').tagName, d.implementation === d.implementation,
                 x instanceof XMLDocument, x.contentType, x.documentElement.tagName, x.documentElement.namespaceURI, x.createElement('Div').tagName,
                 x.createElement('Div').namespaceURI, [t.name, t.publicId, t.systemId, t.nodeType, t.ownerDocument === document],
                 document.implementation.hasFeature(), document.contentType, document.defaultView === window];",
    );
    assert_eq!(
        out,
        format!(
            r#"[true,true,"T","<html><head><title>T</title></head><body></body></html>","html",null,null,true,"complete","text/html",true,"DIV",true,true,"application/xml","x:root","urn:x","Div",null,["svg","pub","sys",10,true],true,"text/html",true]"#
        )
    );
}

#[test]
fn a_node_moves_between_documents() {
    let mut h = page("<body><p id=p>one</p><template id=t><b>bold</b><script>window.ran = 1</script></template>");
    let out = eval(
        &mut h,
        "const d = document.implementation.createHTMLDocument('');
         const p = document.getElementById('p');
         const copy = d.importNode(p, true);
         const own = [copy.ownerDocument === d, copy.firstChild.ownerDocument === d, copy !== p, copy.isConnected];
         d.body.appendChild(p);
         const moved = [p.ownerDocument === d, p.firstChild.ownerDocument === d, p.isConnected, document.getElementById('p'), d.getElementById('p') === p];
         const back = document.adoptNode(p);
         const adopted = [back === p, p.parentNode, p.ownerDocument === document, d.body.childNodes.length];
         document.body.appendChild(p);
         // The content of a template has its own document, which the page does not show.
         const t = document.getElementById('t'), inert = t.content.ownerDocument;
         const tmpl = [inert !== document, inert.defaultView, t.content.firstChild.ownerDocument === inert, t.content.nodeType, window.ran,
                       document.createElement('template').content.ownerDocument === inert, inert.createElement('template').content.ownerDocument === inert];
         const clone = document.importNode(t.content, true);
         document.body.appendChild(clone);
         const used = [document.body.lastElementChild.previousElementSibling.outerHTML, document.body.lastElementChild.ownerDocument === document];
         let errors = [];
         for (const f of [() => document.importNode(d), () => document.adoptNode(d), () => d.body.appendChild(document)]) {
           try { f(); errors.push('no error'); } catch (e) { errors.push(e.name); }
         }
         return [own, moved, adopted, tmpl, used, errors];",
    );
    assert_eq!(
        out,
        r#"[[true,true,true,false],[true,true,true,null,true],[true,null,true,0],[true,null,true,11,null,true,true],["<b>bold</b>",true],["NotSupportedError","NotSupportedError","HierarchyRequestError"]]"#
    );
    // A script that a template had runs when its copy comes into the document of the page.
    assert_eq!(eval(&mut h, "return window.ran;"), "1");
    // The nodes of the documents that no script holds go away.
    let before = h.page.dom().live_nodes();
    eval(&mut h, "for (let i = 0; i < 50; i++) document.implementation.createHTMLDocument('x'); return 0;");
    h.page.gc();
    assert!(h.page.dom().live_nodes() <= before + 2, "{} nodes before, {} after", before, h.page.dom().live_nodes());
}

#[test]
fn dom_parser_and_xml_serializer() {
    let mut h = page("<body><div id=d><br><span class=a>x&amp;y</span></div>");
    let out = eval(
        &mut h,
        "const p = new DOMParser(), s = new XMLSerializer();
         const html = p.parseFromString('<title>T</title><p onclick=\"window.clicked = 1\">a<script>window.bad = 1</' + 'script><img src=x onerror=\"window.bad = 2\">', 'text/html');
         const xml = p.parseFromString('<?xml version=\"1.0\"?><feed xmlns=\"urn:f\" xmlns:m=\"urn:m\"><!--c--><entry id=\"1\"><m:t>A &amp; B</m:t><![CDATA[<raw>]]></entry><?go now?></feed>', 'application/xml');
         const bad = p.parseFromString('<a><b></a>', 'text/xml');
         const entry = xml.getElementsByTagName('entry')[0];
         let type;
         try { p.parseFromString('x', 'text/plain'); } catch (e) { type = e.name; }
         document.body.appendChild(document.adoptNode(html.querySelector('script')));
         return [html.title, html.body.firstChild.localName, html.contentType, html.URL === document.URL, html.defaultView, window.bad, html instanceof XMLDocument,
                 xml instanceof XMLDocument, xml.documentElement.localName, xml.documentElement.namespaceURI, xml.documentElement.firstChild.nodeType,
                 entry.getAttribute('id'), entry.firstChild.localName, entry.firstChild.prefix, entry.firstChild.namespaceURI, entry.textContent,
                 xml.documentElement.lastChild.nodeType, xml.documentElement.lastChild.target, xml.documentElement.lastChild.data,
                 xml.querySelector('entry') === entry, s.serializeToString(xml),
                 bad.documentElement.localName, bad.documentElement.namespaceURI, bad.getElementsByTagName('parsererror').length, /Line Number 1/.test(bad.documentElement.textContent),
                 type, s.serializeToString(document.getElementById('d')), s.serializeToString(document.createTextNode('a<b')), window.bad];",
    );
    assert_eq!(
        out,
        r#"["T","p","text/html",true,null,null,false,true,"feed","urn:f",8,"1","t","m","urn:m","A & B<raw>",7,"go","now",true,"<feed xmlns=\"urn:f\" xmlns:m=\"urn:m\"><!--c--><entry id=\"1\"><m:t>A &amp; B</m:t>&lt;raw&gt;</entry><?go now?></feed>","parsererror","http://www.mozilla.org/newlayout/xml/parsererror.xml",1,true,"TypeError","<div xmlns=\"http://www.w3.org/1999/xhtml\" id=\"d\"><br /><span class=\"a\">x&amp;y</span></div>","a&lt;b",null]"#
    );
    // The page did not ask for the image of the parsed document.
    assert!(h.net.take_requests().iter().all(|r| !r.url.ends_with("/x")));
}

#[test]
fn xhr_gives_a_document() {
    let mut h = page("<body>");
    h.net.respond("GET", &format!("{ORIGIN}/feed"), ScriptedResponse::new(200, "application/xml", b"<list><item n='1'/><item n='2'/></list>"));
    h.net.respond("GET", &format!("{ORIGIN}/bad"), ScriptedResponse::new(200, "text/xml", b"<list>"));
    h.net.respond("GET", &format!("{ORIGIN}/part"), ScriptedResponse::html("<p id=x>part</p>"));
    h.net.respond("GET", &format!("{ORIGIN}/json"), ScriptedResponse::new(200, "application/json", b"{}"));
    h.page
        .eval(
            "globalThis.out = {};
             const get = (name, url, type) => { const x = new XMLHttpRequest(); x.open('GET', url); if (type) x.responseType = type; x.onload = () => { out[name] = x; }; x.send(); };
             get('feed', '/feed'); get('bad', '/bad'); get('part', '/part'); get('doc', '/part', 'document'); get('json', '/json'); 0",
        )
        .unwrap();
    h.settle();
    let out = eval(
        &mut h,
        "const f = out.feed.responseXML;
         return [f instanceof XMLDocument, f === out.feed.responseXML, f.documentElement.childNodes.length, f.querySelectorAll('item')[1].getAttribute('n'), f.URL,
                 out.bad.responseXML, out.part.responseXML, out.json.responseXML,
                 out.doc.response instanceof Document, out.doc.response === out.doc.responseXML, out.doc.response.getElementById('x').textContent, out.doc.response.contentType];",
    );
    assert_eq!(out, format!(r#"[true,true,2,"2","{ORIGIN}/feed",null,null,null,true,true,"part","text/html"]"#));
}

#[test]
fn ranges() {
    let mut h = page("<body><p id=p>Hello <b id=b>big</b> world</p><ul id=u><li>one</li><li>two</li><li>three</li></ul>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p'), b = document.getElementById('b'), u = document.getElementById('u');
         const r = document.createRange();
         const start = [r.startContainer === document, r.startOffset, r.collapsed];
         r.setStart(p.firstChild, 2); r.setEnd(p.lastChild, 3);
         const text = [r.toString(), r.collapsed, r.commonAncestorContainer === p, r.startOffset, r.endOffset];
         const copy = r.cloneContents();
         const cloned = [copy.nodeType, copy.childNodes.length, copy.textContent, p.textContent];
         const r2 = document.createRange(); r2.selectNode(b);
         const sel = [r2.startContainer === p, r2.startOffset, r2.endOffset, r2.toString(), r.compareBoundaryPoints(Range.START_TO_START, r2), r.compareBoundaryPoints(Range.END_TO_END, r2),
                      r.intersectsNode(b), r.isPointInRange(b.firstChild, 1), r.comparePoint(u, 0)];
         const r3 = document.createRange(); r3.setStart(u.children[0].firstChild, 1); r3.setEnd(u.children[2].firstChild, 2);
         const out = r3.extractContents();
         const extracted = [out.childNodes.length, out.textContent, u.innerHTML, r3.collapsed, r3.startContainer === u, r3.startOffset];
         const mark = document.createElement('i'); mark.textContent = '!';
         r3.insertNode(mark);
         const inserted = [u.innerHTML, r3.collapsed, r3.toString()];
         r.deleteContents();
         const deleted = [p.innerHTML, r.collapsed, r.startContainer === p, r.startOffset];
         const r4 = document.createRange(); r4.selectNodeContents(p); const em = document.createElement('em'); r4.surroundContents(em);
         const errors = [];
         for (const f of [() => r.setStart(p, 9), () => r.setStart(document.doctype || document.implementation.createDocumentType('a', '', ''), 0), () => r.selectNode(document)]) {
           try { f(); errors.push('no error'); } catch (e) { errors.push(e.name); }
         }
         return [start, text, cloned, sel, extracted, inserted, deleted, p.innerHTML, errors, Object.prototype.toString.call(r), r.cloneRange().toString() === r.toString()];",
    );
    assert_eq!(
        out,
        r#"[[true,0,true],["llo big wo",false,true,2,3],[11,3,"llo big wo","Hello big world"],[true,1,2,"big",-1,1,true,true,1],[3,"netwoth","<li>o</li><li>ree</li>",true,true,1],["<li>o</li><i>!</i><li>ree</li>",false,"!"],["Herld",true,true,1],"<em>Herld</em>",["IndexSizeError","InvalidNodeTypeError","InvalidNodeTypeError"],"[object Range]",true]"#
    );
}

#[test]
fn static_ranges_and_the_abstract_range() {
    let mut h = page("<body><p id=p>Hello <b id=b>big</b></p>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p'), t = p.firstChild;
         const s = new StaticRange({ startContainer: t, startOffset: 2, endContainer: p, endOffset: 9 });
         const c = new StaticRange({ startContainer: p, startOffset: 1, endContainer: p, endOffset: 1 });
         const r = document.createRange(); r.setStart(t, 1);
         const get = (name, o) => Object.getOwnPropertyDescriptor(AbstractRange.prototype, name).get.call(o);
         const shape = [Object.getPrototypeOf(Range.prototype) === AbstractRange.prototype, Object.getPrototypeOf(StaticRange.prototype) === AbstractRange.prototype,
                        Object.getPrototypeOf(Range) === AbstractRange, s instanceof AbstractRange, r instanceof AbstractRange, s instanceof Range,
                        Object.hasOwn(Range.prototype, 'startContainer'), Object.hasOwn(AbstractRange.prototype, 'collapsed'), Object.prototype.toString.call(s),
                        Object.prototype.toString.call(AbstractRange.prototype), typeof StaticRange.prototype.setStart, typeof s.commonAncestorContainer];
         const state = [s.startContainer === t, s.startOffset, s.endContainer === p, s.endOffset, s.collapsed, c.collapsed, get('startOffset', r), get('collapsed', r),
                        r.startContainer === t, r.startOffset, r.collapsed];
         const errors = [];
         p.setAttribute('a', '1');
         const attr = p.getAttributeNode('a'), type = document.implementation.createDocumentType('x', '', '');
         for (const f of [() => new AbstractRange(), () => AbstractRange(), () => new StaticRange(), () => new StaticRange({ startContainer: p, startOffset: 0, endContainer: p }),
                          () => new StaticRange({ startContainer: 'p', startOffset: 0, endContainer: p, endOffset: 0 }),
                          () => new StaticRange({ startContainer: attr, startOffset: 0, endContainer: p, endOffset: 0 }),
                          () => new StaticRange({ startContainer: p, startOffset: 0, endContainer: type, endOffset: 0 }),
                          () => get('startOffset', {}), () => StaticRange({ startContainer: p, startOffset: 0, endContainer: p, endOffset: 0 })]) {
           try { f(); errors.push('no error'); } catch (e) { errors.push(e.name); }
         }
         // The offsets are unsigned long values, and the members are read in the order of Web IDL.
         const order = [];
         const init = {};
         for (const name of ['startContainer', 'startOffset', 'endContainer', 'endOffset']) {
           Object.defineProperty(init, name, { get() { order.push(name); return name.endsWith('Offset') ? -1 : p; } });
         }
         const wrapped = new StaticRange(init);
         // The target ranges of an input event.
         const e = new InputEvent('beforeinput', { targetRanges: [s, c] });
         const list = e.getTargetRanges();
         const ranges = [list.length, list[0] === s, list !== e.getTargetRanges(), new InputEvent('input').getTargetRanges().length];
         try { new InputEvent('input', { targetRanges: [r] }); ranges.push('no error'); } catch (x) { ranges.push(x.name); }
         return [shape, state, errors, order, wrapped.startOffset, ranges];",
    );
    assert_eq!(
        out,
        r#"[[true,true,true,true,true,false,false,true,"[object StaticRange]","[object AbstractRange]","undefined","undefined"],[true,2,true,9,false,true,1,true,true,1,true],["TypeError","TypeError","TypeError","TypeError","TypeError","InvalidNodeTypeError","InvalidNodeTypeError","TypeError","TypeError"],["endContainer","endOffset","startContainer","startOffset"],4294967295,[2,true,true,0,"TypeError"]]"#
    );
    // The page edits a text control: the target ranges of its events are empty.
    let mut h = page("<body><input id=i>");
    eval(
        &mut h,
        "window.got = []; const i = document.getElementById('i');
         for (const type of ['beforeinput', 'input']) i.addEventListener(type, (e) => got.push(e.type + ' ' + (e instanceof InputEvent) + ' ' + e.getTargetRanges().length));
         i.focus(); return 0;",
    );
    h.page.handle_event(gloria::page::InputEvent::Text("a".into()));
    assert_eq!(eval(&mut h, "return got;"), r#"["beforeinput true 0","input true 0"]"#);
}

#[test]
fn a_range_has_a_box_and_the_window_has_a_selection() {
    let mut h = page("<body style='margin:0'><p id=p style='margin:0'>Hello <b id=b>big</b> world</p><p id=q style='margin:0'>second</p><input id=i value=abc>");
    let out = eval(
        &mut h,
        "const p = document.getElementById('p'), q = document.getElementById('q'), b = document.getElementById('b');
         const r = document.createRange(); r.selectNodeContents(p);
         const box = r.getBoundingClientRect(), pb = p.getBoundingClientRect(), bb = b.getBoundingClientRect();
         const r2 = document.createRange(); r2.selectNodeContents(b);
         const inner = r2.getBoundingClientRect();
         const s = getSelection();
         const empty = [s.rangeCount, s.type, s.toString(), s.anchorNode, s.isCollapsed, s === document.getSelection()];
         s.selectAllChildren(p);
         const all = [s.rangeCount, s.type, s.toString(), s.anchorNode === p, s.focusOffset, s.isCollapsed];
         s.removeAllRanges();
         const r3 = document.createRange(); r3.setStart(p.firstChild, 0); r3.setEnd(q.firstChild, 3);
         s.addRange(r3);
         const added = [s.toString(), s.getRangeAt(0) === r3, s.containsNode(b), s.containsNode(q), s.containsNode(q, true)];
         s.setBaseAndExtent(q.firstChild, 4, p.firstChild, 1);
         const backward = [s.toString(), s.anchorNode === q.firstChild, s.focusOffset, s.direction];
         s.collapseToStart();
         const caret = [s.type, s.anchorOffset, s.toString()];
         s.extend(p.firstChild, 5);
         const extended = s.toString();
         // The selection of a text control is not the selection of the document.
         const i = document.getElementById('i'); i.focus(); i.select();
         const control = [i.selectionStart, i.selectionEnd, s.toString()];
         s.deleteFromDocument();
         return [box.width > 0 && box.height > 0, box.top === pb.top, box.left === pb.left, inner.left === bb.left, inner.width === bb.width, inner.width < box.width,
                 r.getClientRects().length, empty, all, added, backward, caret, extended, control, p.firstChild.data, Object.prototype.toString.call(s)];",
    );
    assert_eq!(
        out,
        r#"[true,true,true,true,true,true,4,[0,"None","",null,true,true],[1,"Range","Hello big world",true,3,false],["Hello big world\n\nsec",true,true,false,true],["ello big world\n\nseco",true,1,"backward"],["Caret",1,""],"ello",[0,3,"ello"],"H ","[object Selection]"]"#
    );
}

#[test]
fn the_running_script_sees_the_nodes_of_document_write() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/late.js"), ScriptedResponse::new(200, "text/javascript", b"log.push('late:' + !!document.getElementById('after') + ':' + !!document.getElementById('tail'));"));
    h.page.load_html(
            "<body><script>
               window.log = [];
               document.write('<p id=a>one</p><p id=b>');
               log.push(document.getElementById('a').textContent, document.body.lastElementChild.id);
               document.write('two</p>');
               log.push(document.getElementById('b').textContent);
               // An inline script of the text runs in the call, and its own text comes before the rest.
               document.write('<script>log.push(\"inner\"); document.write(\"<i id=i>i</i>\"); log.push(!!document.getElementById(\"i\"), !!document.getElementById(\"rest\"));</' + 'script><u id=rest>r</u>');
               log.push('outer', document.getElementById('rest').previousElementSibling.id);
               // A script with src stops the parser: the rest of the text waits, and so does the text of later calls.
               document.write('<script src=\"/late.js\"></' + 'script><s id=after>x</s>');
               log.push(!!document.getElementById('after'));
               document.writeln('<s id=tail>y</s>');
               log.push(!!document.getElementById('tail'));
             </script><p id=end>end</p><script>log.push('next:' + !!document.getElementById('tail'));</script>",
        &format!("{ORIGIN}/"),
    );
    h.settle();
    assert_eq!(
        eval(&mut h, "return [log, [...document.body.children].map((e) => e.id || e.localName).join(' ')];"),
        r#"[["one","b","two","inner",true,false,"outer","i",false,false,"late:false:false","next:true"],"script a b script i rest script after tail end script"]"#
    );
}

/// A range follows the changes of the tree (DOM Standard, section 5.3). `live-ranges.html` of `gloria-ref/tests/chrome`
/// compares each kind of change with Chrome.
#[test]
fn many_live_ranges_and_their_end() {
    let mut h = harness("<!DOCTYPE html><p id=p>one<b>two</b>three</p>");
    let out = h.page.eval(
        "const p = document.getElementById('p'), kept = [];
         for (let i = 0; i < 3000; i++) { const r = document.createRange(); r.setStart(p, i % 3); r.setEnd(p, 3); if (i % 100 === 0) kept.push(r); }
         p.prepend('x');
         p.childNodes[2].remove();
         [kept.length, kept.slice(0, 3).map((r) => r.startOffset + '-' + r.endOffset).join(' '), kept.every((r) => r.startContainer === p)].join()",
    );
    assert_eq!(out.unwrap(), "30,0-3 2-3 2-3,true");
    // The ranges without a holder go away, and the others stay correct after a collection.
    let out = h.page.eval(
        "for (let i = 0; i < 300000; i++) ({ i });
         for (let i = 0; i < 3000; i++) document.createRange();
         p.firstChild.remove();
         kept.slice(0, 3).map((r) => r.startOffset + '-' + r.endOffset).join(' ')",
    );
    assert_eq!(out.unwrap(), "0-2 1-2 1-2");
}

/// A change of the tree moves the selection and its Range object together: the direction stays.
#[test]
fn the_range_of_the_selection_keeps_the_direction() {
    let mut h = harness("<!DOCTYPE html><p id=p>one<b>two</b>three</p>");
    let out = h.page.eval(
        "const p = document.getElementById('p'), s = getSelection();
         s.setBaseAndExtent(p.lastChild, 3, p.firstChild, 1);
         const r = s.getRangeAt(0), state = () => [s.direction, r.startOffset, r.endOffset, s.anchorOffset, s.focusOffset].join();
         const out = [state()];
         p.firstChild.insertData(0, 'zz'); out.push(state());
         r.setStart(p.firstChild, 2); out.push(state());
         out.join(' ')",
    );
    assert_eq!(out.unwrap(), "backward,1,3,3,1 backward,3,3,3,3 forward,2,3,2,3");
}
