//! The `details` element: the `open` attribute, the boxes of the content, the `toggle` event, and the name groups.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::dom::DomTree;
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Runs the timers that are due: the `toggle` events fire in a task.
fn tasks(h: &mut Harness) {
    h.clock.advance(1.0);
    h.settle();
}

const LOG: &str = "<script>globalThis.log = []; document.addEventListener('toggle', (e) => log.push([e.target.id, e.oldState, e.newState, e instanceof ToggleEvent, e.bubbles, e.cancelable].join()), true);</script>";

#[test]
fn the_open_property_reflects_the_attribute() {
    let mut h = harness(&format!("{PLAIN}<details id=d name=g><summary id=s>More</summary><p id=p>text</p></details>"));
    assert_eq!(
        eval(&mut h, "const d = document.getElementById('d'); return [d instanceof HTMLDetailsElement, Object.getPrototypeOf(HTMLDetailsElement.prototype) === HTMLElement.prototype, d.open, d.name, document.getElementById('s').constructor.name]"),
        r#"[true,true,false,"g","HTMLElement"]"#
    );
    assert_eq!(eval(&mut h, "const d = document.getElementById('d'); d.open = true; d.name = 'h'; return [d.hasAttribute('open'), d.getAttribute('name'), d.open]"), r#"[true,"h",true]"#);
    h.settle();
    assert!(h.page.dom().layout_rect(h.id("p")).is_some());
    assert_eq!(eval(&mut h, "const d = document.getElementById('d'); d.open = false; return d.hasAttribute('open')"), "false");
    h.settle();
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
    h.page.check_incremental().unwrap();
}

#[test]
fn the_content_of_a_closed_element_has_no_box() {
    // The text, the second `summary`, and the elements are hidden. The first `summary` shows first.
    let mut h = harness(&format!(
        "{PLAIN}<details id=d>loose text<p id=p>one</p><summary id=s>S</summary><summary id=s2>second</summary><a href=/x id=a>link</a></details><div id=after>after</div>"
    ));
    let dom = h.page.dom();
    assert!(dom.layout_rect(h.id("s")).is_some());
    for id in ["p", "s2", "a"] {
        assert!(dom.layout_rect(h.id(id)).is_none(), "{id} has no box");
    }
    assert!(!h.texts().iter().any(|t| t.contains("loose")), "{:?}", h.texts());
    // The element is one line high: the summary.
    assert_eq!(h.rect("d").height, 20.0);
    assert_eq!(h.rect("after").y, 20.0);
    // The computed style of the hidden content is the style of its rules: the content is not `display: none`.
    assert_eq!(eval(&mut h, "return [getComputedStyle(document.getElementById('p')).display, document.getElementById('p').offsetHeight, document.getElementById('p').getClientRects().length]"), r#"["block",0,0]"#);
    // The point of the hidden link has the next paragraph, and the Tab key does not find the link.
    assert_eq!(h.page.hit_test(5.0, 25.0), Some(h.id("after")));
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("s")));
    h.key("Tab");
    assert_ne!(h.page.focused(), Some(h.id("a")));
    eval(&mut h, "document.getElementById('d').open = true");
    h.settle();
    // The summary is above the content that is before it in the tree.
    assert!(h.rect("s").y < h.rect("p").y);
    assert!(h.rect("s2").y > h.rect("p").y);
    assert!(h.texts().iter().any(|t| t.contains("loose")));
    eval(&mut h, "document.getElementById('s').focus()");
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("a")));
    assert_eq!(h.rect("after").y, h.rect("d").height);
    h.page.check_incremental().unwrap();
}

/// The disclosure symbols of the page: the triangle of a closed element is higher than it is wide.
fn marks(h: &Harness) -> Vec<&'static str> {
    let triangle = |i: &DisplayItem| match i {
        DisplayItem::PushClipPolygon { points, .. } if points.len() == 3 => {
            let size = |f: fn(&gloria::geom::Point) -> f32| points.iter().map(f).fold(f32::MIN, f32::max) - points.iter().map(f).fold(f32::MAX, f32::min);
            Some(if size(|p| p.x) > size(|p| p.y) { "open" } else { "closed" })
        }
        _ => None,
    };
    h.page.display_list().items.iter().filter_map(triangle).collect()
}

#[test]
fn the_summary_has_a_disclosure_marker() {
    let mut h = harness(&format!(
        "{PLAIN}<style>.plain > summary {{ list-style: none }}</style><details id=d><summary id=s>More</summary>x</details>
         <details class=plain><summary id=n>None</summary></details><details id=two><summary>a</summary><summary id=s2>b</summary></details>"
    ));
    // The marker of `list-style: none` does not show.
    assert_eq!(marks(&h), ["closed", "closed"]);
    assert_eq!(eval(&mut h, "const s = (id) => getComputedStyle(document.getElementById(id)).display; return [s('s'), s('n'), s('s2')]"), r#"["list-item","list-item","block"]"#);
    eval(&mut h, "document.getElementById('d').open = true");
    h.settle();
    assert_eq!(marks(&h), ["open", "closed"]);
    // The marker does not change the number of a list item.
    let mut h = harness(&format!("{PLAIN}<ol><li>a</li><details open><summary>s</summary></details><li id=b>b</li></ol>"));
    assert!(h.texts().join("|").contains("2."), "{:?}", h.texts());
    h.page.check_incremental().unwrap();
}

#[test]
fn an_element_without_a_summary_shows_one() {
    let mut h = harness(&format!("{PLAIN}<details id=d><div id=p>content</div></details>"));
    assert!(h.texts().iter().any(|t| t == "Details"), "{:?}", h.texts());
    assert_eq!(marks(&h), ["closed"]);
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
    // A click on the summary of the user agent has the `details` element as its target.
    h.click(30.0, 10.0);
    assert!(h.page.dom().has_attr(h.id("d"), "open"));
    assert_eq!(marks(&h), ["open"]);
    assert_eq!(h.rect("p").y, 20.0);
    // A click on the content does not close the element.
    h.click_id("p");
    assert!(h.page.dom().has_attr(h.id("d"), "open"));
    h.click(30.0, 10.0);
    assert!(!h.page.dom().has_attr(h.id("d"), "open"));
    h.page.check_incremental().unwrap();
}

#[test]
fn a_change_of_the_state_fires_one_toggle_event_in_a_task() {
    let mut h = harness(&format!("{PLAIN}{LOG}<details id=d><summary id=s>More</summary><p>text</p></details><details id=e open><summary>x</summary></details>"));
    // A click: the event comes in a task after the task of the click.
    eval(&mut h, "document.getElementById('s').click(); globalThis.atClick = [document.getElementById('d').open, log.length]");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return atClick"), "[true,0]");
    assert_eq!(eval(&mut h, "return log.splice(0)"), r#"["d,closed,open,true,false,false"]"#);
    // The keys Enter and Space of the summary.
    // The pointer gives the focus to the summary. Then the keys Enter and Space do the same as a click.
    h.click_id("s");
    tasks(&mut h);
    h.key("Enter");
    tasks(&mut h);
    h.key("Space");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return log.splice(0)"), r#"["d,open,closed,true,false,false","d,closed,open,true,false,false","d,open,closed,true,false,false"]"#);
    eval(&mut h, "document.getElementById('d').open = true");
    tasks(&mut h);
    eval(&mut h, "log.splice(0)");
    // Two changes in one task give one event with the first old state. An element that changed back gets no event.
    eval(&mut h, "const d = document.getElementById('d'), e = document.getElementById('e'); d.open = false; d.open = true; d.removeAttribute('open'); e.open = false; e.setAttribute('open', 'x'); e.setAttribute('open', 'y')");
    assert_eq!(eval(&mut h, "return log"), "[]");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return log.splice(0)"), r#"["d,open,closed,true,false,false"]"#);
    // A listener that cancels the `click` event of the summary keeps the state.
    eval(&mut h, "document.getElementById('s').addEventListener('click', (e) => e.preventDefault())");
    h.click_id("s");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return [log.length, document.getElementById('d').open, typeof document.getElementById('d').ontoggle]"), r#"[0,false,"object"]"#);
    assert_eq!(eval(&mut h, "const e = new ToggleEvent('toggle', { oldState: 'a', newState: 'b' }); return [e.oldState, e.newState, new ToggleEvent('x').oldState, String(e)]"), r#"["a","b","","[object ToggleEvent]"]"#);
}

#[test]
fn only_one_element_of_a_name_group_is_open() {
    let mut h = harness(&format!(
        "{PLAIN}{LOG}<details id=a name=g open><summary id=sa>a</summary>A</details><details id=b name=g open><summary id=sb>b</summary>B</details>
         <details id=c name=g><summary id=sc>c</summary>C</details><details id=other name=h open><summary>o</summary></details><details id=none open><summary>n</summary></details>"
    ));
    let open = |h: &mut Harness| eval(h, "return ['a', 'b', 'c', 'other', 'none'].filter((id) => document.getElementById(id).open).join()");
    // The parser put two open elements into the tree: the second one closed.
    assert_eq!(open(&mut h), r#""a,other,none""#);
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return log.splice(0)"), r#"["b,open,closed,true,false,false"]"#);
    h.click_id("sc");
    assert_eq!(open(&mut h), r#""c,other,none""#);
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return log.splice(0).sort()"), r#"["a,open,closed,true,false,false","c,closed,open,true,false,false"]"#);
    eval(&mut h, "document.getElementById('b').open = true");
    assert_eq!(open(&mut h), r#""b,other,none""#);
    // An open element that gets the name of the group closes. An element without a name is in no group.
    eval(&mut h, "document.getElementById('other').name = 'g'; document.getElementById('none').setAttribute('name', '')");
    assert_eq!(open(&mut h), r#""b,none""#);
    // An open element that comes into the tree closes if the group has an open element.
    eval(&mut h, "const d = document.createElement('details'); d.id = 'late'; d.name = 'g'; d.open = true; document.body.appendChild(d); globalThis.late = d.open");
    assert_eq!(eval(&mut h, "return [late, document.getElementById('b').open]"), "[false,true]");
    h.settle();
    h.page.check_incremental().unwrap();
}
