//! The sheet of a `link` element (`link.sheet`) and `document.styleSheets` with it (docs/browser-design.md,
//! section 5, "The sheet objects").

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const OTHER: &str = "http://other.test";

fn css(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/css", text.as_bytes())
}

fn open(html: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{html}")));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..4 {
        h.settle();
    }
    h
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("(() => {{ const $ = (id) => document.getElementById(id); const fail = (f) => {{ try {{ return String(f()); }} catch (e) {{ return e.name; }} }}; const color = () => getComputedStyle($('p')).color; {code} }})()")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn a_link_has_its_sheet_after_the_load() {
    let files = [(format!("{ORIGIN}/a.css"), css("@charset 'utf-8'; p { color: rgb(1, 2, 3) } @media print { p { top: 0 } }"))];
    let mut h = open(
        "<link id=l rel=stylesheet href=/a.css title=T onload=\"window.atLoad = this.sheet.cssRules.length\"><link id=no rel=stylesheet href=/none.css><link id=icon rel=icon href=/a.css><script>window.inScript = String(document.getElementById('l').sheet)</script><style id=s>p { top: 0 }</style><p id=p>x",
        &[(&files[0].0, files[0].1.clone())],
    );
    assert_eq!(js(&mut h, "return inScript + ' ' + atLoad"), "[object CSSStyleSheet] 2", "the script waits for the sheet");
    assert_eq!(
        js(&mut h, "const t = $('l').sheet; return [t instanceof CSSStyleSheet, t === $('l').sheet, t.href, t.title, t.ownerNode.id, t.type, t.disabled, t.cssRules[0].selectorText, t.cssRules[0].parentStyleSheet === t].join(' ')"),
        format!("true true {ORIGIN}/a.css T l text/css false p true")
    );
    assert_eq!(js(&mut h, "return [$('no').sheet, $('icon').sheet, document.createElement('link').sheet].join()"), ",,");
    assert_eq!(js(&mut h, "return [...document.styleSheets].map((t) => t.ownerNode.id).join()"), "l,s", "the list has the order of the document");
    assert_eq!(js(&mut h, "const l = $('l'); l.remove(); const a = l.sheet; document.body.append(l); return a + ' ' + document.styleSheets.length"), "null 2");
}

#[test]
fn a_script_changes_the_rules_of_a_link() {
    let mut h = open(
        "<link id=l rel=stylesheet href=/css/a.css media='(min-width: 1px)'><style>p { left: 0 }</style><p id=p>x",
        &[(&format!("{ORIGIN}/css/a.css"), css("p { color: rgb(1, 2, 3) }"))],
    );
    assert_eq!(js(&mut h, "const t = $('l').sheet; const at = t.insertRule('p { color: rgb(4, 5, 6); display: list-item; list-style-image: url(x.png) }', 1); return at + ' ' + color() + ' ' + t.cssRules.length"), "1 rgb(4, 5, 6) 2");
    // The file gives the base URL also for the new rule.
    h.settle();
    let urls: Vec<String> = h.net.requests().iter().map(|r| r.url.clone()).collect();
    assert!(urls.contains(&format!("{ORIGIN}/css/x.png")), "{urls:?}");
    assert_eq!(urls.iter().filter(|u| u.ends_with("a.css")).count(), 1, "a change of the rules does not load the file again");
    assert_eq!(js(&mut h, "return $('l').sheet.cssRules.length + ' ' + color()"), "2 rgb(4, 5, 6)", "the change stays");
    assert_eq!(js(&mut h, "$('l').sheet.deleteRule(1); return color()"), "rgb(1, 2, 3)");
    // The media query of the element stays.
    assert_eq!(js(&mut h, "$('l').media = 'print'; return color()"), "rgb(0, 0, 0)");
}

#[test]
fn a_script_disables_a_sheet() {
    for head in ["<link id=l rel=stylesheet href=/a.css>", "<style id=l>p { color: rgb(1, 2, 3) }</style>", "<link id=l rel=stylesheet href=http://other.test/a.css>"] {
        let mut h = open(
            &format!("{head}<p id=p>x"),
            &[(&format!("{ORIGIN}/a.css"), css("p { color: rgb(1, 2, 3) }")), (&format!("{OTHER}/a.css"), css("p { color: rgb(1, 2, 3) }"))],
        );
        let code = "const t = $('l').sheet, out = [color()]; t.disabled = true; out.push(color(), t.disabled, $('l').sheet === t, document.styleSheets.length, $('l').hasAttribute('disabled')); t.disabled = false; out.push(color()); return out.join(' ')";
        assert_eq!(js(&mut h, code), "rgb(1, 2, 3) rgb(0, 0, 0) true true 1 false rgb(1, 2, 3)", "{head}");
    }
    // The attribute of the element removes the sheet.
    let mut h = open("<link id=l rel=stylesheet href=/a.css><p id=p>x", &[(&format!("{ORIGIN}/a.css"), css("p { color: rgb(1, 2, 3) }"))]);
    assert_eq!(js(&mut h, "$('l').disabled = true; return $('l').sheet + ' ' + document.styleSheets.length + ' ' + color()"), "null 0 rgb(0, 0, 0)");
    assert_eq!(js(&mut h, "const t = new CSSStyleSheet(); t.replaceSync('p { color: rgb(7, 7, 7) }'); document.adoptedStyleSheets = [t]; const a = color(); t.disabled = true; return a + ' ' + color()"), "rgb(7, 7, 7) rgb(0, 0, 0)");
}

#[test]
fn a_new_address_gives_a_new_sheet() {
    let mut h = open("<link id=l rel=stylesheet href=/a.css><p id=p>x", &[(&format!("{ORIGIN}/a.css"), css("p { color: rgb(1, 2, 3) }")), (&format!("{ORIGIN}/b.css"), css("b { top: 0 } i { top: 0 }"))]);
    assert_eq!(js(&mut h, "window.old = $('l').sheet; old.insertRule('u { top: 0 }'); $('l').href = '/b.css'; return $('l').sheet"), "null");
    h.settle();
    h.settle();
    assert_eq!(js(&mut h, "return $('l').sheet.cssRules.length + ' ' + ($('l').sheet === old) + ' ' + old.cssRules.length"), "2 false 2");
    // The old object has no element any more: it does not change the new sheet.
    assert_eq!(js(&mut h, "old.insertRule('p { color: rgb(9, 9, 9) }'); return color() + ' ' + $('l').sheet.cssRules.length"), "rgb(0, 0, 0) 2");
}

#[test]
fn attack_the_rules_of_a_sheet_of_another_origin() {
    let secret = "p { color: rgb(1, 2, 3) } .token { top: 0 }";
    let files = [
        (format!("{OTHER}/a.css"), css(secret)),
        (format!("{OTHER}/open.css"), css(secret).header("Access-Control-Allow-Origin", "*")),
        (format!("{ORIGIN}/moved.css"), ScriptedResponse::new(302, "text/plain", b"").header("Location", &format!("{OTHER}/secret-place.css"))),
        (format!("{OTHER}/secret-place.css"), css(secret)),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = open(
        &format!("<link id=a rel=stylesheet href={OTHER}/a.css><link id=o rel=stylesheet crossorigin href={OTHER}/open.css><link id=m rel=stylesheet href=/moved.css><link id=c rel=stylesheet crossorigin href='{OTHER}/a.css?'><p id=p>x"),
        &files,
    );
    assert_eq!(js(&mut h, "return color()"), "rgb(1, 2, 3)", "the sheet applies");
    for id in ["a", "m"] {
        let code = "const t = $('ID').sheet; return [() => t.cssRules, () => t.rules, () => t.insertRule('p {}', 0), () => t.insertRule('p {}', 9), () => t.deleteRule(0), () => t.addRule('p', ''), () => t.removeRule(0)].map(fail).join(' ')".replace("ID", id);
        assert_eq!(js(&mut h, &code), ["SecurityError"; 7].join(" "), "{id}");
    }
    // The document does not learn the target of the redirect.
    assert_eq!(js(&mut h, "return $('m').sheet.href"), format!("{ORIGIN}/moved.css"));
    assert_eq!(js(&mut h, "return $('o').sheet.cssRules.length + ' ' + $('c').sheet"), "2 null", "a CORS check decides");
}

#[test]
fn the_sheets_of_a_shadow_tree_have_the_links_of_the_tree() {
    let mut h = open(
        "<div id=d></div><p id=p>x<script>const r = document.getElementById('d').attachShadow({ mode: 'open' }); r.innerHTML = '<link rel=stylesheet href=/a.css><style>i { top: 0 }</style><p>y</p>';</script>",
        &[(&format!("{ORIGIN}/a.css"), css("p { color: rgb(1, 2, 3) }"))],
    );
    assert_eq!(
        js(&mut h, "const r = $('d').shadowRoot, p = r.querySelector('p'); const t = r.styleSheets[0]; t.insertRule('p { color: rgb(4, 5, 6) }', 1); return [r.styleSheets.length, document.styleSheets.length, t === r.querySelector('link').sheet, getComputedStyle(p).color, color()].join(' ')"),
        "2 0 true rgb(4, 5, 6) rgb(0, 0, 0)"
    );
}

/// Only the preferred style sheet set applies (CSSOM, section 6.2; HTML Standard, section 4.6.7). The expected lines
/// are the lines of Chrome 156 for the same pages: `on` names the elements whose sheet applies, `sheets` lists
/// `document.styleSheets` (`-off` for `disabled`), and `links` gives the sheet of each element (`D`: the `disabled`
/// attribute).
#[test]
fn only_the_preferred_style_sheet_set_applies() {
    let files: Vec<(String, ScriptedResponse)> = ["a", "b", "c", "d"].iter().map(|x| (format!("{ORIGIN}/{x}.css"), css(&format!("#{x} {{ color: rgb(9, 9, 9) }}")))).collect();
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    const HELPERS: &str = "const on = () => ['a', 'b', 'bs', 'c', 'd', 'p'].filter((id) => getComputedStyle($(id)).color === 'rgb(9, 9, 9)').join(',');
        const sheets = () => [...document.styleSheets].map((s) => s.ownerNode.id + (s.disabled ? '-off' : '')).join(',');
        const links = () => ['la', 'lb', 'lc', 'ld', 'sb'].map((id) => id + ':' + ($(id).sheet ? ($(id).sheet.disabled ? 'off' : 'on') : 'null') + ($(id).disabled ? 'D' : '')).join(' ');";
    let page = |head: &str| {
        let mut h = open(
            &format!(
                "<head>{head}<link id=la rel=stylesheet href=/a.css title=A><link id=lb rel=stylesheet href=/b.css title=B><style id=sb title=B>#bs {{ color: rgb(9, 9, 9) }}</style>
                <link id=lc rel='alternate stylesheet' href=/c.css title=C><link id=ld rel='alternate stylesheet' href=/d.css><style id=sp>#p {{ color: rgb(9, 9, 9) }}</style></head>
                <body><i id=a></i><i id=b></i><i id=bs></i><i id=c></i><i id=d></i><i id=p></i>"
            ),
            &files,
        );
        let mut step = |code: &str| {
            let out = js(&mut h, &format!("{HELPERS} {code}"));
            h.settle();
            out
        };
        let mut lines = vec![step("return ['load', on(), '|', sheets(), '|', links()].join(' ')")];
        for code in ["$('lc').disabled = false", "$('lc').disabled = true", "$('lb').sheet.disabled = false", "$('la').disabled = true", "$('la').disabled = false"] {
            step(&format!("{code}; return 0"));
            lines.push(step(&format!("return [`{code}`, on(), '|', links()].join(' ')")));
        }
        lines
    };
    assert_eq!(
        page(""),
        [
            "load a,p | la,lb,sb,lc,ld,sp | la:on lb:on lc:on ld:on sb:on",
            "$('lc').disabled = false a,p | la:on lb:on lc:on ld:on sb:on",
            "$('lc').disabled = true a,p | la:on lb:on lc:nullD ld:on sb:on",
            "$('lb').sheet.disabled = false a,p | la:on lb:on lc:nullD ld:on sb:on",
            "$('la').disabled = true p | la:nullD lb:on lc:nullD ld:on sb:on",
            "$('la').disabled = false a,p | la:on lb:on lc:nullD ld:on sb:on",
        ]
    );
    // `<meta http-equiv=default-style>` names the preferred set. A removed `disabled` attribute enables a sheet of
    // another set.
    assert_eq!(
        page("<meta http-equiv=default-style content=B>"),
        [
            "load b,bs,p | la,lb,sb,lc,ld,sp | la:on lb:on lc:on ld:on sb:on",
            "$('lc').disabled = false b,bs,p | la:on lb:on lc:on ld:on sb:on",
            "$('lc').disabled = true b,bs,p | la:on lb:on lc:nullD ld:on sb:on",
            "$('lb').sheet.disabled = false b,bs,p | la:on lb:on lc:nullD ld:on sb:on",
            "$('la').disabled = true b,bs,p | la:nullD lb:on lc:nullD ld:on sb:on",
            "$('la').disabled = false a,b,bs,p | la:on lb:on lc:nullD ld:on sb:on",
        ]
    );
}

/// An alternative sheet applies after a script removed its `disabled` attribute, if it has a title. A later change of a
/// `title` attribute does not change the sets. The lines are the lines of Chrome 156.
#[test]
fn a_script_enables_an_alternative_style_sheet() {
    let mut h = open(
        "<head><link id=lc rel='alternate stylesheet' href=/c.css title=C disabled><link id=ld rel='alternate stylesheet' href=/d.css disabled>
        <style id=sb title=B>#b { color: rgb(9, 9, 9) }</style><style id=sa title=A>#a { color: rgb(9, 9, 9) }</style></head>
        <body><i id=a></i><i id=b></i><i id=c></i><i id=d></i><p id=p>",
        &[(&format!("{ORIGIN}/c.css"), css("#c { color: rgb(9, 9, 9) }")), (&format!("{ORIGIN}/d.css"), css("#d { color: rgb(9, 9, 9) }"))],
    );
    let on = "const on = () => ['a', 'b', 'c', 'd'].filter((id) => getComputedStyle($(id)).color === 'rgb(9, 9, 9)').join(',');";
    assert_eq!(js(&mut h, &format!("{on} return ['load', on(), $('lc').sheet, $('ld').sheet].join(' ')")), "load b  ");
    js(&mut h, "$('lc').disabled = false; $('ld').removeAttribute('disabled'); return 0");
    for _ in 0..4 {
        h.settle();
    }
    assert_eq!(js(&mut h, &format!("{on} return ['enabled', on(), !!$('lc').sheet, !!$('ld').sheet].join(' ')")), "enabled b,c true true");
    js(&mut h, "$('sb').title = 'Z'; $('sa').title = ''; return 0");
    h.settle();
    assert_eq!(js(&mut h, &format!("{on} return on()")), "b,c");
}

#[test]
fn the_style_of_a_rule_changes_the_sheet_of_a_link() {
    let mut h = open("<link id=l rel=stylesheet href=/a.css><p id=p>x", &[(&format!("{ORIGIN}/a.css"), css("p { color: rgb(1, 2, 3) }"))]);
    assert_eq!(js(&mut h, "const r = $('l').sheet.cssRules[0]; r.style.color = 'rgb(4, 5, 6)'; return [r.selectorText, color()].join(' ')"), "p rgb(4, 5, 6)");
}

#[test]
fn attack_a_sandboxed_frame_reads_a_sheet_of_the_site() {
    // The document has an opaque origin: each file is of another origin.
    let mut h = open(
        "<script>onmessage = (e) => { window.got = e.data; };</script><iframe sandbox=allow-scripts src=/f></iframe>",
        &[
            (&format!("{ORIGIN}/a.css"), css(".token { top: 0 }")),
            (&format!("{ORIGIN}/f"), ScriptedResponse::html("<!doctype html><link rel=stylesheet href=/a.css><script>onload = () => { const s = document.styleSheets[0]; let r; try { r = s.cssRules.length; } catch (e) { r = e.name; } parent.postMessage(String(r), '*'); };</script>")),
        ],
    );
    for _ in 0..4 {
        h.settle();
    }
    assert_eq!(js(&mut h, "return window.got"), "SecurityError");
}
