//! The date and time types and the color type of `input`: the text of a date field, the keys that step a part of
//! its value, the color well, and the request for a picker of the host (`PageEvent::PickerRequested`,
//! `Page::set_picked_value`).

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::geom::Color;
use gloria::host::ScriptedResponse;
use gloria::input::PickerKind;
use gloria::navigate::PageEvent;
use gloria::paint::DisplayItem;

const LOG: &str = "<script>var log = []; for (const el of document.querySelectorAll('input')) {
    el.addEventListener('input', () => log.push('input ' + el.id + ' ' + el.value)); el.addEventListener('change', () => log.push('change ' + el.id + ' ' + el.value)); }</script>";

fn log(h: &mut Harness) -> String {
    h.page.eval("(() => { const out = log.join(', '); log.length = 0; return out; })()").unwrap()
}

fn requests(h: &mut Harness) -> Vec<(PickerKind, String)> {
    h.page
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            PageEvent::PickerRequested { kind, value, .. } => Some((kind, value)),
            _ => None,
        })
        .collect()
}

fn focus(h: &mut Harness, id: &str) {
    let n = h.id(id);
    h.page.focus_element(Some(n), true);
    h.settle();
}

#[test]
fn text_that_is_not_a_date_gives_the_empty_value_at_the_commit() {
    let mut h = harness(&format!("{PLAIN}<input type=date id=d><input type=datetime-local id=l><input type=time id=t value=10:00><input id=x>{LOG}"));
    focus(&mut h, "d");
    h.text("2024-02-30");
    // The user sees the text. The value of the control is empty, and the control is not valid.
    assert_eq!(h.value("d"), "2024-02-30");
    assert_eq!(h.page.eval("const d = document.getElementById('d'); d.value + '|' + d.validity.badInput").unwrap(), "|true");
    focus(&mut h, "l");
    assert_eq!(h.value("d"), "");
    // The value did not change from the empty value: no `change` event.
    assert!(!log(&mut h).contains("change"));
    h.text("2024-02-29 13:45:00");
    focus(&mut h, "t");
    // The commit gives the text the normalized form.
    assert_eq!(h.value("l"), "2024-02-29T13:45");
    assert_eq!(log(&mut h).rsplit(", ").next(), Some("change l 2024-02-29T13:45"));
    h.steps("End Backspace");
    focus(&mut h, "x");
    assert_eq!(h.value("t"), "");
    assert_eq!(log(&mut h), "input t , change t ");
}

#[test]
fn the_up_and_down_keys_step_the_part_at_the_caret() {
    let mut h = harness(&format!(
        "{PLAIN}<input type=date id=d value=2024-02-29><input type=time id=t value=13:59><input type=month id=m value=2024-12><input type=week id=w value=2020-W53>
         <input type=datetime-local id=l value=2024-02-29T23:59:30><input type=date id=r value=2024-02-29 readonly><input type=date id=e>{LOG}"
    ));
    let caret = |h: &mut Harness, id: &str, at: usize| {
        focus(h, id);
        let n = h.id(id);
        h.page.set_text_selection(n, at, at);
    };
    // The day goes around in its month.
    caret(&mut h, "d", 10);
    h.key("Up");
    assert_eq!(h.value("d"), "2024-02-01");
    assert_eq!(log(&mut h), "input d 2024-02-01");
    h.key("Down");
    assert_eq!(h.value("d"), "2024-02-29");
    // The month, then the year: the day stays in the month.
    caret(&mut h, "d", 6);
    h.key("Up");
    assert_eq!(h.value("d"), "2024-03-29");
    h.steps("Down Down");
    assert_eq!(h.value("d"), "2024-01-29");
    caret(&mut h, "d", 0);
    h.key("Down");
    caret(&mut h, "d", 5);
    h.key("Up");
    assert_eq!(h.value("d"), "2023-02-28");
    // A time: the minute and the hour.
    caret(&mut h, "t", 5);
    h.key("Up");
    assert_eq!(h.value("t"), "13:00");
    caret(&mut h, "t", 1);
    h.steps("Down Down");
    assert_eq!(h.value("t"), "11:00");
    caret(&mut h, "m", 7);
    h.key("Up");
    assert_eq!(h.value("m"), "2024-01");
    // 2021 has 52 weeks.
    caret(&mut h, "w", 2);
    h.key("Up");
    assert_eq!(h.value("w"), "2021-W52");
    caret(&mut h, "l", 19);
    h.key("Up");
    caret(&mut h, "l", 11);
    h.key("Up");
    assert_eq!(h.value("l"), "2024-02-29T00:59:31");
    // The caret stays in the part.
    assert_eq!(h.marked("l"), "2024-02-29T|00:59:31");
    // A control that the user cannot change, and a control without a value, do not use the keys.
    caret(&mut h, "r", 10);
    h.key("Up");
    caret(&mut h, "e", 0);
    h.key("Up");
    assert_eq!((h.value("r"), h.value("e")), ("2024-02-29".to_string(), String::new()));
}

#[test]
fn a_click_asks_the_host_for_a_picker() {
    let mut h = harness(&format!(
        "{PLAIN}<input type=date id=d value=2024-02-29><input type=color id=c value=#FF8800><input type=time id=t disabled><input type=month id=m readonly><input id=x>{LOG}"
    ));
    h.click_id("d");
    assert_eq!(requests(&mut h), [(PickerKind::Date, "2024-02-29".to_string())]);
    h.click_id("c");
    let events = h.page.take_events();
    let rect = events.iter().find_map(|e| match e {
        PageEvent::PickerRequested { node, kind: PickerKind::Color, value, rect } if *node == h.id("c") && value == "#ff8800" => Some(*rect),
        _ => None,
    });
    assert_eq!(rect, Some(h.rect("c")));
    // The Space key and the Enter key activate the color well.
    assert_eq!(h.page.focused(), Some(h.id("c")));
    h.key("Space");
    h.key("Enter");
    assert_eq!(requests(&mut h).len(), 2);
    for id in ["t", "m", "x"] {
        h.click_id(id);
    }
    assert_eq!(requests(&mut h), []);
}

#[test]
fn the_host_gives_the_value_of_its_picker() {
    let mut h = harness(&format!("{PLAIN}<input type=date id=d><input type=color id=c><input type=time id=t disabled><input id=x>{LOG}"));
    let (d, c, t, x) = (h.id("d"), h.id("c"), h.id("t"), h.id("x"));
    assert!(h.page.set_picked_value(d, "2025-01-02"));
    assert_eq!(log(&mut h), "input d 2025-01-02, change d 2025-01-02");
    // The same value changes nothing. A value that is not a date is not accepted. The empty value clears the control.
    assert!(h.page.set_picked_value(d, "2025-01-02"));
    assert!(!h.page.set_picked_value(d, "tomorrow"));
    assert_eq!((h.value("d"), log(&mut h)), ("2025-01-02".to_string(), String::new()));
    assert!(h.page.set_picked_value(d, ""));
    assert_eq!(h.value("d"), "");
    log(&mut h);
    assert!(h.page.set_picked_value(c, "#FF0000"));
    assert_eq!(log(&mut h), "input c #ff0000, change c #ff0000");
    assert!(!h.page.set_picked_value(c, "no color"));
    // The color well shows the value.
    h.settle();
    let r = h.rect("c");
    let red = Color { r: 0xff, g: 0, b: 0, a: 0xff };
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Rect { rect, color, .. } if *color == red && rect.x >= r.x && rect.right() <= r.right())));
    // A disabled control and a control without a picker take no value.
    assert!(!h.page.set_picked_value(t, "10:00"));
    assert!(!h.page.set_picked_value(x, "text"));
    assert_eq!((h.value("t"), h.value("x")), (String::new(), String::new()));
}

#[test]
fn a_script_gets_no_picker_without_a_user_activation() {
    let mut h = harness(&format!("{PLAIN}<input type=color id=c><input type=date id=d>"));
    h.page.eval("document.getElementById('c').click(); document.getElementById('d').click(); 0").unwrap();
    h.settle();
    assert_eq!(requests(&mut h), []);
    // A listener can cancel the request of a click of the user.
    h.page.eval("document.getElementById('c').addEventListener('click', (e) => e.preventDefault()); 0").unwrap();
    h.click_id("c");
    assert_eq!(requests(&mut h), []);
}

#[test]
fn the_request_of_a_frame_has_a_place_in_the_viewport_of_the_page() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("{PLAIN}<iframe id=f src=/f style='border:0;margin:40px 0 0 50px;width:200px;height:100px'></iframe>")));
    h.net.respond("GET", &format!("{ORIGIN}/f"), ScriptedResponse::html(&format!("{PLAIN}<input type=color id=c style='margin:10px 0 0 20px' value=#00ff00>{LOG}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    let f = h.rect("f");
    // The box of the control in the viewport of the frame.
    let inner = h.page.eval_in_frame(0, "const r = document.getElementById('c').getBoundingClientRect(); [r.x, r.y, r.width, r.height].join()").unwrap();
    let inner: Vec<f32> = inner.split(',').map(|v| v.parse().unwrap()).collect();
    assert_eq!((inner[0], inner[2], inner[3]), (20.0, 50.0, 27.0));
    h.click(f.x + inner[0] + 5.0, f.y + inner[1] + 5.0);
    let events = h.page.take_events();
    let (node, rect) = events
        .iter()
        .find_map(|e| match e {
            PageEvent::PickerRequested { node, kind: PickerKind::Color, rect, .. } => Some((*node, *rect)),
            _ => None,
        })
        .expect("the frame asks for a picker");
    assert_eq!((rect.x, rect.y, rect.width, rect.height), (f.x + inner[0], f.y + inner[1], inner[2], inner[3]));
    // The value goes to the control of the frame.
    assert!(h.page.set_picked_value(node, "#0000ff"));
    assert_eq!(h.page.eval_in_frame(0, "log.join(', ')").unwrap(), "input c #0000ff, change c #0000ff");
}
