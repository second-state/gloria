//! The rules and the selectors of a style sheet count in the layout limit (docs/browser-design.md, section 9, "The layout
//! limit"). A sheet with few bytes of values and many rules is refused, and the page comes back without it.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const LIMIT: usize = 8 << 20;

/// Sheets that need much more memory than their text. The first ones have large sheets, and the last ones have a sheet
/// that fits and a rule set that does not fit.
fn sheets() -> Vec<(&'static str, String)> {
    let rules = |n: usize, one: &dyn Fn(usize) -> String| (0..n).map(one).collect::<String>();
    vec![
        ("small rules", rules(40_000, &|i| format!(".a{i}{{top:0}}"))),
        ("one rule with many selectors", format!("{}{{top:0}}", vec!["*"; 200_000].join(","))),
        ("one selector with many classes", format!("{}{{top:0}}", ".b".repeat(300_000))),
        ("nested rules", format!("p{{{}}}", rules(40_000, &|i| format!("&.a{i}{{top:0}}")))),
        ("rules in @media rules", format!("{}{}{}", "@media (width>1px){".repeat(60), "a{top:0}".repeat(15_000), "}".repeat(60))),
        ("layers in a layer with a long name", format!("@layer {}{{{}}}", vec!["a"; 2000].join("."), rules(2000, &|i| format!("@layer b{i}{{}}")))),
        ("an index and few declarations", format!("{}{{top:0}}", (0..25_000).map(|i| format!("#a{i}")).collect::<Vec<_>>().join(","))),
    ]
}

fn run_frames(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        h.clock.advance(20.0);
        h.settle();
        h.page.display_list();
    }
}

fn ends(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

fn width(h: &mut Harness) -> String {
    h.page.eval("document.getElementById('top').getBoundingClientRect().width").expect("a width")
}

/// How a document gets the sheet with the URL `/s.css`, and how the sheet goes away.
const WAYS: [(&str, &str, &str); 4] = [
    ("a style element", "e = document.head.appendChild(document.createElement('style')); e.textContent = TEXT;", "e.remove();"),
    ("a link", "e = document.createElement('link'); e.rel = 'stylesheet'; e.href = '/s.css'; document.head.appendChild(e);", "e.remove();"),
    ("an import", "e = document.head.appendChild(document.createElement('style')); e.textContent = '@import url(/s.css) (width > 1px);';", "e.textContent = '';"),
    ("a shadow tree", "e = document.body.appendChild(document.createElement('div')); e.attachShadow({ mode: 'open' }).innerHTML = '<style></style><p>p</p>'; e.shadowRoot.firstChild.textContent = TEXT;", "e.remove();"),
];

#[test]
fn a_sheet_with_many_rules_above_the_limit_is_refused_and_the_page_comes_back() {
    for (kind, text) in sheets() {
        for (way, add, remove) in WAYS {
            let name = format!("{kind} in {way}");
            let mut h = empty();
            h.page.set_layout_limit(LIMIT);
            h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><style>#top { width: 77px }</style><body><p id=top>top</p></body>"));
            h.net.respond("GET", &format!("{A}/s.css"), ScriptedResponse::new(200, "text/css", text.as_bytes()));
            h.page.navigate(&format!("{A}/"));
            run_frames(&mut h, 4);
            assert_eq!((ends(&mut h), width(&mut h)), (vec![], "77".to_string()), "{name}");
            let before = h.page.layout_memory().0;
            h.page.eval(&format!("var e; const TEXT = {text:?}; {add} 0")).unwrap_or_else(|e| panic!("{name}: {e}"));
            run_frames(&mut h, 4);
            assert_eq!(ends(&mut h), [format!("{A}/")], "{name}");
            assert_eq!(width(&mut h), "0", "{name}");
            assert!(h.page.layout_memory().0 <= before, "{name}: {}", h.page.layout_memory().0);
            h.page.eval(&format!("{remove} 0")).expect("the sheet goes away");
            run_frames(&mut h, 4);
            assert_eq!((ends(&mut h), width(&mut h)), (vec![], "77".to_string()), "{name}");
            h.page.gc();
            run_frames(&mut h, 2);
            assert!(h.page.layout_memory().0 <= before + 4096, "{name}: {} and {before}", h.page.layout_memory().0);
        }
    }
}

/// A frame of another origin gets at most one half of the limit, and its refusal does not change the document around it.
#[test]
fn the_rules_of_a_foreign_frame_do_not_take_the_room_of_the_page() {
    for (name, text) in sheets() {
        let mut h = empty();
        h.page.set_layout_limit(LIMIT);
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>#top {{ width: 77px }}</style><body><p id=top>top</p><iframe src='{B}/f'></iframe></body>")));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href=/s.css><body><p>frame</p></body>"));
        h.net.respond("GET", &format!("{B}/s.css"), ScriptedResponse::new(200, "text/css", text.as_bytes()));
        h.page.navigate(&format!("{A}/"));
        run_frames(&mut h, 6);
        assert_eq!(ends(&mut h), [format!("{B}/f")], "{name}");
        assert_eq!(width(&mut h), "77", "{name}");
    }
}

/// The count has the selectors one time: 300 nested rules in a rule with 200 selectors fit in a small limit.
#[test]
fn normal_sheets_fit() {
    let parent = (0..200).map(|i| format!(".parent{i}")).collect::<Vec<_>>().join(",");
    let text = format!("{parent}{{{}}}", (0..300).map(|i| format!("& .child{i}{{color:red}}")).collect::<String>());
    let mut h = empty();
    h.page.set_layout_limit(4 << 20);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><style>{text}</style><body><p id=top>top</p></body>")));
    h.page.navigate(&format!("{A}/"));
    run_frames(&mut h, 4);
    assert_eq!(ends(&mut h), [""; 0]);
    let count = h.page.layout_memory().0;
    assert!(count < 1_500_000, "{count}");
}
