//! Tests of HTML parsing and of the cascade.

use gloria::css::cascade::{Origin, Stylist};
use gloria::css::sheet::{parse_stylesheet, Device};
use gloria::css::ua::UA_CSS;
use gloria::css::values::LP;
use gloria::dom::{Dom, DomTree, NodeId};
use gloria::geom::Color;
use gloria::style::*;
use std::rc::Rc;

fn styled(html: &str, width: f32) -> Dom {
    let mut dom = gloria::html::parse(html);
    let mut stylist = Stylist::new(Device {
        width,
        height: 600.0,
        device_pixel_ratio: 1.0,
    });
    stylist.add(Origin::UserAgent, Rc::new(parse_stylesheet(UA_CSS, false)));
    for n in dom.descendants(dom.document()) {
        if dom.is_html(n, "style") {
            stylist.add(
                Origin::Author,
                Rc::new(parse_stylesheet(&dom.text_content(n), false)),
            );
        }
    }
    stylist.style_document(&mut dom);
    dom
}

fn by_id(dom: &Dom, id: &str) -> NodeId {
    dom.descendants(dom.document())
        .into_iter()
        .find(|n| dom.attr(*n, "id") == Some(id))
        .unwrap_or_else(|| panic!("no element with id {id}"))
}

fn style<'a>(dom: &'a Dom, id: &str) -> &'a ComputedStyle {
    dom.style(by_id(dom, id)).expect("the element has a style")
}

#[test]
fn parser_builds_the_tree() {
    let dom = gloria::html::parse(
        "<!doctype html><title>T &amp; t</title><p id=a>one<b>two</b>&lt;three",
    );
    assert_eq!(dom.quirks_mode(), gloria::dom::QuirksMode::NoQuirks);
    let a = by_id(&dom, "a");
    assert_eq!(dom.text_content(a), "onetwo<three");
    let title = dom
        .descendants(dom.document())
        .into_iter()
        .find(|n| dom.is_html(*n, "title"))
        .unwrap();
    assert_eq!(dom.text_content(title), "T & t");
    let quirks = gloria::html::parse("<p>no doctype");
    assert_eq!(quirks.quirks_mode(), gloria::dom::QuirksMode::Quirks);
}

#[test]
fn parser_fixes_tables_and_templates() {
    let dom = gloria::html::parse("<!doctype html><table id=t><tr><td>a</td></tr>x</table><template id=tp><p>in</p></template>");
    let t = by_id(&dom, "t");
    // The text "x" is foster-parented before the table. The row gets a `tbody`.
    assert_eq!(dom.text(dom.prev_sibling(t).unwrap()), Some("x"));
    assert!(dom.is_html(dom.first_child(t).unwrap(), "tbody"));
    let tp = by_id(&dom, "tp");
    assert!(dom.first_child(tp).is_none());
    let contents = dom.template_contents(tp).unwrap();
    assert!(dom.is_html(dom.first_child(contents).unwrap(), "p"));
}

#[test]
fn ua_sheet_and_inheritance() {
    let dom = styled(
        "<!doctype html><body><h1 id=h>x</h1><p id=p>a <b id=b>b</b> <a id=l href=x>l</a></p><script id=s></script>",
        800.0,
    );
    assert_eq!(style(&dom, "h").display, Display::Block);
    assert_eq!(style(&dom, "h").font_size, 32.0);
    assert_eq!(style(&dom, "h").margin_top, Size::Lp(LP::px(32.0 * 0.67)));
    assert_eq!(style(&dom, "b").font_weight, 700);
    assert_eq!(style(&dom, "b").display, Display::Inline);
    assert_eq!(style(&dom, "l").color, Color::rgb(0, 0, 238));
    assert_eq!(style(&dom, "l").decor_lines.0, DecorLines::UNDERLINE);
    assert_eq!(style(&dom, "s").display, Display::None);
}

#[test]
fn cascade_order() {
    let dom = styled(
        "<!doctype html><style>
        #a { color: red; } .c { color: blue !important; } p { color: green; }
        p.c { margin: 1px 2px 3px; padding: calc(1em + 2px) 10%; }
        #b { color: rgb(1 2 3 / 50%); border: 2px solid; width: calc(100% - 20px); }
        #b { color: inherit; background: url(a.png) no-repeat center / cover #fff; }
        div > p:first-child:not(.x) { font: italic bold 20px/1.5 Arial, 'Noto Sans', sans-serif; }
        :root { --gap: 4px; --main: var(--undefined, hsl(120, 100%, 25%)); }
        #v { margin-left: var(--gap); color: var(--main); padding: var(--gap) calc(var(--gap) * 2); width: var(--nope); }
        @media (max-width: 500px) { #m { display: none; } }
        @media (min-width: 500px) and (orientation: landscape) { #m { float: left; display: inline; } }
        @supports (display: flex) { #m { opacity: 0.5; } }
        @supports (display: nonsense) { #m { opacity: 0.1; } }
        #u { colour: red; color: nonsense; width: -5px; height: 10; display: flex; gap: 3px 6px; flex: 2; }
        </style>
        <p id=a class=c style='color: yellow; margin-top: 7px'>x</p>
        <div style='color: purple'><p id=b>y</p><p id=v>v</p></div><span id=m></span><div id=u></div>",
        800.0,
    );
    let a = style(&dom, "a");
    assert_eq!(a.color, Color::rgb(0, 0, 255));
    assert_eq!(a.margin_top, Size::Lp(LP::px(7.0)));
    assert_eq!(a.margin_right, Size::Lp(LP::px(2.0)));
    assert_eq!(a.margin_bottom, Size::Lp(LP::px(3.0)));
    assert_eq!(a.margin_left, Size::Lp(LP::px(2.0)));
    assert_eq!(a.padding_top, LP::px(18.0));
    assert_eq!(a.padding_left, LP::percent(0.1));
    let b = style(&dom, "b");
    assert_eq!(b.color, Color::rgb(128, 0, 128));
    assert_eq!(b.border_top_width, 2.0);
    assert_eq!(b.border_widths().left, 2.0);
    assert_eq!(
        b.width,
        Size::Lp(LP {
            px: -20.0,
            percent: 1.0
        })
    );
    assert_eq!(b.background_image, BgImage::Url("a.png".to_string()));
    assert_eq!(b.background_repeat, BgRepeat::NoRepeat);
    assert_eq!(b.background_size, BgSize::Cover);
    assert_eq!(b.background_position, [LP::percent(0.5), LP::percent(0.5)]);
    assert_eq!(b.font_style, FontStyle::Italic);
    assert_eq!(b.font_weight, 700);
    assert_eq!(b.font_size, 20.0);
    assert_eq!(b.line_height, LineHeight::Number(1.5));
    assert_eq!(
        &*b.font_family,
        [
            "Arial".to_string(),
            "Noto Sans".to_string(),
            "sans-serif".to_string()
        ]
    );
    let v = style(&dom, "v");
    assert_eq!(v.margin_left, Size::Lp(LP::px(4.0)));
    assert_eq!(v.color, Color::rgb(0, 128, 0));
    assert_eq!(v.padding_top, LP::px(4.0));
    assert_eq!(v.padding_left, LP::px(8.0));
    assert_eq!(v.width, Size::Auto);
    let m = style(&dom, "m");
    assert_eq!(m.float, Float::Left);
    assert_eq!(m.display, Display::Block);
    assert_eq!(m.opacity, 0.5);
    let u = style(&dom, "u");
    assert_eq!(u.color, Color::BLACK);
    assert_eq!(u.width, Size::Auto);
    assert_eq!(u.height, Size::Auto);
    assert_eq!(u.display, Display::Flex);
    assert_eq!((u.row_gap, u.column_gap), (LP::px(3.0), LP::px(6.0)));
    assert_eq!(
        (u.flex_grow, u.flex_shrink, u.flex_basis),
        (2.0, 1.0, Size::Lp(LP::percent(0.0)))
    );

    let narrow =
        styled("<!doctype html><style>@media (max-width: 500px) { #m { display: none; } }</style><span id=m>", 400.0);
    assert!(narrow
        .style(by_id(&narrow, "m"))
        .is_some_and(|s| s.display == Display::None));
}

#[test]
fn selectors_and_pseudo_classes() {
    let dom = styled(
        "<!doctype html><style>
        li:nth-child(2n+1) { color: red; } li:last-child { color: blue; }
        input:checked { opacity: 0.5; } input:disabled { opacity: 0.25; } a:link { color: lime; }
        :is(ul, ol) > li.k:where(.k) { font-size: 10px; } [data-x^='ab' i] { z-index: 3; position: relative; }
        p::before { content: 'x'; color: red; } :root { background-color: #abc; } p:empty { display: none; }
        div:has(> #c) { opacity: 0.75; } h1 + p ~ p { text-indent: 5px; }
        </style>
        <ul><li id=l1>1</li><li id=l2 class=k>2</li><li id=l3>3</li><li id=l4>4</li></ul>
        <div id=d><input id=c type=checkbox checked><input id=x disabled></div><a id=a href=#>a</a><a id=n>n</a>
        <p id=p DATA-X=ABc>p</p><p id=e></p><h1>h</h1><p>q</p><p id=q>q</p>",
        800.0,
    );
    assert_eq!(style(&dom, "l1").color, Color::rgb(255, 0, 0));
    assert_eq!(style(&dom, "l2").color, Color::BLACK);
    assert_eq!(style(&dom, "l2").font_size, 10.0);
    assert_eq!(style(&dom, "l3").color, Color::rgb(255, 0, 0));
    assert_eq!(style(&dom, "l4").color, Color::rgb(0, 0, 255));
    assert_eq!(style(&dom, "c").opacity, 0.5);
    assert_eq!(style(&dom, "x").opacity, 0.25);
    assert_eq!(style(&dom, "a").color, Color::rgb(0, 255, 0));
    assert_eq!(style(&dom, "n").color, Color::BLACK);
    assert_eq!(style(&dom, "p").z_index, Some(3));
    assert_eq!(style(&dom, "e").display, Display::None);
    assert_eq!(style(&dom, "d").opacity, 0.75);
    assert_eq!(style(&dom, "q").text_indent, LP::px(5.0));
    let before = dom
        .pseudo_style(by_id(&dom, "p"), gloria::dom::Pseudo::Before)
        .expect("p has ::before");
    assert_eq!(before.content, Content::Text("x".to_string()));
    assert_eq!(before.color, Color::rgb(255, 0, 0));
    let root = dom.root_element().unwrap();
    assert_eq!(
        dom.style(root)
            .unwrap()
            .background_color
            .resolve(Color::BLACK),
        Color::rgb(0xaa, 0xbb, 0xcc)
    );
}

#[test]
fn presentational_attributes() {
    let dom = styled(
        "<!doctype html><table id=t width=50% border=1 cellpadding=5 cellspacing=3><tr><td id=c bgcolor=ff0000 align=right>x</td></tr></table>
         <img id=i width=20 height=30><font id=f color=#00f size=5>f</font>",
        800.0,
    );
    assert_eq!(style(&dom, "t").width, Size::Lp(LP::percent(0.5)));
    assert_eq!(style(&dom, "t").border_spacing, [3.0, 3.0]);
    assert_eq!(style(&dom, "t").border_widths().top, 1.0);
    let c = style(&dom, "c");
    assert_eq!(c.padding_left, LP::px(5.0));
    assert_eq!(c.border_widths().left, 1.0);
    assert_eq!(
        c.background_color.resolve(Color::BLACK),
        Color::rgb(255, 0, 0)
    );
    assert_eq!(c.text_align, TextAlign::Right);
    assert_eq!(style(&dom, "i").width, Size::Lp(LP::px(20.0)));
    assert_eq!(style(&dom, "i").height, Size::Lp(LP::px(30.0)));
    assert_eq!(style(&dom, "f").color, Color::rgb(0, 0, 255));
    assert_eq!(style(&dom, "f").font_size, 24.0);
}

#[test]
fn grid_properties_parse_to_computed_values() {
    let dom = styled(
        "<style>#g{display:grid;grid-template-columns:[a] 10px repeat(2, 1fr [b]) minmax(1em, max-content) repeat(auto-fill, 20px);
            grid-template-areas:'h h' 'x .';grid-auto-flow:column dense;grid-auto-rows:5px 1fr;place-items:center end}
         #i{grid-area:2 / span 3 / foo / -1;font-size:10px}
         #j{grid-area:h} #k{display:inline-grid} #bad{display:grid;grid-template-columns:repeat(auto-fill, 1fr);grid-template-areas:'a a' 'a .'}</style>
         <div id=g><span id=i></span><div id=j></div></div><span id=k></span><div id=bad></div>",
        800.0,
    );
    let g = style(&dom, "g");
    assert_eq!(g.display, Display::Grid);
    let fr = TrackEntry::Track(TrackSize { min: Breadth::Auto, max: Breadth::Fr(1.0) });
    let px = |v: f32| TrackSize { min: Breadth::Len(LP::px(v)), max: Breadth::Len(LP::px(v)) };
    assert_eq!(
        *g.grid_template_columns,
        vec![
            TrackEntry::Names(vec!["a".to_string()]),
            TrackEntry::Track(px(10.0)),
            fr.clone(),
            TrackEntry::Names(vec!["b".to_string()]),
            fr,
            TrackEntry::Names(vec!["b".to_string()]),
            TrackEntry::Track(TrackSize { min: Breadth::Len(LP::px(16.0)), max: Breadth::MaxContent }),
            TrackEntry::Repeat { fit: false, entries: vec![TrackEntry::Track(px(20.0))] },
        ]
    );
    assert_eq!((g.grid_template_areas.rows, g.grid_template_areas.columns), (2, 2));
    assert_eq!(g.grid_template_areas.areas[0].columns, (0, 2));
    assert_eq!(g.grid_auto_flow, GridAutoFlow { column: true, dense: true });
    assert_eq!(g.grid_auto_rows.len(), 2);
    assert_eq!((g.align_items, g.justify_items), (AlignItems::Center, JustifyItems::End));
    // A grid item is a block box.
    let i = style(&dom, "i");
    assert_eq!(i.display, Display::Block);
    assert_eq!(i.grid_row_start, GridLine::Line(2, None));
    assert_eq!(i.grid_column_start, GridLine::Span(3, None));
    assert_eq!(i.grid_row_end, GridLine::Ident("foo".to_string()));
    assert_eq!(i.grid_column_end, GridLine::Line(-1, None));
    // One name gives the four lines of the area.
    let j = style(&dom, "j");
    assert_eq!(j.grid_column_end, GridLine::Ident("h".to_string()));
    assert_eq!(style(&dom, "k").display, Display::InlineGrid);
    // An automatic repetition needs a fixed size, and an area is a rectangle: the two declarations are dropped.
    let bad = style(&dom, "bad");
    assert!(bad.grid_template_columns.is_empty());
    assert_eq!(bad.grid_template_areas.rows, 0);
}

#[test]
fn supports_is_true_only_for_what_layout_and_paint_implement() {
    use gloria::css::sheet::{supports_declaration, supports_text};
    for (name, value) in [
        ("display", "grid"),
        ("display", "inline-grid"),
        ("grid-template-columns", "repeat(auto-fit, minmax(100px, 1fr))"),
        ("grid-area", "1 / 2 / 3 / 4"),
        ("gap", "1px 2px"),
        ("place-items", "center"),
        ("width", "fit-content"),
        ("width", "var(--w)"),
        ("position", "sticky"),
        ("position", "-webkit-sticky"),
        ("text-overflow", "ellipsis"),
    ] {
        assert!(supports_declaration(name, value), "{name}: {value}");
    }
    for (name, value) in [
        ("grid-template-columns", "subgrid"),
        ("display", "ruby"),
        ("display", "-webkit-box"),
        ("white-space", "break-spaces"),
        ("word-break", "keep-all"),
        ("background-repeat", "space"),
        ("width", "stretch"),
        ("width", "none"),
        ("max-width", "auto"),
        ("text-decoration", "underline wavy"),
        ("background", "url(a.png) fixed"),
        ("background-image", "radial-gradient(red, blue)"),
        ("writing-mode", "vertical-rl"),
        ("filter", "blur(2px)"),
    ] {
        assert!(!supports_declaration(name, value), "{name}: {value}");
    }
    assert!(supports_text("(display: grid) and (not (display: ruby))"));
    assert!(!supports_text("(display: grid) and (grid-template-columns: subgrid)"));
}
