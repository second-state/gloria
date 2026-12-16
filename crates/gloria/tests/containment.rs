//! Containment (CSS Containment 2), `content-visibility` with `contain-intrinsic-size`, `will-change`, `overflow: clip`
//! with `overflow-clip-margin`, and `checkVisibility`. The numbers are the ones of Chrome, except where a test says it.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::DisplayItem;

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}<style>canvas{{display:block}}p{{margin:0}}</style>{html}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The width and the height of an element.
fn size(h: &Harness, id: &str) -> (f32, f32) {
    let r = h.rect(id);
    (r.width, r.height)
}

#[test]
fn the_properties_have_the_texts_of_the_standard() {
    let mut h = page("<div id=e></div>");
    let invalid = "";
    for (name, value, text, computed) in [
        ("contain", "layout paint style", "layout style paint", "content"),
        ("contain", "paint size layout", "size layout paint", "size layout paint"),
        ("contain", "size layout style paint", "size layout style paint", "strict"),
        ("contain", "size inline-size", invalid, "none"),
        ("contain", "size size", invalid, "none"),
        ("contain", "content size", invalid, "none"),
        ("content-visibility", "auto", "auto", "auto"),
        ("contain-intrinsic-size", "10px 10px", "10px", "10px"),
        ("contain-intrinsic-size", "auto 10px 20px", "auto 10px 20px", "auto 10px 20px"),
        ("contain-intrinsic-size", "auto none", "auto none", "auto none"),
        ("contain-intrinsic-size", "auto", invalid, "none"),
        ("contain-intrinsic-size", "10%", invalid, "none"),
        ("contain-intrinsic-inline-size", "7px", "7px", "7px"),
        ("will-change", "Transform, top", "Transform, top", "Transform, top"),
        ("will-change", "auto, top", invalid, "auto"),
        ("will-change", "all", invalid, "auto"),
        ("overflow-clip-margin", "10px content-box", "content-box 10px", "content-box 10px"),
        ("overflow-clip-margin", "padding-box 0px", "0px", "0px"),
        ("overflow-clip-margin", "border-box", "border-box", "border-box"),
        ("overflow-clip-margin", "10%", invalid, "0px"),
    ] {
        let code = format!("e.style.cssText = ''; e.style.setProperty('{name}', '{value}'); e.style.getPropertyValue('{name}') + '|' + getComputedStyle(e).getPropertyValue('{name}') + '|' + CSS.supports('{name}', '{value}')");
        assert_eq!(js(&mut h, &code), format!("{text}|{computed}|{}", !text.is_empty()), "{name}: {value}");
    }
}

#[test]
fn size_containment_takes_the_content_out_of_the_size() {
    for (html, want) in [
        ("<div id=a style='contain:size;padding:2px;width:50px'>x</div>", (54.0, 4.0)),
        ("<div id=a style='float:left;contain:size;contain-intrinsic-size:30px 40px;border:1px solid'>text</div>", (32.0, 42.0)),
        ("<div id=a style='float:left;contain:inline-size;contain-intrinsic-size:30px 90px;height:7px'>text</div>", (30.0, 7.0)),
        ("<div id=a style='display:inline-flex;contain:size;contain-intrinsic-size:10px 20px'>text<b>x</b></div>", (10.0, 20.0)),
        ("<div id=a style='display:inline-grid;grid:50px/60px;contain:size;contain-intrinsic-size:10px 20px'>text</div>", (10.0, 20.0)),
        ("<div style='display:flex'><div id=a style='contain:size;contain-intrinsic-size:10px 20px'>text</div></div>", (10.0, 20.0)),
        ("<div id=a style='columns:2;width:80px;contain:size'>text<br>text</div>", (80.0, 0.0)),
        ("<div id=a style='contain:size;aspect-ratio:2;width:100px'><p style='height:200px'></p></div>", (100.0, 50.0)),
        ("<canvas id=a width=50 height=20 style='contain:size'></canvas>", (0.0, 0.0)),
        ("<canvas id=a width=50 height=20 style='contain:size;width:100px'></canvas>", (100.0, 40.0)),
        ("<button id=a style='contain:size;border:0;padding:0'>text</button>", (0.0, 0.0)),
        ("<textarea id=a style='contain:size;border:0;padding:0;height:33px;width:44px'>text</textarea>", (44.0, 33.0)),
        // The properties do not apply to an inline box and to the boxes of a table.
        ("<table cellspacing=0 cellpadding=0 style='contain:size'><td id=a style='contain:size;width:30px;height:20px'>x</table>", (30.0, 20.0)),
        ("<div style='writing-mode:vertical-rl;height:100px'><div id=a style='contain:size;contain-intrinsic-size:30px 40px;float:left'>x</div></div>", (30.0, 40.0)),
    ] {
        assert_eq!(size(&page(html), "a"), want, "{html}");
    }
    // The legend does not make the `fieldset` higher: the border is 2 pixels.
    let h = page("<fieldset id=a style='contain:size;margin:0;border:2px solid;padding:7px 0 12px;width:100px'><legend id=b style='height:20px'>leg</legend>text</fieldset>");
    assert_eq!((size(&h, "a"), h.rect("b").height), ((104.0, 23.0), 20.0));
}

#[test]
fn layout_and_paint_containment_make_a_containing_block() {
    for (contain, holds) in [("none", false), ("size", false), ("style", false), ("layout", true), ("paint", true)] {
        let h = page(&format!(
            "<div style='padding:5px;position:relative'><div id=a style='contain:{contain};height:9px'>
             <i id=b style='position:absolute;top:0;left:0'></i><i id=c style='position:fixed;top:0;left:0'></i><p id=d style='margin:3px 0;height:1px'></p></div></div>"
        ));
        let (a, b, c, d) = (h.rect("a"), h.rect("b"), h.rect("c"), h.rect("d"));
        assert_eq!((b.y == a.y, c.y == a.y, d.y == a.y + 3.0), (holds, holds, holds), "{contain}");
    }
    // Layout containment takes the baseline away.
    let y = |contain: &str| page(&format!("<div>x<span id=a style='display:inline-block;contain:{contain};width:9px;height:9px'>a</span></div>")).rect("a").y;
    assert!(y("layout") != y("paint") && y("paint") == y("none"));
    // The content is not in the scrollable overflow of the boxes around it.
    let mut h = page("<div id=s style='width:100px;height:50px;overflow:auto'><div id=a style='height:20px'><p style='height:200px'></p></div></div>");
    for (contain, height) in [("none", "200"), ("layout", "50"), ("paint", "50")] {
        assert_eq!(js(&mut h, &format!("a.style.contain = '{contain}'; String(s.scrollHeight)")), height, "{contain}");
    }
}

#[test]
fn style_containment_limits_the_counters_and_the_quotes() {
    let html = |contain: &str| {
        format!(
            "<style>.i{{counter-increment:n}} .v::before{{content:counter(n)}} .q::before{{content:open-quote}} body{{quotes:'a' 'b' 'c' 'd';counter-reset:n}}</style>
             <div class=i></div><div style='contain:{contain}'><div class='i v'></div><div class=q></div></div><div class=v></div><div class=q></div>"
        )
    };
    let texts = |html: String| -> Vec<String> {
        page(&html).page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(text.to_string()) } else { None }).collect()
    };
    assert_eq!(texts(html("none")), ["2", "a", "2", "c"]);
    // A counter that the element changes in the content is a new counter there.
    assert_eq!(texts(html("style")), ["1", "a", "1", "a"]);
}

#[test]
fn content_visibility_hidden_skips_the_content() {
    let mut h = page(
        "<div id=a style='content-visibility:hidden;padding:2px;width:60px'><button id=b>text</button></div>
         <div id=c style='content-visibility:hidden;contain-intrinsic-size:auto 100px auto 50px;float:left'>text</div>
         <p id=d style='opacity:0'>x</p><details id=e><summary id=f>s</summary><p id=g>x</p></details><div id=i style='display:contents'></div>",
    );
    assert_eq!((size(&h, "a"), size(&h, "c")), ((64.0, 4.0), (100.0, 50.0)));
    assert_eq!(js(&mut h, "b.focus(); [a.innerText, document.activeElement.nodeName, a.checkVisibility(), b.checkVisibility()].join()"), ",BODY,true,false");
    assert_eq!(js(&mut h, "[d.checkVisibility(), d.checkVisibility({ checkOpacity: true }), f.checkVisibility(), g.checkVisibility(), i.checkVisibility()].join()"), "true,false,true,false,false");
    assert_eq!(js(&mut h, "d.style.visibility = 'hidden'; [d.checkVisibility(), d.checkVisibility({ visibilityProperty: true }), document.createElement('p').checkVisibility()].join()"), "true,false,false");
    // A script shows the content and gives it the focus in one task.
    assert_eq!(js(&mut h, "a.style.contentVisibility = 'visible'; b.focus(); [a.innerText, document.activeElement.id, b.offsetHeight > 0].join()"), "text,b,true");
    // `auto` contains the box, and the engine always lays out the content. Chrome skips it away from the view.
    assert_eq!(js(&mut h, "a.style.contentVisibility = 'auto'; [b.checkVisibility({ contentVisibilityAuto: true }), b.offsetHeight > 0].join()"), "true,true");
    h.page.check_incremental().expect("the same state as an update from nothing");
}

#[test]
fn will_change_makes_the_contexts_of_the_property() {
    for (value, absolute, fixed) in [
        ("auto", false, false),
        ("top, width", false, false),
        ("opacity", false, false),
        ("position", true, false),
        ("transform", true, true),
        ("top, FILTER", true, true),
        ("contain", true, true),
    ] {
        let h = page(&format!(
            "<div style='padding:5px;position:relative'><div id=a style='will-change:{value};height:9px'>
             <i id=b style='position:absolute;top:0;left:0'></i><i id=c style='position:fixed;top:0;left:0'></i></div></div>"
        ));
        let a = h.rect("a").y;
        assert_eq!((h.rect("b").y == a, h.rect("c").y == a), (absolute, fixed), "{value}");
    }
    // A stacking context holds its descendants with a negative `z-index`: the click finds them in front of the box.
    for (value, hit) in [("auto", "a"), ("opacity", "b"), ("transform", "b"), ("mask-image", "b"), ("scroll-position", "a"), ("z-index", "a")] {
        let mut h = page(&format!("<div id=a style='will-change:{value};width:50px;height:50px'><p id=b style='position:relative;z-index:-1;height:20px'></p></div>"));
        assert_eq!(js(&mut h, "const r = a.getBoundingClientRect(); document.elementFromPoint(r.x + 5, r.y + 5).id"), hit, "{value}");
    }
}

/// The rectangles of the clips of a page.
fn clips(h: &Harness) -> Vec<(f32, f32, f32, f32)> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushClip { rect, .. } = i { Some((rect.x, rect.y, rect.width, rect.height)) } else { None }).collect()
}

#[test]
fn overflow_clip_is_not_a_scroll_container() {
    let html = |overflow: &str| {
        format!(
            "<div id=o style='width:60px;height:30px;overflow:auto'><div id=a style='overflow:{overflow};width:50px;height:20px'><p id=b style='margin:3px 0;width:200px;height:300px'></p></div></div>
             <div style='display:flex;width:20px'><div id=c style='overflow:{overflow}'><p style='width:40px;height:1px'></p></div></div>"
        )
    };
    let code = "a.scrollTop = 9; [a.scrollTop, o.scrollWidth, o.scrollHeight, b.offsetTop - a.offsetTop + a.scrollTop, c.offsetWidth].join()";
    for (overflow, want) in [("clip", "0,60,30,0,40"), ("hidden", "9,60,30,12,20"), ("clip visible", "0,60,303,0,40"), ("visible", "0,200,303,0,40")] {
        assert_eq!(js(&mut page(&html(overflow)), code), want, "{overflow}");
    }
}

#[test]
fn the_clip_margin_moves_the_edge_of_the_clip() {
    for (style, grow) in [
        ("overflow:clip", Some(0.0)),
        ("overflow:clip;overflow-clip-margin:10px", Some(10.0)),
        ("overflow:clip;overflow-clip-margin:content-box 3px", Some(-4.0)),
        ("overflow:clip;overflow-clip-margin:border-box", Some(5.0)),
        ("contain:paint;overflow-clip-margin:10px", Some(10.0)),
        ("overflow:hidden;overflow-clip-margin:10px", Some(0.0)),
        ("overflow-clip-margin:10px", None),
    ] {
        let h = page(&format!("<div id=a style='{style};width:50px;height:50px;border:5px solid;padding:7px'><p style='width:99px;height:99px;background:red'></p></div>"));
        let a = h.rect("a");
        let want = grow.map(|g| (a.x + 5.0 - g, a.y + 5.0 - g, 64.0 + 2.0 * g, 64.0 + 2.0 * g));
        assert_eq!(clips(&h).into_iter().find(|c| c.2 < 100.0), want, "{style}");
    }
}

#[test]
fn containment_changes_with_the_style() {
    let mut h = page("<div id=a style='width:50px'><p id=b style='height:20px'>x</p></div><div id=c></div>");
    for (code, height) in [("a.style.contain = 'strict'", "0"), ("a.style.containIntrinsicHeight = '7px'", "7"), ("a.style.contain = ''", "20"), ("a.style.contentVisibility = 'hidden'", "7"), ("a.style.cssText = 'will-change: transform'", "20")] {
        assert_eq!(js(&mut h, &format!("{code}; String(a.offsetHeight)")), height, "{code}");
        h.settle();
        h.page.check_incremental().expect(code);
    }
}

#[test]
fn a_grid_and_a_multi_column_container_keep_their_tracks() {
    // `contain` and `container-type` have one code path, so they give the same sizes.
    for kind in ["contain:size", "container-type:size"] {
        let grid = format!("<div id=a style='float:left;display:grid;grid:50px auto/60px auto;gap:5px;{kind}'><i>text</i><i>more</i><i>x</i></div>");
        assert_eq!(size(&page(&grid), "a"), (65.0, 55.0), "{kind}");
        let columns = format!("<div id=a style='float:left;columns:3 70px;column-gap:10px;{kind}'>text</div>");
        assert_eq!(size(&page(&columns), "a"), (230.0, 0.0), "{kind}");
        // An explicit size wins over the tracks.
        for html in [grid, columns] {
            assert_eq!(size(&page(&html.replace(kind, &format!("{kind};contain-intrinsic-size:30px 40px"))), "a"), (30.0, 40.0), "{kind}");
        }
        let table = format!("<canvas id=a width=50 height=20 style='{kind}'></canvas>");
        assert_eq!(size(&page(&table), "a"), (0.0, 0.0), "{kind}");
    }
}

#[test]
fn the_margins_of_the_content_collapse_through_a_size() {
    // The box has no formatting context of its own, so its margins are the margins of its content.
    for (css, want) in [("contain:size", 20.0), ("contain:size;contain-intrinsic-size:30px 40px", 60.0)] {
        let h = page(&format!("<div id=a style='{css}'><p style='margin:10px 0'>x</p></div><div id=b>y</div>"));
        assert_eq!((h.rect("a").y, h.rect("b").y), (10.0, want), "{css}");
    }
}

#[test]
fn a_counter_starts_again_in_a_container() {
    let texts = |html: &str| -> Vec<String> {
        page(html).page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, .. } = i { Some(text.to_string()) } else { None }).collect()
    };
    for kind in ["contain:style", "container-type:inline-size", "container-type:size"] {
        let html = format!(
            "<style>.v::before{{content:counters(c,'-')}} .k{{counter-increment:c}}</style><div style='counter-reset:c 7'>
             <div style='{kind}'><p class=v></p><p class='v k'></p><p class='v k'></p></div><p class='v k'></p></div>"
        );
        // The value from outside shows until the content changes the counter.
        assert_eq!(texts(&html), ["7", "7-1", "7-2", "8"], "{kind}");
    }
}
