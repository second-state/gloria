//! The gaps that the acceptance run with real pages found (`docs/acceptance.md`). Each test has a small page that
//! uses the interface in the same way as the real page.

mod common;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A library tests the support of the browser with the rows and the cells of a table that it parses.
#[test]
fn a_table_has_rows_and_cells() {
    let mut h = harness(
        "<!doctype html><body><table id=t><caption>c</caption><thead><tr><th>h</th></tr></thead>
         <tbody><tr id=r1><td>a</td><td id=b>b</td></tr></tbody><tfoot><tr><td>f</td></tr></tfoot></table></body>",
    );
    assert_eq!(eval(&mut h, "const t = document.getElementById('t'); return [t.rows.length, t.rows[1].id, t.rows[0].cells[0].localName, t.tBodies.length, t.tHead.localName, t.tFoot.localName, t.caption.textContent]"), r#"[3,"r1","th",1,"thead","tfoot","c"]"#);
    assert_eq!(eval(&mut h, "const r = document.getElementById('r1'); return [r.rowIndex, r.sectionRowIndex, r.cells.length, document.getElementById('b').cellIndex, r.cells instanceof HTMLCollection]"), "[1,0,2,1,true]");
    // `insertRow(-1)` adds a row to the group of the last row. A new cell is a `td` element.
    assert_eq!(
        eval(&mut h, "const t = document.getElementById('t'); const row = t.insertRow(-1); const cell = row.insertCell(0); cell.textContent = 'new'; return [t.rows.length, row.parentNode.localName, row.rowIndex, cell.localName, t.tBodies[0].insertRow(0).rowIndex]"),
        r#"[4,"tfoot",3,"td",1]"#
    );
    assert_eq!(eval(&mut h, "const t = document.getElementById('t'); t.deleteRow(0); t.deleteTFoot(); const r = t.rows[0]; r.deleteCell(-1); return [t.rows.length, t.tFoot, r.cells.length]"), "[2,null,0]");
    assert_eq!(eval(&mut h, "const t = document.createElement('table'); const r = t.insertRow(); try { t.insertRow(5); } catch (e) { return [t.innerHTML, r.rowIndex, e.name]; }"), r#"["<tbody><tr></tr></tbody>",0,"IndexSizeError"]"#);
    assert_eq!(eval(&mut h, "const t = document.createElement('table'); t.createTBody(); const head = t.createTHead(); t.createCaption(); return [head === t.createTHead(), t.innerHTML]"), r#"[true,"<caption></caption><thead></thead><tbody></tbody>"]"#);
}

/// A page puts the symbols of its icons into an `svg` element and hides the element with its `style`.
#[test]
fn an_svg_element_has_a_style() {
    let mut h = harness("<!doctype html><body><div id=d></div></body>");
    assert_eq!(
        eval(&mut h, "const d = document.getElementById('d'); d.innerHTML = '<svg><symbol id=s></symbol></svg>'; const svg = d.firstChild; svg.style.position = 'absolute'; svg.dataset.kind = 'icons';
            return [svg instanceof SVGElement, svg instanceof HTMLElement, svg.getAttribute('style'), svg.getAttribute('data-kind'), svg.firstChild.ownerSVGElement === svg, typeof svg.focus, svg.onclick]"),
        r#"[true,false,"position: absolute;","icons",true,"function",null]"#
    );
    assert_eq!(eval(&mut h, "const el = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); el.style.width = '0'; return [el instanceof SVGElement, el.style.width, Object.getPrototypeOf(SVGElement.prototype) === Element.prototype]"), r#"[true,"0px",true]"#);
}

/// A script looks for the custom elements that have no definition with the selector `:not(:defined)`.
#[test]
fn the_defined_selector_matches_an_element_with_a_definition() {
    let mut h = harness("<!doctype html><style>x-late:not(:defined) { display: none }</style><body><x-late id=a></x-late><x-none></x-none><p></p></body>");
    let count = "return [document.querySelectorAll(':not(:defined)').length, document.querySelectorAll('body :defined').length, getComputedStyle(document.getElementById('a')).display]";
    assert_eq!(eval(&mut h, count), r#"[2,1,"none"]"#);
    assert_eq!(eval(&mut h, &format!("customElements.define('x-late', class extends HTMLElement {{}}); {count}")), r#"[1,2,"inline"]"#);
    assert_eq!(eval(&mut h, "const C = customElements.get('x-late'); return [new C().matches(':defined'), document.createElement('x-none').matches(':defined')]"), "[true,false]");
}

/// A library of metrics makes a `PerformanceObserver` and does not test that the class exists.
#[test]
fn a_performance_observer_gets_marks_and_measures() {
    let mut h = harness("<!doctype html><body></body>");
    assert_eq!(
        eval(&mut h, "globalThis.seen = []; const o = new PerformanceObserver((list, observer) => seen.push(list.getEntries().map((e) => e.entryType + ' ' + e.name).join(), observer === o));
            o.observe({ entryTypes: ['mark', 'measure', 'longtask'] });
            new PerformanceObserver(() => seen.push('paint')).observe({ type: 'paint', buffered: true });
            const mark = performance.mark('a', { detail: { n: 1 } }); const measure = performance.measure('m', 'a');
            return [PerformanceObserver.supportedEntryTypes, mark instanceof PerformanceMark, mark.detail, measure.entryType, measure.duration >= 0, seen.length]"),
        r#"[["event","first-input","largest-contentful-paint","layout-shift","mark","measure","navigation","paint","resource"],true,{"n":1},"measure",true,0]"#
    );
    h.settle();
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(eval(&mut h, "return seen"), r#"["mark a,measure m",true]"#);
    assert_eq!(
        eval(&mut h, "performance.mark('b', { startTime: 7 }); const m = performance.measure('n', { start: 'b', duration: 5 });
            try { performance.measure('x', 'none'); } catch (e) { var name = e.name; }
            performance.clearMarks('a');
            return [m.startTime, m.duration, name, performance.getEntriesByType('mark').map((e) => e.name), performance.getEntriesByName('m').length, performance.measure('load', 'navigationStart').startTime, performance.measure('e', {}, 'b').duration]"),
        r#"[7,5,"SyntaxError",["b"],1,0,7]"#
    );
}

/// A library that writes CSS from a script makes a `style` element and adds each rule with `insertRule`.
#[test]
fn a_script_inserts_rules_into_the_sheet_of_a_style_element() {
    let mut h = harness("<!doctype html><style id=first>/* c */ p { color: rgb(1, 2, 3) } @media (min-width: 1px) { p { margin-left: 4px } }</style><body><p id=p>text</p></body>");
    assert_eq!(
        eval(&mut h, "const s = document.getElementById('first').sheet; return [s instanceof CSSStyleSheet, s.cssRules.length, s.cssRules[0].selectorText, s.cssRules[1].type, s.ownerNode.id, document.styleSheets.length, document.styleSheets[0] === s, document.createElement('style').sheet]"),
        r#"[true,2,"p",4,"first",1,true,null]"#
    );
    let style = "const c = getComputedStyle(document.getElementById('p')); return [c.color, c.marginLeft, c.paddingLeft, c.paddingTop]";
    assert_eq!(eval(&mut h, style), r#"["rgb(1, 2, 3)","4px","0px","0px"]"#);
    // The new element has no text. Its rules come only from `insertRule`.
    assert_eq!(
        eval(&mut h, "const el = document.createElement('style'); el.setAttribute('data-kit', ''); el.appendChild(document.createTextNode('')); document.head.appendChild(el);
            const sheet = el.sheet || [...document.styleSheets].find((s) => s.ownerNode === el);
            const at = sheet.insertRule('.a{padding-left:7px;}', sheet.cssRules.length); sheet.insertRule('#p { padding-top: 9px }', sheet.cssRules.length); sheet.insertRule('.gone { top: 0 }', 0);
            document.getElementById('p').className = 'a';
            return [at, sheet.cssRules.length, el.textContent, document.styleSheets.length]"),
        r#"[0,3,"",2]"#
    );
    assert_eq!(eval(&mut h, style), r#"["rgb(1, 2, 3)","4px","7px","9px"]"#);
    assert_eq!(eval(&mut h, &format!("const sheet = document.styleSheets[1]; sheet.deleteRule(2); const left = sheet.cssRules.length; {style}")), r#"["rgb(1, 2, 3)","4px","7px","0px"]"#);
    assert_eq!(
        eval(&mut h, "const sheet = document.styleSheets[1]; const names = []; for (const f of [() => sheet.insertRule('p { top: 0 } b { top: 0 }'), () => sheet.insertRule('not a rule'), () => sheet.insertRule('p {}', 9), () => sheet.deleteRule(5), () => new CSSStyleSheet().insertRule('}')]) { try { f(); } catch (e) { names.push(e.name); } } return names"),
        r#"["SyntaxError","SyntaxError","IndexSizeError","IndexSizeError","SyntaxError"]"#
    );
    // A new text content replaces the rules that the script inserted.
    assert_eq!(eval(&mut h, &format!("const el = document.styleSheets[1].ownerNode; el.textContent = '#p {{ padding-top: 2px }}'; const n = el.sheet.cssRules.length; {style}")), r#"["rgb(1, 2, 3)","4px","0px","2px"]"#);
}

/// A script reads `HTMLDialogElement.prototype` at its start, and it opens a dialog later.
#[test]
fn a_dialog_opens_and_closes() {
    let mut h = harness("<!doctype html><body><dialog id=d>text</dialog></body>");
    assert_eq!(
        eval(&mut h, "const d = document.getElementById('d'); const before = getComputedStyle(d).display; d.showModal(); globalThis.closings = 0; d.onclose = () => closings++;
            try { d.showModal(); d.close(); d.show(); d.showModal(); } catch (e) { var name = e.name; }
            return [d instanceof HTMLDialogElement, 'closedBy' in HTMLDialogElement.prototype, before, d.open, getComputedStyle(d).display, name]"),
        r#"[true,true,"none",true,"block","InvalidStateError"]"#
    );
    assert_eq!(eval(&mut h, "const d = document.getElementById('d'); d.close('yes'); return [d.open, d.returnValue, d.hasAttribute('open')]"), r#"[false,"yes",false]"#);
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(eval(&mut h, "return closings"), "2");
}

/// A page has one sheet for each theme, and a script disables the sheets of the themes that it does not show.
#[test]
fn a_script_disables_the_sheet_of_a_link() {
    let mut h = empty();
    let page = "https://example.test/";
    h.net.respond("GET", page, ScriptedResponse::html("<!doctype html><link id=a rel=stylesheet href='a.css'><link id=b rel=stylesheet href='b.css'><body><p id=p>x</p></body>"));
    h.net.respond("GET", "https://example.test/a.css", ScriptedResponse::new(200, "text/css", b"#p { color: rgb(1, 2, 3) }"));
    h.net.respond("GET", "https://example.test/b.css", ScriptedResponse::new(200, "text/css", b"#p { color: rgb(4, 5, 6) }"));
    h.page.navigate(page);
    h.settle();
    let color = "return getComputedStyle(document.getElementById('p')).color";
    assert_eq!(eval(&mut h, color), r#""rgb(4, 5, 6)""#);
    assert_eq!(eval(&mut h, &format!("const b = document.getElementById('b'); b.disabled = true; return [b.disabled, b.hasAttribute('disabled'), (() => {{ {color} }})()]")), r#"[true,true,"rgb(1, 2, 3)"]"#);
    // The page loads the sheet again.
    eval(&mut h, "document.getElementById('b').disabled = false");
    h.settle();
    assert_eq!(eval(&mut h, color), r#""rgb(4, 5, 6)""#);
}

/// The page makes new styles only for the elements that a change can reach. The changes of this file must give
/// the same styles, layout, and display list as an update from nothing.
#[test]
fn the_incremental_update_is_correct_after_the_new_changes() {
    let mut h = harness(
        "<!doctype html><style id=s>x-late:not(:defined) { display: none } x-late:defined { display: block; height: 10px } dialog { color: rgb(1, 2, 3) }</style>
         <body><p id=p class=a>x</p><x-late></x-late><dialog id=d>d</dialog><table id=t><tr><td>a</td></tr></table></body>",
    );
    h.settle();
    let steps = [
        "document.getElementById('s').sheet.insertRule('.a { padding-left: 7px; background: red }', 0)",
        "document.getElementById('s').sheet.insertRule('#p { display: inline-block }', 1)",
        "document.getElementById('s').sheet.deleteRule(0)",
        "customElements.define('x-late', class extends HTMLElement {})",
        "document.getElementById('d').show()",
        "document.getElementById('t').insertRow(0).insertCell(0).textContent = 'new'",
        "document.getElementById('d').close()",
        "document.getElementById('t').deleteRow(1)",
    ];
    for step in steps {
        eval(&mut h, step);
        h.settle();
        h.page.check_incremental().unwrap_or_else(|e| panic!("{step}: {e}"));
    }
}

/// A page puts a box at `left: 50%` and moves it back with a transform. The scrollable overflow of the page has
/// the place of the box after the transform. The viewport of the test is 400 pixels wide.
#[test]
fn a_transform_moves_the_scrollable_overflow() {
    let mut h = harness(
        "<!doctype html><style>body { margin: 0 } #a { position: absolute; left: 80%; top: 0; width: 150px; height: 10px; transform: translateX(-50%) }</style>
         <body><div id=a></div></body>",
    );
    // Without the transform, the box ends at 470.
    assert_eq!(eval(&mut h, "return document.documentElement.scrollWidth"), "400");
    // A change of the transform needs no layout, but the overflow follows it.
    assert_eq!(eval(&mut h, "document.getElementById('a').style.transform = 'none'; return document.documentElement.scrollWidth"), "470");
    h.page.check_incremental().unwrap();
    assert_eq!(eval(&mut h, "const s = document.getElementById('a').style; s.left = '0'; s.transformOrigin = '0 0'; s.transform = 'scale(3)'; return document.documentElement.scrollWidth"), "450");
    h.page.check_incremental().unwrap();
}
