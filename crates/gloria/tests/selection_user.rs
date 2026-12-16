//! The selection of the document by the user: the pointer, the keys, the paint, the events, and the clipboard.
//!
//! A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::{Color, Rect};
use gloria::host::Clipboard;
use gloria::page::Modifiers;
use gloria::paint::DisplayItem;
use std::cell::RefCell;
use std::rc::Rc;

const HIGHLIGHT: Color = Color { r: 0xb3, g: 0xd4, b: 0xfc, a: 0xff };

fn page(body: &str) -> Harness {
    // The elements with an id are variables of the scripts of the tests.
    harness(&format!("{PLAIN}<style>p{{margin:0}}</style>{body}<script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e;</script>"))
}

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap()
}

/// The selection as a script sees it: the text, and the two boundary points.
fn selection(h: &mut Harness) -> String {
    eval(
        h,
        "(() => { const s = getSelection(); if (s.rangeCount === 0) return 'none';
            const name = (n) => n.nodeType === 3 ? JSON.stringify(n.data) : n.nodeName.toLowerCase() + (n.id ? '#' + n.id : '');
            return `${s.toString()} | ${name(s.anchorNode)} ${s.anchorOffset} | ${name(s.focusNode)} ${s.focusOffset}`; })()",
    )
}

fn drag(h: &mut Harness, from: (f32, f32), to: (f32, f32)) {
    h.clock.advance(1000.0);
    h.down(from.0, from.1);
    h.moved(to.0, to.1);
    h.up(to.0, to.1);
}

/// The rectangles of the display list with a color.
fn rects(h: &Harness, color: Color) -> Vec<Rect> {
    h.page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Rect { rect, color: c, .. } if *c == color => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drag_selects_text_and_the_script_sees_the_same_selection() {
    let mut h = page(
        "<p id=p>Hello big world</p>
        <script>var log = []; document.addEventListener('selectionchange', () => log.push('change'));
        document.addEventListener('selectstart', (e) => log.push('start ' + e.target.nodeName + ' ' + e.cancelable));</script>",
    );
    drag(&mut h, (12.0, 10.0), (52.0, 10.0));
    assert_eq!(selection(&mut h), r#"ello | "Hello big world" 1 | "Hello big world" 5"#);
    assert_eq!(h.page.selected_text(), "ello");
    assert_eq!(eval(&mut h, "getSelection().direction + ' ' + getSelection().type"), "forward Range");
    // The page paints the selected part behind the text.
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(10.0, 0.0, 40.0, 20.0)]);
    let log = eval(&mut h, "log.join(',')");
    assert!(log.starts_with("start #text true,change"), "{log}");
    // A drag to the left gives a selection whose focus is before its anchor.
    drag(&mut h, (100.0, 10.0), (60.0, 10.0));
    assert_eq!(selection(&mut h), r#"big  | "Hello big world" 10 | "Hello big world" 6"#);
    assert_eq!(eval(&mut h, "getSelection().direction"), "backward");
    // A press without a move puts a collapsed selection, and the page paints nothing for it.
    h.clock.advance(1000.0);
    h.click(31.0, 10.0);
    assert_eq!(selection(&mut h), r#" | "Hello big world" 3 | "Hello big world" 3"#);
    assert_eq!(rects(&h, HIGHLIGHT), []);
    assert_eq!(h.page.selected_text(), "");
}

#[test]
fn two_presses_select_a_word_and_three_select_the_block() {
    let mut h = page("<p id=p>Hello big world</p><p>Second block</p>");
    h.clock.advance(1000.0);
    h.click(75.0, 10.0);
    h.click(75.0, 10.0);
    assert_eq!(h.page.selected_text(), "big");
    // A drag after the second press selects by words.
    h.down(75.0, 10.0);
    assert_eq!(h.page.selected_text(), "Hello big world");
    h.up(75.0, 10.0);
    h.clock.advance(1000.0);
    h.click(75.0, 10.0);
    h.down(75.0, 10.0);
    h.moved(125.0, 10.0);
    assert_eq!(h.page.selected_text(), "big world");
    h.moved(15.0, 10.0);
    assert_eq!(h.page.selected_text(), "Hello big");
    h.up(15.0, 10.0);
}

#[test]
fn the_shift_key_moves_the_focus_of_the_selection() {
    let mut h = page("<p id=p>Hello big world</p><p id=q>Second block</p>");
    h.clock.advance(1000.0);
    h.click(20.0, 10.0);
    // A press with the Shift key keeps the anchor.
    h.page.set_modifiers(Modifiers { shift: true, ..Default::default() });
    h.clock.advance(1000.0);
    h.click(50.0, 10.0);
    h.page.set_modifiers(Modifiers::default());
    assert_eq!(h.page.selected_text(), "llo");
    // The arrow keys with Shift move the focus by a character, by a word, by a line, and to the end of the line.
    h.key("Shift+Right");
    assert_eq!(h.page.selected_text(), "llo ");
    h.key("Shift+Ctrl+Right");
    assert_eq!(h.page.selected_text(), "llo big");
    h.key("Shift+Left");
    assert_eq!(h.page.selected_text(), "llo bi");
    h.key("Shift+End");
    assert_eq!(h.page.selected_text(), "llo big world");
    h.key("Shift+Down");
    assert_eq!(h.page.selected_text(), "llo big world\n\nSecond block");
    h.key("Shift+Home");
    assert_eq!(h.page.selected_text(), "llo big world");
    h.key("Shift+Up");
    assert_eq!(selection(&mut h), r#"He | "Hello big world" 2 | "Hello big world" 0"#);
    // An arrow key without Shift scrolls the page: the selection stays.
    h.key("Right");
    assert_eq!(h.page.selected_text(), "He");
    // The key of "select all" selects the document.
    h.key("Ctrl+a");
    assert_eq!(h.page.selected_text(), "Hello big world\n\nSecond block");
    h.page.clear_selection();
    h.settle();
    assert_eq!(selection(&mut h), "none");
}

#[test]
fn the_selection_goes_over_inline_boxes_line_wraps_and_blocks() {
    let mut h = page(
        "<div id=d style='width:100px'>one <b>two</b> three four</div><ul><li>item</li></ul>
        <table><tr><td>a</td><td>b</td></tr></table><pre>x  y\nz</pre>",
    );
    // The lines of the first block: "one two", "three four".
    drag(&mut h, (15.0, 10.0), (55.0, 30.0));
    assert_eq!(selection(&mut h), r#"ne two three | "one " 1 | " three four" 6"#);
    // One rectangle for each text fragment with a selected part.
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(10.0, 0.0, 30.0, 20.0), Rect::new(40.0, 0.0, 30.0, 20.0), Rect::new(0.0, 20.0, 50.0, 20.0)]);
    assert_eq!(h.page.selected_html(), "ne <b>two</b> three");
    // A point at the right of a line is the end of that line, and a point below the text is in the last line.
    // A press on the selection drags it (`tests/drag.rs`).
    h.page.clear_selection();
    drag(&mut h, (15.0, 10.0), (390.0, 10.0));
    assert_eq!(h.page.selected_text(), "ne two");
    h.key("Ctrl+a");
    assert_eq!(h.page.selected_text(), "one two three four\nitem\na\tb\nx  y\nz");
}

#[test]
fn user_select_and_the_selection_pseudo_element() {
    let mut h = page(
        "<style>#n { user-select: none } #a { user-select: all } #c::selection { color: rgb(255, 0, 0); background: rgb(0, 0, 255) }</style>
        <p id=n>fixed text</p><p>pick <span id=a>all of this</span> now</p><p id=c>colors</p>",
    );
    assert_eq!(eval(&mut h, "[getComputedStyle(n).userSelect, getComputedStyle(a).userSelect, getComputedStyle(c).userSelect, CSS.supports('user-select', 'none'), CSS.supports('-webkit-user-select: none'), CSS.supports('user-select', 'element')].join()"), "none,all,auto,true,true,false");
    // A press in an element with `user-select: none` starts no selection.
    drag(&mut h, (5.0, 10.0), (60.0, 10.0));
    assert_eq!(selection(&mut h), "none");
    // A press in an element with `user-select: all` selects all of it.
    h.clock.advance(1000.0);
    h.click(85.0, 30.0);
    assert_eq!(h.page.selected_text(), "all of this");
    // The text of an element with `user-select: none` is not in the text of the selection, and it has no highlight.
    h.key("Ctrl+a");
    assert_eq!(h.page.selected_text(), "pick all of this now\n\ncolors");
    assert!(rects(&h, HIGHLIGHT).iter().all(|r| r.y >= 20.0), "{:?}", rects(&h, HIGHLIGHT));
    // `::selection` gives the colors of the selected text.
    assert_eq!(rects(&h, Color::rgb(0, 0, 255))[0], Rect::new(0.0, 40.0, 60.0, 20.0));
    let red = h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { text, color, .. } if text == "colors" && *color == Color::rgb(255, 0, 0)));
    assert!(red);
}

#[test]
fn a_change_of_a_script_shows_on_the_screen() {
    let mut h = page("<p id=p>Hello big world</p><p id=q>next</p>");
    eval(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 6, p.firstChild, 9); 0");
    h.settle();
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(60.0, 0.0, 30.0, 20.0)]);
    assert_eq!(h.page.selected_text(), "big");
    // A script changes the Range object of the selection.
    eval(&mut h, "var r = getSelection().getRangeAt(0); r.setEnd(p.firstChild, 15); 0");
    h.settle();
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(60.0, 0.0, 90.0, 20.0)]);
    // The selection of the user is in the same Range object.
    drag(&mut h, (0.0, 10.0), (20.0, 10.0));
    assert_eq!(eval(&mut h, "[r === getSelection().getRangeAt(0), r.startOffset, r.endOffset, String(r)].join()"), "true,0,2,He");
    eval(&mut h, "getSelection().removeAllRanges(); 0");
    h.settle();
    assert_eq!((rects(&h, HIGHLIGHT), h.page.selected_text()), (vec![], String::new()));
    // A change of the document moves the selection as it moves a live range.
    eval(&mut h, "getSelection().selectAllChildren(q); p.firstChild.data = 'x'; q.remove(); 0");
    h.settle();
    assert_eq!(selection(&mut h), " | body 1 | body 1");
    eval(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 0, p.firstChild, 1); p.firstChild.data = 'abcdef'; getSelection().collapse(p.firstChild, 4); p.firstChild.deleteData(1, 2); 0");
    assert_eq!(selection(&mut h), r#" | "adef" 2 | "adef" 2"#);
}

#[test]
fn a_listener_can_cancel_the_start_of_a_selection() {
    let mut h = page("<p id=p>Hello big world</p><p id=q>free text</p><script>document.getElementById('p').addEventListener('selectstart', (e) => e.preventDefault());</script>");
    drag(&mut h, (12.0, 10.0), (52.0, 10.0));
    assert_eq!(selection(&mut h), "none");
    drag(&mut h, (0.0, 30.0), (40.0, 30.0));
    assert_eq!(h.page.selected_text(), "free");
    // A listener removes the node of the press: the selection starts in the text that is nearest to the point
    // in the new document.
    eval(&mut h, "q.addEventListener('selectstart', () => q.remove()); 0");
    h.page.clear_selection();
    drag(&mut h, (0.0, 30.0), (40.0, 30.0));
    assert_eq!(selection(&mut h), r#"Hell | "Hello big world" 0 | "Hello big world" 4"#);
}

#[test]
fn a_text_control_and_the_document_do_not_share_a_selection() {
    let mut h = page("<p id=p>Hello big world</p><input id=i value='field text'><button id=b>go</button>");
    drag(&mut h, (0.0, 10.0), (50.0, 10.0));
    assert_eq!(h.page.selected_text(), "Hello");
    // A press on a button keeps the selection of the document.
    h.click_id("b");
    assert_eq!(h.page.selected_text(), "Hello");
    // A press in a text control removes it. The selection of the control is not the selection of the document.
    let r = h.rect("i");
    h.clock.advance(1000.0);
    h.click(r.x + 5.0, r.y + 10.0);
    h.click(r.x + 5.0, r.y + 10.0);
    assert_eq!(selection(&mut h), "none");
    assert_eq!(h.marked("i"), "[field] text");
    assert_eq!(h.page.selected_text(), "field");
    assert_eq!(rects(&h, HIGHLIGHT).len(), 1);
    // A drag in the document that goes over the control does not change the selection of the control.
    drag(&mut h, (0.0, 10.0), (r.x + 30.0, r.y + 10.0));
    assert_eq!(h.marked("i"), "[field] text");
}

#[test]
fn text_from_right_to_left_and_a_replaced_box() {
    // The Hebrew letters are in logical order in the text node. On the screen the first letter is at the right.
    let mut h = page("<p id=p dir=rtl style='width:100px'>\u{5d0}\u{5d1}\u{5d2}</p><p id=q>ab<img id=m style='width:30px;height:20px'>cd</p>");
    let r = h.rect("p");
    // The offsets are byte offsets: a Hebrew letter has two bytes.
    let at = |h: &mut Harness, x: f32, y: f32| h.page.position_at(x, y).map(|p| p.offset);
    assert_eq!(at(&mut h, r.right() - 1.0, 10.0), Some(0));
    assert_eq!(at(&mut h, r.right() - 11.0, 10.0), Some(2));
    assert_eq!(at(&mut h, r.right() - 29.0, 10.0), Some(6));
    drag(&mut h, (r.right() - 1.0, 10.0), (r.right() - 19.0, 10.0));
    assert_eq!(h.page.selected_text(), "\u{5d0}\u{5d1}");
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(r.right() - 20.0, 0.0, 20.0, 20.0)]);
    // With Shift, the left arrow key moves forward in a block from right to left.
    h.key("Shift+Left");
    assert_eq!(h.page.selected_text(), "\u{5d0}\u{5d1}\u{5d2}");
    // An image in a selection has a color above it. A point in its left half is the place before it.
    drag(&mut h, (10.0, 30.0), (60.0, 30.0));
    assert_eq!(selection(&mut h), r#"bc | "ab" 1 | "cd" 1"#);
    assert_eq!(h.page.selected_html(), r#"b<img id="m" style="width:30px;height:20px">c"#);
    let over = h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Rect { rect, color, .. } if *rect == Rect::new(20.0, 20.0, 30.0, 20.0) && color.a < 255 && color.a > 0));
    assert!(over);
    h.page.clear_selection();
    drag(&mut h, (10.0, 30.0), (25.0, 30.0));
    assert_eq!(selection(&mut h), r#"b | "ab" 1 | "ab" 2"#);
    h.page.clear_selection();
    drag(&mut h, (10.0, 30.0), (45.0, 30.0));
    assert_eq!(selection(&mut h), r#"b | "ab" 1 | "cd" 0"#);
}

/// Calls `Selection.modify` and gives the focus of the selection: the node and the offset.
fn modify(h: &mut Harness, alter: &str, direction: &str, granularity: &str) -> String {
    eval(
        h,
        &format!(
            "(() => {{ const s = getSelection(); s.modify('{alter}', '{direction}', '{granularity}');
                const n = s.focusNode; return (n.nodeType === 3 ? n.parentNode.id + ':' : n.nodeName.toLowerCase() + '#') + s.focusOffset + (s.isCollapsed ? '' : ' [' + s.toString() + ']'); }})()"
        ),
    )
}

#[test]
fn modify_moves_the_focus_of_the_selection() {
    // Each line has 10 characters: "one two" and "three four" are the lines of the first paragraph.
    let mut h = page("<div style='width:100px'><p id=p>one two three four</p><p id=q>five six</p><p id=r>seven</p></div>");
    eval(&mut h, "getSelection().collapse(p.firstChild, 1); 0");
    assert_eq!(modify(&mut h, "move", "forward", "character"), "p:2");
    assert_eq!(modify(&mut h, "move", "backward", "character"), "p:1");
    assert_eq!(modify(&mut h, "move", "right", "character"), "p:2");
    assert_eq!(modify(&mut h, "move", "left", "character"), "p:1");
    assert_eq!(modify(&mut h, "move", "forward", "word"), "p:3");
    assert_eq!(modify(&mut h, "move", "forward", "word"), "p:7");
    assert_eq!(modify(&mut h, "move", "backward", "word"), "p:4");
    assert_eq!(modify(&mut h, "move", "forward", "lineboundary"), "p:7");
    assert_eq!(modify(&mut h, "move", "backward", "lineboundary"), "p:0");
    assert_eq!(modify(&mut h, "move", "right", "lineboundary"), "p:7");
    assert_eq!(modify(&mut h, "move", "left", "lineboundary"), "p:0");
    // A line down keeps the horizontal place.
    eval(&mut h, "getSelection().collapse(p.firstChild, 2); 0");
    assert_eq!(modify(&mut h, "move", "forward", "line"), "p:10");
    assert_eq!(modify(&mut h, "move", "backward", "line"), "p:2");
    assert_eq!(modify(&mut h, "move", "forward", "paragraphboundary"), "p:18");
    assert_eq!(modify(&mut h, "move", "backward", "paragraphboundary"), "p:0");
    eval(&mut h, "getSelection().collapse(p.firstChild, 2); 0");
    assert_eq!(modify(&mut h, "move", "forward", "paragraph"), "q:2");
    assert_eq!(modify(&mut h, "move", "forward", "paragraph"), "r:2");
    // The last paragraph: the move goes to its end.
    assert_eq!(modify(&mut h, "move", "forward", "paragraph"), "r:5");
    assert_eq!(modify(&mut h, "move", "backward", "paragraph"), "q:5");
    assert_eq!(modify(&mut h, "move", "backward", "documentboundary"), "p:0");
    assert_eq!(modify(&mut h, "move", "forward", "documentboundary"), "r:5");
    // The end of the document: no place to go to.
    assert_eq!(modify(&mut h, "move", "forward", "character"), "r:5");

    // `extend` keeps the anchor. The keywords are not case-sensitive.
    eval(&mut h, "getSelection().collapse(p.firstChild, 4); 0");
    assert_eq!(modify(&mut h, "Extend", "FORWARD", "Word"), "p:7 [two]");
    assert_eq!(modify(&mut h, "extend", "backward", "character"), "p:6 [tw]");
    assert_eq!(eval(&mut h, "getSelection().anchorOffset"), "4");
    assert_eq!(modify(&mut h, "extend", "backward", "lineboundary"), "p:0 [one ]");
    assert_eq!(eval(&mut h, "getSelection().direction"), "backward");
    // A move by a character from a range goes to the end of the range on that side.
    eval(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 1, p.firstChild, 5); 0");
    assert_eq!(modify(&mut h, "move", "forward", "character"), "p:5");
    eval(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 1, p.firstChild, 5); 0");
    assert_eq!(modify(&mut h, "move", "left", "character"), "p:1");

    // A word that is not a keyword changes nothing, and a selection without a range stays empty.
    assert_eq!(modify(&mut h, "move", "up", "character"), "p:1");
    assert_eq!(modify(&mut h, "move", "forward", "sentence"), "p:1");
    assert_eq!(modify(&mut h, "select", "forward", "character"), "p:1");
    assert_eq!(eval(&mut h, "getSelection().removeAllRanges(); getSelection().modify('move', 'forward', 'character'); getSelection().rangeCount"), "0");
    // The Range object of the selection follows, and the event comes.
    assert_eq!(
        eval(&mut h, "var changes = 0; document.addEventListener('selectionchange', () => changes++); getSelection().collapse(p.firstChild, 0); const g = getSelection().getRangeAt(0); getSelection().modify('move', 'forward', 'word'); g.startOffset"),
        "3"
    );
    h.settle();
    assert_eq!(eval(&mut h, "changes > 0"), "true");
}

#[test]
fn modify_moves_on_the_screen_in_bidirectional_text() {
    // "ab" then three Hebrew letters then "cd". On the screen: a b ג ב א c d. A letter has two bytes; the
    // offsets of a script are UTF-16 code units.
    let mut h = page("<p id=p>ab\u{5d0}\u{5d1}\u{5d2}cd</p><p id=q dir=rtl style='width:100px'>\u{5d0}\u{5d1} xy</p>");
    eval(&mut h, "getSelection().collapse(p.firstChild, 1); 0");
    // To the right: the places at 10, 20, 30, 40, 50, 60, 70. In the Hebrew run the offsets go down.
    let mut seen = Vec::new();
    for _ in 0..7 {
        seen.push(modify(&mut h, "move", "right", "character"));
    }
    // After the end of the line, the move goes to the start of the next line.
    assert_eq!(seen, ["p:2", "p:4", "p:3", "p:5", "p:6", "p:7", "q:0"]);
    eval(&mut h, "getSelection().collapse(p.firstChild, 7); 0");
    let mut seen = Vec::new();
    for _ in 0..6 {
        seen.push(modify(&mut h, "move", "left", "character"));
    }
    assert_eq!(seen, ["p:6", "p:5", "p:3", "p:4", "p:2", "p:1"]);
    // `forward` and `backward` follow the order of the text.
    eval(&mut h, "getSelection().collapse(p.firstChild, 2); 0");
    assert_eq!(modify(&mut h, "move", "forward", "character"), "p:3");
    assert_eq!(modify(&mut h, "move", "forward", "character"), "p:4");
    // A block from right to left: `left` is forward in its Hebrew text, and the edges of the line change sides.
    eval(&mut h, "getSelection().collapse(q.firstChild, 0); 0");
    assert_eq!(modify(&mut h, "move", "left", "character"), "q:1");
    assert_eq!(modify(&mut h, "move", "right", "character"), "q:0");
    assert_eq!(modify(&mut h, "move", "left", "lineboundary"), "q:5");
    assert_eq!(modify(&mut h, "move", "right", "lineboundary"), "q:0");
    assert_eq!(modify(&mut h, "move", "left", "word"), "q:2");
    // The arrow keys of the user move in the same way.
    eval(&mut h, "getSelection().collapse(p.firstChild, 2); 0");
    h.key("Shift+Right");
    // The place at the right of the letter "b" is the place after the second Hebrew letter.
    assert_eq!(h.page.selected_text(), "\u{5d0}\u{5d1}");
}

#[test]
fn the_columns_of_a_multi_column_container() {
    // Two columns of 50px. The block has four lines: two in each column. It has one fragment for each column.
    let mut h = page("<div style='columns:2;column-gap:0;width:100px;height:40px;column-fill:auto'><p id=p>aaaa bbbb cccc dddd</p></div>");
    let at = |h: &mut Harness, x: f32, y: f32| h.page.position_at(x, y).map(|p| p.offset);
    assert_eq!(at(&mut h, 16.0, 30.0), Some(7));
    assert_eq!(at(&mut h, 66.0, 10.0), Some(12));
    drag(&mut h, (16.0, 30.0), (66.0, 30.0));
    assert_eq!(h.page.selected_text(), "bb cccc dd");
    assert_eq!(rects(&h, HIGHLIGHT), [Rect::new(20.0, 20.0, 20.0, 20.0), Rect::new(50.0, 0.0, 40.0, 20.0), Rect::new(50.0, 20.0, 20.0, 20.0)]);
    // The arrow keys go from the last line of a column to the first line of the next column.
    h.clock.advance(1000.0);
    h.click(16.0, 30.0);
    h.key("Shift+Down");
    assert_eq!(h.page.selected_text(), "bb cc");
}

#[derive(Clone, Default)]
struct Board(Rc<RefCell<(String, String)>>);

impl Clipboard for Board {
    fn read_text(&mut self) -> Option<String> {
        Some(self.0.borrow().0.clone()).filter(|t| !t.is_empty())
    }
    fn write_text(&mut self, text: &str) {
        *self.0.borrow_mut() = (text.to_string(), String::new());
    }
    fn read_html(&mut self) -> Option<String> {
        Some(self.0.borrow().1.clone()).filter(|t| !t.is_empty())
    }
    fn write_html(&mut self, html: &str) {
        self.0.borrow_mut().1 = html.to_string();
    }
}

#[test]
fn copy_gives_the_selection_to_the_clipboard_of_the_host() {
    let mut h = page(
        "<p id=p>Hello <b>big</b> world</p><input id=i value=field>
        <script>var log = []; for (const type of ['copy', 'cut', 'paste']) document.addEventListener(type, (e) => {
            log.push(`${e.type} ${e.target.nodeName} ${e.constructor.name} ${e.isTrusted} [${e.clipboardData.types}] ${e.clipboardData.getData('text')}`); window.last = e; });</script>",
    );
    let board = Board::default();
    h.page.set_clipboard(Box::new(board.clone()));
    // Nothing is selected: nothing goes to the clipboard.
    assert!(!h.page.copy());
    drag(&mut h, (30.0, 10.0), (130.0, 10.0));
    assert!(h.page.copy());
    assert_eq!(*board.0.borrow(), ("lo big wor".to_string(), "lo <b>big</b> wor".to_string()));
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), "copy BODY ClipboardEvent true [] ;copy BODY ClipboardEvent true [] ");
    // The key does the same.
    board.0.borrow_mut().0.clear();
    h.key("Ctrl+c");
    assert_eq!(board.0.borrow().0, "lo big wor");
    // A cut outside of an editing host removes nothing and copies nothing.
    assert!(!h.page.cut());
    assert_eq!(eval(&mut h, "p.textContent"), "Hello big world");
    // A listener gives its own data.
    eval(&mut h, "log.length = 0; document.addEventListener('copy', (e) => { e.clipboardData.setData('text/plain', 'mine'); e.clipboardData.setData('text/html', '<i>mine</i>'); e.preventDefault(); }, { once: true }); 0");
    assert!(h.page.copy());
    assert_eq!(*board.0.borrow(), ("mine".to_string(), "<i>mine</i>".to_string()));
    // After the dispatch the data of the event is not readable.
    assert_eq!(eval(&mut h, "[last.clipboardData.getData('text/plain'), last.clipboardData.types.length].join()"), ",0");
    // A paste in a text control: the event has the data, and the control takes the text.
    h.click_id("i");
    h.key("End");
    eval(&mut h, "log.length = 0; 0");
    assert!(h.page.paste());
    assert_eq!(h.value("i"), "fieldmine");
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), "paste INPUT ClipboardEvent true [text/plain,text/html] mine");
    // A listener cancels the paste. A script cannot write the data of a paste.
    eval(&mut h, "document.addEventListener('paste', (e) => { e.clipboardData.setData('text/plain', 'other'); e.preventDefault(); }, { once: true }); 0");
    assert!(!h.page.paste());
    assert_eq!(h.value("i"), "fieldmine");
    // A copy and a cut in the control.
    h.steps("Ctrl+a Ctrl+x");
    assert_eq!((h.value("i"), board.0.borrow().0.clone()), (String::new(), "fieldmine".to_string()));
    // The document is not a secure context, so it has no clipboard for scripts (`tests/clipboard_api.rs`).
    assert_eq!(eval(&mut h, "[typeof navigator.clipboard, document.execCommand('copy')].join()"), "undefined,false");
    // An event of a script has the data that the script gives.
    assert_eq!(eval(&mut h, "(() => { const d = new DataTransfer(); d.setData('Text', 'a'); d.setData('text/html', 'b'); d.clearData('text/html'); const e = new ClipboardEvent('copy', { clipboardData: d }); return [e.clipboardData === d, d.types, d.getData('text/plain'), e.isTrusted, new ClipboardEvent('x').clipboardData].join(); })()"), "true,text/plain,a,false,");
}

#[test]
fn the_selection_of_a_frame_belongs_to_its_document() {
    let mut h = page("<p id=p>outer text</p><iframe id=f style='border:0;width:200px;height:40px;display:block' srcdoc=\"<style>html,body{margin:0;font-size:20px;line-height:20px}</style><p id=q>inner text</p>\"></iframe><p>after it</p>");
    // A drag that starts in the document of the page does not go into the frame.
    h.down(0.0, 10.0);
    h.moved(50.0, 10.0);
    h.moved(50.0, 30.0);
    h.up(50.0, 30.0);
    assert_eq!(h.page.selected_text(), "outer");
    assert_eq!(eval(&mut h, "String(f.contentWindow.getSelection())"), "");
    eval(&mut h, "getSelection().selectAllChildren(p); 0");
    // A drag in the frame selects in the document of the frame. The frame has the focus: the host reads its selection.
    drag(&mut h, (0.0, 30.0), (50.0, 30.0));
    assert_eq!(eval(&mut h, "String(f.contentWindow.getSelection())"), "inner");
    assert_eq!(eval(&mut h, "String(getSelection())"), "outer text");
    assert_eq!(h.page.selected_text(), "inner");
    assert!(h.page.copy());
    h.page.clear_selection();
    assert_eq!(eval(&mut h, "String(f.contentWindow.getSelection()) + '|' + String(getSelection())"), "|outer text");
}

#[test]
fn the_keys_without_a_selection_scroll_the_page() {
    let mut h = page("<p style='height:2000px'>tall</p>");
    h.key("Shift+Down");
    assert!(h.page.scroll_offset().y > 0.0);
}
