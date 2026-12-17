//! The properties of CSS Basic User Interface and of CSS Scrollbars: `caret-color`, `scrollbar-color`,
//! `scrollbar-gutter`, `resize`, and `field-sizing`. The user drags the thumb of a scroll bar and the resize handle.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::paint::DisplayItem;
use gloria::style::Cursor;

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const THUMB: Color = Color::rgba(96, 96, 96, 170);

/// A scroll container of 200 by 100 pixels at (0, 0) with a content of 200 by 400 pixels, and a log of the events.
const SCROLLER: &str = "<style>#s{overflow:auto;width:200px;height:100px} #in{height:400px}</style><div id=s><div id=in></div></div><input id=i>
    <script>var log = []; for (const t of ['mousedown', 'mouseup', 'click', 'scroll', 'focusin', 'focusout']) document.addEventListener(t, e => log.push(t), true);</script>";

fn rects_of(h: &Harness, color: Color) -> Vec<Rect> {
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| match i {
        DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
        _ => None,
    })
    .collect()
}

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap()
}

fn log(h: &mut Harness) -> String {
    eval(h, "log.splice(0).join(' ')")
}

#[test]
fn the_values_have_the_text_of_the_standard() {
    let mut h = harness("<p id=p style='color:rgb(1,2,3)'></p>");
    let mut both = |name: &str, value: &str| eval(&mut h, &format!("p.style.cssText = '{name}: {value}'; p.style.getPropertyValue('{name}') + ' / ' + getComputedStyle(p).getPropertyValue('{name}')"));
    for (name, value, want) in [
        ("scrollbar-gutter", "stable", "stable / stable"),
        ("scrollbar-gutter", "both-edges stable", "stable both-edges / stable both-edges"),
        ("scrollbar-gutter", "both-edges", " / auto"),
        ("scrollbar-color", "red", " / auto"),
        ("scrollbar-color", "red blue", "red blue / rgb(255, 0, 0) rgb(0, 0, 255)"),
        ("scrollbar-color", "auto", "auto / auto"),
        ("scrollbar-color", "currentcolor rgb(0 0 0 / 20%)", "currentcolor rgba(0, 0, 0, 0.2) / rgb(0, 0, 0) rgba(0, 0, 0, 0.2)"),
        ("caret-color", "auto", "auto / rgb(0, 0, 0)"),
        ("caret-color", "red", "red / rgb(255, 0, 0)"),
        ("resize", "inline", "inline / inline"),
        ("resize", "left", " / none"),
        ("field-sizing", "content", "content / content"),
        ("field-sizing", "auto", " / fixed"),
    ] {
        assert_eq!(both(name, value), want, "{name}: {value}");
    }
    // `resize` of a `textarea`, and the inheritance.
    let mut h = harness("<div style='caret-color:red;scrollbar-color:red blue;resize:both;field-sizing:content'><p id=p></p></div><textarea id=t></textarea>");
    let all = "(e => ['caretColor', 'scrollbarColor', 'resize', 'fieldSizing'].map(n => getComputedStyle(e)[n]).join('; '))";
    assert_eq!(eval(&mut h, &format!("{all}(p)")), "rgb(255, 0, 0); rgb(255, 0, 0) rgb(0, 0, 255); none; fixed");
    assert_eq!(eval(&mut h, &format!("{all}(t)")), "rgb(0, 0, 0); auto; both; fixed");
}

#[test]
fn the_caret_has_its_color() {
    let mut h = harness(&format!("{PLAIN}<input id=i style='caret-color:red'><div id=d contenteditable style='caret-color:blue'>abc</div>"));
    h.click_id("i");
    assert_eq!(rects_of(&h, RED).len(), 1);
    h.click_id("d");
    assert_eq!((rects_of(&h, RED).len(), rects_of(&h, BLUE).len()), (0, 1));
}

#[test]
fn the_scroll_bar_has_its_colors() {
    let h = harness(&format!("{PLAIN}<div style='scrollbar-color:red blue'>{SCROLLER}</div>"));
    // The page gave the track a color, so the track shows also for `overflow: auto`.
    assert_eq!(rects_of(&h, RED), [Rect::new(192.0, 2.0, 6.0, 24.0)]);
    assert_eq!(rects_of(&h, BLUE), [Rect::new(192.0, 2.0, 6.0, 96.0)]);
    // The viewport has the color of the root element.
    let h = harness(&format!("{PLAIN}<style>html{{scrollbar-color:red transparent}}</style><div style='height:2000px'></div>"));
    assert_eq!(rects_of(&h, RED).len(), 1);
    // The bars take no space, so the gutter has no width.
    let mut h = harness(&format!("{PLAIN}{SCROLLER}<style>#s{{scrollbar-gutter:stable both-edges}}</style>"));
    assert_eq!(eval(&mut h, "s.clientWidth + ' ' + document.getElementById('in').offsetWidth"), "200 200");
}

#[test]
fn the_user_drags_the_thumb() {
    let mut h = harness(&format!("{PLAIN}{SCROLLER}"));
    eval(&mut h, "i.focus(); log = []");
    h.down(195.0, 10.0);
    // The thumb moves 72 pixels for the 300 pixels of the range.
    h.moved(195.0, 34.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "100");
    assert_eq!(rects_of(&h, THUMB), [Rect::new(192.0, 26.0, 6.0, 24.0)]);
    // The pointer can leave the bar, and the thumb stops at the end of the track.
    h.moved(20.0, 290.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "300");
    h.up(20.0, 290.0);
    h.moved(20.0, 10.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "300");
    // The bar is not a part of the document: no click, and the focus stays.
    assert_eq!(log(&mut h), "mousedown scroll scroll mouseup");
}

#[test]
fn a_press_on_the_track_scrolls_by_one_page() {
    let mut h = harness(&format!("{PLAIN}{SCROLLER}"));
    h.click(195.0, 90.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "87.5");
    h.click(195.0, 90.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "175");
    h.click(195.0, 4.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "87.5");
    // A listener that cancels the press does not stop the scroll bar, as in Chrome.
    eval(&mut h, "s.onmousedown = e => e.preventDefault()");
    h.click(195.0, 90.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "175");
    // A finger does not hit the thin bar: the tap is for the content.
    eval(&mut h, "s.onmousedown = null; log = []");
    for phase in [gloria::page::TouchPhase::Start, gloria::page::TouchPhase::End] {
        h.page.handle_event(gloria::page::InputEvent::Touch { id: 1, x: 195.0, y: 90.0, phase });
    }
    h.settle();
    assert_eq!(eval(&mut h, "s.scrollTop + ' ' + log.includes('click')"), "175 true");
    // Without the scroll bars of the page, the press is for the content.
    h.page.set_scrollbars(false);
    h.click(195.0, 90.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "175");
}

#[test]
fn the_bars_of_the_viewport_of_a_frame_and_of_a_transformed_box_work() {
    // The viewport is 400 by 300 pixels.
    let mut h = harness(&format!("{PLAIN}<div style='height:3000px'></div>"));
    h.down(396.0, 10.0);
    h.moved(396.0, 1000.0);
    h.up(396.0, 1000.0);
    assert_eq!(h.page.scroll_offset().y, 2700.0);
    // The scale of the transform is in the distance.
    let mut h = harness(&format!("{PLAIN}<div style='transform:scale(1.5);transform-origin:0 0'>{SCROLLER}</div>"));
    h.down(292.5, 15.0);
    h.moved(292.5, 51.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "100");
    // The drag goes on when the pointer leaves the frame, and when it goes over a frame.
    let mut h = harness(&format!("{PLAIN}<iframe id=f style='display:block;border:0;width:200px;height:100px' srcdoc='<body style=margin:0><div style=height:400px>'></iframe>"));
    h.down(195.0, 10.0);
    h.moved(300.0, 34.0);
    assert_eq!(eval(&mut h, "f.contentWindow.scrollY"), "100");
    h.up(300.0, 34.0);
    h.moved(195.0, 10.0);
    assert_eq!(eval(&mut h, "f.contentWindow.scrollY"), "100");
    let mut h = harness(&format!("{PLAIN}{SCROLLER}<iframe style='position:absolute;left:200px;top:0;border:0;width:100px;height:100px' srcdoc=x></iframe>"));
    h.down(195.0, 10.0);
    h.moved(250.0, 34.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "100");
    h.up(250.0, 34.0);
    h.moved(195.0, 10.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "100");
}

/// The lines of the resize handles.
fn handles(h: &Harness) -> usize {
    h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Line { from, to, .. } if from.x != to.x && from.y != to.y)).count() / 2
}

#[test]
fn the_user_drags_the_resize_handle() {
    // The expected sizes are the ones of Chrome.
    let mut h = harness(&format!(
        "{PLAIN}<textarea id=t style='position:absolute;left:0;top:0;width:100px;height:50px'>a</textarea>
        <div id=r style='position:absolute;left:150px;top:0;width:100px;height:50px;border:5px solid;padding:3px;overflow:auto;resize:both;max-height:90px'>a</div>
        <div id=h style='position:absolute;left:0;top:150px;width:100px;height:50px;overflow:hidden;resize:horizontal;direction:rtl'>a</div>
        <div id=b style='position:absolute;left:200px;top:150px;width:100px;height:50px;overflow:auto;resize:both;border:4px solid;box-sizing:border-box'></div>
        <div id=v style='position:absolute;left:300px;top:150px;width:50px;height:50px;resize:both'>x</div>"
    ));
    assert_eq!(handles(&h), 4);
    let drag = |h: &mut Harness, id: &str, from: (f32, f32), to: (f32, f32)| {
        h.down(from.0, from.1);
        h.moved(to.0, to.1);
        h.up(to.0, to.1);
        eval(h, &format!("{id}.style.width + ' ' + {id}.style.height + ' ' + {id}.offsetWidth + ' ' + {id}.offsetHeight"))
    };
    assert_eq!(drag(&mut h, "t", (92.0, 42.0), (132.0, 72.0)), "140px 80px 140 80");
    // The smallest size is the size of the handle.
    assert_eq!(drag(&mut h, "t", (132.0, 72.0), (0.0, 0.0)), "15px 15px 15 15");
    // The handle is in the border. The limits of the style apply to the box and not to the new value.
    assert_eq!(drag(&mut h, "r", (255.0, 55.0), (275.0, 65.0)), "120px 60px 136 76");
    assert_eq!(drag(&mut h, "r", (275.0, 65.0), (275.0, 265.0)), "120px 260px 136 106");
    // From right to left, the handle is at the left side. One axis changes.
    assert_eq!(drag(&mut h, "h", (4.0, 196.0), (14.0, 210.0)), "90px 50px 90 50");
    assert_eq!(drag(&mut h, "b", (290.0, 190.0), (300.0, 200.0)), "110px 60px 110 60");
    // A box that does not clip its content has no handle.
    assert_eq!(drag(&mut h, "v", (345.0, 195.0), (355.0, 205.0)), "50px 50px 50 50");
    // A listener can cancel the press.
    eval(&mut h, "b.onmousedown = e => e.preventDefault()");
    assert_eq!(drag(&mut h, "b", (300.0, 200.0), (310.0, 210.0)), "110px 60px 110 60");
}

#[test]
fn a_script_removes_the_element_during_the_drag() {
    let mut h = harness(&format!("{PLAIN}<div id=w><textarea id=t style='width:100px;height:50px'></textarea></div>"));
    eval(&mut h, "var count = 0; new MutationObserver(() => { count++; t.remove(); }).observe(t, {attributes: true})");
    h.down(92.0, 42.0);
    h.moved(112.0, 62.0);
    h.moved(132.0, 72.0);
    h.up(132.0, 72.0);
    assert_eq!(eval(&mut h, "count + ' ' + w.childNodes.length"), "1 0");
}

#[test]
fn a_finger_drags_the_resize_handle() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t style='width:100px;height:50px'></textarea>"));
    for (x, y, phase) in [(92.0, 42.0, gloria::page::TouchPhase::Start), (110.0, 60.0, gloria::page::TouchPhase::Move), (132.0, 72.0, gloria::page::TouchPhase::Move), (132.0, 72.0, gloria::page::TouchPhase::End)] {
        h.page.handle_event(gloria::page::InputEvent::Touch { id: 1, x, y, phase });
    }
    h.settle();
    assert_eq!(eval(&mut h, "t.offsetWidth + ' ' + t.offsetHeight"), "140 80");
}

#[test]
fn the_cursor_over_the_parts_of_a_box() {
    let h = harness(&format!("{PLAIN}<textarea id=t style='width:100px;height:50px;resize:horizontal'></textarea><div style='position:absolute;top:100px;cursor:pointer'>{SCROLLER}</div>"));
    assert_eq!(h.page.cursor_at(20.0, 20.0), Cursor::Text);
    assert_eq!(h.page.cursor_at(95.0, 45.0), Cursor::ColResize);
    assert_eq!(h.page.cursor_at(100.0, 150.0), Cursor::Pointer);
    assert_eq!(h.page.cursor_at(195.0, 150.0), Cursor::Default);
}

#[test]
fn field_sizing_gives_a_control_the_size_of_its_content() {
    // A character is 10 pixels wide, and a line is 20 pixels high.
    let mut h = harness(&format!(
        "{PLAIN}<style>input,textarea,select{{field-sizing:content;display:block}}</style>
        <input id=a value=Hello><input id=b placeholder='A placeholder'><input id=c><input id=d value=Hello style='width:100px'>
        <input id=e value=Hello style='min-width:80px'><input id=f type=password value=abc><input id=g value=Hello style='max-width:30px'>
        <textarea id=j style='resize:none'>one</textarea><textarea id=k rows=9 cols=50>one\ntwo long line\nthree</textarea><textarea id=l></textarea>
        <textarea id=m style='width:100px'>a long text with more lines</textarea><textarea id=n placeholder='type here'></textarea>
        <textarea id=o style='max-width:120px'>a long text with more lines</textarea><textarea id=q>x\n</textarea>
        <select id=r style='padding:0'><option>a<option>a very long option</select>
        <select id=u multiple><option>a<option>b<option>c<option>d<option>e<option>f</select>"
    ));
    let mut size = |id: &str| eval(&mut h, &format!("{id}.offsetWidth + 'x' + {id}.offsetHeight"));
    for (id, want) in [
        ("a", "50x20"), ("b", "130x20"), ("c", "1x20"), ("d", "100x20"), ("e", "80x20"), ("f", "30x20"), ("g", "30x20"),
        ("j", "30x20"), ("k", "130x60"), ("l", "1x20"), ("m", "100x60"), ("n", "90x20"), ("o", "120x60"), ("q", "10x40"),
        ("r", "26x22"), ("u", "14x150"),
    ] {
        assert_eq!(size(id), want, "{id}");
    }
    // A control with `display: block` has its own width too, and not the width of its container.
    assert_eq!(eval(&mut h, "a.style.fieldSizing = 'fixed'; a.offsetWidth"), "206");
    eval(&mut h, "a.style.fieldSizing = ''");
    h.settle();
    // The control grows while the user types, and its text does not move for the caret.
    h.click_id("a");
    h.key("End");
    h.text(" you");
    assert_eq!(h.rect("a").width, 90.0);
    let text = |h: &Harness| h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Text { origin, text, .. } if text == "Hello you" => Some(origin.x),
        _ => None,
    });
    assert_eq!(text(&h), Some(0.0));
    assert_eq!(rects_of(&h, Color::BLACK), [Rect::new(89.0, 0.0, 1.0, 20.0)]);
    h.click_id("j");
    h.key("End");
    h.key("Enter");
    assert_eq!((h.value("j").as_str(), h.rect("j").height), ("one\n", 40.0));
}

/// Goes `ms` milliseconds forward in steps of 10 ms, with a frame for each.
fn run(h: &mut Harness, ms: u32) {
    for _ in 0..ms / 10 {
        h.clock.advance(10.0);
        h.page.pump();
    }
}

#[test]
fn the_thumb_moves_at_once_and_the_container_snaps_after_the_drag() {
    let html = "<style>#s{scroll-behavior:smooth;scroll-snap-type:y mandatory} #in div{height:80px;scroll-snap-align:start}</style>
        <script>var ends = 0; document.getElementById('in').innerHTML = '<div></div>'.repeat(5); s.addEventListener('scrollend', () => ends++)</script>";
    let mut h = harness(&format!("{PLAIN}{SCROLLER}{html}"));
    h.down(195.0, 10.0);
    h.moved(195.0, 34.0);
    // Not smooth, and no snap while the user holds the thumb.
    assert_eq!(eval(&mut h, "s.scrollTop + ' ' + ends"), "100 0");
    run(&mut h, 1000);
    assert_eq!(eval(&mut h, "s.scrollTop + ' ' + ends"), "100 0");
    h.up(195.0, 34.0);
    run(&mut h, 2000);
    assert_eq!(eval(&mut h, "s.scrollTop + ' ' + ends"), "80 1");
}

#[test]
fn a_press_on_the_track_snaps_in_its_direction() {
    let items = "<div style='height:80px;scroll-snap-align:start'></div>".repeat(6);
    let mut h = harness(&format!(
        "{PLAIN}<style>#s{{overflow:auto;width:200px;height:100px;scroll-behavior:smooth;scroll-snap-type:y mandatory}}</style><div id=s>{items}</div>"
    ));
    h.click(195.0, 90.0);
    assert_eq!(eval(&mut h, "s.scrollTop"), "87.5");
    run(&mut h, 1000);
    // The nearest position is 80, and it is in the direction of the scroll.
    assert_eq!(eval(&mut h, "s.scrollTop"), "80");
    // The viewport has the same rules.
    let items = "<div style='height:280px;scroll-snap-align:start'></div>".repeat(6);
    let mut h = harness(&format!("{PLAIN}<style>html{{scroll-behavior:smooth;scroll-snap-type:y mandatory}}</style>{items}"));
    h.down(396.0, 10.0);
    h.moved(396.0, 40.0);
    let held = h.page.scroll_offset().y;
    run(&mut h, 500);
    assert!(held > 0.0 && h.page.scroll_offset().y == held);
    h.up(396.0, 40.0);
    run(&mut h, 2000);
    assert_eq!(h.page.scroll_offset().y % 280.0, 0.0);
}

#[test]
fn the_resize_handle_writes_the_size_without_the_zoom() {
    let mut h = harness(&format!("{PLAIN}<div style='zoom:2'><textarea id=t style='width:60px;height:30px'></textarea></div>"));
    h.down(112.0, 52.0);
    h.moved(132.0, 72.0);
    h.up(132.0, 72.0);
    assert_eq!(eval(&mut h, "t.style.width + ' ' + t.style.height + ' ' + t.getBoundingClientRect().width"), "70px 40px 140");
}

/// A positioned box in a scroll container that makes no stacking context paints after the container. The scroll bar
/// of the container paints after that box, and it takes the press.
#[test]
fn a_positioned_child_does_not_cover_the_scroll_bar() {
    for (outer, inner, covers) in [
        ("", "position:relative", false),
        ("", "position:relative;z-index:3", false),
        ("", "opacity:0.99", false),
        ("position:relative", "position:absolute;top:0;left:0;width:200px;z-index:1", false),
        ("", "position:relative;z-index:-1", false),
        ("float:left", "position:relative", false),
        // A box out of the container that is above the container is above its scroll bar.
        ("", "position:relative\"></div></div><div style=\"position:absolute;z-index:9;top:0;left:0;width:200px;height:90px;background:red", true),
    ] {
        let html = format!("<style>#s{{overflow:auto;width:200px;height:100px}} .in{{height:400px;background:red}}</style><div id=s style=\"{outer}\"><div class=in style=\"{inner}\"></div></div>");
        let mut h = harness(&format!("{PLAIN}{html}"));
        let colors: Vec<Color> = h.page.display_list().items.iter().filter_map(|i| match i {
            DisplayItem::Rect { color, .. } if *color == RED || *color == THUMB => Some(*color),
            _ => None,
        })
        .collect();
        assert_eq!(colors.iter().filter(|c| **c == THUMB).count(), 1, "{outer} {inner}");
        assert_eq!(colors.last(), Some(if covers { &RED } else { &THUMB }), "{outer} {inner}");
        h.down(196.0, 10.0);
        h.moved(196.0, 40.0);
        h.up(196.0, 40.0);
        h.settle();
        let top: f32 = eval(&mut h, "document.getElementById('s').scrollTop").parse().unwrap();
        assert_eq!(top > 50.0, !covers, "{outer} {inner}: {top}");
    }
}

/// A text area of 100 by 50 pixels at (0, 0) with ten lines of 10 pixels.
const TEXT_AREA: &str = "<style>textarea{position:absolute;left:0;top:0;width:100px;height:50px;font:10px/10px monospace;padding:0;border:0;resize:none}</style>
    <textarea id=t>0\n1\n2\n3\n4\n5\n6\n7\n8\n9</textarea>
    <script>var log = []; for (const t of ['scroll', 'scrollend']) t_.addEventListener(t, e => log.push(t + t_.scrollTop));</script>";

fn text_area(style: &str) -> Harness {
    harness(&format!("{PLAIN}{}", TEXT_AREA.replace("id=t>", &format!("id=t_ style='{style}'>"))))
}

/// The places of the text items, relative to the first line.
fn first_line(h: &Harness) -> f32 {
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| if let DisplayItem::Text { text, origin, .. } = i { text.parse::<f32>().ok().map(|n| origin.y - 10.0 * n) } else { None }).next().unwrap()
}

#[test]
fn the_text_of_a_text_area_has_a_scroll_bar() {
    let mut h = text_area("");
    let top = first_line(&h);
    // The track has 46 pixels, and one half of the text shows.
    assert_eq!(rects_of(&h, THUMB), [Rect::new(92.0, 2.0, 6.0, 23.0)]);
    h.down(95.0, 10.0);
    h.moved(95.0, 21.5);
    assert_eq!(eval(&mut h, "t_.scrollTop + ' ' + document.activeElement.localName"), "25 body");
    assert_eq!(first_line(&h), top - 25.0);
    h.up(95.0, 21.5);
    h.settle();
    assert_eq!(log(&mut h), "scroll25 scrollend25");
    // A press on the track scrolls by one page, and the wheel stops at the end of the text.
    h.down(95.0, 47.0);
    h.up(95.0, 47.0);
    assert_eq!(eval(&mut h, "String(t_.scrollTop)"), "50");
    h.page.handle_event(gloria::page::InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: -20.0 });
    assert_eq!(eval(&mut h, "String(t_.scrollTop)"), "30");
    // A text that fits has no bar, and the offset goes into the new range.
    eval(&mut h, "t_.value = '0\\n1'");
    h.settle();
    assert_eq!((rects_of(&h, THUMB).len(), first_line(&h)), (0, top));
    assert_eq!(eval(&mut h, "t_.scrollTop + ' ' + t_.scrollHeight"), "0 50");
}

#[test]
fn the_overflow_of_a_text_area_decides_about_its_bar() {
    // `hidden`: a script scrolls, and the user does not.
    let mut h = text_area("overflow:hidden");
    assert!(rects_of(&h, THUMB).is_empty());
    h.page.handle_event(gloria::page::InputEvent::Wheel { x: 10.0, y: 10.0, dx: 0.0, dy: 20.0 });
    assert_eq!(eval(&mut h, "const before = t_.scrollTop; t_.scrollTop = 20; before + ' ' + t_.scrollTop"), "0 20");
    let h = text_area("overflow:visible");
    assert_eq!(rects_of(&h, THUMB).len(), 1);
    let h = text_area("scrollbar-width:none");
    assert!(rects_of(&h, THUMB).is_empty());
    // A text that does not wrap has the horizontal bar.
    let mut h = text_area("white-space:pre");
    assert_eq!(rects_of(&h, THUMB).len(), 1);
    eval(&mut h, "t_.value = 'a'.repeat(100)");
    h.settle();
    let bars = rects_of(&h, THUMB);
    assert_eq!((bars.len(), bars[0].y), (1, 42.0));
}

#[test]
fn the_caret_moves_the_scroll_offset_of_a_control() {
    let mut h = text_area("");
    eval(&mut h, "t_.focus(); t_.setSelectionRange(19, 19)");
    h.settle();
    assert_eq!(eval(&mut h, "String(t_.scrollTop)"), "50");
    assert_eq!(log(&mut h), "scroll50 scrollend50");
    // The text of an `input` has an offset too, and no bar.
    let mut h = harness(&format!("{PLAIN}<input id=i style='width:60px;padding:0;border:0;font:10px monospace;overflow:auto' value='{}'><input id=r dir=rtl style='width:60px;padding:0;border:0;font:10px monospace' value='{}'>", "a".repeat(40), "a".repeat(40)));
    assert!(rects_of(&h, THUMB).is_empty());
    assert_eq!(eval(&mut h, "i.scrollLeft = 1e4; r.scrollLeft = -1e4; [i.scrollWidth, i.scrollLeft, r.scrollWidth, r.scrollLeft].join()"), "201,141,200,-140");
    // A script reads the new range before the next frame.
    assert_eq!(eval(&mut h, "i.value = 'a'; [i.scrollWidth, i.scrollLeft].join()"), "60,0");
}
