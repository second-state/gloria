//! `adoptedStyleSheets` of a document and of a shadow root, with the sheets of `new CSSStyleSheet()`.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const PAGE: &str = "<body><style>p { margin-left: 1px; }</style><p id=p class=a>document</p><div id=one></div><div id=two></div>
    <script>
      const $ = (id) => document.getElementById(id);
      const style = (el, name) => getComputedStyle(el).getPropertyValue(name);
      for (const id of ['one', 'two']) $(id).attachShadow({ mode: 'open' }).innerHTML = '<style>p { margin-left: 2px; }</style><p class=a>shadow</p>';
      const inner = (id) => $(id).shadowRoot.querySelector('p');
    </script>";

#[test]
fn a_sheet_of_a_script_gives_its_rules_to_the_trees_that_adopt_it() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const sheet = new CSSStyleSheet();
         sheet.replaceSync('@import url(no.css); .a { margin-left: 5px; color: rgb(1, 2, 3); } :host { padding-left: 7px; }');
         const before = [style($('p'), 'margin-left'), style(inner('one'), 'margin-left')];
         $('one').shadowRoot.adoptedStyleSheets = [sheet];
         const one = [style($('p'), 'margin-left'), style(inner('one'), 'margin-left'), style(inner('two'), 'margin-left'), style($('one'), 'padding-left')];
         document.adoptedStyleSheets.push(sheet);
         $('two').shadowRoot.adoptedStyleSheets = [sheet];
         const all = [style($('p'), 'margin-left'), style(inner('two'), 'margin-left'), style($('p'), 'padding-left')];
         // A change of the sheet reaches each tree that has it.
         sheet.insertRule('.a { margin-left: 9px; }', sheet.cssRules.length);
         const changed = [style($('p'), 'margin-left'), style(inner('one'), 'margin-left'), style(inner('two'), 'margin-left')];
         sheet.replaceSync('.a { color: rgb(4, 5, 6); }');
         const replaced = [style($('p'), 'margin-left'), style(inner('one'), 'margin-left'), style(inner('one'), 'color')];
         document.adoptedStyleSheets = [];
         $('one').shadowRoot.adoptedStyleSheets.length = 0;
         const removed = [style($('p'), 'color'), style(inner('one'), 'color'), style(inner('two'), 'color')];
         return [before, one, all, changed, replaced, removed, sheet.cssRules.length, document.adoptedStyleSheets.length, $('two').shadowRoot.adoptedStyleSheets[0] === sheet];",
    );
    assert_eq!(
        out,
        r#"[["1px","2px"],["1px","5px","2px","7px"],["5px","5px","0px"],["9px","9px","9px"],["1px","2px","rgb(4, 5, 6)"],["rgb(0, 0, 0)","rgb(0, 0, 0)","rgb(4, 5, 6)"],1,0,true]"#
    );
    h.page.check_incremental().unwrap();
}

#[test]
fn the_list_takes_only_the_sheets_of_a_script() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const name = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
         const sheet = new CSSStyleSheet({ media: '(min-width: 5000px)' }), off = new CSSStyleSheet({ disabled: true });
         sheet.replaceSync('.a { margin-left: 5px; }'); off.replaceSync('.a { margin-left: 6px; }');
         document.adoptedStyleSheets = [sheet, off];
         const ofElement = document.querySelector('style').sheet;
         let async;
         sheet.replace('.a { margin-left: 7px; }').then((s) => { async = s === sheet; });
         return [
           name(() => { document.adoptedStyleSheets = [ofElement]; }), name(() => document.adoptedStyleSheets.push({})), name(() => ofElement.replaceSync('p {}')),
           name(() => Object.getOwnPropertyDescriptor(Document.prototype, 'adoptedStyleSheets').get.call({})),
           document.adoptedStyleSheets.length, Array.isArray(document.adoptedStyleSheets), style($('p'), 'margin-left'), off.disabled, sheet.ownerNode,
           $('one').shadowRoot.styleSheets.length, document.styleSheets.length, 'adoptedStyleSheets' in Document.prototype, 'replace' in CSSStyleSheet.prototype,
           document.createDocumentFragment().adoptedStyleSheets,
         ];",
    );
    assert_eq!(out, r#"["NotAllowedError","NotAllowedError","NotAllowedError","TypeError",2,true,"1px",true,null,1,1,true,true,null]"#);
}

#[test]
fn a_sheet_does_not_keep_the_shadow_trees_that_adopted_it() {
    use gloria::dom::DomTree;
    let mut h = harness("<body><div id=box></div><script>window.sheet = new CSSStyleSheet(); sheet.replaceSync('p { color: red; }');</script>");
    h.page.gc();
    let before = h.page.dom().live_nodes();
    eval(
        &mut h,
        "const box = document.getElementById('box');
         for (let i = 0; i < 50; i++) {
           const host = document.createElement('div');
           host.attachShadow({ mode: 'open' }).innerHTML = '<p>text</p>';
           host.shadowRoot.adoptedStyleSheets = [sheet];
           box.appendChild(host);
         }
         return box.children.length;",
    );
    h.settle();
    assert!(h.page.dom().live_nodes() >= before + 200);
    eval(&mut h, "document.getElementById('box').replaceChildren(); return 0;");
    h.settle();
    h.page.gc();
    // The script still has the sheet, and the sheet still works.
    assert_eq!(h.page.dom().live_nodes(), before);
    assert_eq!(eval(&mut h, "sheet.insertRule('b { color: blue; }'); return sheet.cssRules.length;"), "2");
}
