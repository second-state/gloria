//! The style of bidirectional text: `direction`, `unicode-bidi`, the `dir` attribute, `:dir()`, and the rules of
//! the user agent for `bdi` and `bdo` (HTML Standard, section 15.3.5).

use gloria::css::cascade::{Origin, Stylist};
use gloria::css::sheet::{parse_stylesheet, Device};
use gloria::css::ua::UA_CSS;
use gloria::dom::{Dom, DomTree, NodeId};
use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::style::{Direction, UnicodeBidi};
use std::rc::Rc;

fn styled(html: &str) -> Dom {
    let mut dom = gloria::html::parse(html);
    let mut stylist = Stylist::new(Device { width: 400.0, height: 300.0, device_pixel_ratio: 1.0, reduced_motion: false, touch: false });
    stylist.add(Origin::UserAgent, Rc::new(parse_stylesheet(UA_CSS, false)));
    for n in dom.descendants(dom.document()) {
        if dom.is_html(n, "style") {
            stylist.add(Origin::Author, Rc::new(parse_stylesheet(&dom.text_content(n), false)));
        }
    }
    stylist.style_document(&mut dom);
    dom
}

fn by_id(dom: &Dom, id: &str) -> NodeId {
    dom.descendants(dom.document()).into_iter().find(|n| dom.attr(*n, "id") == Some(id)).unwrap_or_else(|| panic!("no element {id}"))
}

fn dir(dom: &Dom, id: &str) -> (Direction, UnicodeBidi) {
    let s = dom.style(by_id(dom, id)).expect("a style");
    (s.direction, s.unicode_bidi)
}

#[test]
fn the_dir_attribute_sets_direction_and_isolates() {
    let dom = styled(
        "<div dir=rtl id=a><span id=b>x</span><span dir=LTR id=c>y</span><span dir=up id=d>z</span></div><span id=e>w</span>",
    );
    assert_eq!(dir(&dom, "a"), (Direction::Rtl, UnicodeBidi::Isolate));
    assert_eq!(dir(&dom, "b"), (Direction::Rtl, UnicodeBidi::Normal));
    assert_eq!(dir(&dom, "c"), (Direction::Ltr, UnicodeBidi::Isolate));
    // A value that is not a state inherits the direction; `[dir]` still isolates.
    assert_eq!(dir(&dom, "d"), (Direction::Rtl, UnicodeBidi::Isolate));
    assert_eq!(dir(&dom, "e"), (Direction::Ltr, UnicodeBidi::Normal));
}

#[test]
fn dir_auto_uses_the_first_strong_character() {
    let dom = styled(
        "<p dir=auto id=a> 12 \u{05E9}\u{05DC}\u{05D5}\u{05DD} abc</p>
         <p dir=auto id=b>123 abc \u{05D0}</p>
         <p dir=auto id=c>123</p>
         <div dir=rtl><p dir=auto id=d>!!</p></div>
         <div dir=auto id=e><span dir=ltr>abc</span><script>x</script>\u{0627}</div>
         <div dir=auto id=f><bdi>\u{05D0}</bdi>abc</div>
         <input dir=auto id=g value='\u{0627}bc'><textarea dir=auto id=h>abc</textarea>",
    );
    assert_eq!(dir(&dom, "a").0, Direction::Rtl);
    assert_eq!(dir(&dom, "b").0, Direction::Ltr);
    // No strong character: `ltr`, also in a parent with `rtl`.
    assert_eq!(dir(&dom, "c").0, Direction::Ltr);
    assert_eq!(dir(&dom, "d").0, Direction::Ltr);
    // The text of an element with `dir` and of a script does not count.
    assert_eq!(dir(&dom, "e").0, Direction::Rtl);
    assert_eq!(dir(&dom, "f").0, Direction::Ltr);
    assert_eq!(dir(&dom, "g"), (Direction::Rtl, UnicodeBidi::Isolate));
    assert_eq!(dir(&dom, "h"), (Direction::Ltr, UnicodeBidi::Plaintext));
}

#[test]
fn bdi_and_bdo_have_their_rules() {
    let dom = styled(
        "<div dir=rtl><bdi id=a>abc</bdi><bdi id=b>\u{05D0}</bdi><bdo id=c dir=ltr>\u{05D0}</bdo><bdo id=d>x</bdo>
         <input type=tel id=e></div>",
    );
    assert_eq!(dir(&dom, "a"), (Direction::Ltr, UnicodeBidi::Isolate));
    assert_eq!(dir(&dom, "b"), (Direction::Rtl, UnicodeBidi::Isolate));
    assert_eq!(dir(&dom, "c"), (Direction::Ltr, UnicodeBidi::IsolateOverride));
    assert_eq!(dir(&dom, "d"), (Direction::Rtl, UnicodeBidi::IsolateOverride));
    // A telephone number is `ltr` in a `rtl` document.
    assert_eq!(dir(&dom, "e").0, Direction::Ltr);
}

#[test]
fn css_sets_direction_and_unicode_bidi() {
    let dom = styled(
        "<style>#a{direction:rtl;unicode-bidi:bidi-override} #b{unicode-bidi:plaintext} #c{direction:sideways}</style>
         <div id=a><span id=b>x</span></div><p id=c dir=rtl>y</p>",
    );
    assert_eq!(dir(&dom, "a"), (Direction::Rtl, UnicodeBidi::BidiOverride));
    assert_eq!(dir(&dom, "b"), (Direction::Rtl, UnicodeBidi::Plaintext));
    // A value that is not valid is ignored.
    assert_eq!(dir(&dom, "c").0, Direction::Rtl);
}

#[test]
fn the_dir_pseudo_class_reads_the_directionality() {
    let dom = styled(
        "<style>:dir(rtl){color:red} span:dir(ltr){color:blue} :dir(up){color:green}</style>
         <div dir=rtl id=a><span id=b>x</span><span id=c dir=auto>abc</span></div><span id=d>y</span>",
    );
    let color = |id: &str| dom.style(by_id(&dom, id)).expect("a style").color;
    assert_eq!(color("a"), gloria::geom::Color::rgb(255, 0, 0));
    assert_eq!(color("b"), gloria::geom::Color::rgb(255, 0, 0));
    assert_eq!(color("c"), gloria::geom::Color::rgb(0, 0, 255));
    assert_eq!(color("d"), gloria::geom::Color::rgb(0, 0, 255));
}

fn page(html: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html(html, "about:blank");
    page.pump();
    page
}

#[test]
fn a_change_of_text_changes_the_direction_of_dir_auto() {
    let mut p = page(
        "<p dir=auto id=a><span id=s>abc</span></p><div id=b><span id=t>x</span></div>
         <script>
           document.getElementById('s').firstChild.data = '\u{05D0}';
           document.getElementById('b').setAttribute('dir', 'rtl');
           getComputedStyle(document.getElementById('a')).direction;
         </script>",
    );
    p.pump();
    let dom = p.dom();
    assert_eq!(dir(dom, "a").0, Direction::Rtl);
    assert_eq!(dir(dom, "s").0, Direction::Rtl);
    assert_eq!(dir(dom, "t").0, Direction::Rtl);
    assert!(p.check_incremental().is_ok());
}

#[test]
fn get_computed_style_gives_direction() {
    let mut p = page("<div dir=rtl id=a></div><bdo id=b dir=ltr></bdo><pre id=c></pre>");
    let out = p.eval(
        "['a','b','c'].map(id => { const s = getComputedStyle(document.getElementById(id)); return s.direction + ' ' + s.unicodeBidi; }).join(',')",
    );
    assert_eq!(out, Ok("rtl isolate,ltr isolate-override,ltr isolate".to_string()));
}
