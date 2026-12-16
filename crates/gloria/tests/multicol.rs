//! Multi-column layout (CSS Multi-column Layout Level 1): the number and the width of the columns, the gap,
//! balanced columns, columns that fill in order, `column-span`, the rules, and content that does not break.
//!
//! The viewport is 400 by 300 pixels. With `FixedText` and a font size of 20px, a character is 10px wide and a
//! line is 20px high.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::Rect;
use gloria::paint::DisplayItem;

fn page(body: &str) -> Harness {
    harness(&format!("{PLAIN}<style>.k{{break-inside:avoid}}</style>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, w, h)
}

/// The lines of the layout tree dump that have `word`.
fn dump_lines(h: &Harness, word: &str) -> Vec<String> {
    h.page.dump_layout().lines().filter(|l| l.contains(word)).map(|l| l.trim().to_string()).collect()
}

#[test]
fn column_count_gives_the_number_and_the_width() {
    let h = page(
        "<div id=m style='column-count:2;column-gap:20px'><div id=a style='height:100px'></div><div id=b style='height:100px'></div></div>
         <div id=after style='height:10px'></div>",
    );
    assert_eq!(h.rect("a"), r(0.0, 0.0, 190.0, 100.0));
    assert_eq!(h.rect("b"), r(210.0, 0.0, 190.0, 100.0));
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 100.0));
    assert_eq!(h.rect("after"), r(0.0, 100.0, 400.0, 10.0));
}

#[test]
fn column_width_gives_the_number_of_columns_that_fit() {
    // floor((400 + 20) / (150 + 20)) is 2, and each column gets (400 + 20) / 2 - 20.
    let h = page("<div style='column-width:150px;column-gap:20px'><div id=a class=k style='height:50px'></div><div id=b class=k style='height:50px'></div></div>");
    assert_eq!(h.rect("a"), r(0.0, 0.0, 190.0, 50.0));
    assert_eq!(h.rect("b"), r(210.0, 0.0, 190.0, 50.0));
    // A column width that is larger than the container: one column with the width of the container.
    let h = page("<div style='column-width:500px'><div id=a style='height:50px'></div><div id=b style='height:50px'></div></div>");
    assert_eq!(h.rect("a"), r(0.0, 0.0, 400.0, 50.0));
    assert_eq!(h.rect("b"), r(0.0, 50.0, 400.0, 50.0));
    // The two properties: the count is the largest number of columns.
    let h = page("<div style='columns:3 150px;column-gap:20px'><div id=a class=k style='height:50px'></div><div id=b class=k style='height:50px'></div><div id=c class=k style='height:50px'></div></div>");
    assert_eq!(h.rect("a"), r(0.0, 0.0, 190.0, 50.0));
    assert_eq!(h.rect("b"), r(0.0, 50.0, 190.0, 50.0));
    assert_eq!(h.rect("c"), r(210.0, 0.0, 190.0, 50.0));
    let h = page("<div style='columns:100px 3;column-gap:20px'><div id=a class=k style='height:50px'></div><div id=b class=k style='height:50px'></div><div id=c class=k style='height:50px'></div></div>");
    assert_eq!(h.rect("c"), r(280.0, 0.0, 120.0, 50.0));
}

#[test]
fn the_gap_is_one_em_or_the_length() {
    // `normal` is 1em: 20px.
    let h = page("<div style='column-count:2'><div id=a style='height:40px'></div><div id=b style='height:40px'></div></div>");
    assert_eq!(h.rect("b"), r(210.0, 0.0, 190.0, 40.0));
    let h = page("<div style='column-count:2;column-gap:40px'><div id=a style='height:40px'></div><div id=b style='height:40px'></div></div>");
    assert_eq!(h.rect("b"), r(220.0, 0.0, 180.0, 40.0));
    let h = page("<div style='column-count:4;gap:0'><div id=a style='height:40px'></div><div id=b style='height:40px'></div><div id=c style='height:40px'></div><div id=d style='height:40px'></div></div>");
    assert_eq!(h.rect("d"), r(300.0, 0.0, 100.0, 40.0));
    // A percentage is a part of the content box of the container.
    let h = page("<div style='column-count:2;column-gap:10%'><div id=a style='height:40px'></div><div id=b style='height:40px'></div></div>");
    assert_eq!(h.rect("b"), r(220.0, 0.0, 180.0, 40.0));
}

#[test]
fn lines_balance_between_the_columns() {
    // Each word is one line of a column of 200px. Six lines: three in each column.
    let words = "aaaaaaaaaaaaaaaaaaa ".repeat(6);
    let h = page(&format!("<p id=m style='columns:2;column-gap:0;margin:0'>{words}</p>"));
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 60.0));
    let lines = dump_lines(&h, "line ");
    assert_eq!(lines, ["line 0,0 200x20", "line 0,20 200x20", "line 0,40 200x20", "line 200,0 200x20", "line 200,20 200x20", "line 200,40 200x20"]);
    // Five lines: three, then two.
    let words = "aaaaaaaaaaaaaaaaaaa ".repeat(5);
    let h = page(&format!("<p id=m style='columns:2;column-gap:0;margin:0'>{words}</p>"));
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 60.0));
    let lines = dump_lines(&h, "line ");
    assert_eq!(lines[2..], ["line 0,40 200x20", "line 200,0 200x20", "line 200,20 200x20"]);
    // Seven lines in three columns: 3, 2, 2, because `widows` is 2.
    let words = "aaaaaaaaaaaa ".repeat(7);
    let h = page(&format!("<p id=m style='columns:3;column-gap:5px;margin:0'>{words}</p>"));
    assert_eq!(h.rect("m").height, 60.0);
    assert_eq!(dump_lines(&h, "line ").len(), 7);
    assert_eq!(dump_lines(&h, "line 270,").len(), 2);
}

#[test]
fn a_block_without_content_breaks_at_the_end_of_a_column() {
    // One block of 300px in three columns: three parts of 100px.
    let h = page("<div id=m style='columns:3;column-gap:0'><div id=a style='height:300px'></div></div>");
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 100.0));
    let parts = dump_lines(&h, "<div#a>");
    assert_eq!(parts.len(), 3, "{parts:?}");
    assert!(parts[0].ends_with("0,0 133.33x100") && parts[2].ends_with("266.67,0 133.33x100"), "{parts:?}");
}

#[test]
fn a_box_that_breaks_has_its_borders_only_at_its_ends() {
    let words = "aaaaaaaaaaaaaaaaa ".repeat(4);
    let h = page(&format!(
        "<div style='columns:2;column-gap:0'><div id=a style='border:5px solid;padding:5px 0'>{words}</div></div>"
    ));
    // 10 + 80 + 10 pixels in two columns: 50 in each. The first part has the top border and two lines.
    let parts = dump_lines(&h, "<div#a>");
    assert_eq!(parts, ["block <div#a> 0,0 200x50", "block-part <div#a> 200,0 200x50"]);
    // The rectangle of the element has the two parts.
    assert_eq!(h.rect("a"), r(0.0, 0.0, 400.0, 50.0));
    let borders: Vec<(f32, f32)> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Border { widths, .. } => Some((widths.top, widths.bottom)),
            _ => None,
        })
        .collect();
    assert_eq!(borders, [(5.0, 0.0), (0.0, 5.0)]);
}

#[test]
fn a_height_with_fill_auto_fills_in_order_and_overflows_to_the_side() {
    let boxes = "<div id=a class=k style='height:60px'></div><div id=b class=k style='height:60px'></div><div id=c class=k style='height:60px'></div><div id=d class=k style='height:60px'></div>";
    let h = page(&format!("<div id=m style='columns:2;column-gap:0;column-fill:auto;height:100px'>{boxes}</div><div id=after style='height:10px'></div>"));
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 100.0));
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 60.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 60.0));
    // The third and the fourth box are in columns outside of the container.
    assert_eq!(h.rect("c"), r(400.0, 0.0, 200.0, 60.0));
    assert_eq!(h.rect("d"), r(600.0, 0.0, 200.0, 60.0));
    assert_eq!(h.rect("after"), r(0.0, 100.0, 400.0, 10.0));
    // With `auto` and a height that fits all, the content stays in the first column.
    let h = page("<div id=m style='columns:2;column-gap:0;column-fill:auto;height:200px'><div id=a style='height:60px'></div><div id=b style='height:60px'></div></div>");
    assert_eq!(h.rect("b"), r(0.0, 60.0, 200.0, 60.0));
    // With `balance` and a height, the columns balance in the height.
    let h = page("<div id=m style='columns:2;column-gap:0;height:200px'><div id=a style='height:60px'></div><div id=b style='height:60px'></div></div>");
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 60.0));
    assert_eq!(h.rect("m").height, 200.0);
    // The rule has the height of the container.
    let h = page("<div id=m style='columns:2;column-gap:0;height:200px;column-rule:2px solid'><div id=a style='height:60px'></div><div id=b style='height:60px'></div></div>");
    let rule = h.page.display_list().items.iter().find_map(|i| match i {
        DisplayItem::Border { rect, .. } => Some(*rect),
        _ => None,
    });
    assert_eq!(rule, Some(r(199.0, 0.0, 2.0, 200.0)));
    // With `balance` and a height that is too small, the columns have that height and overflow to the side.
    let h = page(&format!("<div id=m style='columns:2;column-gap:0;height:70px'>{boxes}</div>"));
    assert_eq!(h.rect("c"), r(400.0, 0.0, 200.0, 60.0));
    // `max-height` is a limit of the same kind.
    let h = page(&format!("<div id=m style='columns:2;column-gap:0;max-height:70px'>{boxes}</div>"));
    assert_eq!(h.rect("m").height, 70.0);
    assert_eq!(h.rect("d"), r(600.0, 0.0, 200.0, 60.0));
}

#[test]
fn fill_auto_without_a_height_uses_one_column() {
    let h = page("<div id=m style='columns:2;column-gap:0;column-fill:auto'><div id=a style='height:60px'></div><div id=b style='height:60px'></div></div>");
    assert_eq!(h.rect("b"), r(0.0, 60.0, 200.0, 60.0));
    assert_eq!(h.rect("m").height, 120.0);
}

#[test]
fn column_span_all_divides_the_columns() {
    let h = page(
        "<div id=m style='columns:2;column-gap:0'>
           <div id=a class=k style='height:40px'></div><div id=b class=k style='height:40px'></div>
           <h2 id=s style='column-span:all;height:30px;margin:10px 20px'></h2>
           <div id=c class=k style='height:50px'></div><div id=d class=k style='height:50px'></div>
         </div>",
    );
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 40.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 40.0));
    assert_eq!(h.rect("s"), r(20.0, 50.0, 360.0, 30.0));
    assert_eq!(h.rect("c"), r(0.0, 90.0, 200.0, 50.0));
    assert_eq!(h.rect("d"), r(200.0, 90.0, 200.0, 50.0));
    assert_eq!(h.rect("m"), r(0.0, 0.0, 400.0, 140.0));
}

#[test]
fn a_spanner_can_be_a_descendant_in_the_same_formatting_context() {
    let h = page(
        "<div id=m style='columns:2;column-gap:0'><section id=w>
           <div id=a class=k style='height:40px'></div><div id=b class=k style='height:40px'></div>
           <h2 id=s style='column-span:all;height:30px;margin:0'>t</h2>
           <div id=c class=k style='height:50px'></div><div id=d class=k style='height:50px'></div>
         </section></div>",
    );
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 40.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 40.0));
    assert_eq!(h.rect("s"), r(0.0, 40.0, 400.0, 30.0));
    assert_eq!(h.rect("c"), r(0.0, 70.0, 200.0, 50.0));
    assert_eq!(h.rect("d"), r(200.0, 70.0, 200.0, 50.0));
    // The section has a part in each column of each row.
    assert_eq!(dump_lines(&h, "<section#w>").len(), 4);
    // In another formatting context, the value has no effect.
    let h = page(
        "<div id=m style='columns:2;column-gap:0'><div style='display:flow-root'>
           <div id=a class=k style='height:40px'></div><h2 id=s style='column-span:all;height:30px;margin:0'></h2>
         </div></div>",
    );
    assert_eq!(h.rect("s").width, 200.0);
    // Outside of a multi-column container, the box is a usual block.
    let h = page("<div id=a style='height:40px'></div><h2 id=s style='column-span:all;height:30px;margin:0'></h2>");
    assert_eq!(h.rect("s"), r(0.0, 40.0, 400.0, 30.0));
}

#[test]
fn the_rules_are_in_the_middle_of_the_gaps() {
    let h = page(
        "<div id=m style='columns:3;column-gap:20px;column-rule:4px solid #f00;margin:10px'>
           <div class=k style='height:40px'></div><div class=k style='height:40px'></div><div class=k style='height:40px'></div>
         </div>",
    );
    // The content box is 380px wide: three columns of 113.33px.
    let rules: Vec<(Rect, f32, gloria::geom::Color)> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Border { rect, widths, colors, .. } => Some((*rect, widths.left, colors[3])),
            _ => None,
        })
        .collect();
    assert_eq!(rules.len(), 2, "{rules:?}");
    let column = (380.0 - 40.0) / 3.0;
    for (i, (rect, width, color)) in rules.iter().enumerate() {
        let middle = 10.0 + (i as f32 + 1.0) * (column + 20.0) - 10.0;
        assert!((rect.x + rect.width / 2.0 - middle).abs() < 0.01, "{rect:?}");
        assert_eq!((rect.y, rect.width, rect.height, *width), (10.0, 4.0, 40.0, 4.0));
        assert_eq!(*color, gloria::geom::Color::rgb(255, 0, 0));
    }
    // No rule without a style, and no rule next to a column without content.
    let h = page("<div style='columns:3;column-rule-width:4px'><div class=k style='height:40px'></div><div class=k style='height:40px'></div></div>");
    assert!(!h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Border { .. })));
    let h = page("<div style='columns:3;column-rule:4px dotted'><div class=k style='height:40px'></div><div class=k style='height:40px'></div></div>");
    assert_eq!(h.page.display_list().items.iter().filter(|i| matches!(i, DisplayItem::Border { .. })).count(), 1);
}

#[test]
fn a_change_of_the_rule_needs_no_layout() {
    let mut h = page(
        "<div id=m style='columns:2;column-rule:2px solid #00f'><div class=k style='height:40px'></div><div class=k style='height:40px'></div></div>",
    );
    let color = |h: &Harness| {
        h.page.display_list().items.iter().find_map(|i| match i {
            DisplayItem::Border { colors, widths, .. } => Some((colors[3], widths.left)),
            _ => None,
        })
    };
    assert_eq!(color(&h), Some((gloria::geom::Color::rgb(0, 0, 255), 2.0)));
    eval(&mut h, "document.getElementById('m').style.columnRule = '6px dashed #0f0'");
    h.settle();
    assert_eq!(color(&h), Some((gloria::geom::Color::rgb(0, 255, 0), 6.0)));
    h.page.check_incremental().unwrap();
}

#[test]
fn a_multicol_container_in_a_column_does_not_break() {
    let h = page(
        "<div id=m style='columns:2;column-gap:0;column-fill:auto;height:50px'>
           <div id=a style='height:30px'></div>
           <div id=n style='columns:2;column-gap:0'><div id=x class=k style='height:40px'></div><div id=y class=k style='height:40px'></div></div>
           <div id=b class=k style='height:30px'></div>
         </div>",
    );
    // The inner container has 40 pixels. It does not fit after the first box, so it starts the second column.
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 30.0));
    assert_eq!(h.rect("n"), r(200.0, 0.0, 200.0, 40.0));
    assert_eq!(h.rect("x"), r(200.0, 0.0, 100.0, 40.0));
    assert_eq!(h.rect("y"), r(300.0, 0.0, 100.0, 40.0));
    assert_eq!(h.rect("b"), r(400.0, 0.0, 200.0, 30.0));
    assert_eq!(h.rect("m").height, 50.0);
    // Balanced: the smallest height that needs two columns is the height of the first box and the container.
    let h = page(
        "<div id=m style='columns:2;column-gap:0'>
           <div id=a style='height:30px'></div>
           <div id=n style='columns:2;column-gap:0'><div id=x class=k style='height:40px'></div><div id=y class=k style='height:40px'></div></div>
           <div id=b class=k style='height:30px'></div>
         </div>",
    );
    assert_eq!(h.rect("n"), r(0.0, 30.0, 200.0, 40.0));
    assert_eq!(h.rect("y"), r(100.0, 30.0, 100.0, 40.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 30.0));
    assert_eq!(h.rect("m").height, 70.0);
}

#[test]
fn content_that_does_not_break_overflows_its_column() {
    // A replaced box of 300px in columns of 100px.
    let h = page(
        "<div id=m style='columns:2;column-gap:0;column-fill:auto;height:100px'>
           <div id=a style='height:20px'></div>
           <canvas id=tall width=50 height=300 style='display:block'></canvas>
           <div id=b style='height:20px'></div>
         </div>",
    );
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 20.0));
    assert_eq!(h.rect("tall"), r(200.0, 0.0, 50.0, 300.0));
    assert_eq!(h.rect("b"), r(400.0, 0.0, 200.0, 20.0));
    assert_eq!(h.rect("m").height, 100.0);
    // Without a height, the row has the height of the box.
    let h = page(
        "<div id=m style='columns:2;column-gap:0'><canvas id=tall width=50 height=300 style='display:block'></canvas><div id=b style='height:20px'></div></div>",
    );
    assert_eq!(h.rect("tall"), r(0.0, 0.0, 50.0, 300.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 20.0));
    assert_eq!(h.rect("m").height, 300.0);
}

#[test]
fn forced_breaks_and_break_inside() {
    let h = page(
        "<div id=m style='columns:3;column-gap:0'>
           <div id=a style='height:20px'></div><div id=b style='height:20px;break-before:column'></div>
           <div id=c style='height:20px;break-after:column'></div><div id=d style='height:20px'></div>
         </div>",
    );
    assert_eq!(h.rect("a").x, 0.0);
    assert_eq!((h.rect("b").x, h.rect("b").y), (400.0 / 3.0, 0.0));
    assert_eq!((h.rect("c").x, h.rect("c").y), (400.0 / 3.0, 20.0));
    assert_eq!((h.rect("d").x, h.rect("d").y), (800.0 / 3.0, 0.0));
    assert_eq!(h.rect("m").height, 40.0);
    // `break-inside: avoid` keeps the lines of a block in one column.
    let words = "aaaaaaaaaaaaaaaaa ".repeat(3);
    let h = page(&format!("<div id=m style='columns:2;column-gap:0'><p id=a style='margin:0'>{words}</p><p id=b style='margin:0;break-inside:avoid'>{words}</p></div>"));
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 60.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 60.0));
    // The old names.
    let h = page(&format!("<div id=m style='columns:2;column-gap:0'><p id=a style='margin:0'>{words}</p><p id=b style='margin:0;page-break-inside:avoid'>{words}</p></div>"));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 60.0));
}

#[test]
fn margins_at_a_break_go_away() {
    // The margin between the two blocks is at the break: the second block starts at the top of its column.
    let h = page(
        "<div id=m style='columns:2;column-gap:0'><div id=a class=k style='height:50px;margin-bottom:30px'></div><div id=b class=k style='height:50px;margin-top:10px'></div></div>",
    );
    assert_eq!(h.rect("a"), r(0.0, 0.0, 200.0, 50.0));
    assert_eq!(h.rect("b"), r(200.0, 0.0, 200.0, 50.0));
    // The margin of the first block stays: the container makes a block formatting context.
    let h = page("<div id=m style='columns:2;column-gap:0'><div id=a class=k style='height:50px;margin-top:10px'></div><div id=b class=k style='height:50px'></div></div>");
    assert_eq!(h.rect("a"), r(0.0, 10.0, 200.0, 50.0));
    assert_eq!(h.rect("m").height, 60.0);
}

#[test]
fn floats_and_positioned_boxes_go_with_their_column() {
    let words = "aaaaaaaaa ".repeat(8);
    let h = page(&format!(
        "<div id=m style='columns:2;column-gap:0;position:relative'>
           <div id=a class=k style='height:60px'></div>
           <div id=f style='float:left;width:50px;height:40px'></div><p style='margin:0'>{words}</p>
           <div id=p style='position:absolute;width:10px;height:10px'></div>
         </div>"
    ));
    // 60 pixels, then two lines of one word next to the float, then three lines of two words: 160 pixels.
    // The float and the two lines next to it do not break, so the first column has 100 pixels.
    assert_eq!(h.rect("f"), r(0.0, 60.0, 50.0, 40.0));
    assert_eq!(h.rect("m").height, 100.0);
    assert_eq!(dump_lines(&h, "line 200,"), ["line 200,0 200x20", "line 200,20 200x20", "line 200,40 200x20"]);
    // The static position of the positioned box is after the last line, in the second column.
    assert_eq!(h.rect("p"), r(200.0, 60.0, 10.0, 10.0));
}

#[test]
fn the_intrinsic_widths_have_all_columns() {
    let h = page("<div id=m style='float:left;columns:3;column-gap:10px'><div style='width:50px;height:30px'></div></div>");
    assert_eq!(h.rect("m").width, 170.0);
    let h = page("<div id=m style='float:left;column-width:120px;column-gap:10px'><div style='width:50px;height:30px'></div></div>");
    assert_eq!(h.rect("m").width, 120.0);
}

#[test]
fn many_columns_have_a_limit() {
    // A height of one pixel for each column, and content of 100 000 pixels: the container makes 1000 columns.
    let h = page("<div id=m style='columns:2;column-gap:0;column-fill:auto;height:1px'><div id=a style='height:100000px'></div></div>");
    let parts = dump_lines(&h, "<div#a>");
    assert_eq!(parts.len(), 1000);
    let h = page("<div id=m style='column-count:1000000;column-gap:0'><div id=a style='height:5000px'></div></div>");
    assert_eq!(dump_lines(&h, "<div#a>").len(), 1000);
}

#[test]
fn the_properties_parse_and_have_computed_values() {
    let mut h = page("<div id=m style='columns:3 120px;column-gap:8px;column-rule:thick dashed #010203;column-fill:auto'><h2 id=s style='column-span:all;break-inside:avoid'></h2></div><div id=n></div>");
    let get = "const cs = (id, p) => getComputedStyle(document.getElementById(id))[p];";
    assert_eq!(
        eval(&mut h, &format!("{get} return ['column-count','column-width','column-gap','column-rule-width','column-rule-style','column-rule-color','column-fill'].map(p => cs('m', p))")),
        r#"["3","120px","8px","5px","dashed","rgb(1, 2, 3)","auto"]"#
    );
    assert_eq!(eval(&mut h, &format!("{get} return [cs('s','column-span'), cs('s','break-inside'), cs('n','column-count'), cs('n','column-width'), cs('n','column-gap'), cs('n','column-rule-width'), cs('n','column-span'), cs('n','column-fill')]")),
        r#"["all","avoid","auto","auto","normal","3px","none","balance"]"#);
    assert_eq!(
        eval(
            &mut h,
            "return [CSS.supports('columns: 2'), CSS.supports('columns', '10em auto'), CSS.supports('column-count', '0'), CSS.supports('column-width', '-1px'),
                     CSS.supports('column-width', '10%'), CSS.supports('column-span', 'all'), CSS.supports('column-fill', 'balance'), CSS.supports('column-rule', '1px solid red'),
                     CSS.supports('break-inside', 'avoid'), CSS.supports('break-before', 'column'), CSS.supports('break-before', 'page'), CSS.supports('break-after', 'avoid'),
                     CSS.supports('columns', '2 3'), CSS.supports('-webkit-columns', '2'), CSS.supports('-webkit-column-count', '2')]"
        ),
        "[true,true,false,false,false,true,true,true,true,true,false,true,false,true,true]"
    );
}

/// The breaks themselves are in `crates/gloria-ref/tests/chrome/breaks.html`.
#[test]
fn the_properties_of_the_breaks_have_computed_values() {
    let mut h = page("<div style='orphans:3;widows:5'><p id=m></p></div><p id=n></p>");
    let get = "const cs = (id, p) => getComputedStyle(document.getElementById(id))[p];";
    assert_eq!(eval(&mut h, &format!("{get} return [cs('m','orphans'), cs('m','widows'), cs('n','orphans'), cs('n','widows')]")), r#"["3","5","2","2"]"#);
    let sets = "const set = (p, v) => { n.style.cssText = ''; n.style.setProperty(p, v); return cs('n', p.replace('page-break', 'break')); };";
    assert_eq!(
        eval(&mut h, &format!("{get} {sets} return [set('orphans','0'), set('orphans','-1'), set('orphans','2.5'), set('widows','auto'), set('widows','calc(0)'), set('widows','7')]")),
        r#"["2","2","2","2","1","7"]"#
    );
    assert_eq!(
        eval(&mut h, &format!("{get} {sets} return ['avoid','avoid-column','avoid-page','column','page','left','recto'].map(v => set('break-before', v))")),
        r#"["avoid","avoid-column","avoid-page","column","page","left","recto"]"#
    );
    assert_eq!(
        eval(&mut h, &format!("{get} {sets} return ['always','avoid','left','column'].map(v => set('page-break-after', v))")),
        r#"["page","avoid","left","auto"]"#
    );
    assert_eq!(eval(&mut h, &format!("{get} {sets} return ['avoid','avoid-column','avoid-page'].map(v => set('break-inside', v))")), r#"["avoid","avoid-column","avoid-page"]"#);
    assert_eq!(
        eval(&mut h, "return ['orphans: 2', 'widows: 1', 'widows: 0', 'break-before: avoid', 'break-before: avoid-column', 'break-before: avoid-page', 'break-inside: avoid-page', 'page-break-after: always'].map(v => CSS.supports(v))"),
        "[true,true,false,true,true,false,false,false]"
    );
}

#[test]
fn a_change_of_the_count_lays_out_again() {
    let mut h = page("<div id=m style='columns:2;column-gap:0'><div id=a class=k style='height:40px'></div><div id=b class=k style='height:40px'></div><div id=c class=k style='height:40px'></div></div>");
    assert_eq!(h.rect("c"), r(200.0, 0.0, 200.0, 40.0));
    eval(&mut h, "document.getElementById('m').style.columnCount = '3'");
    h.settle();
    assert_eq!(h.rect("c").x, 800.0 / 3.0);
    h.page.check_incremental().unwrap();
    eval(&mut h, "document.getElementById('m').style.columnCount = 'auto'");
    h.settle();
    assert_eq!(h.rect("c"), r(0.0, 80.0, 400.0, 40.0));
}

#[test]
fn the_hit_test_and_the_scrollable_overflow_have_all_columns() {
    let mut h = page(
        "<div id=m style='columns:2;column-gap:20px;column-rule:4px solid;column-fill:auto;height:40px;overflow:auto'>
           <div id=a class=k style='height:40px'></div><div id=b class=k style='height:40px'></div><div id=c class=k style='height:40px'></div>
         </div>",
    );
    assert_eq!(h.page.hit_test(10.0, 10.0), Some(h.id("a")));
    assert_eq!(h.page.hit_test(300.0, 10.0), Some(h.id("b")));
    // The gap and its rule belong to the container.
    assert_eq!(h.page.hit_test(200.0, 10.0), Some(h.id("m")));
    // The third column is outside of the content box: the container scrolls to it.
    assert_eq!(h.rect("c"), r(420.0, 0.0, 190.0, 40.0));
    h.page.handle_event(gloria::page::InputEvent::Wheel { x: 10.0, y: 10.0, dx: 1000.0, dy: 1000.0 });
    assert_eq!(eval(&mut h, "const m = document.getElementById('m'); return [m.scrollLeft, m.scrollTop]"), "[210,0]");
}

#[test]
fn a_list_and_inline_content_are_in_columns() {
    let h = page("<ul id=m style='columns:2;column-gap:0;margin:0;padding:0 0 0 40px'><li id=a>one</li><li id=b>two</li><li id=c>three</li><li id=d>four</li></ul>");
    assert_eq!(h.rect("a"), r(40.0, 0.0, 180.0, 20.0));
    assert_eq!(h.rect("b"), r(40.0, 20.0, 180.0, 20.0));
    assert_eq!(h.rect("c"), r(220.0, 0.0, 180.0, 20.0));
    assert_eq!(dump_lines(&h, "marker").len(), 4);
    // An inline-block container has the width of its columns.
    let h = page("<span id=m style='display:inline-block;columns:2;column-gap:10px'><span id=a style='display:block;width:50px;height:20px'></span><span id=b style='display:block;width:50px;height:20px'></span></span>");
    assert_eq!(h.rect("m"), r(0.0, 0.0, 110.0, 20.0));
    assert_eq!(h.rect("b"), r(60.0, 0.0, 50.0, 20.0));
}

#[test]
fn the_columns_follow_the_direction() {
    let h = page(
        "<div id=m style='direction:rtl;columns:3;column-gap:20px;column-rule:4px solid #f00'>
           <div id=a style='height:40px;break-inside:avoid'></div><div id=b style='height:40px;break-inside:avoid'></div><div id=c style='height:40px;break-inside:avoid'></div>
         </div>",
    );
    // The first column is at the right edge of the content box.
    assert_eq!(h.rect("a"), r(280.0, 0.0, 120.0, 40.0));
    assert_eq!(h.rect("b"), r(140.0, 0.0, 120.0, 40.0));
    assert_eq!(h.rect("c"), r(0.0, 0.0, 120.0, 40.0));
    let rules: Vec<f32> = h
        .page
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Border { rect, .. } => Some(rect.x + rect.width / 2.0),
            _ => None,
        })
        .collect();
    assert_eq!(rules, [270.0, 130.0]);
    // The columns that do not fit are at the left of the content box. A spanning box has the full width.
    let h = page(
        "<div id=m style='direction:rtl;columns:2;column-gap:0;column-fill:auto;height:40px;margin-left:100px'>
           <div id=a style='height:40px'></div><div id=b style='height:40px'></div><div id=c style='height:40px'></div>
         </div>
         <div id=n style='direction:rtl;columns:2;column-gap:0'><div id=d style='height:20px;break-inside:avoid'></div><h2 id=s style='column-span:all;margin:0;height:10px'></h2><div id=e style='height:20px;break-inside:avoid'></div></div>",
    );
    assert_eq!(h.rect("a"), r(250.0, 0.0, 150.0, 40.0));
    assert_eq!(h.rect("b"), r(100.0, 0.0, 150.0, 40.0));
    assert_eq!(h.rect("c"), r(-50.0, 0.0, 150.0, 40.0));
    assert_eq!(h.rect("d"), r(200.0, 40.0, 200.0, 20.0));
    assert_eq!(h.rect("s"), r(0.0, 60.0, 400.0, 10.0));
    assert_eq!(h.rect("e"), r(200.0, 70.0, 200.0, 20.0));
}

#[test]
fn a_box_with_a_filter_does_not_break() {
    for effect in ["filter:blur(1px)", "backdrop-filter:blur(1px)"] {
        let h = page(&format!(
            "<div id=m style='columns:2;column-gap:0;column-fill:auto;height:100px'>
               <div id=a style='height:60px'></div><div id=f style='{effect};height:60px'></div>
             </div>"
        ));
        assert_eq!(h.rect("f"), r(200.0, 0.0, 200.0, 60.0), "{effect}");
    }
    // Without the filter, the box has a part in each column.
    let h = page(
        "<div id=m style='columns:2;column-gap:0;column-fill:auto;height:100px'><div id=a style='height:60px'></div><div id=f style='height:60px'></div></div>",
    );
    assert_eq!(h.rect("f"), r(0.0, 0.0, 400.0, 100.0));
}
