//! The room that an update of a document needs near the layout limit (docs/browser-design.md, section 9, "The layout
//! limit", "The room of a pass").

mod common;

use common::{harness, Harness};
use gloria::navigate::PageEvent;

const ITEMS: usize = 50;

/// A list of items whose colors come from custom properties of the root element.
fn page() -> Harness {
    let item = "<div class=item><h3>Title of the item</h3><p>Some text of the item with a <a href='#'>link</a> and <b>more</b> words to read here.</p><button>Buy</button></div>";
    let sheet = ":root { --c: red } .item { color: var(--c); border: 1px solid } .dark { color: white } .dark .item { background: #222 } h3 { font-size: 1.2rem } p { margin: .5rem } b { color: var(--c); transition: outline-color 1s } .slow b { outline-color: blue }";
    harness(&format!("<!doctype html><style>{sheet}</style><body><div id=list>{}</div></body>", item.repeat(ITEMS)))
}

/// Runs `script` for some frames, with the number of the frame in `i`. Returns the largest count after a frame, the
/// refusals, and the text of the layout at the end.
fn run(script: &str, limit: Option<usize>) -> (usize, usize, String) {
    let mut h = page();
    h.page.take_events();
    if let Some(limit) = limit {
        h.page.set_layout_limit(limit);
    }
    let (mut top, mut refusals) = (h.page.layout_memory().0, 0);
    for i in 0..6 {
        h.page.eval(&format!("{{ const i = {i}; {script} }} 0")).unwrap();
        h.clock.advance(50.0);
        h.settle();
        h.page.display_list();
        top = top.max(h.page.layout_memory().0);
        refusals += h.page.take_events().iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count();
    }
    if refusals == 0 {
        h.page.check_incremental().unwrap_or_else(|e| panic!("{script}: {e}"));
    }
    (top, refusals, h.page.dump_layout())
}

/// An update that changes many elements does not need the old results of the layout beside the new styles, and it does
/// not need the old boxes beside the new ones. Before this rule these updates needed 123 % to 147 % of the count of
/// the document, and the page refused a document that fits.
#[test]
fn an_update_of_many_elements_fits_in_a_limit_near_the_count_of_the_document() {
    let mut failed = Vec::new();
    for (name, percent, script) in [
        ("a custom property of the root element", 105, "document.documentElement.style.setProperty('--c', `rgb(0, 0, ${i})`);"),
        ("the font size of the root element", 105, "document.documentElement.style.fontSize = 16 + i % 2 + 'px';"),
        // The dark items have a group of values more each, so the document counts more for a time.
        ("a class of the body", 115, "document.body.classList.toggle('dark');"),
        ("new elements in the place of all elements", 105, "const list = document.getElementById('list'); list.innerHTML = list.innerHTML;"),
    ] {
        let (top, refusals, wide) = run(script, None);
        assert_eq!(refusals, 0, "{name}");
        let (_, refusals, near) = run(script, Some(top / 100 * percent));
        if refusals > 0 {
            failed.push(format!("{name}: {refusals} refusals with {percent} % of {top} bytes"));
        } else {
            assert_eq!(wide, near, "{name}: the layout near the limit is another one");
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A document that does not fit is refused, also after the pass freed the old results.
#[test]
fn an_update_that_does_not_fit_is_a_refusal() {
    let mut h = page();
    h.page.take_events();
    let count = h.page.layout_memory().0;
    h.page.set_layout_limit(count / 100 * 105);
    h.page.eval("const list = document.getElementById('list'); list.innerHTML += list.innerHTML; 0").unwrap();
    h.settle();
    h.page.display_list();
    assert_eq!(h.page.take_events().iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count(), 1);
    assert!(h.page.layout_memory().0 < count);
}

/// A transition starts from the style before the change, also if the pass freed the results of the layout.
#[test]
fn a_transition_starts_in_an_update_near_the_limit() {
    let mut h = page();
    h.page.take_events();
    let count = h.page.layout_memory().0;
    h.page.set_layout_limit(count / 100 * 115);
    h.page.eval("document.documentElement.style.setProperty('--c', 'green'); document.body.className = 'slow'; 0").unwrap();
    h.settle();
    h.page.display_list();
    assert_eq!(h.page.take_events().iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count(), 0);
    assert_eq!(h.page.eval("document.getAnimations().length").unwrap(), ITEMS.to_string());
}
