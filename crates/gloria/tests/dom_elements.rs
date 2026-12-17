//! The interfaces of the HTML elements (HTML Standard, sections 4 and 16): the interface of each tag, the reflected
//! attributes, the members of `output`, `meter`, `progress`, `object`, and the other elements, and the `form`
//! getters.

mod common;

use common::{harness, Harness, PLAIN};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn each_tag_has_the_interface_of_the_standard() {
    let mut h = harness("<!doctype html><body>");
    let pairs = [
        ("blockquote", "HTMLQuoteElement"), ("q", "HTMLQuoteElement"), ("caption", "HTMLTableCaptionElement"), ("col", "HTMLTableColElement"),
        ("colgroup", "HTMLTableColElement"), ("data", "HTMLDataElement"), ("datalist", "HTMLDataListElement"), ("del", "HTMLModElement"),
        ("ins", "HTMLModElement"), ("dir", "HTMLDirectoryElement"), ("dl", "HTMLDListElement"), ("embed", "HTMLEmbedElement"),
        ("font", "HTMLFontElement"), ("frameset", "HTMLFrameSetElement"), ("legend", "HTMLLegendElement"), ("listing", "HTMLPreElement"),
        ("xmp", "HTMLPreElement"), ("map", "HTMLMapElement"), ("menu", "HTMLMenuElement"), ("meter", "HTMLMeterElement"),
        ("object", "HTMLObjectElement"), ("output", "HTMLOutputElement"), ("param", "HTMLParamElement"), ("picture", "HTMLPictureElement"),
        ("progress", "HTMLProgressElement"), ("source", "HTMLSourceElement"), ("time", "HTMLTimeElement"), ("track", "HTMLTrackElement"),
        ("center", "HTMLElement"), ("acronym", "HTMLElement"), ("noembed", "HTMLElement"), ("plaintext", "HTMLElement"), ("rtc", "HTMLElement"),
        ("dt", "HTMLElement"), ("marquee", "HTMLUnknownElement"), ("blink", "HTMLUnknownElement"),
    ];
    for (tag, name) in pairs {
        let code = format!(
            "const e = document.createElement('{tag}'); return [e instanceof {name}, Object.getPrototypeOf(e) === {name}.prototype, \
             Object.getPrototypeOf({name}.prototype) === HTMLElement.prototype || '{name}' === 'HTMLElement', e.constructor.name]"
        );
        assert_eq!(eval(&mut h, &code), format!(r#"[true,true,true,"{name}"]"#), "{tag}");
    }
    // The two media elements have an interface between them and `HTMLElement`.
    let code = "return ['audio', 'video'].map((t) => { const out = []; for (let p = document.createElement(t); (p = Object.getPrototypeOf(p)) !== HTMLElement.prototype;) out.push(p.constructor.name); return out.join(); })";
    assert_eq!(eval(&mut h, code), r#"["HTMLAudioElement,HTMLMediaElement","HTMLVideoElement,HTMLMediaElement"]"#);
    // The parser gives the same interfaces.
    let mut h = harness("<!doctype html><body><output id=o></output><meter id=m></meter><table><caption id=c></caption><colgroup id=g></colgroup></table>");
    assert_eq!(
        eval(&mut h, "return ['o', 'm', 'c', 'g'].map((id) => document.getElementById(id).constructor.name)"),
        r#"["HTMLOutputElement","HTMLMeterElement","HTMLTableCaptionElement","HTMLTableColElement"]"#
    );
}

#[test]
fn the_reflected_attributes_read_and_write_the_content_attributes() {
    let mut h = harness("<!doctype html><body>");
    let code = "const out = [];
        const q = document.createElement('q'); q.cite = 'c'; out.push(q.cite, q.getAttribute('cite'));
        const del = document.createElement('del'); del.dateTime = '2026-12-14'; out.push(del.getAttribute('datetime'), del.cite);
        const t = document.createElement('time'); t.setAttribute('datetime', 'x'); out.push(t.dateTime);
        const d = document.createElement('data'); d.value = 'v'; out.push(d.getAttribute('value'));
        const col = document.createElement('col'); out.push(col.span);
        for (const v of ['0', '5', '2000', 'x', '-3', ' 7z']) { col.setAttribute('span', v); out.push(col.span); }
        col.span = 3; out.push(col.getAttribute('span')); col.span = -1; out.push(col.getAttribute('span'));
        col.vAlign = 'top'; col.ch = '.'; out.push(col.getAttribute('valign'), col.getAttribute('char'));
        const tr = document.createElement('track'); out.push(tr.kind); tr.setAttribute('kind', 'CAPTIONS'); out.push(tr.kind);
        tr.setAttribute('kind', 'other'); out.push(tr.kind, tr.readyState, HTMLTrackElement.LOADED, tr.ERROR, 'track' in tr);
        tr.default = true; out.push(tr.getAttribute('default'));
        const s = document.createElement('source'); out.push(s.width); s.setAttribute('width', '3000000000'); out.push(s.width);
        s.width = 12; out.push(s.getAttribute('width')); s.srcset = 'a.png 2x'; s.media = '(min-width: 1px)'; out.push(s.getAttribute('srcset'), s.media);
        const p = document.createElement('param'); p.valueType = 'ref'; out.push(p.getAttribute('valuetype'));
        const f = document.createElement('font'); f.color = null; out.push(f.getAttribute('color'));
        const dl = document.createElement('dl'); dl.compact = true; out.push(dl.hasAttribute('compact'));
        const m = document.createElement('map'); m.name = 'n'; out.push(m.getAttribute('name'));
        const fs = document.createElement('frameset'); fs.cols = '1,2'; out.push(fs.getAttribute('cols'));
        return out";
    assert_eq!(
        eval(&mut h, code),
        r#"["http://portal.test/c","c","2026-12-14","","x","v",1,1,5,1000,1,1,7,"3","1","top",".","subtitles","captions","metadata",0,2,3,true,"",0,0,"12","a.png 2x","(min-width: 1px)","ref","",true,"n","1,2"]"#
    );
    let code = "const o = document.createElement('object');
        o.data = '/movie'; o.type = 't'; o.name = 'n'; o.useMap = '#m'; o.width = '10'; o.height = '20'; o.codeBase = 'b'; o.border = null;
        o.setAttribute('hspace', 'x');
        const e = document.createElement('embed'); e.src = 'e.svg'; e.width = '5';
        return [o.data, o.getAttribute('type'), o.name, o.useMap, o.width, o.height, o.getAttribute('codebase'), o.getAttribute('border'), o.hspace,
          o.contentDocument, o.contentWindow, o.getSVGDocument(), e.src, e.width, e.getSVGDocument()]";
    assert_eq!(
        eval(&mut h, code),
        r##"["http://portal.test/movie","t","n","#m","10","20","b","",0,null,null,null,"http://portal.test/e.svg","5",null]"##
    );
}

/// HTML, 4.10.14: the minimum, the maximum, the actual value, the low and the high boundaries, and the optimum
/// point keep their order.
#[test]
fn a_meter_clamps_its_values() {
    let mut h = harness("<!doctype html><body>");
    let read = "const v = (m) => [m.value, m.min, m.max, m.low, m.high, m.optimum];
        const make = (attrs) => { const m = document.createElement('meter'); for (const k in attrs) m.setAttribute(k, attrs[k]); return v(m); };";
    let cases = [
        ("{}", "[0,0,1,0,1,0.5]"),
        ("{ value: '0.25' }", "[0.25,0,1,0,1,0.5]"),
        ("{ value: '5' }", "[1,0,1,0,1,0.5]"),
        ("{ value: '-5' }", "[0,0,1,0,1,0.5]"),
        ("{ min: '10', max: '5', value: '7' }", "[10,10,10,10,10,10]"),
        ("{ min: '0', max: '100', low: '-5', high: '200', optimum: '150' }", "[0,0,100,0,100,100]"),
        ("{ min: '0', max: '100', low: '60', high: '40' }", "[0,0,100,60,60,50]"),
        ("{ min: '0', max: '100', low: '20', high: '80' }", "[0,0,100,20,80,50]"),
        ("{ value: ' 0.5e1x', max: '10' }", "[5,0,10,0,10,5]"),
        ("{ value: 'abc', min: '.5', max: '+2' }", "[0.5,0.5,2,0.5,2,1.25]"),
        ("{ value: '1.', max: '1e400' }", "[1,0,1,0,1,0.5]"),
        ("{ value: '-0' }", "[0,0,1,0,1,0.5]"),
    ];
    for (attrs, want) in cases {
        assert_eq!(eval(&mut h, &format!("{read} return make({attrs})")), want, "{attrs}");
    }
    let code = "const m = document.createElement('meter'); m.value = 0.5; m.max = 3; m.low = 1e21;
        const out = [m.getAttribute('value'), m.getAttribute('max'), m.getAttribute('low'), m.low];
        for (const bad of [NaN, Infinity]) { try { m.min = bad; out.push('ok'); } catch (e) { out.push(e.name); } }
        try { HTMLMeterElement.prototype.value; out.push('ok'); } catch (e) { out.push(e.name); }
        try { Object.getOwnPropertyDescriptor(HTMLMeterElement.prototype, 'value').get.call(document.createElement('progress')); out.push('ok'); } catch (e) { out.push(e.name); }
        return out";
    assert_eq!(eval(&mut h, code), r#"["0.5","3","1e+21",3,"TypeError","TypeError","TypeError","TypeError"]"#);
}

/// HTML, 4.10.13: a progress bar without a `value` attribute is indeterminate.
#[test]
fn a_progress_bar_has_a_value_a_maximum_and_a_position() {
    let mut h = harness("<!doctype html><body>");
    let read = "const make = (attrs) => { const p = document.createElement('progress'); for (const k in attrs) p.setAttribute(k, attrs[k]); return [p.value, p.max, p.position]; };";
    let cases = [
        ("{}", "[0,1,-1]"),
        ("{ max: '4' }", "[0,4,-1]"),
        ("{ value: '0.25' }", "[0.25,1,0.25]"),
        ("{ value: '3', max: '4' }", "[3,4,0.75]"),
        ("{ value: '9', max: '4' }", "[4,4,1]"),
        ("{ value: '-1', max: '4' }", "[0,4,0]"),
        ("{ value: 'x', max: '0' }", "[0,1,0]"),
        ("{ value: '2', max: '-3' }", "[1,1,1]"),
    ];
    for (attrs, want) in cases {
        assert_eq!(eval(&mut h, &format!("{read} return make({attrs})")), want, "{attrs}");
    }
    let code = "const p = document.createElement('progress'); p.value = 2; p.max = 8; const out = [p.getAttribute('value'), p.getAttribute('max'), p.position];
        p.max = 0; p.max = -1; out.push(p.getAttribute('max'));
        try { p.value = Infinity; } catch (e) { out.push(e.name); }
        return out";
    assert_eq!(eval(&mut h, code), r#"["2","8",0.25,"8","TypeError"]"#);
}

/// HTML, 4.10.12: the value of an `output` element is its text; the default value is the text until a script
/// sets the value. A reset puts the default value back.
#[test]
fn an_output_element_keeps_its_default_value() {
    let mut h = harness(&format!("{PLAIN}<form id=f><output id=o name=r for='a b'>start</output><input id=a><input type=reset id=rb></form>"));
    let code = "const o = document.getElementById('o'); const out = [o.type, o.name, o.value, o.defaultValue, o.htmlFor.length, o.htmlFor.contains('b'),
          o.htmlFor === o.htmlFor, o.form.id, o.willValidate, o.validity.valid, o.validationMessage, o.checkValidity(), o.reportValidity()];
        o.htmlFor = 'x'; out.push(o.getAttribute('for'), o.htmlFor.value);
        o.defaultValue = 'dv'; out.push(o.textContent, o.value, o.defaultValue);
        o.value = 'now'; out.push(o.textContent, o.defaultValue);
        o.defaultValue = 'later'; out.push(o.textContent, o.defaultValue);
        o.setCustomValidity('bad'); out.push(o.validity.valid, o.validity.customError, o.validationMessage, o.checkValidity());
        document.getElementById('f').reset(); out.push(o.textContent, o.defaultValue, o.value);
        o.value = 'again'; return out";
    assert_eq!(
        eval(&mut h, code),
        r#"["output","r","start","start",2,true,true,"f",false,true,"",true,true,"x","x","dv","dv","dv","now","dv","now","later",false,true,"",true,"later","later","later"]"#
    );
    // The reset button resets the element too.
    h.click_id("rb");
    assert_eq!(eval(&mut h, "const o = document.getElementById('o'); return [o.textContent, o.defaultValue]"), r#"["later","later"]"#);
    // The element is a listed element of its form.
    assert_eq!(eval(&mut h, "return document.getElementById('f').elements[0].id"), r#""o""#);
}

/// HTML: `label.form` is the form owner of the labeled control, `option.form` is the form owner of the `select`
/// element, and `legend.form` is the form owner of the parent `fieldset` element.
#[test]
fn the_form_getters_follow_the_standard() {
    let mut h = harness(
        "<!doctype html><body><form id=f>
          <label id=l1>A <input id=i></label><label id=l2 for=m>M</label><meter id=m></meter><label id=l3>none</label>
          <label id=l4 for=x>X</label><label id=l5 for=o>O</label>
          <select id=s><option id=o1>a</option><optgroup><option id=o2>b</option></optgroup></select>
          <datalist id=dl><option id=o3>c</option></datalist>
          <fieldset id=fs><legend id=lg>L</legend><div><legend id=lg2>inner</legend></div><input id=fi><object id=ob></object><output id=op></output>
            <input type=image id=im></fieldset>
          <object id=o></object>
        </form>
        <label id=l6 for=i>outside</label><input id=x form=f><option id=o4>loose</option><legend id=lg3>loose</legend>
        <select form=f id=s2><option id=o5>x</option></select>",
    );
    let code = "const g = (id) => document.getElementById(id); const f = (id) => { const v = g(id).form; return v === null ? null : v.id; };
        return [f('l1'), f('l2'), f('l3'), f('l4'), f('l5'), f('l6'), f('o1'), f('o2'), f('o3'), f('o4'), f('o5'), f('lg'), f('lg2'), f('lg3'), f('fs'), f('ob'), f('op'), f('o')]";
    assert_eq!(
        eval(&mut h, code),
        r#"["f",null,null,"f",null,"f","f","f",null,null,"f","f",null,null,"f","f","f","f"]"#
    );
    // `fieldset.elements` has the listed elements below the fieldset (with the image button), and it is the same object.
    let code = "const fs = document.getElementById('fs'); const e = fs.elements;
        const before = [...e].map((n) => n.id).join(); fs.append(document.createElement('textarea'));
        return [before, e.length, e === fs.elements, e instanceof HTMLCollection, fs.type, fs.willValidate, fs.checkValidity()]";
    assert_eq!(eval(&mut h, code), r#"["fi,ob,op,im",5,true,true,"fieldset",false,true]"#);
    // The labels of the labelable elements.
    let code = "const g = (id) => document.getElementById(id); g('l3').append(document.createElement('progress'));
        return [g('m').labels.length, g('m').labels[0].id, g('op').labels.length, g('l3').querySelector('progress').labels[0].id, g('l2').form]";
    assert_eq!(eval(&mut h, code), r#"[1,"l2",0,"l3",null]"#);
}

#[test]
fn a_datalist_and_a_map_have_their_collections() {
    let mut h = harness("<!doctype html><body><datalist id=d><option>a</option><p><option>b</option></p></datalist><map id=m name=n><area id=a1><p><area id=a2></p></map>");
    let code = "const d = document.getElementById('d'), m = document.getElementById('m'); const o = d.options, a = m.areas;
        const before = [o.length, a.length]; d.append(document.createElement('option')); m.append(document.createElement('area'));
        return [...before, o.length, a.length, o === d.options, a === m.areas, a[1].id, o instanceof HTMLCollection]";
    assert_eq!(eval(&mut h, code), r#"[2,2,3,3,true,true,"a2",true]"#);
}

/// The members check the interface of `this`.
#[test]
fn a_member_of_another_element_is_a_type_error() {
    let mut h = harness("<!doctype html><body>");
    let code = "const out = [];
        const tries = [[HTMLOutputElement, 'value'], [HTMLOutputElement, 'htmlFor'], [HTMLProgressElement, 'position'], [HTMLDataListElement, 'options'],
          [HTMLMapElement, 'areas'], [HTMLFieldSetElement, 'elements'], [HTMLObjectElement, 'contentDocument'], [HTMLTrackElement, 'readyState']];
        for (const [C, name] of tries) {
          try { Object.getOwnPropertyDescriptor(C.prototype, name).get.call(document.body); out.push('ok'); } catch (e) { out.push(e.name); }
        }
        return out";
    assert_eq!(eval(&mut h, code), r#"["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError"]"#);
}
