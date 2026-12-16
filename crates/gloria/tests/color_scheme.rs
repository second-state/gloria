//! The color scheme (CSS Color Adjustment 1): the preference of the user, `color-scheme`, `light-dark()`, the system
//! colors, and the dark look of the canvas, of the form controls, and of the scroll bars. The expected values of
//! the styles are the ones of Chrome.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::Color;
use gloria::page::{ColorScheme, Contrast};
use gloria::paint::DisplayItem;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn dark(html: &str) -> Harness {
    let mut h = common::empty();
    h.page.set_color_scheme(ColorScheme::Dark);
    h.page.load_html(html, "http://portal.test/");
    h.settle();
    h
}

const META: &str = "<!doctype html><meta name=color-scheme content='light dark'>";
const DARK: Color = Color::rgb(18, 18, 18);

/// The value of a property of the element with the id `id`.
fn css(h: &mut Harness, id: &str, name: &str) -> String {
    js(h, &format!("getComputedStyle(document.getElementById('{id}')).{name}"))
}

fn rect_colors(h: &Harness) -> Vec<Color> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { color, .. } = i { Some(*color) } else { None }).collect()
}

#[test]
fn the_media_features_read_the_settings_of_the_host() {
    let mut h = harness(
        "<!doctype html><style>#a { width: 10px } @media (prefers-color-scheme: dark) { #a { width: 20px } }
         @media (prefers-contrast: more) { #a { height: 30px } }</style><div id=a></div>
         <script>var log = []; for (const q of ['(prefers-color-scheme: dark)', '(prefers-color-scheme: light)', '(prefers-contrast)', '(prefers-contrast: more)', '(prefers-contrast: no-preference)'])
           matchMedia(q).onchange = (e) => log.push(e.media + e.matches);
         const take = () => log.splice(0).join(' ');</script>",
    );
    let ask = "['(prefers-color-scheme)', '(prefers-color-scheme: dark)', '(prefers-color-scheme: light)', '(prefers-color-scheme: no-preference)', '(prefers-contrast)', '(prefers-contrast: less)'].map((q) => +matchMedia(q).matches).join('')";
    assert_eq!(js(&mut h, ask), "101000");
    assert_eq!(css(&mut h, "a", "width"), "10px");
    h.page.set_color_scheme(ColorScheme::Dark);
    assert_eq!(js(&mut h, ask), "110000");
    assert_eq!(css(&mut h, "a", "width"), "20px");
    h.settle();
    assert_eq!(js(&mut h, "take()"), "(prefers-color-scheme: dark)true (prefers-color-scheme: light)false");
    h.page.set_contrast(Contrast::More);
    h.settle();
    assert_eq!(js(&mut h, "take()"), "(prefers-contrast)true (prefers-contrast: more)true (prefers-contrast: no-preference)false");
    assert_eq!(js(&mut h, &format!("getComputedStyle(a).height + {ask}")), "30px110010");
}

#[test]
fn a_document_is_dark_only_if_it_supports_the_dark_scheme() {
    // Without `color-scheme`, a page is light for each user.
    let mut h = dark("<!doctype html><p id=p>text<input id=i>");
    assert_eq!(css(&mut h, "p", "color"), "rgb(0, 0, 0)");
    assert_eq!(css(&mut h, "i", "backgroundColor"), "rgb(255, 255, 255)");
    assert_eq!(h.page.display_list().background, Color::WHITE);
    for html in [format!("{META}<p id=p>text<input id=i>"), "<!doctype html><style>:root { color-scheme: light dark }</style><p id=p>text<input id=i>".to_string()] {
        let mut h = dark(&html);
        assert_eq!(css(&mut h, "p", "color"), "rgb(255, 255, 255)");
        assert_eq!(css(&mut h, "i", "backgroundColor"), "rgb(59, 59, 59)");
        assert_eq!(css(&mut h, "i", "color"), "rgb(255, 255, 255)");
        assert_eq!(h.page.display_list().background, DARK);
        h.page.set_color_scheme(ColorScheme::Light);
        h.settle();
        assert_eq!(css(&mut h, "p", "color"), "rgb(0, 0, 0)");
        assert_eq!(h.page.display_list().background, Color::WHITE);
    }
    // A page that supports only the dark scheme is dark for each user.
    let mut h = harness("<!doctype html><meta name=COLOR-SCHEME content='foo bar; x'><meta name=color-scheme content=dark><p id=p>text");
    assert_eq!(css(&mut h, "p", "color"), "rgb(255, 255, 255)");
    assert_eq!(h.page.display_list().background, DARK);
    js(&mut h, "document.querySelectorAll('meta')[1].content = 'light'");
    h.settle();
    assert_eq!(css(&mut h, "p", "color"), "rgb(0, 0, 0)");
    js(&mut h, "document.querySelectorAll('meta')[1].content = 'dark'; document.querySelectorAll('meta')[1].remove()");
    h.settle();
    assert_eq!(h.page.display_list().background, Color::WHITE);
}

#[test]
fn an_element_has_its_own_color_scheme() {
    let mut h = harness(
        "<!doctype html><style>div { background: light-dark(red, blue); border-color: LinkText; box-shadow: 0 0 1px light-dark(red, blue) }</style>
         <div id=l></div><div id=d style='color-scheme: dark'><span id=s>x</span><input id=i><b id=b style='color: CanvasText'>x</b><b id=n style='color: initial'>x</b>
         <a id=a href=x>x</a><p id=o style='color-scheme: only light'><i id=j style='background-color: canvas'>x</i></p></div>
         <p id=g style='color-scheme: dark; background-image: linear-gradient(light-dark(red, lime), Canvas)'>x</p>",
    );
    assert_eq!(css(&mut h, "l", "backgroundColor"), "rgb(255, 0, 0)");
    assert_eq!(css(&mut h, "d", "backgroundColor"), "rgb(0, 0, 255)");
    assert_eq!(css(&mut h, "l", "borderTopColor"), "rgb(0, 0, 238)");
    assert_eq!(css(&mut h, "d", "borderTopColor"), "rgb(158, 158, 255)");
    assert!(css(&mut h, "d", "boxShadow").starts_with("rgb(0, 0, 255)"));
    // The color that an element inherits does not change with the color scheme.
    assert_eq!(css(&mut h, "s", "color"), "rgb(0, 0, 0)");
    assert_eq!(css(&mut h, "i", "color"), "rgb(255, 255, 255)");
    assert_eq!(css(&mut h, "b", "color"), "rgb(255, 255, 255)");
    assert_eq!(css(&mut h, "n", "color"), "rgb(255, 255, 255)");
    assert_eq!(css(&mut h, "a", "color"), "rgb(158, 158, 255)");
    assert_eq!(css(&mut h, "j", "backgroundColor"), "rgb(255, 255, 255)");
    assert!(css(&mut h, "g", "backgroundImage").contains("rgb(0, 255, 0), rgb(18, 18, 18)"), "{}", css(&mut h, "g", "backgroundImage"));
    // The canvas has the color scheme of the root element.
    assert_eq!(h.page.display_list().background, Color::WHITE);
}

#[test]
fn the_values_have_a_serialization() {
    let mut h = harness("<!doctype html><div id=a style='color-scheme: dark'></div><div id=c></div>");
    let colors = "['light-dark(red, blue)', 'light-dark(currentcolor, Canvas)', 'color-mix(in srgb, light-dark(red,blue), white)', 'rgb(from light-dark(red, lime) r g b)', 'light-dark(red)'].map((v) => { a.style.backgroundColor = ''; a.style.backgroundColor = v; return a.style.backgroundColor + ' => ' + getComputedStyle(a).backgroundColor; }).join('; ')";
    assert_eq!(
        js(&mut h, colors),
        "light-dark(red, blue) => rgb(0, 0, 255); light-dark(currentcolor, canvas) => rgb(18, 18, 18); color-mix(in srgb, light-dark(red, blue), white) => color(srgb 0.5 0.5 1); rgb(from light-dark(red, lime) r g b) => color(srgb 0 1 0);  => rgba(0, 0, 0, 0)"
    );
    let schemes = "['normal', 'dark light', 'only light', 'light only', 'only dark light', 'only', 'foo dark', 'normal dark', 'LIGHT', 'inherit'].map((v) => { c.style.colorScheme = ''; c.style.colorScheme = v; return c.style.colorScheme + '/' + getComputedStyle(c).colorScheme; }).join('; ')";
    assert_eq!(
        js(&mut h, schemes),
        "normal/normal; dark light/dark light; light only/light only; light only/light only; dark light only/dark light only; /normal; foo dark/dark; /normal; light/light; inherit/normal"
    );
    assert_eq!(js(&mut h, "[CSS.supports('color-scheme', 'dark'), CSS.supports('color', 'light-dark(red, blue)')].join()"), "true,true");
}

#[test]
fn the_controls_and_the_scroll_bars_are_dark() {
    let html = |scheme: &str| {
        format!("<!doctype html><meta name=color-scheme content={scheme}>{PLAIN}<input type=range id=r><select id=s><option>one</select><div style='width:50px;height:20px;overflow-y:scroll'><div style='height:100px'></div></div><div style='height:900px'></div>")
    };
    let mut light = harness(&html("light"));
    let mut dark = harness(&html("dark"));
    let (track, thumb) = (Color::rgb(0xdd, 0xdd, 0xdd), Color::rgba(96, 96, 96, 170));
    assert!(rect_colors(&light).contains(&track) && rect_colors(&light).contains(&thumb));
    assert!(!rect_colors(&dark).contains(&track) && !rect_colors(&dark).contains(&thumb), "{:?}", rect_colors(&dark));
    // The list of a `select`.
    for (h, surface) in [(&mut light, Color::WHITE), (&mut dark, Color::rgb(59, 59, 59))] {
        let before = rect_colors(h).iter().filter(|c| **c == surface).count();
        h.click_id("s");
        assert_eq!(rect_colors(h).iter().filter(|c| **c == surface).count(), before + 1);
    }
}

#[test]
fn a_frame_prefers_the_color_scheme_of_its_element() {
    let frame = "<meta name=color-scheme content='light dark'><script>onload = () => parent.out(matchMedia('(prefers-color-scheme: dark)').matches + getComputedStyle(document.documentElement).color)</script>";
    let html = |meta: &str, style: &str| format!("<!doctype html>{meta}{PLAIN}<script>var r = ''; var out = (t) => r = t;</script><iframe id=f style='border:0;width:100px;height:50px;{style}' srcdoc=\"{frame}\"></iframe>");
    for (meta, style, want) in [
        ("", "", "falsergb(0, 0, 0)"),
        (&META[15..], "", "truergb(255, 255, 255)"),
        (&META[15..], "color-scheme: light", "falsergb(0, 0, 0)"),
        ("", "color-scheme: dark", "truergb(255, 255, 255)"),
    ] {
        let mut h = dark(&html(meta, style));
        h.settle();
        let now = js(&mut h, "f.contentWindow.matchMedia('(prefers-color-scheme: dark)').matches + f.contentWindow.getComputedStyle(f.contentDocument.documentElement).color");
        assert_eq!(now, want, "{meta} {style}");
        if !meta.is_empty() && style.is_empty() {
            assert_eq!(js(&mut h, "r"), want, "the scripts of the frame know the scheme at the start");
        }
    }
}

#[test]
fn the_canvas_of_a_frame_is_opaque_if_the_color_schemes_are_different() {
    let html = |scheme: &str, frame: &str| format!("<!doctype html><meta name=color-scheme content='{scheme}'>{PLAIN}<iframe style='border:0;width:100px;height:50px' srcdoc=\"<meta name=color-scheme content='{frame}'><p>x\"></iframe>");
    let has = |h: &Harness, c: Color| rect_colors(h).contains(&c);
    let h = harness(&html("dark", "light"));
    assert!(has(&h, Color::WHITE), "a light document in a dark page has its white canvas");
    let h = harness(&html("light", "dark"));
    assert!(has(&h, DARK));
    let h = harness(&html("dark", "dark"));
    assert!(!has(&h, DARK), "the canvas of the page shows through");
    let h = harness(&html("light", "light"));
    assert!(!has(&h, Color::WHITE));
}

/// A registered custom property with a color is computed before the other properties: it reads `color-scheme` first.
#[test]
fn a_registered_color_has_the_color_scheme_of_its_element() {
    let mut h = dark(
        "<!doctype html><style>@property --c { syntax: '<color>'; inherits: true; initial-value: red }
         :root { color-scheme: light dark; --c: light-dark(rgb(1, 1, 1), rgb(2, 2, 2)) } #b { color-scheme: light }
         #c { color-scheme: light; --c: light-dark(rgb(3, 3, 3), rgb(4, 4, 4)) } #d { --s: light; color-scheme: var(--s); --c: CanvasText }
         div { color: var(--c) }</style><div id=a></div><div id=b></div><div id=c></div><div id=d></div>",
    );
    for (id, want) in [("a", "rgb(2, 2, 2)"), ("b", "rgb(2, 2, 2)"), ("c", "rgb(3, 3, 3)"), ("d", "rgb(0, 0, 0)")] {
        assert_eq!(css(&mut h, id, "color"), want, "{id}");
        assert_eq!(js(&mut h, &format!("getComputedStyle({id}).getPropertyValue('--c')")), want, "{id}");
    }
}

#[test]
fn the_button_of_a_file_control_is_dark() {
    let page = "<!doctype html><meta name=color-scheme content='light dark'><input type=file>";
    assert!(rect_colors(&dark(page)).contains(&Color::rgb(0x6b, 0x6b, 0x6b)));
    assert!(rect_colors(&harness(page)).contains(&Color::rgb(0xef, 0xef, 0xef)));
}

/// The scroll bar of a box under a modal dialog does nothing.
#[test]
fn a_modal_dialog_makes_the_scroll_bars_below_it_inert() {
    let mut h = harness(&format!(
        "{PLAIN}<div id=s style='overflow:scroll;width:100px;height:100px'><div style='height:1000px'></div></div><dialog id=d style='top:300px'>x</dialog>"
    ));
    let press = |h: &mut Harness| {
        for e in [
            gloria::page::InputEvent::PointerDown { x: 98.0, y: 90.0, button: gloria::page::PointerButton::Primary },
            gloria::page::InputEvent::PointerUp { x: 98.0, y: 90.0, button: gloria::page::PointerButton::Primary },
        ] {
            h.page.handle_event(e);
            h.settle();
        }
        js(h, "var t = s.scrollTop; s.scrollTop = 0; t > 0")
    };
    assert_eq!(press(&mut h), "true");
    js(&mut h, "d.showModal()");
    assert_eq!(press(&mut h), "false");
    js(&mut h, "d.close()");
    assert_eq!(press(&mut h), "true");
}
