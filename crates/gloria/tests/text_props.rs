//! The properties of CSS Text 3 and 4 for tabs, the last line, the indent, and hyphens, `line-clamp`, and the text
//! decorations. The expected rectangles are the ones of Chrome for a font with characters that are 12 pixels wide
//! (Courier, 20 pixels) and lines of 30 pixels. The Text interface is `FixedText` with `font-size: 24px`, so a
//! character is 12 pixels wide here too.

mod common;

use common::{harness, Harness};
use gloria::geom::{Color, Point};
use gloria::paint::{BorderStyle, DisplayItem};

const HEAD: &str = "<!doctype html><style>body { margin: 0; font-size: 24px; line-height: 30px; width: 600px } div, p { margin: 0 }
  .c { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden; width: 100px }</style>
  <script>
  const round = (v) => Math.round(v);
  // The rectangles `x,y,width` of the text nodes, and of each character of the first one.
  const rects = (e) => { const b = e.getBoundingClientRect(), w = document.createTreeWalker(e, 4), out = [];
    while (w.nextNode()) { const r = document.createRange(); r.selectNodeContents(w.currentNode);
      for (const c of r.getClientRects()) out.push([c.left - b.left, c.top - b.top, c.width].map(round).join()); }
    return 'h' + round(b.height) + ' ' + out.join(' '); };
  const chars = (e) => { const b = e.getBoundingClientRect(), n = e.firstChild, out = [];
    for (let i = 0; i < n.length; i++) { const r = document.createRange(); r.setStart(n, i); r.setEnd(n, i + 1);
      const c = r.getBoundingClientRect(); out.push(round(c.left - b.left) + '+' + round(c.width)); }
    return out.join(' '); };
  </script>";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn load(body: &str) -> Harness {
    harness(&format!("{HEAD}{body}"))
}

/// The rectangles of the text of a `div` with a style.
fn rects(style: &str, html: &str) -> String {
    js(&mut load(&format!("<div id=e style='{style}'>{html}</div>")), "rects(e)")
}

/// The place and the width of each character of a `div` with a style and one text node.
fn chars(style: &str, html: &str) -> String {
    js(&mut load(&format!("<div id=e style='{style}'>{html}</div>")), "chars(e)")
}

/// The text items of the page with their places, from the top to the bottom.
fn texts(h: &Harness) -> Vec<(String, f32, f32)> {
    let mut out: Vec<(String, f32, f32)> =
        h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, origin, .. } = i { Some((text.clone(), origin.x, origin.y)) } else { None }).collect();
    out.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)));
    out
}

/// The text of each line of the page.
fn lines(h: &Harness) -> Vec<String> {
    let mut out: Vec<(f32, String)> = Vec::new();
    for (text, _, y) in texts(h) {
        match out.last_mut() {
            Some(l) if l.0 == y => l.1.push_str(&text),
            _ => out.push((y, text)),
        }
    }
    out.into_iter().map(|l| l.1).collect()
}

#[test]
fn a_tab_goes_to_the_next_tab_stop() {
    assert_eq!(chars("tab-size:4;white-space:pre", "a\tb"), "0+12 12+36 48+12");
    assert_eq!(chars("white-space:pre", "a\tb\tcd"), "0+12 12+84 96+12 108+84 192+12 204+12");
    assert_eq!(chars("tab-size:4;white-space:pre", "\t\tb"), "0+48 48+48 96+12");
    // A tab at a tab stop goes to the next one.
    assert_eq!(chars("tab-size:4;white-space:pre", "abcd\tb"), "0+12 12+12 24+12 36+12 48+48 96+12");
    assert_eq!(chars("tab-size:56px;white-space:pre", "abcd\tb"), "0+12 12+12 24+12 36+12 48+8 56+12");
    // A tab is not narrower than one half of the width of a `0`.
    assert_eq!(chars("tab-size:52px;white-space:pre", "abcd\tb"), "0+12 12+12 24+12 36+12 48+56 104+12");
    assert_eq!(chars("tab-size:0;white-space:pre", "abcd\tb"), "0+12 12+12 24+12 36+12 48+0 48+12");
    // The letter spacing and the word spacing are a part of the width of a space.
    assert_eq!(chars("tab-size:4;white-space:pre;letter-spacing:2px;word-spacing:3px", "a\tb"), "0+14 14+54 68+14");
}

#[test]
fn the_tab_stops_start_at_the_edge_of_the_block() {
    assert_eq!(chars("tab-size:4;white-space:pre;text-indent:10px", "a\tb"), "10+12 22+26 48+12");
    assert_eq!(chars("tab-size:4;white-space:pre;padding-left:10px", "a\tb"), "10+12 22+36 58+12");
    assert_eq!(chars("tab-size:4;white-space:pre;text-align:center;width:200px", "a\tb"), "70+12 82+36 118+12");
    assert_eq!(chars("tab-size:4;white-space:pre;direction:rtl;width:200px", "a\tb"), "188+12 152+36 140+12");
    let h = "a<span style=\"padding-left:5px\">\tb</span>";
    let mut page = load(&format!("<div style='tab-size:4;white-space:pre'>{h}</div><div id=w style='tab-size:4;white-space:pre;width:max-content'>a\tb</div>"));
    assert_eq!(js(&mut page, "chars(document.querySelector('span'))"), "5+31 36+12");
    assert_eq!(js(&mut page, "w.offsetWidth"), "60");
}

#[test]
fn a_line_with_a_tab_can_break_after_it() {
    assert_eq!(rects("tab-size:4;white-space:pre-wrap;width:100px", "abcdefg\tbcd").split(' ').next(), Some("h60"));
    let h = load("<div style='tab-size:4;white-space:pre-wrap;width:100px'>ab\tbcd\tef</div>");
    let t = texts(&h);
    assert_eq!(t.iter().map(|t| (t.0.trim_ascii(), t.1)).filter(|t| !t.0.is_empty()).collect::<Vec<_>>(), [("ab", 0.0), ("bcd", 48.0), ("ef", 0.0)]);
}

#[test]
fn the_last_line_has_its_own_alignment() {
    assert_eq!(rects("text-align-last:center;width:100px", "aaa bbb ccc"), "h60 0,3,84 32,33,36");
    assert_eq!(rects("text-align:justify;width:100px", "aa bb cc dd ee"), "h60 0,3,100 0,33,60");
    assert_eq!(rects("text-align-last:justify;width:100px", "aa bb cc"), "h30 0,3,100");
    assert_eq!(rects("text-align:justify;text-align-last:justify;width:100px", "aa bb cc"), "h30 0,3,100");
    // The line before a forced break is a last line too.
    assert_eq!(rects("text-align-last:right;width:100px", "aa bb<br>cc dd ee ff"), "h90 40,3,60 0,33,96 76,63,24");
    assert_eq!(rects("text-align-last:end;direction:rtl;width:100px", "aa"), "h30 0,3,24");
}

#[test]
fn text_justify_selects_the_places_for_the_space() {
    assert_eq!(rects("text-align:justify;text-justify:none;width:100px", "aa bb cc dd ee"), "h60 0,3,96 0,33,60");
    assert_eq!(rects("text-align:justify;text-justify:inter-character;width:100px", "aa bb cc dd ee"), "h60 0,3,100 0,33,60");
    // `inter-character` puts the space between all characters: the 8 characters have 7 gaps.
    let h = load("<div style='text-align:justify;text-justify:inter-character;width:110px'>aa bb cc dd ee</div>");
    let spacing = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Text { letter_spacing, word_spacing, .. } = i { Some((*letter_spacing, *word_spacing)) } else { None });
    assert_eq!(spacing, Some((2.0, 0.0)));
}

#[test]
fn the_indent_can_hang_and_start_again() {
    assert_eq!(rects("text-indent:20px;width:100px", "aa bb cc<br>dd ee"), "h90 20,3,60 0,33,24 0,63,60");
    assert_eq!(rects("text-indent:20px hanging;width:100px", "aa bb cc dd ee"), "h60 0,3,96 20,33,60");
    assert_eq!(rects("text-indent:20px each-line;width:100px", "aa bb cc<br>dd ee"), "h90 20,3,60 0,33,24 20,63,60");
    assert_eq!(rects("text-indent:each-line 20px hanging;width:100px", "aa bb cc dd<br>dd ee"), "h90 0,3,96 20,33,24 0,63,60");
}

#[test]
fn a_hyphen_has_the_characters_of_the_property() {
    let shown = |style: &str| lines(&load(&format!("<div style='width:60px;{style}'>abc\u{AD}defg</div>")));
    assert_eq!(shown(""), ["abc-", "defg"]);
    assert_eq!(shown("hyphenate-character:\"==\""), ["abc==", "defg"]);
    assert_eq!(shown("-webkit-hyphenate-character:\"\""), ["abc", "defg"]);
    // The characters need room in the line.
    let wide = lines(&load("<div style='width:72px;hyphenate-character:\"===\"'>a b\u{AD}cdefg</div>"));
    assert_eq!(wide, ["a b===", "cdefg"]);
    let narrow = lines(&load("<div style='width:60px;hyphenate-character:\"===\"'>a b\u{AD}cdefg</div>"));
    assert_eq!(narrow.iter().map(|l| l.trim_ascii()).collect::<Vec<_>>(), ["a", "b===", "cdefg"]);
}

#[test]
fn text_transform_makes_full_width_characters() {
    let shown = |style: &str, text: &str| lines(&load(&format!("<div style='{style}'>{text}</div>"))).concat();
    assert_eq!(shown("text-transform:full-width", "aB 1!"), "\u{FF41}\u{FF22}\u{3000}\u{FF11}\u{FF01}");
    assert_eq!(shown("text-transform:full-width uppercase", "a"), "\u{FF21}");
    assert_eq!(shown("text-transform:full-width", "\u{FF71}\u{20A9}"), "\u{30A2}\u{FFE6}");
    assert_eq!(shown("text-transform:full-size-kana", "\u{3041}\u{30E3}\u{FF67}"), "\u{3042}\u{30E4}\u{FF71}");
    let mut h = load("<div id=e style='text-transform:full-width capitalize'></div>");
    assert_eq!(js(&mut h, "getComputedStyle(e).textTransform"), "capitalize full-width");
}

#[test]
fn line_clamp_ends_the_box_at_the_line() {
    let clamp = |style: &str, html: &str| js(&mut load(&format!("<div id=e class=c style='{style}'>{html}</div>")), "[e.offsetHeight, e.scrollHeight, getComputedStyle(e).display].join()");
    let long = "aaa bbb ccc ddd eee fff";
    assert_eq!(clamp("", long), "60,90,flow-root");
    assert_eq!(clamp("", "aaa bbb ccc ddd"), "60,60,flow-root");
    // Chrome adds the padding at the end to the scroll height (100).
    assert_eq!(clamp("padding:5px 0", long), "70,95,flow-root");
    assert_eq!(clamp("height:100px", long), "100,100,flow-root");
    assert_eq!(clamp("min-height:80px", long), "80,90,flow-root");
    assert_eq!(clamp("max-height:50px", long), "50,90,flow-root");
    assert_eq!(clamp("display:-webkit-inline-box", long), "60,90,inline-block");
    // The lines of the blocks in the box count. The margin after the line goes away, and the padding stays.
    assert_eq!(clamp("", "<p style=\"margin:10px 0\">aaa bbb ccc</p><p style=\"margin:10px 0\">ddd eee fff</p>"), "70,140,flow-root");
    assert_eq!(clamp("-webkit-line-clamp:1", "<p style=\"margin:10px 0\">aaa</p><p style=\"margin:10px 0\">ddd eee fff</p>"), "40,110,flow-root");
    assert_eq!(clamp("", "<p style=\"margin:0 0 10px;padding:5px;border:1px solid red\">aa bb cc</p><p>ddd</p>"), "72,112,flow-root");
    // The lines of another formatting context do not count, and a float does not make the box higher.
    assert_eq!(clamp("", "<div style=\"display:flow-root\">aa<br>bb<br>cc</div>dd<br>ee<br>ff"), "150,180,flow-root");
    assert_eq!(clamp("", "<div style=\"float:left;width:20px;height:100px\"></div>aaa bbb ccc ddd eee fff"), "60,150,flow-root");
    // Only a `-webkit-box` with a vertical axis clamps.
    let plain = |style: &str| js(&mut load(&format!("<div id=e style='width:100px;overflow:hidden;-webkit-line-clamp:2;{style}'>{long}</div>")), "[e.offsetHeight, getComputedStyle(e).display].join()");
    assert_eq!(plain(""), "90,block");
    assert_eq!(plain("display:flow-root;-webkit-box-orient:vertical"), "90,flow-root");
    assert_eq!(plain("display:-webkit-box"), "90,-webkit-box");
    assert_eq!(plain("display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:none"), "90,-webkit-box");
}

#[test]
fn the_last_line_of_a_clamp_has_an_ellipsis() {
    let shown = |style: &str, html: &str| lines(&load(&format!("<div class=c style='{style}'>{html}</div>")));
    assert_eq!(shown("", "aaa bbb ccc ddd eee"), ["aaa bbb", "ccc ddd\u{2026}", "eee"]);
    assert_eq!(shown("", "aaa bbb ccc ddd"), ["aaa bbb", "ccc ddd"]);
    assert_eq!(shown("", "aaa<br>bbbbbbbb<br>ccc"), ["aaa", "bbbbbbb\u{2026}", "ccc"]);
    assert_eq!(shown("", "aaa<br>bbb<br>ccc"), ["aaa", "bbb\u{2026}", "ccc"]);
    assert_eq!(shown("", "<p>aaa</p><p>bbb</p><p>ccc</p>"), ["aaa", "bbb\u{2026}", "ccc"]);
    // The ellipsis is at the end of the content, also in a line that is not at the start.
    let h = load("<div class=c style='text-align:center'>aaa<br>bbb<br>ccc</div><div class=c style='text-align:right'>aaa<br>bbb<br>ccc</div><div class=c dir=rtl>aaa<br>bbb<br>ccc</div>");
    let dots: Vec<f32> = texts(&h).iter().filter(|t| t.0 == "\u{2026}").map(|t| t.1).collect();
    assert_eq!(dots, [68.0, 88.0, 52.0]);
}

#[test]
fn the_standard_line_clamp_needs_no_old_flexible_box() {
    let mut h = load("<div id=e style='width:100px;line-clamp:2'>aaa bbb ccc ddd eee fff</div>");
    assert_eq!(js(&mut h, "[e.offsetHeight, e.scrollHeight, getComputedStyle(e).lineClamp].join()"), "60,60,2");
    // The lines after the clamp do not show.
    assert_eq!(lines(&h), ["aaa bbb", "ccc ddd\u{2026}"]);
}

#[test]
fn an_old_flexible_box_has_its_axis() {
    let mut h = load("<div id=a style='display:-webkit-box;-webkit-box-orient:vertical;width:100px'><p style='margin:10px 0'>aaa</p><p style='margin:10px 0'>bbb</p></div>
        <div id=b style='display:-webkit-box;width:100px'><p>aaa</p><p>bbb</p></div>");
    assert_eq!(js(&mut h, "[rects(a), rects(b)].join(' | ')"), "h100 0,13,36 0,63,36 | h30 0,3,36 36,3,36");
}

#[test]
fn a_string_of_text_overflow_replaces_the_end_of_a_line() {
    let shown = |style: &str, html: &str| texts(&load(&format!("<div style='width:100px;white-space:nowrap;overflow:hidden;{style}'>{html}</div>")));
    let item = |text: &str, x: f32| (text.to_string(), x);
    let places = |style: &str, html: &str| shown(style, html).into_iter().map(|(t, x, _)| (t, x)).collect::<Vec<_>>();
    assert_eq!(places("text-overflow:\"--\"", "aaaaaaaaaaaa"), [item("aaaaaa", 0.0), item("--", 72.0)]);
    assert_eq!(places("text-overflow:\"--\"", "aaa"), [item("aaa", 0.0)]);
    assert_eq!(places("text-overflow:\"\"", "aaaaaaaaaaaa").iter().map(|t| t.0.as_str()).collect::<String>(), "aaaaaaaa");
    assert_eq!(places("text-overflow:\"--\";direction:rtl", "aaaaaaaaaaaa").iter().map(|t| t.0.as_str()).collect::<String>(), "--aaaaaa");
    // A text from right to left goes to the host with its direction.
    let h = load("<div style='width:100px;white-space:nowrap;overflow:hidden;text-overflow:\"\u{5d0}\u{5d1}\"'>aaaaaaaaaaaa</div>");
    assert!(h.page.display_list().items.iter().any(|i| matches!(i, DisplayItem::Text { text, rtl: true, .. } if text == "\u{5d0}\u{5d1}")));
    // The used text has a limit: each line has a copy.
    let long = format!("text-overflow:\"{}\"", "x".repeat(5000));
    assert_eq!(shown(&long, "aaaaaaaaaaaa")[1].0.len(), 512);
}

/// The decoration lines of the page: the two ends, the width, and the style.
fn marks(h: &Harness) -> Vec<(f32, f32, f32, f32, BorderStyle)> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Line { from, to, width, style, .. } = i { Some((from.x, to.x, from.y - width / 2.0, *width, *style)) } else { None }).collect()
}

/// The top and the thickness of the lines of the text `xxx` with 20 pixels. The baseline is at 27, and the top of the
/// text is at 9, as they are for Arial in Chrome.
fn decoration(style: &str) -> Vec<(f32, f32)> {
    let h = load(&format!("<div style='font-size:20px;line-height:42px;text-decoration:underline;{style}'>xxx</div>"));
    marks(&h).iter().map(|m| (m.2, m.3)).collect()
}

#[test]
fn a_decoration_line_has_a_thickness_and_an_offset() {
    assert_eq!(decoration(""), [(28.0, 2.0)]);
    assert_eq!(decoration("text-decoration-thickness:3px"), [(29.0, 3.0)]);
    assert_eq!(decoration("text-decoration-thickness:10%"), [(28.0, 2.0)]);
    assert_eq!(decoration("text-decoration-thickness:0"), [(28.0, 1.0)]);
    assert_eq!(decoration("text-underline-offset:5px"), [(32.0, 2.0)]);
    assert_eq!(decoration("text-underline-offset:25%"), [(32.0, 2.0)]);
    assert_eq!(decoration("text-underline-offset:0"), [(27.0, 2.0)]);
    assert_eq!(decoration("text-underline-offset:-5px"), [(22.0, 2.0)]);
    assert_eq!(decoration("text-underline-position:under;text-underline-offset:3px"), [(34.0, 2.0)]);
    assert_eq!(decoration("text-decoration-line:overline;text-decoration-thickness:4px"), [(7.0, 4.0)]);
    assert_eq!(decoration("text-decoration-style:double"), [(28.0, 2.0), (31.0, 2.0)]);
    let h = load("<u style='text-decoration-style:dashed'>a</u><u style='text-decoration:underline dotted'>b</u>");
    assert_eq!(marks(&h).iter().map(|m| m.4).collect::<Vec<_>>(), [BorderStyle::Dashed, BorderStyle::Dotted]);
}

#[test]
fn a_decoration_keeps_the_style_of_its_box() {
    // The line of the outer box has the size, the color, and the thickness of the outer box.
    let h = load("<u style='font-size:40px;color:red'><span style='font-size:16px;color:blue;text-decoration:line-through 1px lime'>xxx</span></u>");
    let items: Vec<(Color, f32)> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Line { color, width, .. } = i { Some((*color, *width)) } else { None }).collect();
    assert_eq!(items, [(Color::rgb(255, 0, 0), 4.0), (Color::rgb(0, 255, 0), 1.0)]);
    // An underline is below the text, and a line through the text is above it.
    let order: Vec<&str> = h.page.display_list().items.iter().filter_map(|i| match i {
        DisplayItem::Line { .. } => Some("line"),
        DisplayItem::Text { .. } => Some("text"),
        _ => None,
    }).collect();
    assert_eq!(order, ["line", "text", "line"]);
}

#[test]
fn a_wavy_line_is_a_shape() {
    let h = load("<u style='font-size:20px;line-height:42px;text-decoration-style:wavy'>xxxxx</u>");
    let items = &h.page.display_list().items;
    let points = items.iter().find_map(|i| if let DisplayItem::PushClipPolygon { points, .. } = i { Some(points) } else { None }).expect("the wave");
    let (top, bottom) = points.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    // Chrome paints the rows from 28 to 34 for a line of 2 pixels.
    assert!((27.5..=28.5).contains(&top) && (33.5..=35.5).contains(&bottom), "{top} {bottom}");
    assert!(points.iter().all(|p: &Point| (0.0..=50.0).contains(&p.x)));
}

#[test]
fn the_values_have_a_serialization() {
    let mut h = load("<div id=e></div>");
    let mut get = |css: &str, name: &str| js(&mut h, &format!("e.style.cssText = '{css}'; getComputedStyle(e).getPropertyValue('{name}')"));
    assert_eq!(get("", "tab-size"), "8");
    assert_eq!(get("tab-size:2.5", "tab-size"), "2.5");
    assert_eq!(get("tab-size:1em", "tab-size"), "24px");
    assert_eq!(get("", "text-align-last"), "auto");
    assert_eq!(get("", "text-justify"), "auto");
    assert_eq!(get("text-indent:10% hanging", "text-indent"), "10% hanging");
    assert_eq!(get("text-indent:each-line hanging 10%", "text-indent"), "10% hanging each-line");
    assert_eq!(get("", "hyphenate-character"), "auto");
    assert_eq!(get("hyphenate-character:\"x\"", "hyphenate-character"), "\"x\"");
    assert_eq!(get("", "-webkit-line-clamp"), "none");
    assert_eq!(get("", "-webkit-box-orient"), "horizontal");
    assert_eq!(get("", "text-decoration-thickness"), "auto");
    assert_eq!(get("text-decoration-thickness:10%", "text-decoration-thickness"), "10%");
    assert_eq!(get("", "text-decoration-style"), "solid");
    assert_eq!(get("", "text-underline-offset"), "auto");
    assert_eq!(get("", "text-decoration-skip-ink"), "auto");
    assert_eq!(get("text-decoration:underline dotted 3px red", "text-decoration"), "underline 3px dotted rgb(255, 0, 0)");
    assert_eq!(get("text-decoration:underline", "text-decoration"), "underline");
    let mut set = |css: &str| js(&mut h, &format!("e.style.cssText = '{css}'; e.style.cssText"));
    assert_eq!(set("text-decoration:underline dotted 3px red"), "text-decoration: underline 3px dotted red;");
    assert_eq!(set("text-indent:each-line 0"), "text-indent: 0px each-line;");
    assert_eq!(set("text-decoration:auto"), "text-decoration: none;");
    assert_eq!(set("text-decoration:10% overline"), "text-decoration: overline 10%;");
    assert_eq!(set("text-decoration:underline from-font"), "text-decoration: underline from-font;");
}

#[test]
fn css_supports_knows_the_properties() {
    let mut h = load("");
    let mut ok = |s: &str| js(&mut h, &format!("CSS.supports('{s}')")) == "true";
    for s in ["tab-size:4", "tab-size:4px", "text-align-last:justify", "text-justify:inter-character", "text-indent:1px hanging", "text-indent:1px each-line",
        "hyphenate-character:\"a\"", "text-decoration-skip-ink:all", "text-decoration-thickness:from-font", "text-decoration-thickness:10%",
        "text-underline-offset:10%", "-webkit-line-clamp:2", "display:-webkit-box", "text-decoration:underline wavy red", "line-clamp:3"] {
        assert!(ok(s), "{s}");
    }
    for s in ["tab-size:10%", "tab-size:-1", "text-align:justify-all", "text-decoration-skip-ink:some", "-webkit-line-clamp:0", "text-indent:hanging", "text-decoration:1px 2px"] {
        assert!(!ok(s), "{s}");
    }
}

/// The other cases are in `crates/gloria-ref/tests/chrome/text-box.html`. The baseline of a line is 22.2 pixels below
/// its top here, and the ascent is 19.2 pixels.
#[test]
fn text_box_trim_ends_at_the_text() {
    let height = |style: &str, html: &str| {
        let out = js(&mut load(&format!("<div id=e style='{style}'>{html}</div>")), "String(e.getBoundingClientRect().height)");
        (out.parse::<f32>().unwrap() * 10.0).round() / 10.0
    };
    assert_eq!(height("text-box:trim-both cap alphabetic", "a<br>b"), 49.2);
    assert_eq!(height("text-box:trim-start", "a<br>b"), 57.0);
    // The x-height of `FixedText` is one half of the font size.
    assert_eq!(height("text-box:ex text", "a"), 16.8);
    // The trim goes through blocks, but not through a padding or a flex container.
    assert_eq!(height("text-box:cap alphabetic", "<div><p>a</p></div><p>b</p>"), 49.2);
    assert_eq!(height("text-box:cap alphabetic", "<p style='padding:1px 0'>a</p>"), 32.0);
    assert_eq!(height("text-box:cap alphabetic", "<p style='display:flex'>a</p>"), 30.0);
    // The line that `line-clamp` shows as the last one has the trim.
    assert_eq!(height("text-box:cap alphabetic;line-clamp:2;width:40px", "aaa aaa aaa"), 49.2);
    assert_eq!(height("text-box:cap alphabetic;line-clamp:2;width:40px", "<p>aaa aaa aaa</p>"), 49.2);
}

/// A host with another height of the capital letters.
struct Capitals(gloria::host::FixedText);

impl gloria::host::TextHost for Capitals {
    fn font(&mut self, query: &gloria::host::FontQuery) -> gloria::host::FontId {
        self.0.font(query)
    }
    fn metrics(&mut self, font: gloria::host::FontId, size: f32) -> gloria::host::FontMetrics {
        self.0.metrics(font, size)
    }
    fn cap_height(&mut self, _font: gloria::host::FontId, size: f32) -> f32 {
        size * 0.6
    }
    fn measure(&mut self, font: gloria::host::FontId, size: f32, text: &str) -> f32 {
        self.0.measure(font, size, text)
    }
}

#[test]
fn the_host_gives_the_height_of_the_capital_letters() {
    use gloria::host::{FixedText, ManualClock, ScriptedNetwork, TestEntropy};
    use gloria::page::Hosts;
    let hosts = Hosts { text: Box::new(Capitals(FixedText::new())), network: Box::new(ScriptedNetwork::new()), clock: Box::new(ManualClock::new()), entropy: Box::new(TestEntropy::new()) };
    let mut page = gloria::page::Page::new(hosts, gloria::page::Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    page.load_html("<!doctype html><p id=e style='font:20px/40px a;text-box:trim-both cap alphabetic'>a</p>", "http://portal.test/");
    page.pump();
    assert_eq!(page.eval("String(e.getBoundingClientRect().height)").unwrap(), "12");
}

/// The expected places come from the text of CSS Text 3, section 9.2: Chrome does not have the property. A character of the text is 12 pixels wide, and an ideograph or a wide mark is 24 pixels wide.
#[test]
fn punctuation_hangs_outside_of_the_line() {
    // An opening quote or bracket at the start of the first line.
    assert_eq!(chars("hanging-punctuation:first", "\"ab"), "-12+12 0+12 12+12");
    assert_eq!(rects("hanging-punctuation:first;width:60px", "(aaaaa (bbb"), "h60 -12,3,72 0,33,48");
    assert_eq!(chars("hanging-punctuation:first", "ab"), "0+12 12+12");
    assert_eq!(chars("hanging-punctuation:first;direction:rtl;width:60px", "\u{5d0}"), "48+12");
    // A border between the mark and the edge, and a mark that is not on the first line of the block, do not hang.
    assert_eq!(rects("hanging-punctuation:first", "<span>(a</span>"), "h30 -12,3,24");
    assert_eq!(rects("hanging-punctuation:first", "<span style='padding-left:3px'>(a</span>"), "h30 3,3,24");
    assert_eq!(rects("hanging-punctuation:first", "a<p>(b</p>"), "h60 0,3,12 -12,33,24");
    // The indent moves the place.
    assert_eq!(chars("hanging-punctuation:first;text-indent:20px", "(a"), "8+12 20+12");
    // A stop or a comma hangs always, or only if it does not fit.
    assert_eq!(rects("width:48px", "aaaa, bb"), "h60 0,3,60 0,33,24");
    assert_eq!(rects("width:60px;text-align:right", "aa, bb."), "h60 24,3,36 24,33,36");
    assert_eq!(rects("width:60px;text-align:right;hanging-punctuation:force-end", "aa, bb."), "h60 36,3,36 36,33,36");
    assert_eq!(rects("width:60px;text-align:right;hanging-punctuation:allow-end", "aa, bb."), "h60 24,3,36 24,33,36");
    // Without the property the third line has the last word.
    assert_eq!(rects("width:60px", "aa bb, cc"), "h90 0,3,24 0,33,36 0,63,24");
    assert_eq!(rects("width:60px;hanging-punctuation:allow-end", "aa bb, cc"), "h60 0,3,72 0,33,24");
    assert_eq!(rects("width:60px;hanging-punctuation:force-end", "aa bb, cc"), "h60 0,3,72 0,33,24");
    assert_eq!(rects("width:60px;hanging-punctuation:allow-end", "aa <i style='padding-right:1px'>bb,</i> cc"), "h90 0,3,24 0,33,36 0,63,24");
    // Ideographs: three of them have the width of the line, and the stop is outside.
    assert_eq!(rects("width:72px;hanging-punctuation:allow-end", "\u{6c34}\u{6c34}\u{6c34}\u{3002}\u{6c34}"), "h60 0,3,96 0,33,24");
    assert_eq!(rects("width:72px", "\u{6c34}\u{6c34}\u{6c34}\u{3002}\u{6c34}"), "h60 0,3,48 0,33,72");
    // A closing quote or bracket at the end of the last line.
    assert_eq!(rects("width:60px;text-align:right;hanging-punctuation:last", "(aa) (bb)"), "h60 12,3,48 24,33,48");
    assert_eq!(rects("width:60px;hanging-punctuation:first last", "\"aaaaa\""), "h30 -12,3,84");
    // One mark alone hangs at one edge only.
    assert_eq!(rects("width:60px;hanging-punctuation:first last", "\""), "h30 -12,3,12");
    // The justification fills the line without the mark.
    assert_eq!(rects("width:72px;text-align:justify;hanging-punctuation:force-end", "aa bb, cc"), "h60 0,3,84 0,33,24");
    // The balanced lines know the marks: two lines, as without the balance.
    assert_eq!(rects("width:60px;text-wrap:balance;hanging-punctuation:allow-end", "aa bb, cc"), "h60 0,3,72 0,33,24");
    // The intrinsic widths do not have a mark that hangs always.
    assert_eq!(rects("display:inline-block;hanging-punctuation:first force-end;border-right:1px solid", "(aa."), "h30 -12,3,48");
    let width = |style: &str| js(&mut load(&format!("<span id=e style='display:inline-block;{style}'>(aa bb.</span>")), "String(e.getBoundingClientRect().width)");
    assert_eq!(width(""), "84");
    assert_eq!(width("hanging-punctuation:first force-end"), "60");
    assert_eq!(width("hanging-punctuation:allow-end"), "84");
    assert_eq!(width("width:min-content"), "36");
    assert_eq!(width("width:min-content;hanging-punctuation:allow-end"), "36");
    assert_eq!(width("width:min-content;hanging-punctuation:first allow-end"), "24");
}

#[test]
fn hanging_punctuation_parses() {
    let mut h = load("<p id=e></p>");
    js(&mut h, "globalThis.set = (v) => { e.style.cssText = ''; e.style.hangingPunctuation = v; return e.style.hangingPunctuation + '|' + getComputedStyle(e).hangingPunctuation }; ''");
    for (value, out) in [
        ("none", "none|none"), ("last first", "first last|first last"), ("last allow-end first", "first allow-end last|first allow-end last"),
        ("force-end allow-end", "|none"), ("first first", "|none"), ("none first", "|none"), ("end", "|none"),
    ] {
        assert_eq!(js(&mut h, &format!("set('{value}')")), out, "{value}");
    }
    assert_eq!(js(&mut h, "String([CSS.supports('hanging-punctuation', 'first last'), CSS.supports('hanging-punctuation', 'first none')])"), "true,false");
}
