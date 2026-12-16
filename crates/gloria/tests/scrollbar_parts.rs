//! The scroll bars with the styles of a page (`::-webkit-scrollbar` and its parts) and `::details-content`.
//! `crates/gloria-ref/tests/chrome/scrollbar-parts.html` compares the space of the bars with Chrome.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::paint::DisplayItem;

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const LIME: Color = Color::rgb(0, 255, 0);
const BLACK: Color = Color::rgb(0, 0, 0);

/// A scroll container of 110 by 100 pixels at (0, 0). Its vertical bar has a width of 10 pixels.
const BOX: &str = "<style>#s{overflow:auto;width:110px;height:100px} #in{height:400px}
    #s::-webkit-scrollbar{width:10px;height:10px;background:lime}
    #s::-webkit-scrollbar-thumb{background:red}
    #s::-webkit-scrollbar-thumb:hover{background:blue}
    #s::-webkit-scrollbar-thumb:active{background:black}</style><div id=s><div id=in></div></div>";

fn rects_of(h: &Harness, color: Color) -> Vec<Rect> {
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
        _ => None,
    })
    .collect()
}

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap_or_else(|e| panic!("{script}: {e}"))
}

#[test]
fn the_parts_have_their_styles_and_their_states() {
    let mut h = harness(&format!("{PLAIN}{BOX}"));
    assert_eq!(rects_of(&h, LIME), [Rect::new(100.0, 0.0, 10.0, 100.0)]);
    assert_eq!(rects_of(&h, RED), [Rect::new(100.0, 0.0, 10.0, 25.0)]);
    h.moved(105.0, 10.0);
    assert_eq!((rects_of(&h, RED).len(), rects_of(&h, BLUE).len()), (0, 1));
    // The track is not the thumb.
    h.moved(105.0, 60.0);
    assert_eq!((rects_of(&h, RED).len(), rects_of(&h, BLUE).len()), (1, 0));
    h.down(105.0, 10.0);
    assert_eq!(rects_of(&h, BLACK).len(), 1);
    // The thumb moves 75 pixels for the 300 pixels of the range, and it keeps its state when the pointer leaves it.
    h.moved(20.0, 35.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "100");
    assert_eq!(rects_of(&h, BLACK), [Rect::new(100.0, 25.0, 10.0, 25.0)]);
    h.up(20.0, 35.0);
    assert_eq!(rects_of(&h, RED).len(), 1);
    // A press on the track scrolls by one page.
    h.click(105.0, 99.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "187.5");
    h.page.check_incremental().unwrap();
}

#[test]
fn the_buttons_the_track_pieces_and_the_corner() {
    let css = "<style>#in{width:400px}
        #s::-webkit-scrollbar-button{display:block;width:10px;height:15px;background:blue}
        #s::-webkit-scrollbar-button:start:increment, #s::-webkit-scrollbar-button:end:decrement{display:none}
        #s::-webkit-scrollbar-track-piece:end{background:black}
        #s::-webkit-scrollbar-thumb:horizontal{background:rgb(1,2,3)}
        #s::-webkit-scrollbar-corner{background:rgb(9,9,9)}</style>";
    let mut h = harness(&format!("{PLAIN}{BOX}{css}"));
    let all = rects_of(&h, BLUE);
    assert_eq!(all[0], Rect::new(100.0, 0.0, 10.0, 15.0));
    assert_eq!(all[1], Rect::new(100.0, 75.0, 10.0, 15.0));
    assert_eq!(all[2..], [Rect::new(0.0, 90.0, 10.0, 10.0), Rect::new(90.0, 90.0, 10.0, 10.0)]);
    assert_eq!(rects_of(&h, Color::rgb(9, 9, 9)), [Rect::new(100.0, 90.0, 10.0, 10.0)]);
    assert_eq!(rects_of(&h, Color::rgb(1, 2, 3)).len(), 1);
    assert_eq!(rects_of(&h, BLACK).len(), 2);
    h.click(105.0, 80.0);
    h.click(105.0, 80.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "80");
    h.click(105.0, 5.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "40");
    h.click(95.0, 95.0);
    assert_eq!(eval(&mut h, "s.scrollLeft"), "40");
}

#[test]
fn the_size_of_the_thumb_and_the_margin_of_the_track() {
    let h = harness(&format!("{PLAIN}{BOX}<style>#in{{height:100000px}} #s::-webkit-scrollbar-thumb{{min-height:30px;border-radius:5px}} #s::-webkit-scrollbar-track{{margin:20px 0 10px}}</style>"));
    assert_eq!(rects_of(&h, RED), [Rect::new(100.0, 20.0, 10.0, 30.0)]);
    // A thumb that does not fit does not show.
    let h = harness(&format!("{PLAIN}{BOX}<style>#s::-webkit-scrollbar-thumb{{min-height:130px}}</style>"));
    assert_eq!(rects_of(&h, RED), []);
}

#[test]
fn the_viewport_a_textarea_and_the_resize_handle() {
    let mut h = harness(&format!("{PLAIN}<style>::-webkit-scrollbar{{width:12px}} ::-webkit-scrollbar-thumb{{background:red}}</style><div style='height:600px'></div>"));
    assert_eq!(rects_of(&h, RED), [Rect::new(388.0, 0.0, 12.0, 150.0)]);
    h.down(394.0, 10.0);
    h.moved(394.0, 1000.0);
    assert_eq!(h.page.scroll_offset().y, 300.0);
    let h = harness(&format!(
        "{PLAIN}<style>textarea{{width:100px;height:40px;resize:none}} textarea::-webkit-scrollbar{{width:8px}} textarea::-webkit-scrollbar-thumb{{background:red}}</style><textarea>{}</textarea>",
        "a\n".repeat(50)
    ));
    assert_eq!(rects_of(&h, RED).len(), 1);
    let h = harness(&format!("{PLAIN}<style>div{{width:100px;height:100px;overflow:hidden;resize:both}} ::-webkit-resizer{{background:red}}</style><div></div>"));
    assert_eq!(rects_of(&h, RED), [Rect::new(85.0, 85.0, 15.0, 15.0)]);
}

#[test]
fn the_space_follows_the_host_and_the_styles() {
    let width = "document.getElementById('in').offsetWidth + ' ' + s.clientWidth";
    let mut h = harness(&format!("{PLAIN}{BOX}"));
    assert_eq!(eval(&mut h, width), "100 100");
    // The host paints the bars.
    h.page.set_scrollbars(false);
    assert_eq!(eval(&mut h, width), "110 110");
    h.page.set_scrollbars(true);
    assert_eq!(eval(&mut h, width), "100 100");
    eval(&mut h, "document.querySelectorAll('style')[1]?.remove()");
    assert_eq!(h.page.check_incremental(), Ok(()));
    // The background and the borders are below the bars.
    let h = harness(&format!("{PLAIN}{BOX}<style>#s{{background:rgb(7,7,7);border:5px solid}}</style>"));
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Border { widths, .. } if widths.right == 5.0)));
    assert_eq!(rects_of(&h, Color::rgb(7, 7, 7)), [Rect::new(0.0, 0.0, 120.0, 110.0)]);
}

#[test]
fn vertical_writing_has_the_bars_at_the_physical_sides() {
    let mut h = harness(&format!("{PLAIN}{BOX}<style>#s{{writing-mode:vertical-lr}} #in{{width:400px;height:auto}}</style>"));
    assert_eq!(eval(&mut h, "s.clientWidth + ' ' + s.clientHeight + ' ' + document.getElementById('in').offsetHeight"), "110 90 90");
    h.page.check_incremental().unwrap();
}

#[test]
fn the_layout_of_deep_boxes_ends() {
    // Each level gets its bar one pass later, and the passes have a limit.
    let open = "<div class=n>".repeat(60);
    let style = "<style>.n{overflow:auto;width:100%;max-height:200px} .n::-webkit-scrollbar{width:3px;height:3px}</style>";
    let mut h = harness(&format!("{PLAIN}{style}{open}<p style='height:300px;width:380px'>"));
    assert_eq!(eval(&mut h, "document.querySelectorAll('.n').length"), "60");
    // A bar whose space makes the content fit does not go on and off forever.
    let mut h = harness(&format!(
        "{PLAIN}<style>#s{{overflow:auto;width:100px;height:100px;container-type:inline-size}} #s::-webkit-scrollbar{{width:10px}} p{{margin:0;height:200px}} @container (width < 95px){{p{{height:10px}}}}</style><div id=s><p></p></div>"
    ));
    let first = eval(&mut h, "s.clientWidth");
    assert_eq!(eval(&mut h, "s.clientWidth"), first);
}

#[test]
fn a_state_of_a_part_gives_no_style_to_an_element() {
    let mut h = harness(&format!("{PLAIN}{BOX}"));
    h.moved(105.0, 10.0);
    // The document has the styles of the parts only in the paint.
    assert_eq!(eval(&mut h, "getComputedStyle(s, '::-webkit-scrollbar-thumb').backgroundColor"), "rgb(255, 0, 0)");
    assert_eq!(eval(&mut h, "document.querySelectorAll(':vertical, :enabled, :no-button').length"), "0");
}

#[test]
fn the_content_of_details_has_a_transition() {
    let css = "<style>summary{height:10px;list-style:none} p{margin:0;height:100px}
        details::details-content{height:0;overflow:clip;transition:height 100ms linear,content-visibility 100ms allow-discrete}
        details[open]::details-content{height:100px}</style>";
    let mut h = harness(&format!("{PLAIN}{css}<details id=d><summary>a</summary><p id=p>b</p></details>"));
    let height = "d.offsetHeight + ' ' + p.checkVisibility()";
    assert_eq!(eval(&mut h, height), "10 false");
    eval(&mut h, "d.open = true");
    h.page.pump();
    h.clock.advance(50.0);
    h.page.pump();
    assert_eq!(eval(&mut h, height), "60 true");
    assert_eq!(eval(&mut h, "document.getAnimations().map(a => a.transitionProperty + a.effect.pseudoElement).sort()"), "content-visibility::details-content,height::details-content");
    h.clock.advance(60.0);
    h.page.pump();
    assert_eq!(eval(&mut h, height), "110 true");
    eval(&mut h, "d.open = false");
    h.page.pump();
    h.clock.advance(50.0);
    h.page.pump();
    // The content shows until the end of the transition.
    assert_eq!(eval(&mut h, height), "60 true");
    h.clock.advance(60.0);
    h.page.pump();
    assert_eq!(eval(&mut h, height), "10 false");
    h.page.check_incremental().unwrap();
}

/// The content size of an observer does not have the space of the bars.
#[test]
fn a_resize_observer_reads_the_size_without_the_bars() {
    let script = "<script>var sizes = []; new ResizeObserver((l) => sizes.push(l[0].contentRect.width + ' ' + l[0].contentRect.height)).observe(s)</script>";
    let mut h = harness(&format!("{PLAIN}{BOX}{script}"));
    assert_eq!(eval(&mut h, "sizes.join()"), "100 100");
    eval(&mut h, "document.getElementById('in').style.height = '50px'; 0");
    h.settle();
    assert_eq!(eval(&mut h, "sizes.join()"), "100 100,110 100");
}
