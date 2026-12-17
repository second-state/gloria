//! `input type=range`: a slider with a track and a thumb. The pointer and the keys change the value by steps
//! (HTML Standard, section 4.10.5.1.14). The `input` event fires for each change, and the `change` event when
//! the user commits the value.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::Rect;
use gloria::paint::DisplayItem;

/// A slider whose thumb moves 1 pixel for each unit: the content box is 116 pixels wide and the thumb is 16.
const SLIDER: &str = "<input type=range id=r style='width:116px;margin:20px'><p id=log></p>
    <script>var log = []; const r = document.getElementById('r');
    r.addEventListener('input', () => log.push('input ' + r.value)); r.addEventListener('change', () => log.push('change ' + r.value));</script>";

fn log(h: &mut Harness) -> String {
    h.page.eval("(() => { const out = log.join(', '); log.length = 0; return out; })()").unwrap()
}

/// The x of the middle of the thumb for a value from 0 to 100.
fn at(h: &Harness, value: f32) -> (f32, f32) {
    let r = h.rect("r");
    (r.x + 8.0 + value, r.y + r.height / 2.0)
}

/// The thumb: the round item of the display list in the box of the slider that has the width of the thumb (16 pixels without one half of a pixel at each side).
fn thumb(h: &Harness) -> Rect {
    let r = h.rect("r");
    h.page
        .display_list()
        .items
        .iter()
        .find_map(|i| match i {
            DisplayItem::Rect { rect, .. } if rect.width == 15.0 && rect.height == 15.0 && rect.y >= r.y - 1.0 && rect.bottom() <= r.bottom() + 1.0 => Some(Rect::new(rect.x - 0.5, rect.y - 0.5, 16.0, 16.0)),
            _ => None,
        })
        .expect("the slider has a thumb")
}

#[test]
fn the_thumb_shows_the_value() {
    let mut h = harness(&format!("{PLAIN}{SLIDER}"));
    let r = h.rect("r");
    assert_eq!((r.width, r.height), (116.0, 16.0));
    assert_eq!(thumb(&h).x, r.x + 50.0);
    h.page.eval("r.value = 80").unwrap();
    h.settle();
    assert_eq!(thumb(&h).x, r.x + 80.0);
    h.page.eval("r.min = 60").unwrap();
    h.settle();
    assert_eq!(thumb(&h).x, r.x + 50.0);
}

#[test]
fn the_pointer_drags_the_thumb() {
    let mut h = harness(&format!("{PLAIN}{SLIDER}"));
    let (x, y) = at(&h, 30.0);
    h.down(x, y);
    assert_eq!(h.value("r"), "30");
    assert_eq!(h.page.focused(), Some(h.id("r")));
    assert_eq!(log(&mut h), "input 30");
    h.moved(x + 40.0, y);
    // A move to the same value fires no event. The pointer can leave the box.
    h.moved(x + 40.2, y + 80.0);
    assert_eq!(log(&mut h), "input 70");
    h.moved(x + 400.0, y);
    assert_eq!(h.value("r"), "100");
    h.up(x + 400.0, y);
    assert_eq!(log(&mut h), "input 100, change 100");
    // A move after the release does nothing.
    h.moved(x, y);
    assert_eq!(h.value("r"), "100");
    // A press and a release at the value of the control fire no event.
    h.clock.advance(1000.0);
    let (x, y) = at(&h, 100.0);
    h.click(x, y);
    assert_eq!(log(&mut h), "");
}

#[test]
fn the_pointer_puts_the_value_on_a_step() {
    let mut h = harness(&format!("{PLAIN}<input type=range id=r min=10 max=60 step=20 style='width:116px;margin:20px'>"));
    assert_eq!(h.value("r"), "30");
    // The values are 10, 30, and 50: 2 pixels for each unit.
    let r = h.rect("r");
    h.click(r.x + 8.0 + 2.0 * 33.0, r.y + 8.0);
    assert_eq!(h.value("r"), "50");
    h.clock.advance(1000.0);
    h.click(r.x + 1.0, r.y + 8.0);
    assert_eq!(h.value("r"), "10");
}

#[test]
fn the_keys_change_the_value_by_steps() {
    let mut h = harness(&format!("{PLAIN}{SLIDER}"));
    let r = h.id("r");
    h.page.focus_element(Some(r), true);
    h.key("Right");
    assert_eq!(log(&mut h), "input 51, change 51");
    h.steps("Up Up Left Down Down");
    assert_eq!(h.value("r"), "50");
    log(&mut h);
    // A page is one tenth of the range.
    h.key("PageUp");
    assert_eq!(h.value("r"), "60");
    h.steps("PageDown PageDown");
    assert_eq!(h.value("r"), "40");
    h.key("End");
    assert_eq!(h.value("r"), "100");
    log(&mut h);
    // A key that does not change the value fires no event.
    h.steps("End Right");
    assert_eq!(log(&mut h), "");
    h.key("Home");
    assert_eq!(log(&mut h), "input 0, change 0");
    // The page does not scroll for a key of the slider.
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn the_keys_use_the_step_and_the_limits() {
    let mut h = harness(&format!(
        "{PLAIN}<input type=range id=a min=10 max=40 step=5 value=25><input type=range id=b min=0 max=1 step=any value=0.5><input type=range id=c step=0.1 max=1 value=0.2>"
    ));
    for (id, keys, value) in [("a", "Right", "30"), ("a", "End", "40"), ("a", "Home Left", "10"), ("a", "PageUp", "15"), ("b", "Right Right", "0.52"), ("b", "PageDown", "0.42"), ("c", "Right", "0.3")] {
        let n = h.id(id);
        h.page.focus_element(Some(n), true);
        h.steps(keys);
        assert_eq!(h.value(id), value, "{id} {keys}");
    }
}

#[test]
fn a_listener_can_cancel_the_change() {
    let mut h = harness(&format!(
        "{PLAIN}{SLIDER}<script>r.addEventListener('keydown', (e) => e.preventDefault()); r.addEventListener('mousedown', (e) => e.preventDefault());</script>"
    ));
    let (x, y) = at(&h, 30.0);
    h.down(x, y);
    h.moved(x + 10.0, y);
    h.up(x + 10.0, y);
    let r = h.id("r");
    h.page.focus_element(Some(r), true);
    h.key("Right");
    assert_eq!((h.value("r"), log(&mut h)), ("50".to_string(), String::new()));
}

#[test]
fn a_disabled_slider_does_not_change() {
    let mut h = harness(&format!("{PLAIN}<input type=range id=r disabled style='width:116px;margin:20px'><input type=range id=s readonly>"));
    let (x, y) = at(&h, 30.0);
    h.click(x, y);
    assert_eq!(h.value("r"), "50");
    // The `readonly` attribute does not apply to a slider.
    let s = h.id("s");
    h.page.focus_element(Some(s), true);
    h.key("Right");
    assert_eq!(h.value("s"), "51");
}

#[test]
fn a_slider_that_a_listener_removes_ends_the_drag() {
    let mut h = harness(&format!("{PLAIN}{SLIDER}<script>r.addEventListener('input', () => {{ if (r.value > 60) r.remove(); }});</script>"));
    let (x, y) = at(&h, 30.0);
    h.down(x, y);
    h.moved(x + 40.0, y);
    h.moved(x + 50.0, y);
    h.up(x + 50.0, y);
    assert_eq!(log(&mut h), "input 30, input 70");
}

#[test]
fn a_slider_goes_from_right_to_left_in_a_box_with_that_direction() {
    let mut h = harness(&format!("{PLAIN}<div dir=rtl style='width:300px'>{SLIDER}</div>"));
    // The value 50 is in the middle. The smallest value is at the right end.
    let r = h.rect("r");
    assert_eq!(thumb(&h).x, r.x + 50.0);
    h.page.eval("r.value = 10").unwrap();
    h.settle();
    assert_eq!(thumb(&h).x, r.x + 90.0);
    // A press 20 pixels from the right end of the travel gives the value 20.
    let y = r.y + r.height / 2.0;
    h.click(r.x + 8.0 + 80.0, y);
    assert_eq!(h.value("r"), "20");
    assert_eq!(log(&mut h), "input 20, change 20");
    // The left arrow goes to the larger values. The up arrow does too, as in each direction.
    h.steps("Left Left Right Up");
    assert_eq!(h.value("r"), "22");
    h.key("Home");
    assert_eq!(h.value("r"), "0");
    assert_eq!(thumb(&h).x, r.x + 100.0);
}
