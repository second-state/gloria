//! The font properties of CSS Fonts 4 that go to the host (`TextHost::font_with`), and `font-size-adjust`. The texts of
//! the values are the ones of Chrome.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::{
    FixedText, FontAbilities, FontError, FontFormats, FontId, FontMetrics, FontQuery, FontSettings, FontSynthesis, ManualClock, ScriptedNetwork,
    ScriptedResponse, TestEntropy, TextHost, WebFontFace, WebFontId,
};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::DisplayItem;
use std::cell::RefCell;
use std::rc::Rc;

/// The selections with settings, in order, with the families of each.
type Log = Rc<RefCell<Vec<(String, FontSettings)>>>;

/// A `FixedText` that reads settings.
struct Host {
    inner: FixedText,
    abilities: FontAbilities,
    log: Log,
}

impl TextHost for Host {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.inner.font(query)
    }
    fn font_with(&mut self, query: &FontQuery, settings: &FontSettings) -> FontId {
        self.log.borrow_mut().push((query.families.join(","), settings.clone()));
        // The weight gives each width an id of its own.
        self.inner.font(&FontQuery { weight: settings.width as u16, ..query.clone() })
    }
    fn font_abilities(&self) -> FontAbilities {
        self.abilities
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.inner.metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.inner.measure(font, size, text)
    }
    fn font_formats(&self) -> FontFormats {
        self.inner.font_formats()
    }
    fn add_font(&mut self, face: &WebFontFace, bytes: &[u8]) -> Result<WebFontId, FontError> {
        self.inner.add_font(face, bytes)
    }
    fn remove_font(&mut self, font: WebFontId) {
        self.inner.remove_font(font);
    }
}

const ALL: FontAbilities = FontAbilities(31);

fn start(inner: FixedText, abilities: FontAbilities) -> (Harness, Log) {
    let (net, clock, log) = (ScriptedNetwork::new(), ManualClock::new(), Log::default());
    let text = Box::new(Host { inner, abilities, log: log.clone() });
    let hosts = Hosts { text, network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    (Harness { page, net, clock }, log)
}

/// The settings that the host gets for a paragraph with a style.
fn settings(style: &str) -> Vec<FontSettings> {
    let (mut h, log) = start(FixedText::new(), ALL);
    h.page.load_html(&format!("<!doctype html><p style='{style}'>text</p>"), &format!("{ORIGIN}/"));
    h.settle();
    let mut out: Vec<FontSettings> = log.borrow().iter().map(|l| l.1.clone()).collect();
    out.dedup();
    out
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The features that the host gets for a paragraph with a style and with rules.
fn rule_features(rules: &str, style: &str) -> Vec<([u8; 4], u32)> {
    settings(&format!("{style}'><style>{rules}</style><b class='")).last().map_or(Vec::new(), |s| s.features.clone())
}

#[test]
fn the_names_of_a_rule_give_features() {
    let rules = "@font-feature-values One, \"Two B\" { @styleset { a: 1 12 21; b: 3 } @character-variant { c: 7 2; d: 99; e: 100 } @swash { s: 2 } @stylistic { t: 1 } @ornaments { o: 4 } @annotation { n: 5 } }";
    let check = |rules: &str, style: &str, list: &[(&[u8; 4], u32)]| {
        assert_eq!(rule_features(rules, style), list.iter().map(|(t, v)| (**t, *v)).collect::<Vec<_>>(), "{rules} {style}");
    };
    check(rules, "font-family:x,one;font-variant-alternates:styleset(a, b, no)", &[(b"ss01", 1), (b"ss03", 1), (b"ss12", 1)]);
    check(rules, "font-family:two b;font-variant-alternates:character-variant(c, d, e)", &[(b"cv07", 2), (b"cv99", 1)]);
    check(rules, "font-family:One;font-variant-alternates:swash(s) stylistic(t) ornaments(o) annotation(n) historical-forms", &[(b"hist", 1), (b"cswh", 2), (b"nalt", 5), (b"ornm", 4), (b"salt", 1), (b"swsh", 2)]);
    // The names of a family are for that family only, and a name has the case of its rule.
    check(rules, "font-family:Three;font-variant-alternates:styleset(a)", &[]);
    check(rules, "font-family:One;font-variant-alternates:styleset(A)", &[]);
    // The last rule wins, a layer is weaker, and a media query must match.
    check("@font-feature-values f { @styleset { a: 1; b: 2 } } @font-feature-values F { @styleset { a: 4 } }", "font-family:f;font-variant-alternates:styleset(a, b)", &[(b"ss02", 1), (b"ss04", 1)]);
    check("@font-feature-values f { @styleset { a: 1 } } @layer l { @font-feature-values f { @styleset { a: 4 } } }", "font-family:f;font-variant-alternates:styleset(a)", &[(b"ss01", 1)]);
    check("@media print { @font-feature-values f { @styleset { a: 1 } } }", "font-family:f;font-variant-alternates:styleset(a)", &[]);
}

#[test]
fn a_script_changes_the_names_of_a_rule() {
    let (mut h, log) = start(FixedText::new(), ALL);
    let html = "<!doctype html><style id=s>@font-feature-values f { @styleset { a: 1 } }</style><p style='font-family:f;font-variant-alternates:styleset(a)'>x<b style='font-family:g'>y</b></p>";
    h.page.load_html(html, &format!("{ORIGIN}/"));
    h.settle();
    let last = |h: &mut Harness, code: &str| {
        log.borrow_mut().clear();
        js(h, code);
        h.settle();
        assert_eq!(h.page.check_incremental(), Ok(()));
        let found = log.borrow().iter().rev().find(|l| l.0 == "f").map(|l| l.1.features.clone());
        found.unwrap_or_default()
    };
    assert_eq!(last(&mut h, "s.sheet.cssRules[0].styleset.set('a', 2)"), [(*b"ss02", 1)]);
    assert_eq!(last(&mut h, "s.sheet.cssRules[0].styleset.set('a', [3, 4])"), [(*b"ss03", 1), (*b"ss04", 1)]);
    assert_eq!(last(&mut h, "s.sheet.cssRules[0].styleset.clear()"), []);
    assert_eq!(js(&mut h, "const r = s.sheet.cssRules[0]; r.swash.set('a', [1, 2]); r.styleset.set('1a', []); r.cssText"), "@font-feature-values f { }");
    // A name of a script stays a name in the text.
    assert_eq!(js(&mut h, "r.swash.set('x: 1 } } * { color: red', 1); r.fontFamily = 'q { } * { color: red'; s.sheet.cssRules.length + getComputedStyle(s).color"), "1rgb(0, 0, 0)");
}

#[test]
fn the_names_of_the_rules_have_a_limit() {
    let names: String = (0..9_000).map(|i| format!("n{i}: {};", i % 20 + 1)).collect();
    let rules = format!("@font-feature-values f, g {{ @styleset {{ {names} }} }}");
    assert_eq!(rule_features(&rules, "font-family:f;font-variant-alternates:styleset(n1, n8999)"), [(*b"ss02", 1), (*b"ss20", 1)]);
    assert_eq!(rule_features(&rules, "font-family:g;font-variant-alternates:styleset(n1, n8999)"), [(*b"ss02", 1)]);
    let many = |n: usize| format!("font-variant-alternates:styleset({})", vec!["a"; n].join(","));
    assert_eq!(settings(&many(100)).len(), 0);
    let (mut h, _) = start(FixedText::new(), ALL);
    assert_eq!(js(&mut h, &format!("[100, 101].map((n) => CSS.supports('font-variant-alternates', `styleset(${{Array(n).fill('a')}})`)).join()")), "true,false");
}

#[test]
fn the_host_gets_the_settings_of_the_font() {
    // A page without these properties asks only `TextHost::font`.
    assert_eq!(settings("font:italic bold 12px/20px serif"), []);
    assert_eq!(settings("font-size-adjust:0.4"), []);
    let default = FontSettings::default;
    assert_eq!(settings("font-stretch:condensed"), [FontSettings { width: 75.0, ..default() }]);
    assert_eq!(settings("font-width:112.5%"), [FontSettings { width: 112.5, ..default() }]);
    assert_eq!(settings("font-optical-sizing:none"), [FontSettings { optical_size: false, ..default() }]);
    assert_eq!(settings("font-variation-settings:\"wght\" 350, \"slnt\" -5.5"), [FontSettings { variations: vec![(*b"slnt", -5.5), (*b"wght", 350.0)], ..default() }]);
    assert_eq!(settings("font-synthesis:weight"), [FontSettings { synthesis: FontSynthesis { weight: true, style: false, small_caps: false }, ..default() }]);
    let features = |style: &str, list: &[(&[u8; 4], u32)]| {
        assert_eq!(settings(style), [FontSettings { features: list.iter().map(|(t, v)| (**t, *v)).collect(), ..default() }], "{style}");
    };
    features("font-kerning:none", &[(b"kern", 0)]);
    features("font-variant:small-caps tabular-nums", &[(b"smcp", 1), (b"tnum", 1)]);
    features("font-variant-caps:all-small-caps", &[(b"c2sc", 1), (b"smcp", 1)]);
    features("font:small-caps 12px serif", &[(b"smcp", 1)]);
    features("font-variant-ligatures:none", &[(b"liga", 0), (b"clig", 0), (b"dlig", 0), (b"hlig", 0), (b"calt", 0)]);
    features("font-variant-east-asian:jis04 full-width ruby", &[(b"jp04", 1), (b"fwid", 1), (b"ruby", 1)]);
    features("font-variant-position:super", &[(b"sups", 1)]);
    features("font-variant-alternates:historical-forms", &[(b"hist", 1)]);
    // The low-level property is last, so it has priority. The last value of a tag counts.
    features("font-feature-settings:\"tnum\" 0, \"ss01\" 3, \"tnum\" off;font-variant-numeric:tabular-nums slashed-zero", &[(b"tnum", 1), (b"zero", 1), (b"ss01", 3), (b"tnum", 0)]);
    // A child inherits the settings, and the shorthand `font` gives them their initial values.
    let (mut h, log) = start(FixedText::new(), ALL);
    h.page.load_html("<!doctype html><div style='font-kerning:none;font-family:a'>a<b style='font-family:b'>b</b><i style='font:12px c'>c</i></div>", &format!("{ORIGIN}/"));
    h.settle();
    let mut names: Vec<String> = log.borrow().iter().map(|l| l.0.clone()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn css_supports_depends_on_the_host() {
    let names = [
        ("font-stretch:condensed", FontAbilities::WIDTH), ("font-feature-settings:\"liga\" 0", FontAbilities::FEATURES), ("font-kerning:none", FontAbilities::FEATURES),
        ("font-variant:small-caps", FontAbilities::FEATURES), ("font-variant-numeric:tabular-nums", FontAbilities::FEATURES),
        ("font-variation-settings:\"wght\" 1", FontAbilities::VARIATIONS), ("font-optical-sizing:none", FontAbilities::OPTICAL_SIZE), ("font-synthesis:none", FontAbilities::SYNTHESIS),
        ("font:small-caps 12px serif", FontAbilities::FEATURES),
    ];
    for (declaration, ability) in names {
        for (abilities, expected) in [(ability, "true"), (FontAbilities(31 & !ability.0), "false"), (FontAbilities::NONE, "false")] {
            let (mut h, _) = start(FixedText::new(), abilities);
            h.page.load_html("<!doctype html>", &format!("{ORIGIN}/"));
            assert_eq!(js(&mut h, &format!("CSS.supports('{declaration}')")), expected, "{declaration} {abilities:?}");
        }
    }
    let mut h = harness("");
    for (text, expected) in [
        ("font:bold 12px/1 serif", "true"), ("font-size-adjust:0.5", "true"), ("font-variant:normal", "true"), ("font-variant:small-caps unicase", "false"),
        ("font-feature-settings:\"abc\" 1", "false"), ("font-size-adjust:-1", "false"), ("font-synthesis:weight weight", "false"), ("font-stretch:-1%", "false"),
    ] {
        assert_eq!(js(&mut h, &format!("CSS.supports('{text}')")), expected, "{text}");
    }
    // A page that loads web fonts selects their width itself.
    let (mut h, _) = start(FixedText::with_web_fonts(), FontAbilities::NONE);
    h.page.load_html("<!doctype html>", &format!("{ORIGIN}/"));
    assert_eq!(js(&mut h, "CSS.supports('font-stretch:condensed')"), "true");
}

#[test]
fn the_x_height_changes_the_size_of_the_text() {
    // The x-height of `FixedText` is 0.5 of the size.
    let mut h = harness(
        "<!doctype html><style>body{margin:0;font-size:20px}</style><span id=a style='font-size-adjust:0.25'>ab<span id=b style='font-size:2em'>c</span></span><span id=c>d</span>
         <input id=i value=xy style='font:20px serif;font-size-adjust:0.4;border:0;padding:0'>",
    );
    assert_eq!(js(&mut h, "[a, b, c].map((e) => e.getBoundingClientRect().width).join()"), "20,10,10");
    // The computed font size stays, and an `em` follows it.
    assert_eq!(js(&mut h, "getComputedStyle(a).fontSize + getComputedStyle(b).fontSize"), "20px40px");
    let items: Vec<(String, f32, u32)> =
        h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { text, size, font, .. } = i { Some((text.clone(), *size, font.0)) } else { None }).collect();
    assert_eq!(items.iter().map(|i| (i.0.as_str(), i.1)).collect::<Vec<_>>(), [("ab", 10.0), ("c", 20.0), ("d", 20.0), ("xy", 16.0)]);
    // The host sees only its own fonts.
    assert!(items.iter().all(|i| i.2 < 16), "{items:?}");
    js(&mut h, "a.style.fontSizeAdjust = 'none'");
    h.settle();
    assert_eq!(js(&mut h, "a.getBoundingClientRect().width"), "40");
    h.page.check_incremental().unwrap();
}

/// A script can give the property a new value for each frame: the list of the fonts has a limit, and the sizes stay near.
#[test]
fn many_values_of_the_x_height_need_little_memory() {
    let mut h = harness("<!doctype html><style>body{margin:0;font-size:20px}</style><span id=a>ab</span>");
    js(&mut h, "for (let i = 0; i < 3000; i++) { a.style.fontSizeAdjust = 0.25 + i / 6000; a.getBoundingClientRect().width; } a.style.fontSizeAdjust = 0.251");
    h.settle();
    let width: f32 = js(&mut h, "a.getBoundingClientRect().width").parse().unwrap();
    assert!((width - 10.04).abs() < 0.02, "{width}");
    js(&mut h, "a.style.fontSizeAdjust = 'none'");
    h.settle();
    assert_eq!(js(&mut h, "a.getBoundingClientRect().width"), "20");
}

#[test]
fn the_width_selects_a_face_of_the_page() {
    let (mut h, _) = start(FixedText::with_web_fonts(), FontAbilities::NONE);
    for name in ["narrow", "normal", "wide"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}.ttf"), ScriptedResponse::new(200, "font/ttf", &[0, 1, 0, 0, 0, 0]));
    }
    let html = "<!doctype html><style>@font-face{font-family:F;src:url(narrow.ttf);font-stretch:50% 75%}@font-face{font-family:F;src:url(normal.ttf)}
        @font-face{font-family:F;src:url(wide.ttf);font-stretch:expanded}</style><p style='font-family:F;font-stretch:80%'>a</p>";
    h.page.load_html(html, &format!("{ORIGIN}/"));
    h.settle();
    let requests = |h: &Harness| h.net.take_requests().into_iter().filter(|r| r.kind == gloria::host::ResourceKind::Font).map(|r| r.url.replace(ORIGIN, "")).collect::<Vec<_>>();
    assert_eq!(requests(&h), ["/narrow.ttf"]);
    js(&mut h, "document.querySelector('p').style.fontStretch = 'semi-expanded'");
    h.settle();
    assert_eq!(requests(&h), ["/wide.ttf"]);
    assert_eq!(js(&mut h, "[...document.fonts].map((f) => f.stretch + ' ' + f.status).join()"), "50% 75% loaded,normal unloaded,125% loaded");
    js(&mut h, "document.fonts.load('20px F')");
    h.settle();
    assert_eq!(requests(&h), ["/normal.ttf"]);
}

#[test]
fn the_values_have_a_serialization() {
    let mut h = harness("<!doctype html><div id=e></div>");
    let mut check = |css: &str, name: &str, computed: &str, declared: &str| {
        let got = js(&mut h, &format!("e.style.cssText = '{css}'; getComputedStyle(e).getPropertyValue('{name}') + ' || ' + e.style.cssText"));
        assert_eq!(got, format!("{computed} || {declared}"), "{css}");
    };
    check("font-variant:tabular-nums small-caps no-common-ligatures", "font-variant", "no-common-ligatures small-caps tabular-nums", "font-variant: no-common-ligatures small-caps tabular-nums;");
    check("font-variant:none", "font-variant", "none", "font-variant: none;");
    check("font-variant:none", "font-variant-ligatures", "none", "font-variant: none;");
    check("font-variant-numeric:ordinal lining-nums", "font-variant-numeric", "lining-nums ordinal", "font-variant-numeric: lining-nums ordinal;");
    check("font-variant:normal small-caps", "font-variant", "normal", "");
    check("font-feature-settings:\"liga\" 0, \"tnum\" 1, \"ss01\" on", "font-feature-settings", "\"liga\" 0, \"ss01\", \"tnum\"", "font-feature-settings: \"liga\" 0, \"tnum\", \"ss01\";");
    check("font-variation-settings:\"wght\" 350, \"slnt\" -5.5", "font-variation-settings", "\"slnt\" -5.5, \"wght\" 350", "font-variation-settings: \"wght\" 350, \"slnt\" -5.5;");
    check("font-stretch:condensed", "font-stretch", "75%", "font-stretch: condensed;");
    check("font-size-adjust:ex-height .5", "font-size-adjust", "0.5", "font-size-adjust: 0.5;");
    check("font-synthesis:style weight", "font-synthesis", "weight style", "font-synthesis: weight style;");
    check("", "font-synthesis", "weight style small-caps", "");
    check("font-synthesis:none", "font-synthesis-weight", "none", "font-synthesis: none;");
    check("font:italic small-caps bold condensed 12px/2 serif", "font", "italic small-caps 700 condensed 12px / 24px serif", "font: italic small-caps bold condensed 12px / 2 serif;");
    check("font-feature-settings:\"liga\" 0;font:12px serif", "font-feature-settings", "normal", "font: 12px serif;");
    check("font:12px serif;font-kerning:none", "font", "", &{
        let initial = "font-style: normal; font-weight: normal; font-size: 12px; line-height: normal; font-family: serif; font-variant: normal; font-stretch: normal; ";
        format!("{initial}font-feature-settings: normal; font-variation-settings: normal; font-optical-sizing: auto; font-size-adjust: none; font-kerning: none;")
    });
    check("font-synthesis:none;font:12px serif", "font-synthesis", "none", "font-synthesis: none; font: 12px serif;");
}
