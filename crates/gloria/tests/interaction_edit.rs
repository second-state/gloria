//! Text editing in `input` and `textarea`: keys, text, the composition of an input method, the selection by the
//! pointer, the clipboard, the limits of the control, and the paint of the text.

mod common;

use common::{harness, PLAIN};
use gloria::geom::Rect;
use gloria::host::Clipboard;
use gloria::page::InputEvent;
use gloria::paint::DisplayItem;
use std::cell::RefCell;
use std::rc::Rc;

/// Each row: the value with its selection, the steps, and the value with its selection after the steps.
/// `|` is the caret. `[` is the anchor and `]` is the focus of a selection.
const ONE_LINE: &[(&str, &str, &str)] = &[
    ("ab|c", "Left", "a|bc"),
    ("ab|c", "Right", "abc|"),
    ("abc|", "Right", "abc|"),
    ("|abc", "Left", "|abc"),
    ("ab|c", "Home", "|abc"),
    ("ab|c", "End", "abc|"),
    ("ab|c", "Up", "|abc"),
    ("ab|c", "Down", "abc|"),
    ("ab|c", "Shift+Left", "a]b[c"),
    ("ab|c", "Shift+Right", "ab[c]"),
    ("ab|c", "Shift+Home", "]ab[c"),
    ("ab|c", "Shift+End", "ab[c]"),
    ("ab|c", "Shift+Right Shift+Left", "ab|c"),
    ("a[bc]d", "Left", "a|bcd"),
    ("a[bc]d", "Right", "abc|d"),
    ("a[bc]d", "Shift+Left", "a[b]cd"),
    ("one two| three", "Ctrl+Left", "one |two three"),
    ("one| two three", "Ctrl+Right", "one two| three"),
    ("one two| three", "Alt+Shift+Left", "one ]two[ three"),
    ("one two|", "Ctrl+Backspace", "one |"),
    ("one| two", "Ctrl+Delete", "one|"),
    ("ab|c", "Backspace", "a|c"),
    ("ab|c", "Delete", "ab|"),
    ("|abc", "Backspace", "|abc"),
    ("abc|", "Delete", "abc|"),
    ("a[bc]d", "Backspace", "a|d"),
    ("a]bc[d", "Delete", "a|d"),
    ("ab|c", "type:XY", "abXY|c"),
    ("a[bc]d", "type:X", "aX|d"),
    ("ab|c", "Ctrl+a", "[abc]"),
    ("ab|c", "Meta+a type:z", "z|"),
    // A cluster is one step: a letter with a combining mark, a flag of two code points, an ideograph.
    ("e\u{301}|x", "Backspace", "|x"),
    ("e\u{301}x|", "Left Left", "|e\u{301}x"),
    ("\u{1F1E8}\u{1F1F3}|", "Backspace", "|"),
    ("中文|", "Left", "中|文"),
    ("中文|字", "Shift+Left Shift+Left", "]中文[字"),
    // The clipboard.
    ("a[bc]d", "Ctrl+x", "a|d"),
    ("a[bc]d", "Ctrl+x End Ctrl+v", "adbc|"),
    ("a[bc]d", "Ctrl+c End Ctrl+v Ctrl+v", "abcdbcbc|"),
    ("a[bc]d", "Ctrl+c Ctrl+a Ctrl+v", "bc|"),
];

#[test]
fn keys_and_text_edit_a_one_line_field() {
    let mut h = harness(&format!("{PLAIN}<input id=t>"));
    for (start, steps, expected) in ONE_LINE {
        h.set_marked("t", start);
        assert_eq!(h.marked("t"), *start, "the start of the row {start:?} {steps:?}");
        h.steps(steps);
        assert_eq!(h.marked("t"), *expected, "{start:?} then {steps:?}");
    }
}

/// The text area is 10 characters wide: the text `hello world foo` has the lines `hello ` and `world foo`.
const MULTILINE: &[(&str, &str, &str)] = &[
    ("ab|c", "Enter", "ab\n|c"),
    ("ab|c", "Enter type:x Enter", "ab\nx\n|c"),
    ("hello world foo|\nbar", "Up", "hello| world foo\nbar"),
    ("he|llo world foo\nbar", "Down", "hello wo|rld foo\nbar"),
    ("he|llo world foo\nbar", "Down Down", "hello world foo\nba|r"),
    // The caret keeps its column over a short line.
    ("hello world| foo\nbar", "Down Up", "hello world| foo\nbar"),
    ("hello world foo\nba|r", "Down", "hello world foo\nbar|"),
    ("he|llo world foo\nbar", "Up", "|hello world foo\nbar"),
    ("hello wo|rld foo\nbar", "Home", "hello |world foo\nbar"),
    ("hello wo|rld foo\nbar", "End", "hello world foo|\nbar"),
    ("he|llo world foo\nbar", "End", "hello| world foo\nbar"),
    ("hello wo|rld foo\nbar", "Ctrl+Home", "|hello world foo\nbar"),
    ("hello wo|rld foo\nbar", "Ctrl+End", "hello world foo\nbar|"),
    ("hello wo|rld foo\nbar", "Shift+Down", "hello wo[rld foo\nba]r"),
    ("a\n|b", "Backspace", "a|b"),
    ("a|\nb", "Right", "a\n|b"),
    ("a\n\n|b", "Left Left", "a|\n\nb"),
];

#[test]
fn keys_and_text_edit_a_text_area() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px'></textarea>"));
    assert_eq!(h.rect("t"), Rect::new(0.0, 0.0, 100.0, 80.0));
    for (start, steps, expected) in MULTILINE {
        h.set_marked("t", start);
        assert_eq!(h.marked("t"), *start, "the start of the row {start:?} {steps:?}");
        h.steps(steps);
        assert_eq!(h.marked("t"), *expected, "{start:?} then {steps:?}");
    }
}

#[test]
fn a_replacement_of_the_host_replaces_the_selection() {
    let mut h = harness(&format!("{PLAIN}<input id=t value='teh cat'><script>var log = []; var t = document.getElementById('t');
        for (const type of ['beforeinput', 'input']) t.addEventListener(type, (e) => log.push(`${{e.type}} ${{e.inputType}} ${{e.data}} ${{e.dataTransfer}}`));</script>"));
    h.set_marked("t", "[teh] cat");
    h.page.eval("log.length = 0").unwrap();
    assert!(h.page.replace_text("the"));
    assert_eq!(h.marked("t"), "the| cat");
    // A text control has the text in `data`, and `dataTransfer` is null (Input Events, section 5.1.3).
    assert_eq!(h.page.eval("log.splice(0).join(';')").unwrap(), "beforeinput insertReplacementText the null;input insertReplacementText the null");
    // A listener can cancel the replacement.
    h.page.eval("t.addEventListener('beforeinput', (e) => e.preventDefault()); 0").unwrap();
    assert!(!h.page.replace_text("x"));
    assert_eq!(h.marked("t"), "the| cat");
    // Without a text control and without an editing host, nothing takes the text.
    h.page.eval("t.blur(); 0").unwrap();
    assert!(!h.page.replace_text("x"));
}

#[test]
fn a_composition_shows_and_is_not_in_the_value() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=abc>"));
    h.set_marked("t", "ab|c");
    h.page.handle_event(InputEvent::Composition { text: "ni".to_string(), cursor: 2 });
    h.settle();
    assert_eq!(h.value("t"), "abc");
    assert_eq!(h.texts(), ["abnic"]);
    // The composition has a line under it, from the second character to the fourth one.
    let line = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Line { from, to, .. } => Some((from.x, to.x)),
        _ => None,
    });
    assert_eq!(line, Some((20.0, 40.0)));
    assert_eq!(h.caret().map(|r| r.x), Some(40.0));
    // The input method changes the composition, then the user accepts a character.
    h.page.handle_event(InputEvent::Composition { text: "nih".to_string(), cursor: 3 });
    h.settle();
    assert_eq!(h.texts(), ["abnihc"]);
    h.text("你");
    assert_eq!(h.marked("t"), "ab你|c");
    assert_eq!(h.texts(), ["ab你c"]);

    // A composition replaces the selection. Its end without text leaves the value as it is.
    h.set_marked("t", "a[bc]d");
    h.page.handle_event(InputEvent::Composition { text: "x".to_string(), cursor: 1 });
    h.settle();
    assert_eq!(h.value("t"), "ad");
    assert_eq!(h.texts(), ["axd"]);
    h.page.handle_event(InputEvent::CompositionEnd);
    h.settle();
    assert_eq!(h.marked("t"), "a|d");
    assert_eq!(h.texts(), ["ad"]);
}

#[test]
fn the_pointer_puts_the_caret_and_selects() {
    let mut h = harness(&format!("{PLAIN}<input id=t value='hello world'>"));
    // Each character is 10 pixels wide. The place nearest to x=24 is after two characters.
    h.clock.advance(1000.0);
    h.down(24.0, 10.0);
    assert_eq!(h.marked("t"), "he|llo world");
    assert_eq!(h.caret(), Some(Rect::new(20.0, 0.0, 1.0, 20.0)));
    // A drag selects. The selection has a highlight behind the text, and no caret.
    h.moved(52.0, 10.0);
    assert_eq!(h.marked("t"), "he[llo] world");
    h.moved(8.0, 10.0);
    assert_eq!(h.marked("t"), "h]e[llo world");
    h.moved(300.0, 50.0);
    assert_eq!(h.marked("t"), "he[llo world]");
    h.up(300.0, 50.0);
    assert_eq!(h.caret(), None);
    let highlight = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Rect { rect, .. } if rect.height == 20.0 && rect.width == 90.0 => Some(*rect),
        _ => None,
    });
    assert_eq!(highlight, Some(Rect::new(20.0, 0.0, 90.0, 20.0)));
    // A move without a button does not change the selection.
    h.moved(8.0, 10.0);
    assert_eq!(h.marked("t"), "he[llo world]");

    // Two presses select a word. Three presses select all.
    h.clock.advance(1000.0);
    h.click(74.0, 10.0);
    h.clock.advance(100.0);
    h.down(74.0, 10.0);
    assert_eq!(h.marked("t"), "hello [world]");
    h.moved(12.0, 10.0);
    assert_eq!(h.marked("t"), "h]ello world[");
    h.up(12.0, 10.0);
    h.clock.advance(1000.0);
    h.click(74.0, 10.0);
    h.clock.advance(100.0);
    h.click(74.0, 10.0);
    assert_eq!(h.marked("t"), "hello [world]");
    h.clock.advance(100.0);
    h.click(74.0, 10.0);
    assert_eq!(h.marked("t"), "[hello world]");
}

#[test]
fn the_pointer_puts_the_caret_in_a_line_of_a_text_area() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px'>hello world foo\nbar</textarea>"));
    h.clock.advance(1000.0);
    h.click(31.0, 30.0);
    assert_eq!(h.marked("t"), "hello wor|ld foo\nbar");
    h.clock.advance(1000.0);
    h.click(95.0, 50.0);
    assert_eq!(h.marked("t"), "hello world foo\nbar|");
    assert_eq!(h.caret(), Some(Rect::new(30.0, 40.0, 1.0, 20.0)));
}

#[test]
fn the_caret_blinks_through_the_timer_of_the_pump() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=ab>"));
    assert_eq!(h.page.pump().next_timer, None);
    h.click(4.0, 10.0);
    assert!(h.caret().is_some());
    let pump = h.page.pump();
    let due = pump.next_timer.expect("a timer for the caret");
    assert!(!pump.needs_paint);
    h.clock.advance(due - gloria::host::Clock::now(&h.clock));
    let pump = h.page.pump();
    assert!(pump.needs_paint);
    assert_eq!(h.caret(), None);
    assert!(pump.next_timer.unwrap() > due);
    h.clock.advance(530.0);
    assert!(h.page.pump().needs_paint);
    assert!(h.caret().is_some());
    // A key shows the caret again at once.
    h.clock.advance(530.0);
    h.page.pump();
    assert_eq!(h.caret(), None);
    h.key("Right");
    assert_eq!(h.caret().map(|r| r.x), Some(10.0));
    // Without the focus there is no caret and no timer.
    h.page.focus_element(None, false);
    let pump = h.settle();
    assert_eq!(h.caret(), None);
    assert_eq!(pump.next_timer, None);
}

#[test]
fn a_one_line_field_scrolls_so_that_the_caret_shows() {
    let mut h = harness(&format!("{PLAIN}<input id=t style='width:100px'>"));
    h.click(4.0, 10.0);
    h.text("0123456789abcdef");
    let origin = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Text { origin, .. } => Some(origin.x),
        _ => None,
    });
    // The text is 160 pixels wide. The caret is at the right edge of the box of 100 pixels.
    assert_eq!(origin, Some(-61.0));
    assert_eq!(h.caret().map(|r| r.x), Some(99.0));
    h.key("Home");
    assert_eq!(h.caret().map(|r| r.x), Some(0.0));
    // The clip of the control keeps the text inside the box.
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::PushClip { rect, .. } if *rect == Rect::new(0.0, 0.0, 100.0, 20.0))));
}

#[test]
fn a_text_area_scrolls_by_the_caret_and_by_the_wheel() {
    let mut h = harness(&format!("{PLAIN}<textarea id=t cols=10 rows=2></textarea>"));
    h.click(4.0, 10.0);
    h.text("a\nb\nc\nd");
    // Four lines in a box of two lines: the last line is at the bottom.
    assert_eq!(h.caret(), Some(Rect::new(10.0, 20.0, 1.0, 20.0)));
    assert_eq!(h.texts(), ["b", "c", "d"]);
    h.page.handle_event(InputEvent::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: -100.0 });
    h.settle();
    assert_eq!(h.texts()[0], "a");
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn a_password_field_shows_bullets_and_does_not_copy() {
    let mut h = harness(&format!("{PLAIN}<input id=p type=password><input id=t>"));
    h.click_id("p");
    h.text("secret");
    assert_eq!(h.value("p"), "secret");
    assert_eq!(h.texts(), ["\u{2022}".repeat(6)]);
    assert_eq!(h.caret().map(|r| r.x), Some(60.0));
    h.steps("Ctrl+a Ctrl+c");
    h.click_id("t");
    h.key("Ctrl+v");
    assert_eq!(h.value("t"), "");
}

#[test]
fn the_placeholder_shows_while_the_value_is_empty() {
    let mut h = harness(&format!("{PLAIN}<input id=t placeholder='Your name'><textarea id=a placeholder=Notes></textarea>"));
    assert_eq!(h.texts(), ["Your name", "Notes"]);
    let color = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Text { color, .. } => Some(*color),
        _ => None,
    });
    assert_eq!(color, Some(gloria::geom::Color::rgb(117, 117, 117)));
    h.click_id("t");
    assert_eq!(h.texts(), ["Your name", "Notes"]);
    assert!(h.caret().is_some());
    h.text("x");
    assert_eq!(h.texts(), ["x", "Notes"]);
    h.key("Backspace");
    assert_eq!(h.texts(), ["Your name", "Notes"]);
}

#[test]
fn the_length_limits_are_for_the_edits_of_the_user() {
    let mut h = harness(&format!("{PLAIN}<input id=a maxlength=2 minlength=2 value=abcd>"));
    let read = "(() => [a.value, a.validity.tooLong, a.validity.tooShort, a.checkValidity()].join())()";
    assert_eq!(h.page.eval(read).unwrap(), "abcd,false,false,true");
    // A script can set a value of each length, as in Chrome.
    assert_eq!(h.page.eval(&format!("a.value = 'abcde'; {read}")).unwrap(), "abcde,false,false,true");
    // The user takes one character away: the text is still too long.
    h.click_id("a");
    h.steps("End Backspace");
    assert_eq!(h.page.eval(read).unwrap(), "abcd,true,false,false");
    h.steps("Backspace Backspace Backspace");
    assert_eq!(h.page.eval(read).unwrap(), "a,false,true,false");
    // The same value from a script is a change of the script.
    assert_eq!(h.page.eval(&format!("a.value = 'a'; {read}")).unwrap(), "a,false,false,true");
}

#[test]
fn maxlength_readonly_and_disabled_limit_the_edits() {
    let mut h = harness(&format!(
        "{PLAIN}<input id=m maxlength=3><input id=r readonly value=fixed><input id=d disabled value=off><input id=sp value='a  b'>"
    ));
    h.click_id("m");
    h.text("abcdef");
    assert_eq!(h.value("m"), "abc");
    h.steps("Shift+Left type:xyz");
    assert_eq!(h.value("m"), "abx");

    // A field that is read-only has a selection and no edits.
    h.click_id("r");
    h.steps("type:x Backspace Delete Ctrl+a");
    assert_eq!(h.marked("r"), "[fixed]");
    assert_eq!(h.caret(), None);
    h.key("Ctrl+x");
    assert_eq!(h.value("r"), "fixed");

    h.click_id("d");
    assert_eq!(h.page.focused(), None);
    h.text("x");
    assert_eq!(h.value("d"), "off");

    // The spaces of a value are not collapsed.
    assert!(h.texts().contains(&"a  b".to_string()));
}

#[test]
fn the_host_clipboard_gets_the_text() {
    struct Shared(Rc<RefCell<String>>);
    impl Clipboard for Shared {
        fn read_text(&mut self) -> Option<String> {
            Some(self.0.borrow().clone())
        }
        fn write_text(&mut self, text: &str) {
            *self.0.borrow_mut() = text.to_string();
        }
    }
    let store = Rc::new(RefCell::new("from host\nline".to_string()));
    let mut h = harness(&format!("{PLAIN}<input id=t value=abc>"));
    h.page.set_clipboard(Box::new(Shared(store.clone())));
    h.click_id("t");
    h.steps("End Ctrl+v");
    // A one-line field drops the line break.
    assert_eq!(h.value("t"), "abcfrom hostline");
    h.steps("Home Shift+Right Shift+Right Ctrl+c");
    assert_eq!(*store.borrow(), "ab");
}

#[test]
fn the_placeholder_and_the_selection_take_the_styles_of_their_pseudo_elements() {
    use gloria::geom::Color;
    let mut h = harness(&format!(
        "{PLAIN}<style>#t::placeholder{{color:#f00}} #t::selection{{background:#00f;color:#fff}}</style>
        <input id=t placeholder=hint><br><input id=u placeholder=hint>"
    ));
    let texts = |h: &common::Harness| -> Vec<(String, f32, Color)> {
        let items = &h.page.display_list().items;
        let text = |i: &DisplayItem| match i {
            DisplayItem::Text { text, origin, color, .. } => Some((text.clone(), origin.x, *color)),
            _ => None,
        };
        items.iter().filter_map(text).collect()
    };
    // The second control has the color of the style sheet of the browser.
    let hint = |color| ("hint".to_string(), 0.0, color);
    assert_eq!(texts(&h), [hint(Color::rgb(255, 0, 0)), hint(Color::rgb(117, 117, 117))]);
    h.click(4.0, 10.0);
    h.text("abcd");
    h.set_marked("t", "a[bc]d");
    h.settle();
    let black = Color::rgb(0, 0, 0);
    let white = Color::rgb(255, 255, 255);
    assert_eq!(texts(&h)[..3], [("a".to_string(), 0.0, black), ("bc".to_string(), 10.0, white), ("d".to_string(), 30.0, black)]);
    let blue = Color::rgb(0, 0, 255);
    let items = &h.page.display_list().items;
    assert!(items.iter().any(|i| matches!(i, DisplayItem::Rect { rect, color, .. } if *color == blue && rect.width == 20.0)));
}

#[test]
fn text_align_moves_the_text_the_caret_and_the_hit_test() {
    // Each character is 10 pixels wide. The text "abc" is 30 pixels wide in a box of 100 pixels.
    let origin = |h: &common::Harness| {
        h.page.display_list().items.iter().find_map(|i| match i {
            DisplayItem::Text { origin, .. } => Some(origin.x),
            _ => None,
        })
    };
    let mut h = harness(&format!("{PLAIN}<input id=t value=abc style='width:100px;text-align:center'>"));
    assert_eq!(origin(&h), Some(35.0));
    h.clock.advance(1000.0);
    h.down(47.0, 10.0);
    assert_eq!(h.marked("t"), "a|bc");
    assert_eq!(h.caret().map(|r| r.x), Some(45.0));
    h.moved(90.0, 10.0);
    assert_eq!(h.marked("t"), "a[bc]");
    h.up(90.0, 10.0);

    let mut h = harness(&format!("{PLAIN}<input id=t value=abc style='width:100px;text-align:right'>"));
    assert_eq!(origin(&h), Some(70.0));
    h.clock.advance(1000.0);
    h.down(5.0, 10.0);
    assert_eq!(h.marked("t"), "|abc");
    h.key("End");
    assert_eq!(h.caret().map(|r| r.x), Some(99.0));
    // Text that is wider than the box starts at the left edge and scrolls.
    h.text("0123456789");
    assert_eq!(h.caret().map(|r| r.x), Some(99.0));
    h.key("Home");
    assert_eq!(origin(&h), Some(0.0));

    // Each line of a text area has its own place. The placeholder has the place of the text.
    let mut h = harness(&format!("{PLAIN}<textarea id=t style='width:100px;height:60px;text-align:right'>abc\nabcde</textarea><input placeholder=abc style='width:100px;text-align:center'>"));
    let places: Vec<f32> = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Text { origin, .. } => Some(origin.x),
        _ => None,
    }).collect();
    assert_eq!(places[..2], [70.0, 50.0]);
    assert!(places[2..].iter().any(|x| x % 100.0 == 35.0), "{places:?}");
    h.down(2.0, 30.0);
    assert_eq!(h.marked("t"), "abc\n|abcde");

    // `start` and `end` follow the direction of the control.
    for (style, x) in [("direction:rtl", 70.0), ("direction:rtl;text-align:end", 0.0), ("text-align:end", 70.0), ("direction:rtl;text-align:left", 0.0)] {
        let h = harness(&format!("{PLAIN}<input id=t value=abc style='width:100px;{style}'>"));
        assert_eq!(origin(&h), Some(x), "{style}");
    }
}

/// The lines of the text area with the id `t` and the value `value`: the text items of the display list.
/// The text area is 10 characters wide (100 pixels); a wide character has the width of two.
fn area_lines(style: &str, value: &str) -> Vec<String> {
    let h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px;{style}'>{value}</textarea>"));
    h.texts()
}

#[test]
fn a_text_area_breaks_its_lines_with_the_unicode_algorithm() {
    // A line breaks at a space, and the spaces at the end of a line stay on the line. The spaces
    // that have no room on the line are not in its text item.
    assert_eq!(area_lines("", "hello world foo"), ["hello ", "world foo"]);
    assert_eq!(area_lines("", "aaaaaaaaaa   bb"), ["aaaaaaaaaa", "bb"]);
    // A line can break after a hyphen (class HY), and not at a no-break space (class GL).
    assert_eq!(area_lines("", "aaaa bbbb-cccc"), ["aaaa bbbb-", "cccc"]);
    assert_eq!(area_lines("", "aaaa\u{00A0}bbbb cc"), ["aaaa\u{00A0}bbbb ", "cc"]);
    // Punctuation stays with its word: no break before a closing parenthesis or an ideographic comma.
    assert_eq!(area_lines("", "aaaa (bbbb) c"), ["aaaa ", "(bbbb) c"]);
    assert_eq!(area_lines("", "你好世界你，好"), ["你好世界", "你，好"]);
    assert_eq!(area_lines("", "你好世界，你好"), ["你好世界，", "你好"]);
    // A word that is wider than the box breaks between two clusters (`overflow-wrap: break-word` of the control).
    assert_eq!(area_lines("", "abcdefghijklmno"), ["abcdefghij", "klmno"]);
    assert_eq!(area_lines("", "ab abcdefghijklmno"), ["ab ", "abcdefghij", "klmno"]);
    assert_eq!(area_lines("overflow-wrap:normal", "ab abcdefghijklmno pq"), ["ab ", "abcdefghijklmno", "pq"]);
    // The properties of CSS Text change the opportunities, as in the inline layout.
    assert_eq!(area_lines("word-break:break-all", "aaaa bbbbbbbb"), ["aaaa bbbbb", "bbb"]);
    assert_eq!(area_lines("word-break:keep-all;overflow-wrap:normal", "你好世界你好 你"), ["你好世界你好", "你"]);
    assert_eq!(area_lines("line-break:anywhere", "aaaa (bbbb) c"), ["aaaa (bbbb", ") c"]);
    // A line feed starts a new line, and each line breaks on its own.
    assert_eq!(area_lines("", "aaaa bbbb-cccc\ndd-ee"), ["aaaa bbbb-", "cccc", "dd-ee"]);
}

#[test]
fn the_caret_and_the_selection_follow_the_lines_of_the_algorithm() {
    // The lines are `aaaa bbbb-` and `cccc`.
    let mut h = harness(&format!("{PLAIN}<textarea id=t rows=4 style='width:100px'>aaaa bbbb-cccc</textarea>"));
    h.click(5.0, 5.0);
    // The place after the hyphen is the start of the second line.
    h.set_marked("t", "aaaa bbbb-|cccc");
    assert_eq!(h.caret(), Some(Rect::new(0.0, 20.0, 1.0, 20.0)));
    h.set_marked("t", "aaaa bbbb|-cccc");
    assert_eq!(h.caret(), Some(Rect::new(90.0, 0.0, 1.0, 20.0)));
    // The keys move in the lines.
    for (start, steps, expected) in [
        ("aa|aa bbbb-cccc", "Down", "aaaa bbbb-cc|cc"),
        ("aaaa bbbb-cc|cc", "Up", "aa|aa bbbb-cccc"),
        ("aaaa bbbb-cc|cc", "Home", "aaaa bbbb-|cccc"),
        ("aa|aa bbbb-cccc", "End", "aaaa bbbb|-cccc"),
        ("aaaa bbbb|-cccc", "Right", "aaaa bbbb-|cccc"),
        ("aaaa bbbb-|cccc", "Shift+Up", "]aaaa bbbb-[cccc"),
    ] {
        h.set_marked("t", start);
        h.steps(steps);
        assert_eq!(h.marked("t"), expected, "{start:?} then {steps:?}");
    }
    // The pointer finds a place in the second line.
    h.clock.advance(1000.0);
    h.click(21.0, 30.0);
    assert_eq!(h.marked("t"), "aaaa bbbb-cc|cc");
    // The selection has one rectangle for each line, and a short box for the line break after the first line.
    h.set_marked("t", "aaaa [bbbb-cc]cc");
    let rects: Vec<Rect> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Rect { rect, color, .. } if (color.r, color.g, color.b) == (0xb3, 0xd4, 0xfc) => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(rects, [Rect::new(50.0, 0.0, 50.0, 20.0), Rect::new(100.0, 0.0, 6.0, 20.0), Rect::new(0.0, 20.0, 20.0, 20.0)]);
}
