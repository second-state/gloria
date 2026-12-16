//! The properties of `ARIAMixin` on `Element` and on `ElementInternals` (docs/browser-design.md, section 12, "The ARIA
//! properties").

mod common;

use common::harness;

#[test]
fn the_properties_have_the_values_of_chrome() {
    let mut h = harness(include_str!("aria/elements.html"));
    let got = h.page.eval("document.getElementById('out').textContent").unwrap();
    // The cases with another result than in Chrome.
    let ours = [
        // Chrome does not have the property on `Element`.
        ("member ariaOwnsElements", "true true aria-owns= [a,b] 1 null"),
        ("a removed element of a list", "[a] [a,c]"),
        ("internals unset", "null"),
        ("internals type", "!TypeError"),
        ("internals and the attribute", "null[a]"),
        ("a mutation observer", "aria-owns:,aria-owns:q,aria-owns:,aria-owns:"),
        ("svg", "[a]"),
        // The standard keeps an element that is two times in the list.
        ("set twice one", "[a,a]"),
        // The standard has one rule for the scope. Chrome does not apply it to `ElementInternals`.
        ("internals into the shadow tree", "[a]null"),
        ("internals removed", "nullc"),
    ];
    let chrome = include_str!("aria/elements.txt");
    let mut wrong = Vec::new();
    for (got, want) in got.lines().zip(chrome.lines()) {
        let name = want.split(" => ").next().unwrap();
        if name == "names" {
            // Chrome has two properties of a draft, and not `ariaOwnsElements`.
            assert_eq!(got, want.replace("ariaActionsElements,", "").replace("ariaNotify,", "").replace("ariaOrientation,", "ariaOrientation,ariaOwnsElements,"));
            continue;
        }
        let want = ours.iter().find(|o| o.0 == name).map_or(want.to_string(), |o| format!("{name} => {}", o.1));
        if got != want {
            wrong.push(format!("got  {got}\nwant {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(got.lines().count(), chrome.lines().count());
}

/// The attack: a component refers to an element of its shadow tree from outside of the tree. The code of the page must not get
/// the element.
#[test]
fn a_property_does_not_give_an_element_of_a_closed_shadow_tree() {
    let mut h = harness("<!doctype html><div id=host></div><p id=p></p>");
    let out = h.page.eval(
        "(() => { const r = host.attachShadow({ mode: 'closed' }); r.innerHTML = '<i></i>'; const i = r.firstChild; p.ariaLabelledByElements = [i, r.host]; p.ariaActiveDescendantElement = i;
          const b = document.body.appendChild(document.createElement('button')); b.popoverTargetElement = i;
          return [p.ariaLabelledByElements.length, p.ariaLabelledByElements[0] === host, p.ariaActiveDescendantElement, b.popoverTargetElement].join(); })()",
    );
    assert_eq!(out.unwrap(), "1,true,,");
}

/// Many IDs in an attribute and many elements in a list need a time that grows with their number, not with its square.
#[test]
fn a_long_list_needs_little_time() {
    let mut h = harness("<!doctype html><p id=p></p><div id=d></div>");
    let out = h.page.eval(
        "const n = 20000, e = []; for (let i = 0; i < n; i++) { const c = document.createElement('b'); c.id = 'b' + i; d.append(c); e.push(c); }
         p.setAttribute('aria-owns', e.map((c) => c.id).join(' ')); const a = p.ariaOwnsElements.length; p.ariaOwnsElements = e; [a, p.ariaOwnsElements.length, p.ariaOwnsElements[n - 1].id].join()",
    );
    assert_eq!(out.unwrap(), "20000,20000,b19999");
}
