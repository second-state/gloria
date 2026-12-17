//! Tests of HTML parsing and of the cascade.

use gloria::css::cascade::{Origin, Stylist};
use gloria::css::sheet::{parse_stylesheet, Device};
use gloria::css::ua;
use gloria::css::values::LP;
use gloria::dom::{Dom, DomTree, NodeId};
use gloria::geom::Color;
use gloria::shape::{Form, ShapeRadius};
use gloria::style::*;
use std::rc::Rc;

fn styled(html: &str, width: f32) -> Dom {
    let mut dom = gloria::html::parse(html);
    let mut stylist = Stylist::new(Device {
        width,
        height: 600.0,
        device_pixel_ratio: 1.0,
        ..Device::default()
    });
    stylist.add(Origin::UserAgent, ua::sheet());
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
    assert_eq!(style(&dom, "l").decoration_lines().0, DecorLines::UNDERLINE);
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
        Size::Lp(LP::new(-20.0, 1.0))
    );
    assert_eq!(b.background_image, Layers::one(BgImage::Url("a.png".to_string())));
    assert_eq!(b.background_repeat, Layers::one(BgRepeat::NO_REPEAT));
    assert_eq!(b.background_size, Layers::one(BgSize::Cover));
    assert_eq!([b.background_position_x.clone(), b.background_position_y.clone()], [Layers::one(LP::percent(0.5)), Layers::one(LP::percent(0.5))]);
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
    assert_eq!((&u.row_gap, &u.column_gap), (&LP::px(3.0), &LP::px(6.0)));
    assert_eq!(
        (u.flex_grow, u.flex_shrink, u.flex_basis.clone()),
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
    assert_eq!(style(&dom, "q").inherited.text.indent.length, LP::px(5.0));
    let before = dom
        .pseudo_style(by_id(&dom, "p"), gloria::dom::Pseudo::Before)
        .expect("p has ::before");
    assert_eq!(before.content, Content::text("x"));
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

/// The cascade finds the rules of an element through an index of ids, classes, and element names. The index
/// must give each rule that can match.
#[test]
fn the_rule_index_finds_each_rule() {
    let sheet = "<style>
        #Top.Wide { opacity: 0.5; } .Wide { text-indent: 3px; } .wide.other { z-index: 4; position: relative; }
        DIV > P { font-size: 11px; } linearGradient { opacity: 0.25; } *:not(span) > .k.k { text-indent: 7px; }
        .k::after { content: 'y'; } [title] { color: lime; } section :is(.m, #n) { color: blue; }
        </style>
        <div id=Top class='Wide Wide other'><p id=p class='k k'>p</p></div><svg><linearGradient id=g></linearGradient></svg>
        <b id=t title=x>t</b><section><i id=m class=m>m</i><i id=n>n</i></section>";
    let dom = styled(&format!("<!doctype html>{sheet}"), 800.0);
    assert_eq!(style(&dom, "Top").opacity, 0.5);
    assert_eq!(style(&dom, "Top").inherited.text.indent.length, LP::px(3.0));
    // Without quirks mode, a class matches only with the same case.
    assert_eq!(style(&dom, "Top").z_index, None);
    assert_eq!(style(&dom, "p").font_size, 11.0);
    assert_eq!(style(&dom, "p").inherited.text.indent.length, LP::px(7.0));
    assert_eq!(style(&dom, "g").opacity, 0.25);
    assert_eq!(style(&dom, "t").color, Color::rgb(0, 255, 0));
    assert_eq!(style(&dom, "m").color, Color::rgb(0, 0, 255));
    assert_eq!(style(&dom, "n").color, Color::rgb(0, 0, 255));
    assert!(dom.pseudo_style(by_id(&dom, "p"), gloria::dom::Pseudo::After).is_some());
    assert!(dom.pseudo_style(by_id(&dom, "p"), gloria::dom::Pseudo::Before).is_none());

    // In quirks mode, ids and classes match without case.
    let quirks = styled(sheet, 800.0);
    assert_eq!(quirks.quirks_mode(), gloria::dom::QuirksMode::Quirks);
    assert_eq!(style(&quirks, "Top").z_index, Some(4));
    assert_eq!(style(&quirks, "Top").opacity, 0.5);
}

/// The `source` element that gives the image of a `picture` gives the size too, if it has `width` or `height`.
#[test]
fn a_source_element_gives_the_size_of_the_image() {
    let page = "<!doctype html><picture><source media='(min-width: 500px)' srcset=wide.png width=84 height=29><img id=i src=small.png width=25 height=25></picture>
        <picture><source srcset=other.png><img id=j src=small.png width=25 height=25></picture>";
    let wide = styled(page, 800.0);
    assert_eq!((style(&wide, "i").width.clone(), style(&wide, "i").height.clone()), (Size::Lp(LP::px(84.0)), Size::Lp(LP::px(29.0))));
    assert_eq!(style(&wide, "i").aspect_ratio.ratio(), Some(84.0 / 29.0));
    // A source without the attributes leaves the size of the `img`.
    assert_eq!(style(&wide, "j").width, Size::Lp(LP::px(25.0)));
    // The source does not match in a narrow viewport.
    let narrow = styled(page, 400.0);
    assert_eq!((style(&narrow, "i").width.clone(), style(&narrow, "i").height.clone()), (Size::Lp(LP::px(25.0)), Size::Lp(LP::px(25.0))));
}

/// `frameborder` takes the border of a frame away if its value is zero or is not an integer.
#[test]
fn the_frameborder_attribute() {
    let dom = styled("<!doctype html><iframe id=a></iframe><iframe id=b frameborder=0></iframe><iframe id=c frameborder=no></iframe><iframe id=d frameborder=1></iframe>", 800.0);
    let top = |id: &str| style(&dom, id).border_widths().top;
    assert_eq!([top("a"), top("b"), top("c"), top("d")], [2.0, 0.0, 0.0, 2.0]);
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
    // The attribute moves the blocks and the tables in the cell too, as in Chrome.
    assert_eq!(c.text_align, TextAlign::WebkitRight);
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
    assert_eq!((g.align_items.kind, g.justify_items.kind), (AlignKind::Center, AlignKind::End));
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
        ("text-overflow", "ellipsis"),
        ("content", "counter(n, lower-roman) \": \" attr(title) open-quote url(a.png)"),
        ("counter-reset", "a b 2"),
        ("quotes", "\"<\" \">\""),
        ("list-style-type", "simp-chinese-informal"),
        ("list-style-type", "\"- \""),
        ("list-style-image", "url(a.png)"),
        ("aspect-ratio", "auto 16 / 9"),
        ("object-position", "left 10px"),
        ("width", "min(100%, 600px)"),
        ("border-inline", "1px solid red"),
        ("margin-block", "1px 2px"),
        ("background", "url(a.png) fixed"),
        ("background", "url(a.png) local, linear-gradient(red, blue) content-box"),
        ("background-repeat", "space"),
        ("background-repeat", "round no-repeat"),
        ("background-clip", "content-box, padding-box"),
        ("background-origin", "border-box"),
        ("text-shadow", "1px 2px"),
        ("text-shadow", "red 1px 2px 3px, 0 0 4px blue"),
        ("outline-offset", "-3px"),
        ("box-shadow", "inset 0 0 4px 2px red"),
        ("clip-path", "inset(10px 20% round 5px)"),
        ("clip-path", "circle()"),
        ("clip", "auto"),
        ("clip", "rect(1px, 2px, 3px, auto)"),
        ("clip", "rect(0 -1px 1em auto)"),
        ("clip-path", "circle(closest-side at 10px 20px)"),
        ("clip-path", "ellipse(10px 40% at right 5px top)"),
        ("clip-path", "polygon(evenodd, 0 0, 100% 0, 50% 100%)"),
        ("clip-path", "border-box"),
        ("clip-path", "content-box circle(5px)"),
        ("clip-path", "path(evenodd, 'M0 0h1v1z')"),
        ("shape-outside", "circle() border-box"),
        ("shape-outside", "url(a.png)"),
        ("offset-path", "ray(45deg closest-corner contain) padding-box"),
        ("object-view-box", "inset(1px 10%)"),
        ("corner-shape", "squircle superellipse(-1.5)"),
        ("border-shape", "circle(10px) inset(5px) content-box"),
        ("mask", "url(a.svg), url(b.svg)"),
        ("-webkit-mask-image", "linear-gradient(red, blue)"),
        ("-webkit-mask-composite", "source-in, xor"),
        ("image-orientation", "from-image"),
        ("background-attachment", "fixed, local, scroll"),
        ("background-position", "right 10px bottom 5px"),
        ("background-position", "center top 10%"),
        ("background-image", "radial-gradient(red, blue)"),
        ("background-image", "radial-gradient(circle closest-side at 10px 20%, red 10px, blue)"),
        ("background-image", "radial-gradient(20px 30% at right 5px top, red, blue)"),
        ("background-image", "repeating-radial-gradient(circle 10px, red, blue)"),
        ("background-image", "conic-gradient(red, blue)"),
        ("background-image", "conic-gradient(from 0.25turn at left top, red 0deg 90deg, blue 25% 100%)"),
        ("background-image", "repeating-conic-gradient(red 0 15deg, blue 0 30deg)"),
        ("background-image", "repeating-linear-gradient(45deg, red 0 10px, blue 10px 20px)"),
        ("background-image", "linear-gradient(red, 30%, blue)"),
        ("background-image", "url(a.png), none, linear-gradient(red, blue)"),
        ("grid-template-columns", "subgrid"),
        ("grid-template-rows", "subgrid [a] [b c] []"),
        ("grid-template-rows", "subgrid [a] repeat(2, [b] [c]) repeat(auto-fill, [d]) [e]"),
        ("grid-template", "subgrid / subgrid [a]"),
        ("grid", "subgrid / 1fr 2fr"),
        ("filter", "blur(2px) grayscale(50%) drop-shadow(1px 2px 3px red) hue-rotate(0.5turn)"),
        ("white-space", "break-spaces"),
        ("word-break", "keep-all"),
        ("overflow-wrap", "break-word"),
        ("line-break", "loose"),
        ("hyphens", "manual"),
        ("-webkit-hyphens", "none"),
        ("filter", "none"),
        ("backdrop-filter", "blur(4px) saturate(180%)"),
        ("mix-blend-mode", "color-dodge"),
        ("isolation", "isolate"),
        ("display", "ruby"),
        ("flex-basis", "content"),
        ("background-blend-mode", "multiply"),
        ("background-image", "radial-gradient(red)"),
        ("background-image", "-webkit-radial-gradient(center, red, blue)"),
        ("background-image", "linear-gradient(in oklch, red, blue)"),
    ] {
        assert!(supports_declaration(name, value), "{name}: {value}");
    }
    for (name, value) in [
        ("grid-template-columns", "subgrid 100px"),
        ("grid-template-columns", "subgrid [a] 1fr"),
        ("grid-template-columns", "[a] subgrid"),
        ("grid-template-columns", "subgrid repeat(auto-fill, [a]) repeat(auto-fill, [b])"),
        ("grid-template-columns", "subgrid repeat(0, [a])"),
        ("grid-template-columns", "subgrid repeat(2, 1fr)"),
        ("grid-template-columns", "subgrid repeat(auto-fit, [a])"),
        ("grid-auto-columns", "subgrid"),
        ("text-wrap", "pretty"),
        ("hyphens", "auto"),
        ("line-break", "tight"),
        ("width", "none"),
        ("max-width", "auto"),
        ("background-image", "radial-gradient(circle 50%, red, blue)"),
        ("background-image", "radial-gradient(ellipse 10px, red, blue)"),
        ("background-image", "conic-gradient(from 10px, red, blue)"),
        ("background-image", "linear-gradient(red, 20%, 30%, blue)"),
        ("background-image", "linear-gradient(20%, red, blue)"),
        ("background-image", "linear-gradient(red, blue, 20%)"),
        ("background", "red, url(a.png)"),
        ("background-position", "left 10px right 5px"),
        ("background-position", "left right"),
        ("backdrop-filter", "url(f.svg#f) blur(2px)"),
        ("text-shadow", "1px"),
        ("text-shadow", "inset 1px 1px"),
        ("text-shadow", "1px 1px 1px 1px red"),
        ("clip-path", "url(#a) border-box"),
        ("clip-path", "url(a.svg#a)"),
        ("clip", "rect(1px, 2px 3px, 4px)"),
        ("clip", "rect(1px 2px 3px)"),
        ("clip", "rect(10%, 0, 0, 0)"),
        ("clip", "rect(1px 2px, 3px, 4px)"),
        ("clip", "inset(1px)"),
        ("clip-path", "path('M0 0 X')"),
        ("clip-path", "path('')"),
        ("clip-path", "shape(line to 1px 1px)"),
        ("clip-path", "shape(from 0 0, curve to 1px 1px)"),
        ("shape-outside", "fill-box"),
        ("shape-margin", "-1px"),
        ("image-orientation", "none"),
        ("background-image", "image-set(none 1x)"),
        ("background-image", "image-set(url(a.png) -1x)"),
        ("background-image", "image-set()"),
        ("clip-path", "circle(-1px)"),
        ("clip-path", "polygon(0 0, 10px)"),
        ("clip-path", "inset()"),
        ("mix-blend-mode", "plus-darker"),
        ("filter", "url(f.svg#f)"),
        ("mask-clip", "text"),
        ("mask-origin", "no-clip"),
        ("-webkit-mask-composite", "destination-out"),
        ("background-clip", "no-clip"),
        ("writing-mode", "diagonal"),
        ("text-combine-upright", "digits 2"),
        ("filter", "blur(-2px)"),
        ("content", "counter(n, none)"),
        ("content", "attr()"),
        ("list-style-image", "linear-gradient(red, blue)"),
        ("list-style-type", "symbols(cyclic url(a.png))"),
        ("aspect-ratio", "-1"),
        ("quotes", "\"<\""),
        ("counter-increment", "1"),
    ] {
        assert!(!supports_declaration(name, value), "{name}: {value}");
    }
    assert!(supports_text("(display: grid) and (not (ruby-merge: merge))"));
    assert!(supports_text("(display: grid) and (grid-template-columns: subgrid)"));
    assert!(!supports_text("(display: grid) and (grid-template-columns: subgrid 1fr)"));
}

#[test]
fn generated_content_properties_parse_to_computed_values() {
    let dom = styled(
        "<style>
        #a::before { content: 'x' attr(title) attr(t2, 'f') counter(c) counters(d, '.', upper-roman) open-quote close-quote no-open-quote no-close-quote url(i.png) / 'alt'; }
        #a { counter-reset: c d 3; counter-increment: c 2 d; counter-set: none; quotes: '<' '>' '(' ')'; }
        #b { quotes: none; list-style: square inside url(m.png); counter-reset: none; }
        #c { list-style-type: '*'; list-style: none; }
        #d { list-style-type: '*'; }
        #b::before { content: none; }
        #c::before { content: normal; }
        #d::before { content: 'a' counter(); }
        </style><p id=a><p id=b><p id=c><p id=d>",
        800.0,
    );
    let text = |s: &str| ContentItem::Text(s.to_string());
    let name = |s: &str| s.to_string();
    let before = dom.pseudo_style(by_id(&dom, "a"), gloria::dom::Pseudo::Before).expect("a::before has a style");
    let Content::Items(items) = &before.content else { panic!("content is a list") };
    assert_eq!(
        items.to_vec(),
        vec![
            text("x"),
            // The element does not have the attributes.
            text(""),
            text("f"),
            ContentItem::Counter(name("c"), CounterStyle::named("decimal")),
            ContentItem::Counters(name("d"), name("."), CounterStyle::named("upper-roman")),
            ContentItem::OpenQuote,
            ContentItem::CloseQuote,
            ContentItem::NoOpenQuote,
            ContentItem::NoCloseQuote,
            ContentItem::Image(name("i.png")),
            ContentItem::Alt(name("alt")),
        ]
    );
    let a = style(&dom, "a");
    assert_eq!(a.counter_reset.to_vec(), vec![(name("c"), 0), (name("d"), 3)]);
    assert_eq!(a.counter_increment.to_vec(), vec![(name("c"), 2), (name("d"), 1)]);
    assert!(a.counter_set.is_empty());
    assert_eq!(a.quotes.mark(0, true), "<");
    assert_eq!(a.quotes.mark(1, false), ")");
    // A deeper level uses the last pair.
    assert_eq!(a.quotes.mark(5, true), "(");
    let b = style(&dom, "b");
    assert_eq!(b.quotes.mark(0, true), "");
    assert_eq!(b.list_style_type, ListStyleType::Style(CounterStyle::named("square")));
    assert_eq!(b.list_style_position, ListStylePosition::Inside);
    assert_eq!(b.list_style_image, BgImage::Url(name("m.png")));
    assert!(b.counter_reset.is_empty());
    assert_eq!(style(&dom, "c").list_style_type, ListStyleType::None);
    assert_eq!(style(&dom, "d").list_style_type, ListStyleType::Str("*".into()));
    // `content: none`, `content: normal`, and a declaration that does not parse make no box.
    for id in ["b", "c", "d"] {
        assert!(dom.pseudo_style(by_id(&dom, id), gloria::dom::Pseudo::Before).is_none(), "{id}");
    }
    // The quotation marks of `auto`.
    assert_eq!(style(&dom, "d").quotes.mark(0, true), "\u{201C}");
    assert_eq!(style(&dom, "d").quotes.mark(1, false), "\u{2019}");
}

#[test]
fn pseudo_elements_get_styles_only_where_they_apply() {
    use gloria::dom::Pseudo;
    let dom = styled(
        "<style>
        ::marker { color: red; }
        ::placeholder { color: blue; font-style: italic; }
        #t::-webkit-input-placeholder { color: lime; }
        ::selection { background: yellow; color: black; }
        p::first-letter { font-size: 40px; float: left; position: relative; }
        span::first-letter { color: red; }
        </style><ul><li id=li>x</li></ul><p id=p>text <span id=s>s</span></p><input id=i placeholder=a><textarea id=t></textarea>",
        800.0,
    );
    let ps = |id: &str, p: Pseudo| dom.pseudo_style(by_id(&dom, id), p);
    assert_eq!(ps("li", Pseudo::Marker).map(|s| s.color), Some(Color::rgb(255, 0, 0)));
    assert!(ps("p", Pseudo::Marker).is_none());
    assert_eq!(ps("i", Pseudo::Placeholder).map(|s| (s.color, s.font_style)), Some((Color::rgb(0, 0, 255), FontStyle::Italic)));
    assert_eq!(ps("t", Pseudo::Placeholder).map(|s| s.color), Some(Color::rgb(0, 255, 0)));
    assert!(ps("p", Pseudo::Placeholder).is_none());
    assert_eq!(ps("i", Pseudo::Selection).map(|s| s.color), Some(Color::rgb(0, 0, 0)));
    let letter = ps("p", Pseudo::FirstLetter).expect("p::first-letter has a style");
    assert_eq!((letter.font_size, letter.float, letter.position), (40.0, Float::Left, Position::Static));
    // An inline box has no first letter.
    assert!(ps("s", Pseudo::FirstLetter).is_none());
}

#[test]
fn logical_properties_map_to_the_physical_ones() {
    let dom = styled(
        "<style>
        #a { margin-inline: 1px 2px; margin-block: 3px 4px; padding-inline: 5px; padding-block-start: 6px;
             padding-block-end: 7px; inset-inline: 8px 9px; inset-block-start: 10px; inset-block-end: 11px;
             border-inline: 2px solid red; border-block: 3px dashed lime;
             inline-size: 100px; block-size: 50px; min-inline-size: 10px; max-block-size: 60px;
             overflow-inline: hidden; overflow-block: scroll; }
        #b { margin-inline-start: 1px; margin-inline-end: 2px; margin-block-start: 3px; margin-block-end: 4px;
             padding-inline-start: 5px; padding-inline-end: 6px; inset-inline-start: 7px; inset-inline-end: 8px; inset-block: 9px;
             border-inline-start: 1px solid red; border-inline-end-width: 2px; border-inline-end-style: solid;
             border-block-start-color: blue; border-block-width: 4px 5px; border-block-style: solid; border-inline-color: lime;
             border-start-start-radius: 3px; border-end-end-radius: 4px; }
        </style><p id=a><p id=b>",
        800.0,
    );
    let a = style(&dom, "a");
    let px = |lp: &LP| lp.px;
    assert_eq!([&a.margin_left, &a.margin_right, &a.margin_top, &a.margin_bottom].map(|m| m.resolve(Some(0.0))), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    assert_eq!([&a.padding_left, &a.padding_right, &a.padding_top, &a.padding_bottom].map(px), [5.0, 5.0, 6.0, 7.0]);
    assert_eq!([&a.left, &a.right, &a.top, &a.bottom].map(|m| m.resolve(Some(0.0))), [Some(8.0), Some(9.0), Some(10.0), Some(11.0)]);
    let w = a.border_widths();
    assert_eq!((w.left, w.right, w.top, w.bottom), (2.0, 2.0, 3.0, 3.0));
    assert_eq!((a.border_left_style, a.border_top_style), (BorderStyle::Solid, BorderStyle::Dashed));
    assert_eq!(a.border_right_color.resolve(Color::BLACK), Color::rgb(255, 0, 0));
    assert_eq!(a.border_bottom_color.resolve(Color::BLACK), Color::rgb(0, 255, 0));
    assert_eq!((&a.width, &a.height), (&Size::Lp(LP::px(100.0)), &Size::Lp(LP::px(50.0))));
    assert_eq!((&a.min_width, &a.max_height), (&Size::Lp(LP::px(10.0)), &Size::Lp(LP::px(60.0))));
    assert_eq!((a.overflow_x, a.overflow_y), (Overflow::Hidden, Overflow::Scroll));
    let b = style(&dom, "b");
    assert_eq!([&b.margin_left, &b.margin_right, &b.margin_top, &b.margin_bottom].map(|m| m.resolve(Some(0.0))), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
    assert_eq!([&b.padding_left, &b.padding_right].map(px), [5.0, 6.0]);
    assert_eq!([&b.left, &b.right, &b.top, &b.bottom].map(|m| m.resolve(Some(0.0))), [Some(7.0), Some(8.0), Some(9.0), Some(9.0)]);
    let w = b.border_widths();
    assert_eq!((w.left, w.right, w.top, w.bottom), (1.0, 2.0, 4.0, 5.0));
    assert_eq!(b.border_top_color.resolve(Color::BLACK), Color::rgb(0, 0, 255));
    assert_eq!(b.border_left_color.resolve(Color::BLACK), Color::rgb(0, 255, 0));
    assert_eq!(b.border_right_color.resolve(Color::BLACK), Color::rgb(0, 255, 0));
}

#[test]
fn comparison_functions_and_ratios_parse_to_computed_values() {
    let dom = styled(
        "<style>
        #a { width: min(100%, 600px); height: max(50px, 2em, 10px); margin-left: clamp(10px, 5%, 40px);
             padding-left: min(10px, 30px); max-width: max(50%, 300px); min-width: calc(min(50%, 200px) + 10px);
             aspect-ratio: 16 / 9; object-position: right 10px; object-fit: cover; }
        #b { aspect-ratio: auto 2; object-position: 25% 75%; }
        #c { aspect-ratio: auto; }
        #d { aspect-ratio: 0; }
        </style><p id=a><p id=b><p id=c><p id=d>",
        800.0,
    );
    let a = style(&dom, "a");
    let Size::Lp(w) = &a.width else { panic!("width is a length") };
    assert_eq!((w.resolve(1000.0), w.resolve(400.0)), (600.0, 400.0));
    assert_eq!(a.height, Size::Lp(LP::px(50.0)));
    assert_eq!([100.0, 400.0, 2000.0].map(|base| a.margin_left.resolve(Some(base))), [Some(10.0), Some(20.0), Some(40.0)]);
    assert_eq!(a.padding_left, LP::px(10.0));
    let Size::Lp(max) = &a.max_width else { panic!("max-width is a length") };
    assert_eq!((max.resolve(1000.0), max.resolve(400.0)), (500.0, 300.0));
    let Size::Lp(min) = &a.min_width else { panic!("min-width is a length") };
    assert_eq!((min.resolve(1000.0), min.resolve(200.0)), (210.0, 110.0));
    assert_eq!(a.aspect_ratio, AspectRatio { auto: false, sides: Some([16.0, 9.0]) });
    assert_eq!(a.object_position, [LP::percent(1.0), LP::px(10.0)]);
    let b = style(&dom, "b");
    assert_eq!(b.aspect_ratio, AspectRatio { auto: true, sides: Some([2.0, 1.0]) });
    assert_eq!(b.object_position, [LP::percent(0.25), LP::percent(0.75)]);
    assert_eq!(style(&dom, "c").aspect_ratio, AspectRatio { auto: true, sides: None });
    // A ratio with a zero behaves as `auto`.
    assert_eq!(style(&dom, "d").aspect_ratio.ratio(), None);
}

#[test]
fn background_layers_parse_to_lists() {
    let dom = styled(
        "<style>
        #a { background: url(a.png) right 10px bottom 5px / 20px auto no-repeat fixed content-box,
                         linear-gradient(red, blue) space round padding-box border-box, #123 none; }
        #b { background-image: url(a.png), url(b.png), url(c.png); background-repeat: repeat-x, round;
             background-position: 10px 20px; background-size: cover, 50%; background-clip: content-box;
             background-origin: border-box, content-box; background-attachment: local; }
        #c { background: red; }
        #d { background-image: radial-gradient(circle farthest-side at 25% 10px, red, 30%, blue 80px);
             background-position: top 3px right; }
        #e { background-image: repeating-conic-gradient(from 90deg at 0 0, red 0 25%, blue 180deg); }
        </style><p id=a><p id=b><p id=c><p id=d><p id=e>",
        800.0,
    );
    let a = style(&dom, "a");
    assert_eq!(a.background_color, gloria::css::values::CssColor::Rgba(Color::rgb(0x11, 0x22, 0x33)));
    assert_eq!(a.background_image.0.len(), 3);
    assert_eq!(a.background_image.0[0], BgImage::Url("a.png".to_string()));
    assert!(matches!(a.background_image.0[1], BgImage::Gradient(_)));
    assert_eq!(a.background_image.0[2], BgImage::None);
    // `right 10px` is 100% - 10px.
    assert_eq!([a.background_position_x.0[0].clone(), a.background_position_y.0[0].clone()], [LP::new(-10.0, 1.0), LP::new(-5.0, 1.0)]);
    // The initial value is `0% 0%`.
    assert_eq!([a.background_position_x.0[1].clone(), a.background_position_y.0[1].clone()], [LP::percent(0.0), LP::percent(0.0)]);
    assert_eq!(a.background_size.0[0], BgSize::Explicit(Size::Lp(LP::px(20.0)), Size::Auto));
    assert_eq!(a.background_repeat.0[..2], [BgRepeat::NO_REPEAT, BgRepeat { x: RepeatMode::Space, y: RepeatMode::Round }]);
    assert_eq!(a.background_attachment.0[..], [BgAttachment::Fixed, BgAttachment::Scroll, BgAttachment::Scroll]);
    // One box is the origin and the clip. Two boxes are the origin and then the clip.
    assert_eq!(a.background_origin.0[..], [BgBox::ContentBox, BgBox::PaddingBox, BgBox::PaddingBox]);
    assert_eq!(a.background_clip.0[..], [BgBox::ContentBox, BgBox::BorderBox, BgBox::BorderBox]);

    let b = style(&dom, "b");
    assert_eq!(b.background_image.0.len(), 3);
    // A list that is shorter than the list of the images repeats.
    assert_eq!(*b.background_repeat.get(0), BgRepeat { x: RepeatMode::Repeat, y: RepeatMode::NoRepeat });
    assert_eq!(*b.background_repeat.get(1), BgRepeat { x: RepeatMode::Round, y: RepeatMode::Round });
    assert_eq!(b.background_repeat.get(2), b.background_repeat.get(0));
    assert_eq!([b.background_position_x.get(2).clone(), b.background_position_y.get(2).clone()], [LP::px(10.0), LP::px(20.0)]);
    assert_eq!(*b.background_size.get(1), BgSize::Explicit(Size::Lp(LP::percent(0.5)), Size::Auto));
    assert_eq!((*b.background_clip.get(2), *b.background_origin.get(1)), (BgBox::ContentBox, BgBox::ContentBox));
    assert_eq!(*b.background_attachment.get(1), BgAttachment::Local);

    // The shorthand sets all the longhands again.
    let c = style(&dom, "c");
    assert_eq!(c.background_image, Layers::one(BgImage::None));
    assert_eq!((c.background_clip.0[0], c.background_origin.0[0]), (BgBox::BorderBox, BgBox::PaddingBox));

    use gloria::css::values::Len;
    let d = style(&dom, "d");
    let BgImage::Gradient(g) = &d.background_image.0[0] else { panic!("a gradient") };
    assert_eq!(g.kind, GradientKind::Radial { ellipse: false, size: RadialSize::FarthestSide, at: [Len::Pct(0.25), Len::Px(10.0)] });
    assert!(matches!(g.stops[..], [GradientStop::Color(_, None), GradientStop::Hint(Len::Pct(_)), GradientStop::Color(_, Some(Len::Px(80.0)))]));
    assert_eq!([d.background_position_x.0[0].clone(), d.background_position_y.0[0].clone()], [LP::percent(1.0), LP::px(3.0)]);
    let e = style(&dom, "e");
    let BgImage::Gradient(g) = &e.background_image.0[0] else { panic!("a gradient") };
    assert_eq!(g.kind, GradientKind::Conic { from: 90.0, at: [Len::Px(0.0), Len::Px(0.0)] });
    assert!(g.repeating);
    // The position of a stop of a conic gradient is a part of one turn.
    let positions: Vec<Option<Len>> = g.stops.iter().map(|s| if let GradientStop::Color(_, p) = s { p.clone() } else { None }).collect();
    assert_eq!(positions, [Some(Len::Pct(0.0)), Some(Len::Pct(0.25)), Some(Len::Pct(0.5))]);
}

#[test]
fn text_shadow_and_clip_path_parse_to_computed_values() {
    let dom = styled(
        "<style>
        #a { font-size: 10px; color: red; text-shadow: 1em 2px 3px, blue 0 -1px; clip-path: inset(1em 10% round 2px 50%); }
        #c { clip-path: circle(40% at 10px 25%); }
        #d { clip-path: ellipse(farthest-side 5px); }
        #e { clip-path: polygon(0 0, 100% 0, 50% 10px); }
        </style><p id=a><span id=b></span><p id=c><p id=d><p id=e>",
        800.0,
    );
    use gloria::css::values::CssColor;
    let a = style(&dom, "a");
    let first = Shadow { x: 10.0, y: 2.0, blur: 3.0, spread: 0.0, color: CssColor::Current, inset: false };
    let second = Shadow { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, color: CssColor::Rgba(Color::rgb(0, 0, 255)), inset: false };
    assert_eq!(a.text_shadow[..], [first, second]);
    // `text-shadow` is inherited. `clip-path` is not inherited.
    let b = style(&dom, "b");
    assert_eq!(b.text_shadow.len(), 2);
    let form = |s: &gloria::style::ComputedStyle| s.clip_path.as_ref().expect("a shape").form.clone();
    assert_eq!(b.clip_path, None);
    let (px, pct) = (LP::px, LP::percent);
    assert_eq!(form(&a), Form::Inset([px(10.0), pct(0.1), px(10.0), pct(0.1)], [[px(2.0), px(2.0)], [pct(0.5), pct(0.5)], [px(2.0), px(2.0)], [pct(0.5), pct(0.5)]]));
    assert!(a.is_stacking_context());
    assert_eq!(form(&style(&dom, "c")), Form::Circle(ShapeRadius::Length(pct(0.4)), Some([px(10.0), pct(0.25)])));
    assert_eq!(
        form(&style(&dom, "d")),
        Form::Ellipse(ShapeRadius::FarthestSide, ShapeRadius::Length(px(5.0)), None)
    );
    assert_eq!(form(&style(&dom, "e")), Form::Polygon(vec![[px(0.0), px(0.0)], [pct(1.0), px(0.0)], [pct(0.5), px(10.0)]], false));
}

#[test]
fn transition_properties_parse_to_lists() {
    let dom = styled(
        "<style>
        #a { transition: width 1s, opacity 250ms ease-in 2s, margin .5s cubic-bezier(0.1, 0.7, 1, 0.1) -1s, steps(3, jump-start) 2s; }
        #b { transition-property: width, height; transition-duration: 1s; transition-delay: 100ms, 200ms, 300ms; transition-timing-function: step-end; }
        #c { -webkit-transition: all 300ms linear; transition: width 1s, none; }
        #d { transition: none; }
        #e { transition: -1s; transition-duration: -1s; transition-property: none, width; }
        </style><p id=a><span id=in></span><p id=b><p id=c><p id=d><p id=e>",
        800.0,
    );
    let name = |n: &str| TransitionProperty::Name(Rc::from(n));
    let a = style(&dom, "a");
    assert_eq!(a.transition_property.0[..], [name("width"), name("opacity"), name("margin"), TransitionProperty::All]);
    assert_eq!(a.transition_duration.0[..], [1000.0, 250.0, 500.0, 2000.0]);
    assert_eq!(a.transition_delay.0[..], [0.0, 2000.0, -1000.0, 0.0]);
    assert_eq!(
        a.transition_timing_function.0[..],
        [Easing::EASE, Easing::CubicBezier(0.42, 0.0, 1.0, 1.0), Easing::CubicBezier(0.1, 0.7, 1.0, 0.1), Easing::Steps(3, StepPosition::Start)]
    );
    assert!(a.has_effects());
    // The transition properties are not inherited.
    assert!(!style(&dom, "in").has_effects());
    let b = style(&dom, "b");
    assert_eq!(b.transition_property.0[..], [name("width"), name("height")]);
    // A list that is shorter repeats.
    assert_eq!(*b.transition_duration.get(1), 1000.0);
    assert_eq!(*b.transition_delay.get(1), 200.0);
    assert_eq!(*b.transition_timing_function.get(1), Easing::Steps(1, StepPosition::End));
    // `none` in a list with other items is not valid: the declaration with the prefix stays.
    let c = style(&dom, "c");
    assert_eq!(c.transition_property.0[..], [TransitionProperty::All]);
    assert_eq!(c.transition_duration.0[..], [300.0]);
    assert_eq!(c.transition_timing_function.0[..], [Easing::Linear]);
    assert_eq!(style(&dom, "d").transition_property.0[..], [TransitionProperty::None]);
    // A negative duration is not valid.
    let e = style(&dom, "e");
    assert_eq!(e.transition_duration.0[..], [0.0]);
    assert_eq!(e.transition_property.0[..], [TransitionProperty::All]);
    assert!(!e.has_effects());
}

#[test]
fn animation_properties_and_keyframes_parse() {
    let dom = styled(
        "<style>
        #a { animation: spin 1s linear infinite, 2s ease-out 500ms 2.5 alternate both paused Fade; }
        #b { animation-name: a, none, \"b c\"; animation-duration: 1s, 2s; animation-iteration-count: infinite, 0; animation-direction: reverse;
             animation-fill-mode: forwards; animation-play-state: paused; animation-delay: -1s; animation-timing-function: steps(4); }
        #c { animation: 1s none; }
        #d { -webkit-animation: 3s reverse backwards ease-in-out normal; }
        </style><p id=a><p id=b><p id=c><p id=d>",
        800.0,
    );
    let name = |n: &str| Some(Rc::<str>::from(n));
    let a = style(&dom, "a");
    assert_eq!(a.animation_name.0[..], [name("spin"), name("Fade")]);
    assert_eq!(a.animation_duration.0[..], [1000.0, 2000.0]);
    assert_eq!(a.animation_delay.0[..], [0.0, 500.0]);
    assert_eq!(a.animation_timing_function.0[..], [Easing::Linear, Easing::CubicBezier(0.0, 0.0, 0.58, 1.0)]);
    assert_eq!(a.animation_iteration_count.0[..], [f32::INFINITY, 2.5]);
    assert_eq!(a.animation_direction.0[..], [AnimationDirection::Normal, AnimationDirection::Alternate]);
    assert_eq!(a.animation_fill_mode.0[..], [AnimationFillMode::None, AnimationFillMode::Both]);
    assert_eq!(a.animation_play_state.0[..], [AnimationPlayState::Running, AnimationPlayState::Paused]);
    let b = style(&dom, "b");
    assert_eq!(b.animation_name.0[..], [name("a"), None, name("b c")]);
    assert_eq!(*b.animation_duration.get(2), 1000.0);
    assert_eq!(b.animation_iteration_count.0[..], [f32::INFINITY, 0.0]);
    assert_eq!(b.animation_direction.0[..], [AnimationDirection::Reverse]);
    assert_eq!(b.animation_fill_mode.0[..], [AnimationFillMode::Forwards]);
    assert_eq!(b.animation_delay.0[..], [-1000.0]);
    assert_eq!(b.animation_timing_function.0[..], [Easing::Steps(4, StepPosition::End)]);
    let c = style(&dom, "c");
    assert_eq!(c.animation_name.0[..], [None]);
    assert!(!c.has_effects());
    // In the shorthand a word is the name only if no other part can take it: `reverse` is the direction, so the
    // second keyword of the direction, `normal`, is the name.
    let d = style(&dom, "d");
    assert_eq!(d.animation_direction.0[..], [AnimationDirection::Reverse]);
    assert_eq!(d.animation_fill_mode.0[..], [AnimationFillMode::Backwards]);
    assert_eq!(d.animation_name.0[..], [name("normal")]);

    let sheet = parse_stylesheet(
        "@keyframes spin { to { transform: rotate(360deg) } }
         @-webkit-keyframes \"two words\" { 50%, from { opacity: 0; animation-timing-function: ease-in; color: red !important } 25% { width: 10px } 120% { width: 0 } bad { width: 1px } }
         @media (min-width: 100px) { @keyframes inner { from { top: 0 } } }
         @keyframes { from { top: 0 } }
         p { color: red }",
        false,
    );
    let names: Vec<&str> = sheet.keyframes.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["spin", "two words", "inner"]);
    assert_eq!(sheet.rules.len(), 1);
    let spin = &sheet.keyframes[0];
    assert_eq!(spin.frames.len(), 1);
    assert_eq!(spin.frames[0].offset, 1.0);
    assert_eq!(spin.frames[0].declarations.len(), 1);
    // The keyframes are in the order of their offsets. A keyframe with a selector that is not valid is dropped.
    let two = &sheet.keyframes[1];
    let offsets: Vec<f32> = two.frames.iter().map(|f| f.offset).collect();
    assert_eq!(offsets, [0.0, 0.25, 0.5]);
    assert_eq!(two.frames[0].easing, Some(Easing::CubicBezier(0.42, 0.0, 1.0, 1.0)));
    // The timing function and the `!important` declaration are not values of the keyframe.
    assert_eq!(two.frames[0].declarations.len(), 1);
    assert_eq!(two.frames[1].easing, None);
    assert_eq!(sheet.keyframes[2].media.len(), 1);
}

#[test]
fn media_queries_read_the_reduced_motion_setting() {
    use gloria::css::sheet::MediaList;
    let device = |reduced_motion| Device { width: 800.0, height: 600.0, device_pixel_ratio: 1.0, reduced_motion, ..Device::default() };
    for (query, plain, reduced) in [
        ("(prefers-reduced-motion: reduce)", false, true),
        ("(prefers-reduced-motion: no-preference)", true, false),
        ("(prefers-reduced-motion)", false, true),
        ("not all and (prefers-reduced-motion: reduce)", true, false),
        ("(prefers-reduced-motion: other)", false, false),
    ] {
        let list = MediaList::parse_str(query);
        assert_eq!(list.matches(&device(false)), plain, "{query}");
        assert_eq!(list.matches(&device(true)), reduced, "{query}");
    }
}

#[test]
fn media_queries_have_math_functions_ranges_and_conditions() {
    use gloria::css::sheet::MediaList;
    let device = |width| Device { width, height: 600.0, device_pixel_ratio: 1.0, ..Device::default() };
    // The query, and the answer at 480 px and at 1000 px. 1rem is 16px in a media query.
    for (query, narrow, wide) in [
        ("(width < calc(1rem * 2 + 15rem + 2rem + 31rem))", true, false),
        ("(width < calc(1rem * 2 + (15rem + 2rem) * 2 + 31rem))", true, true),
        ("(min-width: calc(10rem + 5px))", true, true),
        ("(max-width: max(30rem, 100px))", true, false),
        ("screen and (width >= calc(40rem))", false, true),
        ("(400px < width <= 700px)", true, false),
        ("(400px < width <= calc(70rem))", true, true),
        ("(500px < width < 900px)", false, false),
        ("(width < 500px) or (width > 900px)", true, true),
        ("(width < 400px) or (width > 900px)", false, true),
        ("(width > 400px) and ((width < 500px) or (orientation: portrait))", true, false),
        ("(not (width < 500px))", false, true),
        ("not (width < 500px)", false, true),
        ("(width < 500px) and (height > 100px) or (width > 900px)", false, false),
        ("screen and (width < 500px) or (width > 900px)", false, false),
        ("(width < calc(1rem +))", false, false),
    ] {
        let list = MediaList::parse_str(query);
        assert_eq!(list.matches(&device(480.0)), narrow, "{query} at 480");
        assert_eq!(list.matches(&device(1000.0)), wide, "{query} at 1000");
    }
}

/// A CSS-wide keyword is the full value of a custom property. `initial` gives the guaranteed-invalid value, so
/// `var()` uses its fallback; the other keywords give the inherited value.
#[test]
fn css_wide_keywords_on_custom_properties() {
    let dom = styled(
        "<style>
        :root { --a: 1px; --b: 2px; --c: 3px; --d: 4px; --e: 5px; --on: initial; --off: ; }
        #box { --a: initial; --b: inherit; --c: unset; --d: revert; --e: revert-layer; --new: INHERIT;
               --chain: var(--a, 9px); --toggle: var(--on) 7px; --space: var(--off) 8px; }
        #k { margin-left: var(--a, 11px); margin-right: var(--b, 12px); margin-top: var(--c, 13px);
             margin-bottom: var(--d, 14px); padding-left: var(--e, 15px); padding-right: var(--new, 16px);
             padding-top: var(--chain); padding-bottom: var(--toggle, 17px); border-left: var(--space) solid; }
        #important { --a: 6px; --a: initial !important; margin-left: var(--a, 18px); }
        #deep { --a: inherit; margin-left: var(--a, 19px); }
        </style>
        <div id=box><p id=k>x</p><p id=deep>y</p></div><p id=important>z</p>",
        800.0,
    );
    let k = style(&dom, "k");
    assert_eq!(k.margin_left, Size::Lp(LP::px(11.0)), "initial");
    assert_eq!(k.margin_right, Size::Lp(LP::px(2.0)), "inherit");
    assert_eq!(k.margin_top, Size::Lp(LP::px(3.0)), "unset");
    assert_eq!(k.margin_bottom, Size::Lp(LP::px(4.0)), "revert");
    assert_eq!(k.padding_left, LP::px(5.0), "revert-layer");
    assert_eq!(k.padding_right, LP::px(16.0), "inherit without a value in the parent");
    assert_eq!(k.padding_top, LP::px(9.0), "a reference to a property that is initial");
    assert_eq!(k.padding_bottom, LP::px(17.0), "a value that refers to the guaranteed-invalid value");
    assert_eq!(k.border_left_width, 8.0, "an empty value is a valid value");
    assert_eq!(style(&dom, "important").margin_left, Size::Lp(LP::px(18.0)));
    // `--a` of the parent is guaranteed-invalid, so `inherit` gives no value.
    assert_eq!(style(&dom, "deep").margin_left, Size::Lp(LP::px(19.0)));
    assert!(!style(&dom, "box").custom.contains_key("--a"));
    assert!(!style(&dom, "box").custom.contains_key("--on"));
}
