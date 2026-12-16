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

/// The rectangle of each element on the screen: the width and the height.
fn sizes(h: &mut Harness, ids: &[&str]) -> String {
    let one = |id: &&str| {
        let code = format!("(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return Math.round(r.width * 100) / 100 + ' ' + Math.round(r.height * 100) / 100 }})()");
        js(h, &code)
    };
    ids.iter().map(one).collect::<Vec<_>>().join(", ")
}

#[test]
fn a_container_gives_its_size_without_the_zoom() {
    let style = "<style>.c{container-type:inline-size;width:100px} .s{container-type:size;width:100px;height:60px}
        @container (width = 100px){.q{color:rgb(1, 2, 3)}} @container (width = 5em){.q{margin-left:1px}}</style>";
    for (html, want) in [
        ("<div class=c style='zoom:2'><p id=a class=q style='width:50cqw;height:10cqi'></p><p id=b class=q style='zoom:2;width:50cqw;height:5px'></p></div>", "100 20, 200 20"),
        ("<div style='zoom:2'><div class=c><p id=a class=q style='width:50cqw;height:1px'></p></div></div><b id=b></b>", "100 2, 0 23"),
        ("<div class=s style='zoom:2'><p id=a class=q style='width:50cqh;height:50cqb'></p></div><b id=b></b>", "60 60, 0 23"),
    ] {
        let mut h = page(&format!("{style}{html}"));
        // The inline element has the height of its font, which is not a subject of this test.
        let got = sizes(&mut h, &["a", "b"]);
        assert_eq!(got.split(", ").next(), want.split(", ").next(), "{html}");
        if want.ends_with("200 20") {
            assert_eq!(got, want, "{html}");
        }
        assert_eq!(js(&mut h, "getComputedStyle(a).color + getComputedStyle(a).marginLeft"), "rgb(1, 2, 3)1px", "{html}");
    }
}

#[test]
fn the_units_of_the_line_height_and_the_steps_have_the_zoom() {
    // The font size is 20px and the line height is 20px.
    let mut h = page(
        "<style>@property --l{syntax:'<length>';inherits:true;initial-value:3px}</style>
         <div style='zoom:2;width:100px;--l:2em'><p id=a style='width:2lh;height:2rlh'></p><p id=b style='zoom:2;width:1lh;height:1rlh'></p>
         <p id=c style='width:round(30%,20px);height:round(up,11px,5px)'></p><p id=d style='width:mod(100%,30px);height:5px'></p>
         <p id=e style='width:clamp(10px,50%,40px);height:5px'></p><p id=f style='width:var(--l);font-size:10px;height:1em'></p></div>",
    );
    assert_eq!(sizes(&mut h, &["a", "b", "c", "d", "e", "f"]), "80 80, 80 80, 80 30, 20 10, 80 10, 80 20");
    assert_eq!(js(&mut h, "[c, d, e].map((x) => getComputedStyle(x).width).join()"), "40px,10px,40px");
    assert_eq!(js(&mut h, "getComputedStyle(f).getPropertyValue('--l')"), "40px");
}

#[test]
fn the_text_properties_have_the_zoom() {
    let mut h = page(
        "<div style='zoom:2;width:200px'><p id=p style='text-indent:30px;tab-size:50px;white-space:pre;letter-spacing:3px;text-underline-offset:5px;text-decoration:underline 4px'><b id=a>x</b>&#9;<b id=b>y</b></p></div>",
    );
    assert_eq!(js(&mut h, "[a, b].map((x) => x.getBoundingClientRect().x).join()"), "60,100");
    let names = "['textIndent', 'tabSize', 'letterSpacing', 'textUnderlineOffset', 'textDecorationThickness']";
    assert_eq!(js(&mut h, &format!("{names}.map((n) => getComputedStyle(p)[n]).join()")), "30px,50px,3px,5px,4px");
}

#[test]
fn a_line_keeps_the_thickness_of_the_box_that_made_it() {
    let lines = |html: &str| -> Vec<f32> {
        let h = page(html);
        h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Line { width, .. } = i { Some(*width) } else { None }).collect()
    };
    assert_eq!(lines("<p style='text-decoration:underline 2px'><span style='zoom:3'>x</span></p>"), [2.0]);
    assert_eq!(lines("<p style='zoom:3;text-decoration:underline 2px'><span style='zoom:2'>x</span></p>"), [6.0]);
}

#[test]
fn a_change_of_the_zoom_changes_the_natural_size_of_an_image() {
    let mut h = page("<style>.z{zoom:2}</style><div id=d><canvas id=a width=30 height=20></canvas></div>");
    assert_eq!(sizes(&mut h, &["a"]), "30 20");
    js(&mut h, "d.className = 'z'");
    assert_eq!(sizes(&mut h, &["a"]), "60 40");
    h.page.check_incremental().unwrap();
}
