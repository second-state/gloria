//! The work of layout for nested containers. A container can lay out one child more than one time. If each level
//! does that without a table of the results, the work grows exponentially with the depth: 40 levels with two
//! layouts for each level are 2^40 layouts.
//!
//! The tests do not measure time: a time depends on the load of the machine. Each test counts the fragments of
//! boxes that the layout makes and its questions for intrinsic widths (`gloria::work::boxes`) for 6 levels and
//! for 12 levels. A linear count has the quotient 2 and a quadratic count has 4. An exponential count with two
//! layouts for each level has 64.
//! Then the test builds 40 levels, which ends only if the work is not exponential.

mod common;

const LEVELS: usize = 40;
/// The test compares the count of this number of levels with the count of two times the number.
const SMALL: usize = 6;
/// The quotient of the two counts that a test accepts.
const QUOTIENT: u64 = 8;
/// The tests run on a thread with this stack, so that the stack guard does not cut the tree in a debug build.
const STACK: usize = 64 << 20;

/// Loads a page of `LEVELS` nested copies of `level` around an element with the id `x`. `{h}` in `level` is a
/// height in pixels that is larger at the outer levels. Returns the rectangle of `x`.
fn nested(level: &'static str) -> gloria::geom::Rect {
    nested_in("", level)
}

/// The same, with `outer` around the levels.
fn nested_in(outer: &'static str, level: &'static str) -> gloria::geom::Rect {
    nested_as("<!doctype html><body style='height:100%'>", outer, level)
}

/// The same, with the start of the document.
fn nested_as(start: &'static str, outer: &'static str, level: &'static str) -> gloria::geom::Rect {
    // Loads `levels` levels. Returns the rectangle of `x` and the count of the layout.
    let load = move |levels: usize| {
        let mut html = String::from(start);
        html.push_str(outer);
        for i in 0..levels {
            html.push_str(&level.replace("{h}", &((levels - i) * 30).to_string()));
        }
        html.push_str("<b id=x>x</b>");
        let boxes = gloria::work::boxes();
        let mut h = common::empty();
        h.page.set_stack_budget(STACK - (1 << 20));
        h.page.load_html(&html, &format!("{}/", common::ORIGIN));
        h.settle();
        let rect = h.rect("x");
        let _ = h.page.display_list().items.len();
        (rect, gloria::work::boxes() - boxes)
    };
    let run = move || {
        let (small, large) = (load(SMALL).1, load(2 * SMALL).1);
        assert!(large < small * QUOTIENT, "the layout of {level:?} has the count {small} for {SMALL} levels and {large} for {} levels", 2 * SMALL);
        load(LEVELS).0
    };
    std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread").join().expect("the thread did not panic")
}

/// The innermost element has a box: the stack guard did not cut the tree.
fn check(level: &'static str) {
    let r = nested(level);
    assert!(r.width > 0.0 && r.height > 0.0, "the innermost element of {level:?} has the box {r:?}");
}

#[test]
fn column_flex() {
    check("<div style='display:flex;flex-direction:column'>");
    check("<div style='display:flex;flex-direction:column;align-items:center'>");
    check("<div style='display:flex;flex-direction:column;min-height:{h}px'><p>a</p><div style='flex:1;display:flex;flex-direction:column'>");
}

#[test]
fn multicol() {
    // The content of a multi-column container has one layout, also when the columns balance.
    check("<div style='columns:1'>");
    check("<div style='columns:1;column-fill:auto;height:{h}px'><p>a</p>");
    check("<div style='column-width:1px;column-gap:0'><p>a</p>");
    // A container in a flex item has the two layouts of the item.
    check("<div style='display:flex;flex-direction:column;min-height:{h}px'><div style='flex:1;columns:1'><p>a</p>");
    // A box with `column-span: all` has one more layout at each level.
    check("<div style='columns:1'><div style='column-span:all'>");
}

#[test]
fn row_flex() {
    check("<div style='display:flex'>");
    // A stretched item has a second layout at the height of the line.
    check("<div style='display:flex'><div style='height:{h}px;width:5px'></div><div style='display:flex'>a b");
    check("<div style='display:flex;flex-wrap:wrap'><div style='height:{h}px;width:5px'></div><div style='display:flex;flex-wrap:wrap'>a b");
    check("<div style='display:flex'><div style='display:flex;flex-direction:column;flex:1'><p>a b</p>");
}

#[test]
fn grid() {
    check("<div style='display:grid'>");
    check("<div style='display:grid;grid-template-columns:auto 1fr'><div style='height:{h}px'>s</div><div>");
    check("<div style='display:grid;grid-template-rows:1fr auto;min-height:{h}px'><div>");
    check("<div style='display:grid;place-items:center'><div>a b");
}

/// A subgrid has no tracks of its own on a subgridded axis: the grid above it sizes the tracks with the items
/// of all levels, and each level gets its tracks.
#[test]
fn subgrid() {
    const GRID: &str = "<div style='display:grid;grid-template-columns:auto 1fr;grid-template-rows:auto auto'>";
    for level in [
        "<div style='display:grid;grid-template-columns:subgrid;grid-column:1 / 3'><i>s</i>",
        "<div style='display:grid;grid-template-rows:subgrid;grid-row:1 / 3'><i>s</i>",
        "<div style='display:grid;grid-template:subgrid / subgrid;grid-area:1 / 1 / 3 / 3;padding:1px;gap:2px'><i style='height:{h}px'>s</i>",
        // Each second level is a grid with its own tracks.
        "<div style='display:grid;grid-template:subgrid / subgrid;grid-area:1 / 1 / 3 / 3'><i>s</i><div style='display:grid;grid-template:auto auto / auto 1fr;min-height:{h}px'>",
        "<div style='display:grid;grid-template-rows:subgrid;grid-row:1 / 3'><i>s</i><div style='display:grid;grid-template:auto auto / auto 1fr'><div style='height:{h}px'>t</div>",
    ] {
        // 40 subgrids in one grid: each one is a subgrid of the subgrid above it.
        let r = nested_in(GRID, level);
        assert!(r.width > 0.0 && r.height > 0.0, "the innermost element of {level:?} has the box {r:?}");
    }
}

#[test]
fn table() {
    check("<table><tr><td>");
    check("<table><tr><td style='height:{h}px'>a b</td><td style='vertical-align:middle'>");
    check("<table style='width:100%;height:100%'><tr><td>a b");
    check("<div style='display:table'>");
    // The heights that a cell gets: from the table, from a percentage, from the other cells, and from its baseline.
    check("<table style='height:{h}px'><tr><td style='height:50%'>a<td style='height:100%;vertical-align:bottom'>");
    check("<table><tbody style='height:{h}px'><tr style='height:30%'><td>a<tr><td rowspan=2 style='vertical-align:baseline'>");
    check("<table style='height:{h}px'><tr><td><div style='height:100%;position:relative'>");
    // The widths: percentages, spans, fixed tables, collapsed columns, and captions.
    check("<table style='width:100%;table-layout:fixed'><tr><td style='width:20%'>a<td colspan=2>");
    check("<table><col style='visibility:collapse'><tr><td>a<td style='width:90%'>");
    check("<table style='height:{h}px'><caption>a</caption><tr><td>");
    check("<table style='border-collapse:collapse;border:2px solid'><tr><td style='border:1px solid;height:50%'>");
    check("<table><caption>");
    check("<table><tr><td style='columns:2'>");
    // A table that stretches, and a table whose height has a caption in the base size of a flex item.
    check("<div style='display:grid;height:{h}px'><table><tr><td style='height:100%'>");
    check("<div style='display:flex;flex-direction:column'><table style='height:{h}px;flex:1'><caption>a</caption><tr><td style='height:100%'>");
    check("<div style='display:inline-flex'><table style='width:50%'><tr><td style='width:50%'>");
}

#[test]
fn shrink_to_fit() {
    check("<div style='float:left'>a b <div style='float:right'>c</div>");
    check("<span style='display:inline-block;max-width:90%'>a b ");
    check("<div style='position:absolute;left:1px'>a b ");
    check("<div style='width:fit-content;min-width:min-content'>a b ");
}

#[test]
fn blocks() {
    check("<div style='margin:1px 0'><p style='margin:3px 0'></p>");
    check("<div style='overflow:hidden'><p>a</p>");
    check("<fieldset><legend>a</legend>b ");
    check("<fieldset style='display:flex;min-height:{h}px'><legend>a</legend>b ");
    check("<fieldset style='float:left'><legend>a b ");
}

#[test]
fn mixed() {
    check("<div style='display:flex;flex-direction:column'><div style='display:grid'><table><tr><td><div style='float:left'><span style='display:inline-block'>a b ");
}

#[test]
fn orthogonal_flows() {
    check("<div style='writing-mode:vertical-rl'>a b <div style='writing-mode:horizontal-tb'>c d ");
    check("<div style='writing-mode:vertical-rl;height:{h}px'><div style='writing-mode:horizontal-tb;width:{h}px'>");
    check("<span style='display:inline-block;writing-mode:vertical-lr'>a <span style='display:inline-block;writing-mode:horizontal-tb'>b ");
    check("<div style='writing-mode:vertical-rl'><div style='writing-mode:vertical-lr'><div style='writing-mode:sideways-lr'>a ");
    check("<div style='display:flex;writing-mode:vertical-rl'><div style='display:grid;writing-mode:horizontal-tb'>");
    check("<table style='writing-mode:vertical-rl'><tr><td style='writing-mode:horizontal-tb'>a b ");
}

/// An item that reads the height of its container has a second layout, and a box with a ratio has a layout for the
/// height of its content. A grid with such an item sizes its columns two times.
#[test]
fn items_that_read_the_height_do_not_multiply_the_layouts() {
    for level in [
        "<div style='display:flex;height:100%;padding:1px'>",
        "<div style='display:flex;flex-direction:column;flex:1;height:100%;padding:1px'>",
        "<div style='display:flex;flex-direction:column;min-height:50%'>",
        "<div style='display:flex;flex:1;aspect-ratio:2;padding:1px'>",
        "<div style='display:grid;height:100%;padding:1px'>",
        "<div style='display:grid;grid-template:auto auto / auto 1fr;height:50%;padding:1px'>",
        "<div style='display:grid;aspect-ratio:1;padding:1px'>",
        "<div style='display:grid;grid-template-rows:50% 50%;gap:10%'>",
        "<div style='display:grid;height:100%'><div style='display:flex;flex-direction:column;aspect-ratio:2'>",
        "<div style='display:flex;flex-wrap:wrap;aspect-ratio:2'>a b ",
        "<div style='display:flex;aspect-ratio:2'><p>a b</p><div>a",
        "<div style='display:grid;justify-items:start;height:100%'><div style='aspect-ratio:1;display:grid'>a",
        "<div style='display:grid;grid-template-columns:auto 1fr'><div style='aspect-ratio:2'>a</div><div>b",
        "<div style='display:flex'><div style='height:50%'>a</div><div style='display:flex;flex-direction:column'>a b ",
    ] {
        let r = nested(level);
        assert!(r.width.is_finite() && r.height.is_finite(), "{level:?} {r:?}");
    }
}

/// In quirks mode, a percentage goes through the boxes with an automatic height, a cell with a percentage in it has a
/// second layout, and a box that fills the body has one more.
#[test]
fn quirks_mode() {
    for level in [
        "<div>",
        "<div style='height:100%'>",
        "<div><div style='height:50%;padding:1px'>a b ",
        "<table><tr><td>",
        "<table height='100%'><tr><td>",
        "<table style='height:100%'><tr><td style='height:100%'>a b ",
        "<table style='height:{h}px'><tr><td><div style='height:100%'>",
        "<table style='height:{h}px'><tr><td height=10>a<td><div style='height:50%'>a b ",
        "<div style='display:flex;height:100%'>",
        "<div style='display:flex'><table height='100%'><tr><td>",
        "<div style='display:grid'><div style='height:50%'>a ",
        "<div style='columns:1'><div style='height:50%'>a ",
        "<form><ul><li>a<p>",
        "<table><tr><td><p>a<center>",
    ] {
        let r = nested_as("<body>", "", level);
        assert!(r.width.is_finite() && r.height.is_finite(), "{level:?} {r:?}");
    }
}

/// The count of the layout of one document, and the rectangle of the element with the id `x`.
fn count(html: &str) -> (u64, gloria::geom::Rect) {
    let mut h = common::empty();
    h.page.load_html(html, &format!("{}/", common::ORIGIN));
    h.settle();
    let _ = h.rect("x");
    let boxes = gloria::work::boxes();
    h.page.set_viewport(gloria::page::Viewport { width: 801.0, height: 600.0, device_pixel_ratio: 1.0 });
    h.settle();
    let rect = h.rect("x");
    (gloria::work::boxes() - boxes, rect)
}

/// A grid item that stretches gets a second layout only if its content reads its height. A percentage below a block
/// with an automatic height reads the height of that block, and `flex-basis` in a row reads a width: the item
/// keeps its first layout. A page with a long article in a grid item (an MDN page) then lays out the article one time.
#[test]
fn a_percentage_below_a_block_with_an_automatic_height_does_not_lay_out_the_item_again() {
    let page = |entry: &str| {
        let mut html = String::from("<!doctype html><div style='display:grid;grid-template-columns:1fr 100px'><div>");
        for _ in 0..50 {
            html.push_str(entry);
        }
        html.push_str("<p id=x>x</p></div><div style='height:9px'></div></div>");
        count(&html)
    };
    let (plain, plain_rect) = page("<div><div style='display:flex'><div>a b</div><div>c</div></div></div>");
    let (read, read_rect) = page("<div><div style='display:flex'><div style='flex:1'>a b</div><div><div style='height:100%'>c</div></div></div></div>");
    assert_eq!(plain_rect, read_rect);
    assert!(read * 10 < plain * 13, "the item with percentages has the count {read}, the item without them {plain}");
    // A percentage that reads the height of the item still gives the item a second layout.
    let (direct, _) = page("<div style='height:50%'>a</div>");
    let (direct_plain, _) = page("<div>a</div>");
    assert!(direct > direct_plain * 3 / 2, "the item whose child reads its height has the count {direct}, the item without it {direct_plain}");
}

/// A grid item that stretches has a second layout with the height of its row. The boxes in it that do not read that
/// height keep the result of their first layout: their own content is not laid out again. A table of the browser
/// support on an MDN page is a grid of subgrids that stretch, with a flex container in each subgrid.
#[test]
fn the_content_of_a_stretched_grid_item_keeps_its_first_layout() {
    let page = |align: &str| {
        let mut html = format!("<!doctype html><div style='display:grid;grid-template-columns:auto 1fr 1fr;align-items:{align}'>");
        for _ in 0..40 {
            html.push_str("<div style='height:60px'>a</div>");
            for _ in 0..2 {
                html.push_str(
                    "<div style='display:grid;grid-template-columns:subgrid;grid-column:span 1;align-content:start'>\
                     <div style='display:flex'><span>a b</span><span style='display:inline-block'>c</span><div>d</div></div></div>",
                );
            }
        }
        html.push_str("</div><p id=x>x</p>");
        count(&html)
    };
    let (start, start_rect) = page("start");
    let (stretch, stretch_rect) = page("normal");
    assert_eq!(start_rect, stretch_rect);
    // Each of the 80 subgrids has one more layout. Their content has no more.
    assert!(stretch <= start + 80, "the stretched items have the count {stretch}, the items that do not stretch {start}");
}

/// The count of the line boxes of the layout of one document after a change of the viewport.
fn line_count(html: &str) -> u64 {
    let mut h = common::empty();
    h.page.load_html(html, &format!("{}/", common::ORIGIN));
    h.settle();
    let lines = gloria::work::lines();
    h.page.set_viewport(gloria::page::Viewport { width: 801.0, height: 600.0, device_pixel_ratio: 1.0 });
    h.settle();
    gloria::work::lines() - lines
}

/// The min-content and the max-content widths of inline content come from its units, not from two layouts of its
/// lines (one at the width 0, with one line for each word, and one at an infinite width). A table, a flex container,
/// a grid, and a float ask for them. A page of tables with text (Hacker News) spent most of a layout there.
#[test]
fn the_intrinsic_widths_of_inline_content_need_no_lines() {
    let page = |width: &str| {
        let mut html = String::from("<!doctype html>");
        for _ in 0..20 {
            html.push_str(&format!("<div style='width:{width}'>aa bb cc <span style='padding:0 2px'>dd ee</span> ff</div>"));
        }
        line_count(&html)
    };
    let (given, fitted) = (page("600px"), page("fit-content"));
    assert_eq!(fitted, given, "the boxes that fit their content have {fitted} lines, the boxes with a given width {given}");
}

/// The widths that come from the units are the widths that the two layouts of the lines give. An empty float makes the
/// content take the two layouts, and it changes no width.
#[test]
fn the_intrinsic_widths_of_inline_content_are_the_widths_of_the_lines() {
    let cases: &[(&str, &str)] = &[
        ("", "aaa bb cccc d"),
        ("", ""),
        ("", " "),
        ("", "<span style='padding:0 5px;border-left:3px solid;margin-right:7px'>aa bb</span> cc<b> dd</b>"),
        ("", "<span style='white-space:pre'>a  b   c</span> d"),
        ("", "<span style='white-space:pre-wrap'>a  b   </span>"),
        ("", "aa<br>bbbb cc<br><br>d"),
        ("text-indent:20px", "aa bb cc"),
        ("text-indent:-10px", "aa bb cc"),
        ("text-indent:15px hanging", "aa bb<br>cc dd"),
        ("text-indent:15px each-line", "aa bb<br>cc dd"),
        ("text-indent:15px hanging each-line", "aa bb<br>cc dd<br>e"),
        ("text-indent:10%", "aa bb"),
        ("", "aa <span style='display:inline-block'>bb cc dd</span> ee"),
        ("", "<span style='display:inline-block;margin:0 3px;padding:2px'>bb cc</span><span style='display:inline-block'>x</span>"),
        ("", "<img style='width:30px;height:10px'> aa <img style='width:50%;height:5px'>"),
        ("word-break:break-all", "abcdefgh ij"),
        ("overflow-wrap:break-word", "abcdefgh ij"),
        ("overflow-wrap:anywhere", "abcdefgh ij <span style='padding:0 3px'>klm</span> <span style='display:inline-block'>no pq</span>"),
        ("word-break:break-word", "abcdefgh ij<br>rst"),
        ("", "aa <span style='overflow-wrap:anywhere'>bbbbbbbb</span> cc"),
        ("", "中文文本测试，标点。还有“引号”和数字123"),
        ("", "abc שלום עולם def"),
        ("direction:rtl", "abc def <span style='padding-left:3px'>gh</span>"),
        ("letter-spacing:3px;word-spacing:5px", "aa bb cc"),
        ("", "<span style='border:2px solid'></span> aa <span style='padding-left:4px'></span>"),
        ("white-space:nowrap", "aa bb <span style='white-space:normal'>cc dd</span> ee"),
        ("white-space:pre-line", "aa   bb\ncc dd  \n"),
        ("white-space:pre-wrap", "aa  \nbb   "),
        ("white-space:pre-wrap", "  aa  bb  "),
        ("", "<span style='display:inline-block;width:40px'></span><span style='display:inline-block;width:20%'>x</span>"),
        ("", "<input> aa <button>b c</button> <select><option>one</select>"),
        ("", "a <span style='position:absolute'>abs</span> b"),
        ("", "<span style='font-size:20px'>big</span> small"),
        ("text-transform:full-width", "ab cd"),
        ("", "<span style='display:inline-table'><span style='display:table-cell'>a b</span></span> c"),
        ("", "<span style='display:inline-flex'><span>a</span><span>b c</span></span> d"),
        ("", "<span style='padding:0 3px;border:1px solid'>aa<br>bb</span> c"),
        ("", "<span style='margin-left:-20px'>aa bb</span>"),
        ("", "aa<span style='padding-right:9px'> </span>bb"),
        ("", "<a href=x>link text</a>, <code>code_word</code>; <em>em</em>"),
        ("", "<span style='display:inline-block'><span style='display:inline-block'>a b</span> c</span>"),
        ("line-break:anywhere", "abc def"),
        ("hyphens:manual", "long-word with-hyphens"),
    ];
    let mut html = String::from("<!doctype html><body style='margin:0;font-size:16px'>");
    for (i, (style, content)) in cases.iter().enumerate() {
        for (kind, width) in [("n", "min-content"), ("x", "max-content")] {
            html.push_str(&format!("<div id={kind}{i} style='width:{width};{style}'>{content}</div>"));
            html.push_str(&format!("<div id={kind}{i}f style='width:{width};{style}'>{content}<span style='float:left'></span></div>"));
        }
    }
    let mut h = common::empty();
    h.page.load_html(&html, &format!("{}/", common::ORIGIN));
    h.settle();
    for (i, case) in cases.iter().enumerate() {
        for kind in ["n", "x"] {
            let (units, lines) = (h.rect(&format!("{kind}{i}")).width, h.rect(&format!("{kind}{i}f")).width);
            assert_eq!(units.to_bits(), lines.to_bits(), "{kind} {case:?}: {units} from the units, {lines} from the lines");
        }
    }
}
