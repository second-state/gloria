//! `CSSStyleDeclaration` (CSSOM): the shorthands of a computed style, of a `style` attribute, and of a rule, the
//! enumeration of the properties, and the used values of a box (`getComputedStyle`, CSSOM, section 9).

mod common;

use common::{harness, Harness, PLAIN};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The value of a script without the quotes of JSON.
fn text(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A page with the elements `p` (with a color) and `a` in it. `a` has no style.
fn page() -> Harness {
    harness(&format!("{PLAIN}<div id=p style='color: rgb(1, 2, 3)'><div id=a></div></div><script>const a = document.getElementById('a');</script>"))
}

#[test]
fn the_style_attribute_expands_a_shorthand() {
    let mut h = page();
    // The declarations of a block are the longhands (CSSOM, section 6.6). `cssText` puts them together again.
    for (css, list, out) in [
        ("margin: 1px 2px", "margin-top,margin-right,margin-bottom,margin-left", "margin: 1px 2px;"),
        ("margin: 0", "margin-top,margin-right,margin-bottom,margin-left", "margin: 0px;"),
        ("margin-top: 1px; margin-right: 2px; margin-bottom: 1px; margin-left: 4px", "margin-top,margin-right,margin-bottom,margin-left", "margin: 1px 2px 1px 4px;"),
        ("margin-top: 1px; margin-left: 2px", "margin-top,margin-left", "margin-top: 1px; margin-left: 2px;"),
        ("overflow: scroll; overflow-y: hidden", "overflow-x,overflow-y", "overflow: scroll hidden;"),
        ("gap: 4px 4px", "row-gap,column-gap", "gap: 4px;"),
        ("margin-inline: 1px 2px", "margin-inline-start,margin-inline-end", "margin-inline: 1px 2px;"),
        ("COLOR: Red; Width: 10PX", "color,width", "color: red; width: 10px;"),
        ("color: #F00; background-color: rgb(1 2 3)", "color,background-color", "color: rgb(255, 0, 0); background-color: rgb(1, 2, 3);"),
        ("--A: x  y; color: red", "--A,color", "--A: x  y; color: red;"),
        ("width: .5em; height: 1in", "width,height", "width: 0.5em; height: 1in;"),
        ("width:calc( 1px+2px ); width: calc(1px + 2px)", "width", "width: calc(3px);"),
        ("word-wrap: anywhere", "overflow-wrap", "overflow-wrap: anywhere;"),
        ("font-family: Foo Bar, 'Baz', serif", "font-family", "font-family: \"Foo Bar\", Baz, serif;"),
        ("color: red; color: nonsense; color: blue", "color", "color: blue;"),
        ("color: red !important; color: blue", "color", "color: red !important;"),
        ("color: red; width: 1px; color: blue", "width,color", "width: 1px; color: blue;"),
        ("flex: 1", "flex-grow,flex-shrink,flex-basis", "flex: 1 1 0%;"),
        ("color: red; { x: y } width: 1px; height: 2px", "color,height", "color: red; height: 2px;"),
    ] {
        eval(&mut h, &format!("a.style.cssText = {css:?}"));
        assert_eq!(text(&mut h, "return [...a.style].join()"), list, "{css}");
        assert_eq!(text(&mut h, "return Array.from({ length: a.style.length }, (_, i) => a.style.item(i)).join()"), list, "{css}");
        assert_eq!(text(&mut h, "return a.style.cssText"), out, "{css}");
        assert_eq!(text(&mut h, "return a.getAttribute('style')"), out, "{css}");
    }
    assert_eq!(eval(&mut h, "a.style.cssText = 'margin: 1px'; return [a.style[0], a.style[4], a.style.item(4), 1 in a.style, 4 in a.style, Object.keys(a.style).slice(0, 5)]"), r#"["margin-top",null,"",true,false,["0","1","2","3","accentColor"]]"#);
}

#[test]
fn the_shorthands_of_a_style_attribute_serialize_from_the_longhands() {
    let mut h = page();
    let image = "url(\"http://portal.test/a.png\")";
    for (css, name, value) in [
        ("margin: 1px 2px 3px 4px", "margin", "1px 2px 3px 4px"),
        ("margin: 1px 2px 3px 4px", "margin-left", "4px"),
        ("margin-top: 1px", "margin", ""),
        ("margin: inherit", "margin", "inherit"),
        ("margin: inherit; margin-top: 1px", "margin", ""),
        ("margin: 1px; margin-top: 2px !important", "margin", ""),
        ("padding: 1px 2px 1px 2px", "padding", "1px 2px"),
        ("inset: 1px auto", "inset", "1px auto"),
        ("inset-inline: 1px 2px", "inset-inline", "1px 2px"),
        ("inset-inline: 1px 2px", "left", ""),
        ("border: 1px solid red", "border", "1px solid red"),
        ("border: 1px solid red", "border-top", "1px solid red"),
        ("border: 1px solid red", "border-color", "red"),
        ("border: 1px solid red", "border-left-width", "1px"),
        ("border: solid", "border", "solid"),
        ("border: none", "border", ""),
        ("border: 0", "border", "0px"),
        ("border: 1px solid; border-left-width: 2px", "border", ""),
        ("border: 1px solid; border-left-width: 2px", "border-width", "1px 1px 1px 2px"),
        ("border-block: 1px solid", "border-block", "1px solid"),
        ("border-inline-start: 2px", "border-inline-start", "2px"),
        ("border-radius: 1px 2px / 3px", "border-radius", "1px 2px / 3px"),
        ("border-radius: 1px 2px", "border-top-right-radius", "2px"),
        ("border-top-left-radius: 1px 2px; border-top-right-radius: 1px 2px; border-bottom-left-radius: 1px 2px; border-bottom-right-radius: 1px 2px", "border-radius", "1px / 2px"),
        ("outline: 1px dotted blue", "outline", "1px dotted blue"),
        ("background: red", "background", "red"),
        ("background: none", "background", "none"),
        ("background: none", "background-color", "transparent"),
        ("background: url(http://portal.test/a.png) no-repeat 1px 2px / 3px auto fixed content-box red", "background", "IMG 1px 2px / 3px auto no-repeat fixed content-box red"),
        ("background: url(http://portal.test/a.png), red none", "background", "IMG, red"),
        ("background: url(http://portal.test/a.png), red none", "background-image", "IMG, none"),
        ("background: left top / cover", "background", "left top / cover"),
        ("background-image: none, none; background-color: red; background-position: 0 0; background-size: auto; background-repeat: repeat; background-origin: padding-box; background-clip: border-box; background-attachment: scroll", "background", "0px 0px, red"),
        ("mask: url(http://portal.test/a.png) 1px 2px no-repeat", "mask", "IMG 1px 2px no-repeat"),
        ("mask: none", "mask", "none"),
        ("font: italic bold 12px/1.5 Arial, serif", "font", "italic bold 12px / 1.5 Arial, serif"),
        ("font: 12px serif", "font", "12px serif"),
        ("font: 12px serif", "line-height", "normal"),
        ("flex: none", "flex", "0 0 auto"),
        ("flex: auto", "flex", "1 1 auto"),
        ("flex: 2 10px", "flex", "2 1 10px"),
        ("flex-flow: row wrap", "flex-flow", "wrap"),
        ("flex-flow: column", "flex-flow", "column"),
        ("flex-flow: row nowrap", "flex-flow", "row"),
        ("place-items: center", "place-items", "center"),
        ("place-content: center space-between", "place-content", "center space-between"),
        ("place-self: start end", "place-self", "start end"),
        ("grid-row: 1 / 3", "grid-row", "1 / 3"),
        ("grid-row: 1", "grid-row", "1"),
        ("grid-column: a", "grid-column-end", "a"),
        ("grid-area: a", "grid-area", "a"),
        ("grid-area: 1 / 2 / 3 / 4", "grid-area", "1 / 2 / 3 / 4"),
        ("grid-area: 1 / 2 / 3 / auto", "grid-area", "1 / 2 / 3"),
        ("grid-template: 10px 1fr / [x] 20px", "grid-template", "10px 1fr / [x] 20px"),
        ("grid-template: none", "grid-template", "none"),
        ("grid-template: 'a b' 10px 'c c' / 1fr 2fr", "grid-template", "\"a b\" 10px \"c c\" / 1fr 2fr"),
        ("grid-template: 'a b' 10px 'c c' / 1fr 2fr", "grid-template-areas", "\"a b\" \"c c\""),
        ("grid: auto-flow dense 10px / 1fr", "grid", "auto-flow dense 10px / 1fr"),
        ("grid: 10px / auto-flow", "grid", "10px / auto-flow"),
        ("grid: 10px / 20px; grid-auto-rows: 3px", "grid", ""),
        ("white-space: pre-wrap", "white-space", "pre-wrap"),
        ("white-space: pre-wrap", "text-wrap-mode", "wrap"),
        ("white-space: break-spaces", "white-space", "break-spaces"),
        ("text-wrap: balance", "text-wrap", "balance"),
        ("text-wrap: nowrap", "text-wrap", "nowrap"),
        ("list-style: none", "list-style", "none"),
        ("list-style: inside square", "list-style", "inside square"),
        ("columns: 2 10em", "columns", "10em 2"),
        ("columns: auto", "columns", "auto"),
        ("column-rule: 1px solid", "column-rule", "1px solid"),
        ("text-decoration: underline red", "text-decoration", "underline red"),
        ("text-decoration: none", "text-decoration", "none"),
        ("text-emphasis: open dot", "text-emphasis", "open dot"),
        ("transition: opacity 1s ease-in 2s, width .5s", "transition", "opacity 1s ease-in 2s, width 0.5s"),
        ("transition: none", "transition", "none"),
        ("transition: all 0s", "transition", "all"),
        ("transition: opacity 1s ease-in 2s, width .5s", "transition-delay", "2s, 0s"),
        ("transition-property: a, b; transition-duration: 1s; transition-delay: 0s; transition-timing-function: ease; transition-behavior: normal", "transition", ""),
        ("animation: Spin 2s linear infinite", "animation", "2s linear 0s infinite normal none running Spin"),
        ("animation: none", "animation", "0s ease 0s 1 normal none running none"),
        ("animation: 1s both, b 2s 3s", "animation", "1s ease 0s 1 normal both running none, 2s ease 3s 1 normal none running b"),
        ("margin: var(--x) 1px", "margin", "var(--x) 1px"),
        ("margin: var(--x) 1px", "margin-top", ""),
        ("margin: var(--x) 1px; margin-top: 2px", "margin", ""),
        ("box-shadow: 0 0 2px red", "box-shadow", "red 0px 0px 2px"),
        ("transform: translate(0,10PX) rotate(0)", "transform", "translate(0px, 10px) rotate(0deg)"),
        ("line-height: 0", "line-height", "0"),
    ] {
        eval(&mut h, &format!("a.style.cssText = {css:?}"));
        assert_eq!(text(&mut h, &format!("return a.style.getPropertyValue('{name}')")), value.replace("IMG", image), "{css}: {name}");
    }
}

#[test]
fn css_text_uses_the_shorthands_that_keep_the_meaning() {
    let mut h = page();
    for (css, out) in [
        ("border: 1px solid red", "border: 1px solid red;"),
        ("border: 1px; border-top: 1px !important", "border-right: 1px; border-bottom: 1px; border-left: 1px; border-image: none; border-top: 1px !important;"),
        ("outline-width: 2px; outline-style: dotted; outline-color: blue", "outline: 2px dotted blue;"),
        ("margin: 1px; margin-top: 2px", "margin: 2px 1px 1px;"),
        ("margin: var(--a)", "margin: var(--a);"),
        ("margin: var(--a); margin-left: 1px", "margin: var(--a); margin-left: 1px;"),
        // A logical declaration between the physical ones: one shorthand would change the order.
        ("margin-top: 1px; margin-right: 1px; margin-bottom: 1px; margin-inline-start: 5px; margin-left: 1px", "margin-top: 1px; margin-right: 1px; margin-bottom: 1px; margin-inline-start: 5px; margin-left: 1px;"),
        ("margin: 1px !important", "margin: 1px !important;"),
        ("font-size: 12px; font-family: serif", "font-size: 12px; font-family: serif;"),
    ] {
        eval(&mut h, &format!("a.style.cssText = {css:?}"));
        assert_eq!(text(&mut h, "return a.style.cssText"), out, "{css}");
    }
}

#[test]
fn set_property_and_remove_property_work_on_the_longhands() {
    let mut h = page();
    assert_eq!(
        eval(&mut h, "const s = a.style; s.cssText = 'margin: 1px; color: red'; s.marginTop = '3px'; const one = s.cssText; const old = s.removeProperty('margin'); return [one, old, s.cssText, s.removeProperty('color'), s.length, a.getAttribute('style')]"),
        r#"["margin: 3px 1px 1px; color: red;","3px 1px 1px","color: red;","red",0,""]"#
    );
    assert_eq!(
        eval(&mut h, "const s = a.style; s.setProperty('margin', '1px', 'important'); const one = [s.getPropertyPriority('margin'), s.getPropertyPriority('margin-left')]; s.setProperty('margin-left', '2px'); return [...one, s.getPropertyPriority('margin'), s.getPropertyPriority('margin-left'), s.margin]"),
        r#"["important","important","","",""]"#
    );
    // A value that is not valid and a priority that is not `important` change nothing.
    assert_eq!(
        eval(&mut h, "const s = a.style; s.cssText = 'margin: 1px'; s.setProperty('margin', '1px 2px 3px 4px 5px'); s.setProperty('margin', '5px', 'high'); s.setProperty('margin', '6px !important'); s.setProperty('nonsense', '1'); return s.cssText"),
        r#""margin: 1px;""#
    );
    // A declaration stays at its place, if no later declaration is of the same group in the other mapping.
    assert_eq!(
        eval(&mut h, "const s = a.style; s.cssText = 'margin-left: 1px; color: red'; s.marginLeft = '2px'; const one = s.cssText; s.cssText = 'margin-left: 1px; margin-inline-start: 2px'; s.marginLeft = '3px'; return [one, s.cssText]"),
        r#"["margin-left: 2px; color: red;","margin-inline-start: 2px; margin-left: 3px;"]"#
    );
    assert_eq!(eval(&mut h, "const s = a.style; s.cssText = ''; s['background-color'] = 'RED'; s.cssFloat = 'left'; s.webkitUserSelect = 'none'; s.WebkitTransform = 'none'; return s.cssText"), r#""background-color: red; float: left; user-select: none; transform: none;""#);
    // The style works after the changes.
    eval(&mut h, "a.style.cssText = 'margin: 1px 2px; height: 5px'; a.style.marginLeft = '30px'");
    h.settle();
    assert_eq!(h.rect("a").x, 30.0);
}

#[test]
fn a_computed_style_gives_each_shorthand() {
    let mut h = page();
    let image = "url(\"http://portal.test/a.png\")";
    for (css, name, value) in [
        ("margin: 1px 2px 3px 4px", "margin", "1px 2px 3px 4px"),
        ("", "margin", "0px"),
        ("", "padding", "0px"),
        ("margin: 1px 2px", "margin-inline", "2px"),
        ("margin: 1px 2px", "margin-block", "1px"),
        ("margin: 1px 2px 3px 4px; writing-mode: vertical-rl", "margin-block", "2px 4px"),
        ("margin: 1px 2px 3px 4px; direction: rtl", "margin-inline", "2px 4px"),
        ("margin: 1px 2px 3px 4px; direction: rtl", "margin-inline-start", "2px"),
        ("", "inset", "auto"),
        ("", "border", "0px none rgb(1, 2, 3)"),
        ("border: 1px solid red", "border", "1px solid rgb(255, 0, 0)"),
        ("border: 1px solid red; border-top-width: 2px", "border", ""),
        ("border: 1px solid red; border-top-width: 2px", "border-top", "2px solid rgb(255, 0, 0)"),
        ("border: 1px solid red; border-top-width: 2px", "border-width", "2px 1px 1px"),
        ("border: 1px solid red", "border-inline", "1px solid rgb(255, 0, 0)"),
        ("border-style: solid dotted", "border-style", "solid dotted"),
        ("border-radius: 1px 2px / 3px", "border-radius", "1px 2px / 3px"),
        ("border-radius: 50%", "border-radius", "50%"),
        ("", "outline", "3px none rgb(1, 2, 3)"),
        ("", "background", "rgba(0, 0, 0, 0) none repeat scroll 0% 0% / auto padding-box border-box"),
        ("background: url(a.png) no-repeat red", "background", "rgb(255, 0, 0) IMG no-repeat scroll 0% 0% / auto padding-box border-box"),
        ("background: url(a.png), url(a.png) 1px 2px / cover", "background", "IMG repeat scroll 0% 0% / auto padding-box border-box, rgba(0, 0, 0, 0) IMG repeat scroll 1px 2px / cover padding-box border-box"),
        ("background-image: url(a.png), none", "background", "IMG repeat scroll 0% 0% / auto padding-box border-box, rgba(0, 0, 0, 0) none repeat scroll 0% 0% / auto padding-box border-box"),
        ("mask: url(a.png) 1px 2px", "mask", "IMG 1px 2px"),
        ("", "mask", "none"),
        ("font: italic bold 12px/18px Arial, serif", "font", "italic 700 12px / 18px Arial, serif"),
        ("", "flex", "0 1 auto"),
        ("flex: 1", "flex", "1 1 0%"),
        ("flex-flow: column wrap", "flex-flow", "column wrap"),
        ("", "flex-flow", "row nowrap"),
        ("", "gap", "normal"),
        ("gap: 1px 2px", "gap", "1px 2px"),
        ("place-items: center", "place-items", "center"),
        ("place-self: center stretch", "place-self", "center stretch"),
        ("place-content: center", "place-content", "center"),
        ("", "grid-area", "auto"),
        ("grid-area: 1 / 2 / span 3 / x", "grid-area", "1 / 2 / span 3 / x"),
        ("grid-row: 2 / span 2", "grid-row", "2 / span 2"),
        ("", "grid-template", "none"),
        ("grid-template: 10px 1fr / [x] minmax(1px, 2em)", "grid-template", "10px 1fr / [x] minmax(1px, 40px)"),
        ("grid-template: 'a .' 10px 'a b' / 1fr 2fr", "grid-template", "\"a .\" 10px \"a b\" / 1fr 2fr"),
        ("grid: auto-flow dense / 1fr", "grid", "none / 1fr / none / dense / auto / auto"),
        ("", "grid", "none / none / none / row / auto / auto"),
        ("overflow: scroll hidden", "overflow", "scroll hidden"),
        ("overflow: auto", "overflow", "auto"),
        ("white-space: pre", "white-space", "pre"),
        ("text-wrap: balance", "text-wrap", "balance"),
        ("", "list-style", "outside none disc"),
        ("list-style: inside url(a.png) square", "list-style", "inside IMG square"),
        ("columns: 2 100px", "columns", "100px 2"),
        ("", "columns", "auto"),
        ("", "column-rule", "3px rgb(1, 2, 3)"),
        ("text-decoration: underline", "text-decoration", "underline"),
        ("text-decoration: underline red", "text-decoration", "underline rgb(255, 0, 0)"),
        ("text-emphasis: open dot", "text-emphasis", "open dot rgb(1, 2, 3)"),
        ("", "transition", "all"),
        ("transition: opacity 1s, width 2s linear 3s allow-discrete", "transition", "opacity 1s, width 2s linear 3s allow-discrete"),
        ("transition-property: opacity, width", "transition", ""),
        ("", "animation", "none"),
        ("animation: spin 1s infinite", "animation", "1s infinite spin"),
    ] {
        eval(&mut h, &format!("a.style.cssText = {css:?}"));
        assert_eq!(text(&mut h, &format!("return getComputedStyle(a).getPropertyValue('{name}')")), value.replace("IMG", image), "{css}: {name}");
    }
    assert_eq!(text(&mut h, "a.style.cssText = 'margin: 1px 2px'; return getComputedStyle(a).margin"), "1px 2px");
}

#[test]
fn a_computed_style_gives_each_longhand() {
    let mut h = page();
    let image = "url(\"http://portal.test/a.png\")";
    for (css, name, value) in [
        ("background: url(a.png) right 10px bottom 5px / 10px auto round space local content-box padding-box", "background-image", "IMG"),
        ("background: url(a.png) right 10px top 5px / 10px auto", "background-position", "calc(100% - 10px) 5px"),
        ("background-size: 10px, cover, auto 5%", "background-size", "10px auto, cover, auto 5%"),
        ("background-repeat: repeat-x, repeat-y, no-repeat, round space", "background-repeat", "repeat-x, repeat-y, no-repeat, round space"),
        ("background-origin: content-box", "background-origin", "content-box"),
        ("background-clip: padding-box, border-box", "background-clip", "padding-box, border-box"),
        ("background-attachment: fixed", "background-attachment", "fixed"),
        ("background-image: linear-gradient(to right, red, blue 50%)", "background-image", "linear-gradient(to right, rgb(255, 0, 0), rgb(0, 0, 255) 50%)"),
        ("background-image: linear-gradient(red, 10%, blue)", "background-image", "linear-gradient(rgb(255, 0, 0), 10%, rgb(0, 0, 255))"),
        ("background-image: repeating-linear-gradient(45deg, red 0, blue 1em)", "background-image", "repeating-linear-gradient(45deg, rgb(255, 0, 0) 0px, rgb(0, 0, 255) 20px)"),
        ("background-image: radial-gradient(circle closest-side at 10px 20%, red, blue)", "background-image", "radial-gradient(circle closest-side at 10px 20%, rgb(255, 0, 0), rgb(0, 0, 255))"),
        ("background-image: radial-gradient(10px 20px, red, blue)", "background-image", "radial-gradient(10px 20px, rgb(255, 0, 0), rgb(0, 0, 255))"),
        ("background-image: conic-gradient(from 90deg at 1px 2px, red, blue 25%)", "background-image", "conic-gradient(from 90deg at 1px 2px, rgb(255, 0, 0), rgb(0, 0, 255) 25%)"),
        ("mask-image: url(a.png)", "mask-image", "IMG"),
        ("text-decoration: underline line-through", "text-decoration-line", "underline line-through"),
        ("", "text-decoration-line", "none"),
        ("vertical-align: middle", "vertical-align", "middle"),
        ("vertical-align: text-top", "vertical-align", "text-top"),
        ("vertical-align: 2px", "vertical-align", "2px"),
        ("text-overflow: ellipsis", "text-overflow", "ellipsis"),
        ("scrollbar-width: thin", "scrollbar-width", "thin"),
        ("align-self: center", "align-self", "center"),
        ("align-content: space-between", "align-content", "space-between"),
        ("justify-items: start", "justify-items", "start"),
        ("justify-self: end", "justify-self", "end"),
        ("break-before: column", "break-before", "column"),
        ("grid-template-columns: [a] 10px repeat(auto-fill, [b c] minmax(10px, 1fr)) [d]", "grid-template-columns", "[a] 10px repeat(auto-fill, [b c] minmax(10px, 1fr)) [d]"),
        ("grid-template-columns: subgrid [a] [b]", "grid-template-columns", "subgrid [a] [b]"),
        ("grid-template-rows: fit-content(10%) min-content", "grid-template-rows", "fit-content(10%) min-content"),
        ("grid-template-areas: 'a a' '. b'", "grid-template-areas", "\"a a\" \". b\""),
        ("grid-auto-columns: 10px 1fr", "grid-auto-columns", "10px 1fr"),
        ("grid-auto-flow: column dense", "grid-auto-flow", "column dense"),
        ("grid-auto-flow: dense", "grid-auto-flow", "dense"),
        ("grid-row-start: span x 2", "grid-row-start", "span 2 x"),
        ("grid-column-end: 3 x", "grid-column-end", "3 x"),
        ("outline-style: dashed", "outline-style", "dashed"),
        ("clip-path: inset(1px 2px round 3px)", "clip-path", "inset(1px 2px round 3px)"),
        ("clip-path: circle(10px at 1px 2px)", "clip-path", "circle(10px at 1px 2px)"),
        ("clip-path: circle()", "clip-path", "circle()"),
        ("clip-path: polygon(evenodd, 0 0, 10px 5%)", "clip-path", "polygon(evenodd, 0px 0px, 10px 5%)"),
        ("content: 'a\"b' counter(x) open-quote", "content", "\"a\\\"b\" counter(x) open-quote"),
        ("", "content", "normal"),
        ("counter-reset: a 1 b", "counter-reset", "a 1 b 0"),
        ("counter-increment: a", "counter-increment", "a 1"),
        ("", "counter-set", "none"),
        ("object-fit: scale-down", "object-fit", "scale-down"),
        ("aspect-ratio: 2 / 1", "aspect-ratio", "2 / 1"),
        ("aspect-ratio: auto 1.5", "aspect-ratio", "auto 1.5 / 1"),
        ("", "aspect-ratio", "auto"),
        ("transition: opacity 1s ease-in 20ms", "transition-property", "opacity"),
        ("transition: opacity 1s ease-in 20ms", "transition-duration", "1s"),
        ("transition: opacity 1s ease-in 20ms", "transition-delay", "0.02s"),
        ("transition: opacity 1s ease-in 20ms", "transition-timing-function", "ease-in"),
        ("animation: x 2.5 alternate both paused", "animation-name", "x"),
        ("animation: x 2.5 alternate both paused", "animation-iteration-count", "2.5"),
        ("animation: x 2.5 alternate both paused", "animation-direction", "alternate"),
        ("animation: x 2.5 alternate both paused", "animation-fill-mode", "both"),
        ("animation: x 2.5 alternate both paused", "animation-play-state", "paused"),
        ("animation: x 2s linear 1s", "animation-duration", "2s"),
        ("list-style-position: inside", "list-style-position", "inside"),
        ("list-style-image: url(a.png)", "list-style-image", "IMG"),
        ("quotes: '<' '>'", "quotes", "\"<\" \">\""),
        ("caption-side: bottom", "caption-side", "bottom"),
        ("fill: red", "fill", "rgb(255, 0, 0)"),
        ("", "fill", "rgb(0, 0, 0)"),
        ("", "stroke", "none"),
        ("stroke-width: 2px", "stroke-width", "2px"),
        ("", "stroke-linecap", "butt"),
        ("text-align: -webkit-center", "text-align", "-webkit-center"),
    ] {
        eval(&mut h, &format!("a.style.cssText = {css:?}"));
        assert_eq!(text(&mut h, &format!("return getComputedStyle(a).getPropertyValue(\"{name}\")")), value.replace("IMG", image), "{css}: {name}");
    }
}

#[test]
fn a_computed_style_enumerates_the_longhands() {
    let mut h = page();
    // `length` and `item` give each longhand in lexicographical order, with the names with a prefix at
    // the end, as in Chrome. There is no shorthand in the list, and
    // each name has a value. `cssText` is empty (CSSOM, section 6.6).
    assert_eq!(
        eval(&mut h, "a.style.cssText = '--mine: 1'; const c = getComputedStyle(a); const list = [...c];
            return [c.length === list.length, c.length > 150, c[0] === c.item(0), c.item(0) === list[0], list.every((n, i) => i === 0 || (n[0] === '-') > (list[i - 1][0] === '-') || list[i - 1] < n),
                list.includes('margin-left'), list.includes('margin-inline-start'), list.includes('margin'), list.includes('border'),
                list.filter((n) => c.getPropertyValue(n) === ''), c.item(100000), c[100000], c.cssText, Object.keys(c).slice(0, 2), c.getPropertyValue('--mine')]"),
        r#"[true,true,true,true,true,true,true,false,false,[],"",null,"",["0","1"],"1"]"#
    );
    // Each style object has a member for each property, with the names of CSSOM.
    let names = "const names = (o) => { const out = []; for (const k in o) out.push(k); return ['accentColor', 'webkitTransform', 'margin', 'inlineSize', 'float', 'cssFloat', 'wordWrap', 'WebkitTransform', 'margin-left', 'webkitWidth'].map((n) => out.includes(n)); };
        a.style.cssText = 'color: red'; return [names(a.style), names(getComputedStyle(a)), Object.keys(a.style).slice(0, 2), 'webkitWidth' in a.style, CSS.supports('-webkit-width', '1px'), CSS.supports('-webkit-border-after', '1px solid')]";
    assert_eq!(
        eval(&mut h, names),
        r#"[[true,true,true,true,true,true,true,false,false,false],[true,true,true,true,true,true,true,false,false,false],["0","accentColor"],false,false,true]"#
    );
    // Each shorthand has a value too.
    assert_eq!(
        eval(&mut h, "const c = getComputedStyle(a); return ['background','mask','border','border-top','border-block','border-inline-width','border-radius','font','flex','flex-flow','gap','place-items','place-self','place-content','grid-row','grid-column','grid-area','grid-template','grid','overflow','white-space','text-wrap','list-style','outline','columns','column-rule','text-decoration','text-emphasis','transition','animation','margin','padding','inset','inset-block'].filter((n) => c.getPropertyValue(n) === '')"),
        "[]"
    );
    assert_eq!(eval(&mut h, "try { getComputedStyle(a).cssText = 'color: red'; return 'set' } catch (e) { return e.name }"), r#""NoModificationAllowedError""#);
}

/// The values of some properties of `#a` in a computed style.
fn used(h: &mut Harness, names: &str) -> String {
    text(h, &format!("const c = getComputedStyle(document.getElementById('a')); return '{names}'.split(' ').map((n) => c.getPropertyValue(n)).join(' ')"))
}

#[test]
fn the_insets_of_a_positioned_box_are_used_values() {
    // The containing block is 200 x 100, with a padding of 10px: the padding box is 220 x 120.
    let box_of = |css: &str, outer: &str| {
        harness(&format!("{PLAIN}<div style='position: relative; width: 200px; height: 100px; padding: 10px; {outer}'><div id=a style='width: 50px; height: 20px; {css}'></div></div>"))
    };
    for (css, outer, want) in [
        ("position: absolute; left: 5px; top: 6px", "", "5px 6px 165px 94px"),
        ("position: absolute; right: 10%; bottom: 10%", "", "148px 88px 22px 12px"),
        // The static position.
        ("position: absolute", "", "10px 10px 160px 90px"),
        ("position: absolute", "direction: rtl", "160px 10px 10px 90px"),
        // The margins are not part of the insets.
        ("position: absolute; left: 5px; top: 6px; margin: 1px 2px 3px 4px", "", "5px 6px 159px 90px"),
        // A box with too many values keeps them.
        ("position: absolute; left: 5px; right: 5px; top: 0; bottom: 0", "", "5px 0px 5px 0px"),
        ("position: absolute; left: 0; right: 0; width: auto; top: 0", "", "0px 0px 0px 100px"),
        ("position: absolute; left: 5px; top: 6px", "writing-mode: vertical-rl", "5px 6px 165px 94px"),
        ("position: absolute", "writing-mode: vertical-rl", "160px 10px 10px 90px"),
        // A relative position: `auto` is the negative of the other side.
        ("position: relative; left: 5px", "", "5px 0px -5px 0px"),
        ("position: relative; right: 10%; bottom: 10%", "", "-20px -10px 20px 10px"),
        ("position: relative", "", "0px 0px 0px 0px"),
        ("position: relative; left: 5px; right: 7px", "", "5px 0px 7px 0px"),
        // `auto` of a sticky box stays, and a percentage has a value.
        ("position: sticky; top: 10%", "", "auto 10px auto auto"),
        // A box that is not positioned has the computed value.
        ("left: 10%; top: 5px", "", "10% 5px auto auto"),
        ("position: absolute; left: 10%; display: none", "", "10% auto auto auto"),
    ] {
        let mut h = box_of(css, outer);
        assert_eq!(used(&mut h, "left top right bottom"), want, "{css} / {outer}");
    }
    // The flow-relative names and the shorthand have the used values. The element inherits `rtl`.
    let mut h = box_of("position: absolute; left: 5px; top: 6px", "direction: rtl");
    assert_eq!(used(&mut h, "inset-inline-start inset-inline-end inset"), "165px 5px 6px 165px 94px 5px");
    // A fixed box: the viewport is 400 x 300.
    let mut h = box_of("position: fixed; left: 5px; top: 6px", "");
    assert_eq!(used(&mut h, "left top right bottom"), "5px 6px 345px 274px");
    // A percentage of a height that is not definite is `auto` for a relative box.
    let mut h = harness(&format!("{PLAIN}<div><div id=a style='position: relative; top: 10%; height: 5px'></div></div>"));
    assert_eq!(used(&mut h, "top bottom"), "0px 0px");
}

#[test]
fn the_margins_and_the_paddings_of_a_box_are_used_values() {
    let box_of = |css: &str, outer: &str| {
        harness(&format!("{PLAIN}<div style='width: 200px; height: 100px; {outer}'><div id=a style='width: 50px; height: 20px; {css}'></div></div>"))
    };
    let names = "margin-left margin-top margin-right margin-bottom padding-left padding-top";
    for (css, outer, want) in [
        ("margin: 10%; padding: 5%", "", "20px 20px 20px 20px 10px 10px"),
        ("margin: 0 auto", "", "75px 0px 75px 0px 0px 0px"),
        ("margin-left: auto", "", "150px 0px 0px 0px 0px 0px"),
        ("margin: 0 auto", "direction: rtl", "75px 0px 75px 0px 0px 0px"),
        // The block axis is horizontal: the percentages are of the height, and the automatic margins are vertical.
        ("margin: 10%; padding: 5%", "writing-mode: vertical-rl", "10px 10px 10px 10px 5px 5px"),
        ("margin: auto 0", "writing-mode: vertical-rl", "0px 40px 0px 40px 0px 0px"),
        ("margin: auto", "display: flex", "75px 40px 75px 40px 0px 0px"),
        ("margin-left: auto", "display: flex", "150px 0px 0px 0px 0px 0px"),
        ("margin: auto", "display: flex; flex-direction: column", "75px 40px 75px 40px 0px 0px"),
        ("margin: auto", "display: grid", "75px 40px 75px 40px 0px 0px"),
        ("margin: 10% auto; position: absolute; left: 0; right: 0; top: 0", "position: relative", "75px 20px 75px 20px 0px 0px"),
        ("margin: auto; position: absolute; inset: 0", "position: relative", "75px 40px 75px 40px 0px 0px"),
        ("margin: auto; float: left", "", "0px 0px 0px 0px 0px 0px"),
        ("margin: 10%; display: inline-block", "", "20px 20px 20px 20px 0px 0px"),
        ("margin: 10%; display: inline", "", "20px 20px 20px 20px 0px 0px"),
        ("margin: 10%; padding: 5%; display: none", "", "10% 10% 10% 10% 5% 5%"),
    ] {
        let mut h = box_of(css, outer);
        eval(&mut h, "document.getElementById('a').textContent = 'x'");
        h.settle();
        assert_eq!(used(&mut h, names), want, "{css} / {outer}");
    }
    let mut h = box_of("margin: 10% auto", "");
    assert_eq!(used(&mut h, "margin margin-inline margin-block-start width height"), "20px 75px 75px 20px 50px 20px");
}

#[test]
fn the_size_of_a_box_is_the_used_value() {
    let mut h = harness(&format!(
        "{PLAIN}<div style='width: 200px'><div id=a style='width: 50%; height: auto; padding: 10%; border: 1px solid'>x</div><span id=b style='width: 10px'>x</span><div id=c style='padding: 5px; width: 50%; box-sizing: border-box; height: 20px; transform: scale(2)'></div></div>"
    ));
    assert_eq!(used(&mut h, "width height"), "100px 20px");
    assert_eq!(text(&mut h, "const s = (id) => { const c = getComputedStyle(document.getElementById(id)); return c.width + ' ' + c.height }; return s('b') + ', ' + s('c')"), "10px auto, 100px 20px");
}

#[test]
fn a_style_rule_has_a_style_object() {
    let mut h = harness(&format!(
        "{PLAIN}<style id=s>#a {{ margin: 1px 2px; COLOR: red }} @layer m {{ #a {{ height: 5px; }} }} @layer x;</style><div id=a></div>"
    ));
    assert_eq!(
        eval(
            &mut h,
            "const r = document.getElementById('s').sheet.cssRules[0]; return [r instanceof CSSStyleRule, r instanceof CSSRule, r.style === r.style, r.style instanceof CSSStyleDeclaration, r.style.length, r.style.margin, r.style.marginTop, r.style.cssText, r.selectorText, r.style.parentRule === r, document.getElementById('a').style.parentRule, Object.prototype.toString.call(r), r.type]"
        ),
        r##"[true,true,true,true,5,"1px 2px","1px","margin: 1px 2px; color: red;","#a",true,null,"[object CSSStyleRule]",1]"##
    );
    // A change of the style object changes the rule and the page.
    assert_eq!(
        eval(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; r.style.marginLeft = '30px'; r.style.setProperty('width', '40px', 'important'); r.style.removeProperty('color'); return r.cssText"),
        r##""#a { margin: 1px 2px 1px 30px; width: 40px !important; }""##
    );
    h.settle();
    assert_eq!((h.rect("a").x, h.rect("a").width), (30.0, 40.0));
    // A rule in a group rule, the whole text, the assignment to `style`, and the selector.
    assert_eq!(
        eval(&mut h, "const rules = document.getElementById('s').sheet.cssRules; const r = rules[1].cssRules[0]; r.style.cssText = 'height: 7px; nonsense: 1'; const one = r.cssText; r.style = 'height: 9px'; rules[0].selectorText = '#b'; rules[0].selectorText = '!!'; return [one, rules[1].cssText, rules[0].selectorText, rules[2].style]"),
        r##"["#a { height: 7px; }","@layer m {\n  #a { height: 9px; }\n}","#b",null]"##
    );
    h.settle();
    assert_eq!((h.rect("a").x, h.rect("a").height), (0.0, 9.0));
}

#[test]
fn a_style_rule_keeps_its_nested_rules() {
    let mut h = harness(&format!("{PLAIN}<style id=s>#a {{ color: red; @starting-style {{ color: blue; }} width: 1px }}</style><div id=a></div>"));
    assert_eq!(
        eval(&mut h, "const r = document.getElementById('s').sheet.cssRules[0]; const one = r.style.cssText; r.style.color = 'green'; return [one, r.cssText]"),
        r##"["color: red;","#a {\n  color: green;\n  @starting-style {\n  color: blue;\n}\n  width: 1px;\n}"]"##
    );
}

#[test]
fn a_value_has_no_bang() {
    let mut h = page();
    // A value is not a declaration: `!important` is not a part of it (CSS Syntax 3, `<declaration-value>`). The answers are those of Chrome.
    let code = "const d = document.body, r = [];
        for (const [p, v] of [['color', 'red !important'], ['--x', 'a !important'], ['--x', 'a !'], ['--x', '!'], ['--x', 'a (!) b']]) {
          d.style.cssText = ''; d.style.setProperty(p, v); r.push(d.style.getPropertyValue(p) + '/' + CSS.supports(p, v));
        }
        r.push(CSS.supports('color: red !important'), CSS.supports('(--x: a !important)'));
        d.style.cssText = '--y: a ! b; --z: c !important';
        r.push(d.style.getPropertyValue('--y'), d.style.getPropertyValue('--z'));
        d.style.cssText = 'line-height: calc(infinity)';
        r.push(getComputedStyle(d).lineHeight);
        return r.join(',');";
    assert_eq!(eval(&mut h, code), r#""/false,/false,/false,/false,a (!) b/true,true,true,,c,3.40282e+38px""#);
}
