//! The white space of the standards. HTML, CSS, Fetch, and URL name sets of ASCII characters. U+00A0 and U+3000
//! are not in these sets: they stay a part of the value. Each expected value is the result of the standard.

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Runs the body of an async function. The result is the JSON text of the value, or `ERROR name`.
fn run(h: &mut Harness, body: &str) -> String {
    let code = format!(
        "globalThis.__r = 'pending'; (async () => {{ {body} }})().then((v) => {{ __r = JSON.stringify(v); }}, (e) => {{ __r = 'ERROR ' + (e && e.name); }}); 0"
    );
    h.page.eval(&code).unwrap_or_else(|e| panic!("{body}: {e}"));
    h.settle();
    h.page.eval("String(__r)").unwrap()
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

#[test]
fn an_attribute_value_loses_only_ascii_white_space() {
    // HTML, "prepare the script element": the type string is the value without leading and trailing ASCII white
    // space.
    let mut h = harness(
        "<script type=' text/javascript&#x0C;'>window.a = 1</script>\
         <script type='&#xA0;text/javascript'>window.b = 1</script>\
         <script type='text/javascript&#x3000;'>window.c = 1</script>",
    );
    assert_eq!(eval(&mut h, "return [typeof a, typeof b, typeof c]"), r#"["number","undefined","undefined"]"#);

    // `http-equiv` is an enumerated attribute: the value is not stripped, so these are not `refresh`.
    for value in [" refresh", "refresh&#xA0;"] {
        let mut h = empty();
        h.net.respond("GET", &url("/"), ScriptedResponse::html(&format!("<meta http-equiv='{value}' content='1; url=/next'>")));
        h.page.navigate(&url("/"));
        assert_eq!(h.settle().next_timer, None, "{value}");
    }
}

#[test]
fn a_token_list_splits_on_ascii_white_space() {
    // The title and the text of an option: "strip and collapse ASCII whitespace".
    let mut h = harness(
        "<title> a&#xA0;b \n\t c&#x3000;</title>\
         <select><option id=o>&#xA0; a \t\n b &#x3000;</option></select>\
         <p id=p class='a&#xA0;b c'></p>\
         <input id=e1 type=email multiple value='a@b.test, c@d.test'>\
         <input id=e2 type=email multiple value='a@b.test,&#xA0;c@d.test'>",
    );
    assert_eq!(h.page.title(), "a\u{A0}b c\u{3000}");
    assert_eq!(eval(&mut h, "return document.getElementById('o').text"), "\"\u{A0} a b \u{3000}\"");
    assert_eq!(
        eval(&mut h, "return [...document.getElementById('p').classList, document.getElementsByClassName('a').length, document.querySelectorAll('.c').length]"),
        "[\"a\u{A0}b\",\"c\",0,1]"
    );
    // "Split on commas" strips ASCII white space only: `\u{A0}c@d.test` is not a valid email address.
    assert_eq!(eval(&mut h, "return ['e1', 'e2'].map((id) => document.getElementById(id).validity.typeMismatch)"), "[false,true]");
}

#[test]
fn a_number_in_an_attribute_skips_only_ascii_white_space() {
    // The rules for parsing integers skip ASCII white space. `&#xA0;0` is not an integer, so the first element is
    // not focusable.
    let mut h = harness(&format!(
        "{PLAIN}<div id=x tabindex='&#xA0;0'>x</div><div id=y tabindex=' 0 '>y</div>\
         <input id=i maxlength='&#x3000;2'><input id=j maxlength='&#x0A;2 '>\
         <iframe id=f1 width=' 120 '></iframe><iframe id=f2 width='&#xA0;120'></iframe><iframe id=f3 width=120></iframe><iframe id=f4></iframe>"
    ));
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("y")));
    for id in ["i", "j"] {
        eval(&mut h, &format!("document.getElementById('{id}').focus()"));
        h.text("abcd");
    }
    assert_eq!(h.value("i"), "abcd");
    assert_eq!(h.value("j"), "ab");
    assert_eq!(eval(&mut h, "return ['f1', 'f2', 'f3', 'f4'].map((id) => document.getElementById(id).offsetWidth)"), "[124,304,124,304]");
}

#[test]
fn a_header_value_loses_only_http_white_space() {
    let mut h = harness("<!doctype html><body></body>");
    h.net.take_requests();
    // "Parse a MIME type": the name of a parameter starts after the HTTP whitespace. `\u{A0}boundary` is another
    // parameter, so the type has no boundary.
    let body = "'--X\\r\\nContent-Disposition: form-data; name=\"a\"\\r\\n\\r\\n1\\r\\n--X--\\r\\n'";
    let form = |ty: &str| format!("const f = await new Response({body}, {{ headers: {{ 'Content-Type': '{ty}' }} }}).formData(); return f.get('a');");
    assert_eq!(run(&mut h, &form("multipart/form-data; boundary=X\\t")), r#""1""#);
    assert_eq!(run(&mut h, &form("multipart/form-data;\\t boundary=X ;q=1")), r#""1""#);
    assert_eq!(run(&mut h, &form("multipart/form-data;\\u00A0boundary=X")), "ERROR TypeError");

    // "Get, decode, and split" removes the HTTP tab or space around each name of `Access-Control-Expose-Headers`.
    let other = "http://api.test/data";
    h.net.respond(
        "GET",
        other,
        ScriptedResponse::new(200, "text/plain", b"1")
            .header("Access-Control-Allow-Origin", "*")
            .header("X-A", "1")
            .header("X-B", "2")
            .header("X-C", "3")
            .header("Access-Control-Expose-Headers", "X-A,\u{A0}X-B, \tX-C"),
    );
    assert_eq!(run(&mut h, &format!("const r = await fetch('{other}'); return ['x-a', 'x-b', 'x-c'].map((n) => r.headers.get(n));")), r#"["1",null,"3"]"#);
}

#[test]
fn a_url_loses_only_c0_control_or_space() {
    // The URL parser removes the C0 control or space at the ends. It percent-encodes U+00A0.
    for (href, expected) in [(" next&#x0C;", "/next"), ("&#xA0;next", "/%C2%A0next")] {
        let mut h = empty();
        h.net.respond("GET", &url("/"), ScriptedResponse::html(&format!("{PLAIN}<a id=a href='{href}'>link</a>")));
        h.net.respond("GET", &url(expected), ScriptedResponse::html("<title>Next</title>"));
        h.page.navigate(&url("/"));
        h.settle();
        h.click_id("a");
        assert_eq!(h.page.url(), url(expected), "{href}");
    }
}

#[test]
fn css_text_loses_only_css_white_space() {
    let mut h = harness("<!doctype html><p id=p></p>");
    // A declaration of a `style` attribute and of `setProperty`: U+00A0 and U+3000 are not white space in CSS, so
    // the values do not parse.
    assert_eq!(
        eval(
            &mut h,
            "const s = document.getElementById('p').style, out = [];
             s.cssText = 'width:\\u00A010px'; out.push(s.width);
             s.cssText = 'width:\\f10px\\t'; out.push(s.width);
             s.setProperty('height', '\\u3000 10px'); out.push(s.height);
             s.setProperty('height', ' 10px\\n'); out.push(s.height);
             return out;"
        ),
        r#"["","10px","","10px"]"#
    );
    // `CSS.supports(property, value)`: the property is not stripped; the value is CSS.
    assert_eq!(eval(&mut h, "return [CSS.supports('width', '\\t1px '), CSS.supports('width', '\\u00A01px'), CSS.supports(' width', '1px')]"), "[true,false,false]");
    // A `DOMMatrix` from a transform list of CSS, and `rootMargin`.
    assert_eq!(
        eval(
            &mut h,
            "const error = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
             const m = new DOMMatrix('\\ttranslate(1px,\\n2px) scale( 2 )\\f');
             return [m.e, m.f, m.a,
               error(() => new DOMMatrix('\\u00A0translate(1px, 2px)')), error(() => new DOMMatrix('scale(\\u00A02)')),
               error(() => new IntersectionObserver(() => {}, { rootMargin: ' 10px\\n' })),
               error(() => new IntersectionObserver(() => {}, { rootMargin: '\\u3000 10px' }))];"
        ),
        r#"[1,2,2,"SyntaxError","SyntaxError","none","SyntaxError"]"#
    );
}
