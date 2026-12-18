//! `text-wrap-style: balance` (CSS Text 4, section 5.2): the lines of a short paragraph have about the same
//! width, and their number does not change.
//!
//! The Text interface is `FixedText`. With `font-size: 20px`, a Latin character and a space are 10 pixels wide.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::DisplayItem;

fn page(body: &str) -> Harness {
    harness(&format!("{PLAIN}<style>p{{margin:0;width:200px;text-wrap:balance}} i{{display:inline-block;height:10px}}</style>{body}"))
}

/// The text of each line and the place of its left end.
fn places(body: &str) -> Vec<(String, f32)> {
    let mut out: Vec<(f32, String, f32)> = Vec::new();
    for item in &page(body).page.display_list().items {
        let DisplayItem::Text { text, origin, .. } = item else { continue };
        match out.last_mut() {
            Some(l) if l.0 == origin.y => l.1.push_str(text),
            _ => out.push((origin.y, text.clone(), origin.x)),
        }
    }
    out.into_iter().map(|l| (l.1.trim_ascii().to_string(), l.2)).collect()
}

fn lines(body: &str) -> Vec<String> {
    places(body).into_iter().map(|l| l.0).collect()
}

#[test]
fn the_lines_of_a_short_paragraph_have_about_the_same_width() {
    let text = "aaaa bbbb cccc dddd eeee";
    assert_eq!(lines(&format!("<p style='text-wrap:wrap'>{text}</p>")), ["aaaa bbbb cccc dddd", "eeee"]);
    assert_eq!(lines(&format!("<p>{text}</p>")), ["aaaa bbbb cccc", "dddd eeee"]);
    // `pretty` changes only a last line with one short word (the results of Chrome).
    assert_eq!(lines(&format!("<p style='text-wrap:pretty'>{text}</p>")), ["aaaa bbbb cccc", "dddd eeee"]);
    // Three lines stay three lines.
    let three = "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii";
    assert_eq!(lines(&format!("<p style='text-wrap:wrap'>{three}</p>")), ["aaaa bbbb cccc dddd", "eeee ffff gggg hhhh", "iiii"]);
    assert_eq!(lines(&format!("<p>{three}</p>")), ["aaaa bbbb cccc", "dddd eeee ffff", "gggg hhhh iiii"]);
    // One line has nothing to balance.
    assert_eq!(lines("<p>aaaa bbbb</p>"), ["aaaa bbbb"]);
}

#[test]
fn the_lines_stay_in_the_width_of_the_box() {
    // The alignment reads the width of the box, not the width of the longest line.
    let t = |text: &str, x: f32| (text.to_string(), x);
    assert_eq!(places("<p style='text-align:center'>aaaa bbbb cccc dddd eeee</p>"), [t("aaaa bbbb cccc", 30.0), t("dddd eeee", 55.0)]);
    assert_eq!(places("<p style='text-align:right'>aaaa bbbb cccc dddd eeee</p>"), [t("aaaa bbbb cccc", 60.0), t("dddd eeee", 110.0)]);
    assert_eq!(places("<p dir=rtl>\u{05D0}\u{05D1}\u{05D2}\u{05D3} \u{05D0}\u{05D1}\u{05D2}\u{05D3} \u{05D0}\u{05D1}\u{05D2}\u{05D3} \u{05D0}\u{05D1}\u{05D2}\u{05D3} \u{05D0}\u{05D1}\u{05D2}\u{05D3}</p>").iter().map(|l| l.1).collect::<Vec<_>>(), [60.0, 110.0]);
    // The size of the content does not change: a box that shrinks to fit has one line.
    let mut h = page("<p id=a style='width:max-content'>aaaa bbbb cccc dddd eeee</p><p id=b style='width:min-content'>aaaa bbbb</p><p id=c style='float:left;width:auto;max-width:200px'>aaaa bbbb cccc dddd eeee</p>");
    assert_eq!(h.page.eval("['a','b','c'].map((i) => document.getElementById(i).offsetWidth).join()").unwrap(), "240,40,200");
}

#[test]
fn each_paragraph_is_balanced_alone() {
    let text = "aaaa bbbb cccc dddd eeee<br>aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii<br>aaaa";
    assert_eq!(
        lines(&format!("<p>{text}</p>")),
        ["aaaa bbbb cccc", "dddd eeee", "aaaa bbbb cccc", "dddd eeee ffff", "gggg hhhh iiii", "aaaa"]
    );
}

#[test]
fn the_content_of_the_lines_can_be_of_each_kind() {
    // Inline boxes with a border, an atomic inline, the indent, a hyphen, and the spaces that hang. The space of
    // `break-spaces` at the end of a line has a width.
    // The end border of `b` must fit on the line of `cccc` (as in Chrome).
    assert_eq!(lines("<p>aaaa <b style='border:solid;border-width:0 10px'>bbbb cccc</b> dddd eeee</p>"), ["aaaa bbbb", "cccc dddd eeee"]);
    assert_eq!(lines("<p>aaaa <i style='width:40px'></i> cccc dddd eeee</p>"), ["aaaa  cccc", "dddd eeee"]);
    assert_eq!(lines("<p style='text-indent:50px'>aaaa bbbb cccc dddd</p>"), ["aaaa bbbb", "cccc dddd"]);
    assert_eq!(lines("<p>aaaa bbbb cccc dd&shy;dd eeee</p>"), ["aaaa bbbb cccc", "dddd eeee"]);
    assert_eq!(lines("<p style='white-space-collapse:preserve'>aaaa bbbb cccc dddd      eeee</p>"), ["aaaa bbbb cccc", "dddd      eeee"]);
    assert_eq!(lines("<p style='white-space-collapse:break-spaces'>aaaa bbbb cccc dddd eeee</p>"), ["aaaa bbbb", "cccc dddd eeee"]);
    // A vertical line.
    let mut h = page("<p id=m style='writing-mode:vertical-rl;width:auto;height:200px'>aaaa bbbb cccc dddd <u id=u>eeee</u></p>");
    assert_eq!(h.page.eval("document.getElementById('u').getBoundingClientRect().top").unwrap(), "50");
}

#[test]
fn some_paragraphs_have_the_lines_of_auto() {
    let same = |style: &str, before: &str, text: &str| {
        let with = lines(&format!("{before}<p style='{style}'>{text}</p>"));
        assert_eq!(with, lines(&format!("{before}<p style='{style};text-wrap-style:auto'>{text}</p>")), "{text}");
        with.len()
    };
    // More than six lines (as in Chrome).
    assert_eq!(same("", "", &"aaaa ".repeat(25)), 7);
    // A word that is wider than the line.
    same("overflow-wrap:anywhere", "", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbb cccc dddd eeee ffff");
    same("", "", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbb cccc dddd eeee ffff");
    // A float next to the lines.
    same("width:auto", "<div style='float:left;width:150px;height:30px'></div>", "aaaa bbbb cccc dddd eeee ffff gggg hhhh");
    same("", "", "aaaa bbbb <img style='float:left;width:50px;height:30px'>cccc dddd eeee ffff gggg hhhh");
    // Six lines are balanced.
    let six = "a ".repeat(76);
    let count = |style: &str| lines(&format!("<p style='width:300px;{style}'>{six}</p>")).iter().map(|l| l.len().div_ceil(2)).collect::<Vec<_>>();
    assert_eq!(count("text-wrap-style:auto"), [15, 15, 15, 15, 15, 1]);
    assert_eq!(count(""), [13, 13, 13, 13, 12, 12]);
    // The end padding of an inline box is on the line of its last word: the lines do not overflow (as in Chrome).
    assert_eq!(lines("<p>aaaa bbbb <b style='padding-right:60px'>cccc</b> dddd</p>"), ["aaaa bbbb", "cccc dddd"]);
}

#[test]
fn the_number_of_the_lines_does_not_change() {
    // Words with many widths, in boxes with many widths.
    let mut seed = 7u32;
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    let mut body = String::new();
    for _ in 0..300 {
        let words: Vec<String> = (0..3 + next(30))
            .map(|_| ("a".repeat(1 + next(9) as usize), next(5)))
            .map(|(word, kind)| if kind == 0 { format!("<b style='padding:0 9px'>{word}</b>") } else { word })
            .collect();
        let text = words.join(" ");
        let width = 90 + next(250);
        body += &format!("<p style='width:{width}px'>{text}</p><p style='width:{width}px;text-wrap-style:auto'>{text}</p>");
    }
    // The pairs with another height, and the pairs whose content overflows more. The end padding of a box at the end
    // of a line can overflow (as in Chrome).
    let script = "(() => { const p = [...document.querySelectorAll('p')]; const bad = []; let moved = 0;
        const x = (e) => e.lastElementChild ? e.lastElementChild.getBoundingClientRect().left : 0;
        for (let i = 0; i < p.length; i += 2) {
            if (p[i].offsetHeight !== p[i + 1].offsetHeight || p[i].scrollWidth > p[i + 1].scrollWidth + 9) bad.push(p[i].outerHTML);
            if (x(p[i]) !== x(p[i + 1])) moved++;
        }
        return bad.join('; ') + '|' + (moved > 50); })()";
    assert_eq!(page(&body).page.eval(script).unwrap(), "|true");
}

#[test]
fn the_work_grows_with_the_text_and_not_more() {
    let work = |count: usize, part: &str| {
        let body = format!("<p>{}</p>", part.repeat(count));
        let before = gloria::work::items_done();
        page(&body);
        gloria::work::items_done() - before
    };
    // One long paragraph: the layout reads only its first lines.
    let (small, large) = (work(2_000, "aaaa "), work(8_000, "aaaa "));
    assert!(small > 0 && large <= small + 100, "{small} {large}");
    // Many short paragraphs.
    let part = "aaaa bbbb cccc dddd eeee<br>";
    let (small, large) = (work(200, part), work(800, part));
    assert!(small > 2_000 && large <= small * 5, "{small} {large}");
    // Many words on two lines of a wide box.
    let wide = |count: usize| {
        let body = format!("<p style='width:{}px'>{}</p>", count * 40, "aaaa ".repeat(count));
        let before = gloria::work::items_done();
        page(&body);
        gloria::work::items_done() - before
    };
    let (small, large) = (wide(1_000), wide(4_000));
    assert!(small > 2_000 && large <= small * 6, "{small} {large}");
}

#[test]
fn css_supports_each_style_of_wrapping() {
    let mut h = page("");
    let value = h.page.eval("['balance', 'pretty', 'stable'].map((v) => CSS.supports('text-wrap-style', v) + ' ' + CSS.supports('text-wrap', v)).join()").unwrap();
    assert_eq!(value, "true true,true true,true true");
}
