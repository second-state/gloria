//! The property `zoom` (CSS Viewport 1, section 5; `src/zoom.rs`). The numbers are the ones of Chrome.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::DisplayItem;

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}<style>p{{margin:0}}</style>{html}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_value_has_the_texts_of_the_standard() {
    let mut h = page("<div id=e></div>");
    for (value, text, computed) in [
        ("2", "2", "2"),
        ("50%", "50%", "0.5"),
        ("normal", "normal", "1"),
        ("0", "0", "1"),
        ("-1", "", "1"),
        ("reset", "", "1"),
    ] {
        let code = format!("e.style.cssText = 'zoom: {value}'; [e.style.zoom, getComputedStyle(e).zoom, CSS.supports('zoom', '{value}')].join()");
        assert_eq!(js(&mut h, &code), format!("{text},{computed},{}", !text.is_empty()), "{value}");
    }
}

#[test]
fn a_zoom_is_a_factor_of_each_length() {
    // The same page with the zoom, and with lengths that are two times larger.
    let html = |outer: &str, k: f32| {
        let px = |v: f32| format!("{}px", v * k);
        format!(
            "<div style='{outer};position:relative'>
             <div style='font-size:{f};line-height:{l};letter-spacing:{one};width:{w};padding:{one};border:{one} solid red;margin:{m};border-radius:{m};
               box-shadow:{one} {one} {m} blue;background:linear-gradient(red {m},blue 50%,lime);text-indent:{m};transform:translate({m},50%) rotate(5deg)'>text in a box</div>
             <div style='display:grid;grid:{w}/{w} 1fr;gap:{m};clip-path:inset({one} round {m});filter:drop-shadow({one} {one} {one} red)'><i>a</i><b>b</b></div>
             <div style='position:absolute;left:{m};bottom:10%;width:{w};height:{m};outline:{one} solid;background:lime'></div>
             <canvas width=30 height=20 style='width:{w};object-fit:contain'></canvas></div>",
            f = px(10.0),
            l = px(14.0),
            one = px(1.0),
            m = px(4.0),
            w = px(60.0)
        )
    };
    let zoomed = page(&html("zoom:2;width:100px", 1.0));
    let large = page(&html("width:200px;font-size:40px;line-height:40px", 2.0));
    let (a, b) = (&zoomed.page.display_list().items, &large.page.display_list().items);
    assert!(a.len() > 8);
    for (a, b) in a.iter().zip(b) {
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }
    assert_eq!(a.len(), b.len());
}

#[test]
fn the_natural_size_and_the_units_have_the_zoom() {
    for (html, want) in [
        ("<div style='zoom:2'><canvas id=a width=50 height=20></canvas></div>", (100.0, 40.0)),
        ("<div style='zoom:2'><svg id=a width=10 height=10></svg></div>", (20.0, 20.0)),
        ("<div style='zoom:2'><div id=a style='width:2em;height:1rem;font-size:10px'></div></div>", (40.0, 40.0)),
        ("<div style='zoom:2;width:100px'><div id=a style='width:50%;height:calc(5px + 10px)'></div></div>", (100.0, 30.0)),
        ("<div style='zoom:2'><div style='zoom:2'><div id=a style='width:10px;height:5px'></div></div></div>", (40.0, 20.0)),
        ("<div style='zoom:2'><div id=a style='zoom:inherit;width:10px;height:5px'></div></div>", (40.0, 20.0)),
        ("<div style='zoom:2;--w:10px'><div id=a style='width:var(--w);height:5px'></div></div>", (20.0, 10.0)),
        ("<div style='width:30px;height:7px'><div id=a style='zoom:2;width:inherit;height:inherit'></div></div>", (60.0, 14.0)),
    ] {
        let r = page(html).rect("a");
        assert_eq!((r.width, r.height), want, "{html}");
    }
    // `rem` is the font size of the root element without its zoom.
    let mut h = page("<p id=a style='width:10px;height:1rem'></p>");
    assert_eq!(js(&mut h, "document.documentElement.style.zoom = 2; const r = a.getBoundingClientRect(); [r.width, r.height, getComputedStyle(a).height].join()"), "20,40,20px");
}

#[test]
fn a_script_reads_the_lengths_of_the_element() {
    let mut h = page(
        "<div style='zoom:2;position:relative;height:50px'><div id=a style='position:absolute;left:10px;top:5px;width:50px;height:20px;border:1px solid;padding:0 2px;
           font-size:10px;line-height:15px;transform:translate(5px,10%);overflow:auto'><p style='height:100px'></p></div></div>",
    );
    let code = "const s = getComputedStyle(a); [s.width, s.left, s.fontSize, s.lineHeight, s.paddingLeft, s.borderTopWidth, s.transform, s.transformOrigin, s.zoom].join(' | ')";
    assert_eq!(js(&mut h, code), "50px | 10px | 10px | 15px | 2px | 1px | matrix(1, 0, 0, 1, 5, 2.2) | 28px 11px | 1");
    assert_eq!(js(&mut h, "[a.offsetWidth, a.offsetHeight, a.offsetLeft, a.offsetTop, a.clientWidth, a.clientLeft, a.getBoundingClientRect().width].join()"), "56,22,10,5,54,1,112");
    assert_eq!(js(&mut h, "a.scrollTop = 10; a.scrollBy(0, 5); [a.scrollTop, a.scrollHeight, a.clientHeight, a.children[0].getBoundingClientRect().height].join()"), "15,100,20,200");
    assert_eq!(js(&mut h, "getSelection().selectAllChildren(a); document.designMode = 'on'; document.queryCommandValue('fontSize')"), "1");
    // The keyframes of an animation have the zoom of the element.
    assert_eq!(js(&mut h, "const an = a.animate([{ width: '10px' }, { width: '30px' }], 100); an.pause(); an.currentTime = 50; [getComputedStyle(a).width, a.getBoundingClientRect().width].join()"), "20px,52");
}

#[test]
fn the_zoom_applies_to_a_drawing_as_one() {
    let h = page("<div style='zoom:2'><svg width=10 height=10><rect width=5 height=5 stroke=lime stroke-width=2 /></svg></div>");
    let image = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Image { image, .. } = i { h.page.image(*image) } else { None }).expect("the drawing");
    let alpha = |x: usize, y: usize| image.rgba[(y * image.width as usize + x) * 4 + 3];
    assert_eq!((image.width, alpha(4, 4), alpha(11, 4), alpha(13, 4)), (20, 255, 255, 0));
}

#[test]
fn a_change_of_the_zoom_changes_the_descendants() {
    let mut h = page("<div id=a style='font-size:10px;line-height:20px'><p id=b style='width:10px'>x</p><svg id=c width=10 height=10><rect width=5 height=5 /></svg></div>");
    for (zoom, want) in [("2", "20,40,20"), ("50%", "5,10,5"), ("", "10,20,10"), ("1e9", "100000,200000,100000")] {
        let code = format!("a.style.zoom = '{zoom}'; var r = b.getBoundingClientRect(); [r.width, r.height, document.getElementById('c').getBoundingClientRect().width].join()");
        assert_eq!(js(&mut h, &code), want, "{zoom}");
        h.settle();
        h.page.check_incremental().expect("the same state as an update from nothing");
    }
}
