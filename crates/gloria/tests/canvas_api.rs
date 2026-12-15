//! The 2D context of a canvas: the objects, the drawing state, and the attributes. The pixels are in
//! `canvas_draw.rs`.

mod common;

use common::{harness, Harness, PLAIN};

const PAGE: &str = "<canvas id=c width=40 height=20></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d');</script>";

fn page() -> Harness {
    harness(&format!("{PLAIN}{PAGE}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn get_context_gives_one_2d_context_and_no_other_context() {
    let mut h = page();
    assert_eq!(
        eval(&mut h, "return [c.getContext('2d') === x, x instanceof CanvasRenderingContext2D, String(x), x.canvas === c, c instanceof HTMLCanvasElement]"),
        r#"[true,true,"[object CanvasRenderingContext2D]",true,true]"#
    );
    assert_eq!(eval(&mut h, "return ['webgl', 'webgl2', 'experimental-webgl', 'bitmaprenderer', 'webgpu', '2D', ''].map((t) => c.getContext(t))"), "[null,null,null,null,null,null,null]");
    // A context type does not change the context that the canvas has.
    assert_eq!(eval(&mut h, "c.getContext('webgl'); return c.getContext('2d') === x"), "true");
    assert_eq!(eval(&mut h, "try { c.getContext() } catch (e) { return e.name }"), r#""TypeError""#);
    // The classes of the context are not constructors.
    assert_eq!(
        eval(&mut h, "return ['CanvasRenderingContext2D', 'CanvasGradient', 'CanvasPattern', 'TextMetrics'].map((n) => { try { new globalThis[n](); return 'made' } catch (e) { return e.name } })"),
        r#"["TypeError","TypeError","TypeError","TypeError"]"#
    );
    // A method with another `this` throws.
    assert_eq!(eval(&mut h, "try { x.fillRect.call({}, 0, 0, 1, 1) } catch (e) { return e.name }"), r#""TypeError""#);
    assert_eq!(eval(&mut h, "try { c.getContext.call(document.body, '2d') } catch (e) { return e.name }"), r#""TypeError""#);
}

#[test]
fn the_context_attributes_tell_the_alpha() {
    let mut h = page();
    assert_eq!(eval(&mut h, "return x.getContextAttributes()"), r#"{"alpha":true,"colorSpace":"srgb","desynchronized":false,"willReadFrequently":false}"#);
    assert_eq!(
        eval(&mut h, "const d = document.createElement('canvas'); const y = d.getContext('2d', { alpha: false }); return [y.getContextAttributes().alpha, Array.from(y.getImageData(0, 0, 1, 1).data), d.getContext('2d', { alpha: true }) === y]"),
        "[false,[0,0,0,255],true]"
    );
}

#[test]
fn the_defaults_of_the_state() {
    let mut h = page();
    assert_eq!(
        eval(
            &mut h,
            "return [x.globalAlpha, x.globalCompositeOperation, x.fillStyle, x.strokeStyle, x.lineWidth, x.lineCap, x.lineJoin, x.miterLimit, x.lineDashOffset, x.getLineDash(), x.shadowBlur, x.shadowColor, x.shadowOffsetX, x.shadowOffsetY, x.font, x.textAlign, x.textBaseline, x.direction, x.imageSmoothingEnabled, x.imageSmoothingQuality, x.filter, x.letterSpacing, x.wordSpacing, x.isContextLost()]"
        ),
        r##"[1,"source-over","#000000","#000000",1,"butt","miter",10,0,[],0,"rgba(0, 0, 0, 0)",0,0,"10px sans-serif","start","alphabetic","inherit",true,"low","none","0px","0px",false]"##
    );
}

#[test]
fn a_value_that_is_not_valid_changes_nothing() {
    let mut h = page();
    let cases = [
        ("globalAlpha", "[-0.1, 1.1, NaN, Infinity, 'x']", "0.5", "0.5"),
        ("lineWidth", "[0, -1, NaN, Infinity]", "3", "3"),
        ("miterLimit", "[0, -1, NaN, Infinity]", "3", "3"),
        ("shadowBlur", "[-1, NaN, Infinity]", "3", "3"),
        ("shadowOffsetX", "[NaN, Infinity]", "3", "3"),
        ("lineDashOffset", "[NaN, -Infinity]", "3", "3"),
        ("lineCap", "['flat', 'ROUND', '']", "'round'", r#""round""#),
        ("lineJoin", "['flat', 'Bevel', '']", "'bevel'", r#""bevel""#),
        ("textAlign", "['middle', 'justify']", "'center'", r#""center""#),
        ("textBaseline", "['center', 'baseline']", "'middle'", r#""middle""#),
        ("direction", "['up']", "'rtl'", r#""rtl""#),
        ("globalCompositeOperation", "['over', 'SOURCE-IN', 'plus-darker', '']", "'xor'", r#""xor""#),
        ("imageSmoothingQuality", "['best']", "'high'", r#""high""#),
        ("fillStyle", "['notacolor', '#12', 'rgb(1,2)', {}, null, undefined]", "'#123456'", r##""#123456""##),
        ("strokeStyle", "['notacolor', 7]", "'#123456'", r##""#123456""##),
        ("shadowColor", "['notacolor']", "'#123456'", r##""#123456""##),
        ("font", "['', '20px', 'bold', 'inherit', '10px inherit', 'italic 10px']", "'20px serif'", r#""20px serif""#),
        ("letterSpacing", "['2', 'wide', '10%']", "'3px'", r#""3px""#),
        ("filter", "['x', 'blur(-1px)', 'blur(2px) y', 'blur(1px'.padEnd(5000, ' ') + ')']", "'blur(2px)  grayscale(50%)'", r#""blur(2px)  grayscale(50%)""#),
    ];
    for (name, bad, good, text) in cases {
        let got = eval(&mut h, &format!("x.{name} = {good}; for (const v of {bad}) x.{name} = v; return x.{name}"));
        assert_eq!(got, text, "{name}");
    }
    // A value that does not parse is not a warning.
    let warnings: Vec<String> = h.page.take_log().into_iter().map(|m| m.text).filter(|t| t.contains("filter")).collect();
    assert_eq!(warnings.len(), 0, "{warnings:?}");
}

#[test]
fn a_color_has_the_serialization_of_the_standard() {
    let mut h = page();
    let cases = [
        ("red", "#ff0000"),
        ("#FFF", "#ffffff"),
        ("rgb(1, 2, 3)", "#010203"),
        ("rgba(1, 2, 3, 0.5)", "rgba(1, 2, 3, 0.5)"),
        ("rgba(255, 0, 0, 0)", "rgba(255, 0, 0, 0)"),
        ("hsl(120, 100%, 50%)", "#00ff00"),
        ("transparent", "rgba(0, 0, 0, 0)"),
        ("#11223344", "rgba(17, 34, 51, 0.267)"),
        ("  BLUE ", "#0000ff"),
    ];
    for (input, output) in cases {
        assert_eq!(eval(&mut h, &format!("x.fillStyle = '{input}'; return x.fillStyle")), format!("\"{output}\""), "{input}");
    }
    // `currentColor` is the color of the canvas element.
    assert_eq!(eval(&mut h, "c.style.color = 'rgb(0, 128, 0)'; x.fillStyle = 'currentColor'; return x.fillStyle"), r##""#008000""##);
    // A gradient and a pattern are the same objects.
    assert_eq!(
        eval(&mut h, "const g = x.createLinearGradient(0, 0, 1, 1), p = x.createPattern(c, 'repeat'); x.fillStyle = g; x.strokeStyle = p; return [x.fillStyle === g, x.strokeStyle === p, String(g), String(p)]"),
        r#"[true,true,"[object CanvasGradient]","[object CanvasPattern]"]"#
    );
}

#[test]
fn save_and_restore_keep_the_state() {
    let mut h = page();
    let set = "x.globalAlpha = 0.25; x.globalCompositeOperation = 'copy'; x.fillStyle = '#010203'; x.strokeStyle = '#040506'; x.lineWidth = 7; x.lineCap = 'square'; x.lineJoin = 'round'; x.miterLimit = 2; x.setLineDash([1, 2]); x.lineDashOffset = 3; x.shadowBlur = 4; x.shadowColor = '#070809'; x.shadowOffsetX = 5; x.shadowOffsetY = 6; x.font = 'italic 12px serif'; x.textAlign = 'right'; x.textBaseline = 'top'; x.direction = 'rtl'; x.imageSmoothingEnabled = false; x.imageSmoothingQuality = 'medium'; x.letterSpacing = '2px'; x.wordSpacing = '3px'; x.translate(5, 6);";
    let read = "[x.globalAlpha, x.globalCompositeOperation, x.fillStyle, x.strokeStyle, x.lineWidth, x.lineCap, x.lineJoin, x.miterLimit, x.getLineDash(), x.lineDashOffset, x.shadowBlur, x.shadowColor, x.shadowOffsetX, x.shadowOffsetY, x.font, x.textAlign, x.textBaseline, x.direction, x.imageSmoothingEnabled, x.imageSmoothingQuality, x.letterSpacing, x.wordSpacing, x.getTransform().e]";
    let defaults = eval(&mut h, &format!("return {read}"));
    let changed = r##"[0.25,"copy","#010203","#040506",7,"square","round",2,[1,2],3,4,"#070809",5,6,"italic 12px serif","right","top","rtl",false,"medium","2px","3px",5]"##;
    assert_eq!(eval(&mut h, &format!("x.save(); {set} return {read}")), changed);
    assert_eq!(eval(&mut h, &format!("x.save(); x.reset(); x.restore(); return {read}")), defaults, "reset() clears the stack");
    assert_eq!(eval(&mut h, &format!("x.save(); {set} x.save(); x.globalAlpha = 1; x.restore(); return {read}")), changed);
    assert_eq!(eval(&mut h, &format!("x.restore(); return {read}")), defaults);
    // A restore without a save does nothing.
    assert_eq!(eval(&mut h, &format!("x.restore(); x.restore(); return {read}")), defaults);
    // The current default path is not a part of the state.
    assert_eq!(eval(&mut h, "x.save(); x.rect(0, 0, 10, 10); x.restore(); return x.isPointInPath(5, 5)"), "true");
}

#[test]
fn the_transform_functions_multiply_the_matrix() {
    let mut h = page();
    let m = "(() => { const t = x.getTransform(); return [t.a, t.b, t.c, t.d, t.e, t.f].map((v) => Math.round(v * 1000) / 1000) })()";
    assert_eq!(eval(&mut h, &format!("x.translate(10, 20); x.scale(2, 3); return {m}")), "[2,0,0,3,10,20]");
    assert_eq!(eval(&mut h, &format!("x.transform(1, 0, 0, 1, 1, 1); return {m}")), "[2,0,0,3,12,23]");
    assert_eq!(eval(&mut h, &format!("x.resetTransform(); x.rotate(Math.PI / 2); return {m}")), "[0,1,-1,0,0,0]");
    assert_eq!(eval(&mut h, &format!("x.setTransform(1, 2, 3, 4, 5, 6); return {m}")), "[1,2,3,4,5,6]");
    assert_eq!(eval(&mut h, &format!("x.setTransform({{ a: 2, d: 2, e: 7 }}); return {m}")), "[2,0,0,2,7,0]");
    assert_eq!(eval(&mut h, &format!("x.setTransform(new DOMMatrix().translate(3, 4).scale(2)); return {m}")), "[2,0,0,2,3,4]");
    assert_eq!(eval(&mut h, &format!("x.setTransform(); return {m}")), "[1,0,0,1,0,0]");
    // An argument that is not finite changes nothing.
    assert_eq!(eval(&mut h, &format!("x.setTransform(2, 0, 0, 2, 1, 1); x.scale(NaN, 1); x.translate(Infinity, 0); x.rotate(NaN); x.transform(1, 0, 0, 1, NaN, 0); x.setTransform(1, 0, 0, 1, 0, Infinity); return {m}")), "[2,0,0,2,1,1]");
    assert_eq!(eval(&mut h, "try { x.setTransform({ a: 1, m11: 2 }) } catch (e) { return e.name }"), r#""TypeError""#);
    assert_eq!(eval(&mut h, "try { x.setTransform({ m13: 2 }) } catch (e) { return e.name }"), r#""TypeError""#);
    assert_eq!(eval(&mut h, "const t = x.getTransform(); return [t instanceof DOMMatrix, t !== x.getTransform(), t.is2D]"), "[true,true,true]");
}

#[test]
fn a_matrix_and_a_point() {
    let mut h = page();
    assert_eq!(eval(&mut h, "const m = new DOMMatrix([1, 2, 3, 4, 5, 6]); return [m.a, m.b, m.c, m.d, m.e, m.f, m.m11, m.m12, m.m21, m.m22, m.m41, m.m42, m.is2D, m.isIdentity, String(m)]"), r#"[1,2,3,4,5,6,1,2,3,4,5,6,true,false,"matrix(1, 2, 3, 4, 5, 6)"]"#);
    assert_eq!(eval(&mut h, "const m = new DOMMatrix(); return [m.isIdentity, m.is2D, String(m), new DOMMatrix('translate(10px, 20px) scale(2)').toString(), new DOMMatrix('none').isIdentity]"), r#"[true,true,"matrix(1, 0, 0, 1, 0, 0)","matrix(2, 0, 0, 2, 10, 20)",true]"#);
    assert_eq!(eval(&mut h, "const m = new DOMMatrix().translate(10, 20).scale(2, 3); const p = m.transformPoint({ x: 1, y: 1 }); const i = m.inverse().transformPoint(p); return [p.x, p.y, p.z, p.w, i.x, i.y, p instanceof DOMPoint]"), "[12,23,0,1,1,1,true]");
    assert_eq!(eval(&mut h, "const m = new DOMMatrix().rotate(90); const p = m.transformPoint(new DOMPoint(1, 0)); return [Math.round(p.x * 1e6), Math.round(p.y * 1e6), m.is2D]"), "[0,1000000,true]");
    assert_eq!(eval(&mut h, "const a = new DOMMatrix([2, 0, 0, 2, 0, 0]), b = new DOMMatrix([1, 0, 0, 1, 5, 5]); const r = a.multiply(b); a.multiplySelf(b).preMultiplySelf(new DOMMatrix([1, 0, 0, 1, 1, 0])); return [r.e, r.f, a.e, a.f, r instanceof DOMMatrix]"), "[10,10,11,10,true]");
    assert_eq!(eval(&mut h, "const m = new DOMMatrix().rotateAxisAngle(1, 0, 0, 90); const p = m.transformPoint({ y: 1 }); return [m.is2D, Math.round(p.y * 1e6), Math.round(p.z * 1e6), String(m).startsWith('matrix3d(')]"), "[false,0,1000000,true]");
    assert_eq!(eval(&mut h, "const m = new DOMMatrix([0, 0, 0, 0, 0, 0]).invertSelf(); return [Number.isNaN(m.a), m.is2D]"), "[true,false]");
    assert_eq!(eval(&mut h, "const m = new DOMMatrixReadOnly([1, 0, 0, 1, 0, 0]); return [m instanceof DOMMatrixReadOnly, m instanceof DOMMatrix, m.flipX().a, m.skewX(45).c.toFixed(3), DOMMatrix.fromMatrix({ e: 3 }).e, m.toFloat32Array().length, JSON.stringify(m.toJSON()).length > 50]"), r#"[true,false,-1,"1.000",3,16,true]"#);
    assert_eq!(eval(&mut h, "try { new DOMMatrix([1, 2, 3]) } catch (e) { return e.name }"), r#""TypeError""#);
    assert_eq!(eval(&mut h, "try { new DOMMatrix('rotate(1)') } catch (e) { return e.name }"), r#""SyntaxError""#);
    assert_eq!(eval(&mut h, "const p = new DOMPoint(1, 2, 3, 4); p.x = 9; const q = DOMPointReadOnly.fromPoint({ y: 5 }); return [p.x, p.y, p.z, p.w, q.x, q.y, q.w, JSON.stringify(p), new DOMPoint(1, 1).matrixTransform(new DOMMatrix([2, 0, 0, 2, 0, 0])).x]"), r#"[9,2,3,4,0,5,1,"{\"x\":9,\"y\":2,\"z\":3,\"w\":4}",2]"#);
}

#[test]
fn the_dash_list() {
    let mut h = page();
    assert_eq!(eval(&mut h, "x.setLineDash([4, 2]); return x.getLineDash()"), "[4,2]");
    assert_eq!(eval(&mut h, "x.setLineDash([1, 2, 3]); return x.getLineDash()"), "[1,2,3,1,2,3]");
    // A list with a value that is not valid changes nothing.
    assert_eq!(eval(&mut h, "x.setLineDash([5, 5]); x.setLineDash([1, -1]); x.setLineDash([1, NaN]); x.setLineDash([Infinity]); return x.getLineDash()"), "[5,5]");
    assert_eq!(eval(&mut h, "x.setLineDash([]); return [x.getLineDash(), x.getLineDash() !== x.getLineDash()]"), "[[],true]");
    assert_eq!(eval(&mut h, "x.setLineDash(new Set([2, 3])); return x.getLineDash()"), "[2,3]");
    assert_eq!(eval(&mut h, "try { x.setLineDash() } catch (e) { return e.name }"), r#""TypeError""#);
    assert_eq!(eval(&mut h, "try { x.setLineDash(5) } catch (e) { return e.name }"), r#""TypeError""#);
}

#[test]
fn the_font_attribute_takes_a_font_of_css() {
    let mut h = harness(&format!("{PLAIN}<div style='font-size: 30px; font-weight: 700'><canvas id=c></canvas></div><script>var c = document.getElementById('c'), x = c.getContext('2d');</script>"));
    let cases = [
        ("20px serif", "20px serif"),
        ("bold 20px serif", "bold 20px serif"),
        ("italic 600 12.5px Arial, 'Noto Sans', sans-serif", "italic 600 12.5px Arial, \\\"Noto Sans\\\", sans-serif"),
        ("normal normal 16px/30px monospace", "16px monospace"),
        ("oblique 10pt serif", "italic 13.3333px serif"),
        // A relative size uses the font size of the canvas element.
        ("2em serif", "60px serif"),
        ("50% serif", "15px serif"),
        ("larger serif", "36px serif"),
        // `bolder` and `lighter` use the weight of the canvas element.
        ("lighter 10px serif", "10px serif"),
        ("bolder 10px serif", "900 10px serif"),
    ];
    for (input, output) in cases {
        assert_eq!(eval(&mut h, &format!("x.font = \"{input}\"; return x.font")), format!("\"{output}\""), "{input}");
    }
    // A canvas that is not in the document uses the default: 10px.
    assert_eq!(eval(&mut h, "const y = document.createElement('canvas').getContext('2d'); y.font = '2em serif'; return y.font"), r#""20px serif""#);
    // The spacing takes a length. An `em` is the font size of the context.
    assert_eq!(eval(&mut h, "x.font = '20px serif'; x.letterSpacing = '0.5em'; x.wordSpacing = '-2px'; return [x.letterSpacing, x.wordSpacing]"), r#"["10px","-2px"]"#);
}

#[test]
fn the_size_attributes_reset_the_context() {
    let mut h = page();
    assert_eq!(eval(&mut h, "return [c.width, c.height]"), "[40,20]");
    let dirty = "x.fillStyle = '#ff0000'; x.fillRect(0, 0, 40, 20); x.translate(5, 5); x.save(); x.rect(0, 0, 5, 5); x.clip();";
    let read = "[x.fillStyle, x.getTransform().e, Array.from(x.getImageData(0, 0, 1, 1).data), x.isPointInPath(6, 6), c.width, c.height, c.getContext('2d') === x]";
    let fresh = r##"["#000000",0,[0,0,0,0],false,"##;
    assert_eq!(eval(&mut h, &format!("{dirty} c.width = 30; return {read}")), format!("{fresh}30,20,true]"));
    assert_eq!(eval(&mut h, &format!("{dirty} c.height = 10; return {read}")), format!("{fresh}30,10,true]"));
    // The same value resets too. The stack is empty after the reset.
    assert_eq!(eval(&mut h, &format!("{dirty} c.width = c.width; x.fillRect(20, 5, 1, 1); x.restore(); return [...{read}, x.getImageData(20, 5, 1, 1).data[3]]")), format!("{fresh}30,10,true,255]"));
    assert_eq!(eval(&mut h, &format!("{dirty} c.setAttribute('width', '12'); return {read}")), format!("{fresh}12,10,true]"));
    assert_eq!(eval(&mut h, &format!("{dirty} c.removeAttribute('width'); return {read}")), format!("{fresh}300,10,true]"));
    // Values that do not parse give the defaults.
    assert_eq!(eval(&mut h, "c.setAttribute('width', 'abc'); c.setAttribute('height', '-5'); return [c.width, c.height]"), "[300,150]");
    assert_eq!(eval(&mut h, "c.setAttribute('width', ' +7.9px'); c.height = 0; return [c.width, c.height, c.toDataURL()]"), r#"[7,0,"data:,"]"#);
    // Another attribute resets nothing.
    assert_eq!(eval(&mut h, "c.width = 4; c.height = 4; x.fillRect(0, 0, 4, 4); c.id = 'd'; c.style.width = '50px'; c.className = 'k'; return x.getImageData(1, 1, 1, 1).data[3]"), "255");
}

#[test]
fn the_members_that_are_not_implemented_are_not_defined() {
    let mut h = page();
    let absent = "['drawFocusIfNeeded', 'fontKerning', 'fontStretch', 'fontVariantCaps', 'textRendering', 'scrollPathIntoView', 'getContextAttributes2']";
    assert_eq!(eval(&mut h, &format!("return {absent}.filter((n) => n in x)")), "[]");
    assert_eq!(eval(&mut h, "return ['transferControlToOffscreen', 'captureStream', 'mozGetAsFile'].filter((n) => n in c)"), "[]");
    assert_eq!(eval(&mut h, "return ['OffscreenCanvas', 'ImageBitmap', 'createImageBitmap', 'ImageBitmapRenderingContext', 'WebGLRenderingContext', 'WebGL2RenderingContext', 'OffscreenCanvasRenderingContext2D'].filter((n) => n in globalThis)"), "[]");
    // Each member of the standard that is implemented is a property of its prototype.
    let members = "['canvas', 'getContextAttributes', 'save', 'restore', 'reset', 'isContextLost', 'scale', 'rotate', 'translate', 'transform', 'getTransform', 'setTransform', 'resetTransform', 'globalAlpha', 'globalCompositeOperation', 'imageSmoothingEnabled', 'imageSmoothingQuality', 'strokeStyle', 'fillStyle', 'createLinearGradient', 'createRadialGradient', 'createConicGradient', 'createPattern', 'shadowOffsetX', 'shadowOffsetY', 'shadowBlur', 'shadowColor', 'filter', 'clearRect', 'fillRect', 'strokeRect', 'beginPath', 'fill', 'stroke', 'clip', 'isPointInPath', 'isPointInStroke', 'fillText', 'strokeText', 'measureText', 'drawImage', 'createImageData', 'getImageData', 'putImageData', 'lineWidth', 'lineCap', 'lineJoin', 'miterLimit', 'setLineDash', 'getLineDash', 'lineDashOffset', 'font', 'textAlign', 'textBaseline', 'direction', 'letterSpacing', 'wordSpacing', 'closePath', 'moveTo', 'lineTo', 'quadraticCurveTo', 'bezierCurveTo', 'arcTo', 'rect', 'roundRect', 'arc', 'ellipse']";
    assert_eq!(eval(&mut h, &format!("return {members}.filter((n) => !(n in CanvasRenderingContext2D.prototype))")), "[]");
    assert_eq!(eval(&mut h, "return ['addPath', 'closePath', 'moveTo', 'lineTo', 'quadraticCurveTo', 'bezierCurveTo', 'arcTo', 'rect', 'roundRect', 'arc', 'ellipse'].filter((n) => !(n in Path2D.prototype))"), "[]");
    assert_eq!(eval(&mut h, "return [typeof c.toDataURL, typeof c.toBlob, typeof c.getContext, typeof CanvasGradient.prototype.addColorStop, typeof CanvasPattern.prototype.setTransform]"), r#"["function","function","function","function","function"]"#);
}
