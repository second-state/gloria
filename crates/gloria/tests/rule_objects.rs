//! The rule objects of the CSSOM (docs/browser-design.md, section 5, "The rule objects"): their classes, their texts, and the
//! operations that change them. The expected values of the tables come from Chrome 159.

mod common;

use common::{harness, Harness};

const PAGE: &str = "<!DOCTYPE html><style id=st></style><div id=root class=a><div id=b class='b x'>t<span id=c class='c y'>u</span></div></div><script>
const st = document.getElementById('st');
const dump = (r, n) => {
    let s = ' '.repeat(n) + r.constructor.name + ' t' + r.type + ' ' + JSON.stringify(r.cssText);
    for (const k of ['selectorText', 'conditionText', 'name', 'keyText', 'nameList', 'layerName', 'namespaceURI', 'prefix', 'href', 'containerName', 'containerQuery', 'start', 'end']) if (k in r) s += ' ' + k + '=' + JSON.stringify(r[k]);
    if (r.media) s += ' media=' + JSON.stringify(r.media.mediaText);
    if (r.style) s += ' style=' + JSON.stringify(r.style.cssText) + (r.style.parentRule === r ? '' : ' !parent');
    return [s, ...[...(r.cssRules ?? [])].map(c => dump(c, n + 2))].join(String.fromCharCode(10));
};
const texts = (css) => { st.textContent = css; return [...st.sheet.cssRules].map(r => dump(r, 1)).join(String.fromCharCode(10)); };
const run = (css, f) => {
    st.textContent = '';
    st.sheet;
    st.textContent = css;
    const s = st.sheet;
    let r;
    try { r = f(s.cssRules[0], s); } catch (e) { r = '!' + e.name; }
    return JSON.stringify(r) + ' | ' + JSON.stringify([...s.cssRules].map(r => r.cssText).join(' '));
};
</script>";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n"))
}

/// The text of a sheet, and its rules.
const RULES: &[(&str, &str)] = &[
    (r###".a>.b,A  B{COLOR:red;top:1px}"###, r###" CSSStyleRule t1 ".a > .b, a b { color: red; top: 1px; }" selectorText=".a > .b, a b" style="color: red; top: 1px;""###),
    (r###".a{}"###, r###" CSSStyleRule t1 ".a { }" selectorText=".a" style="""###),
    (r###".a{top:1px;.b{left:1px}}"###, r###" CSSStyleRule t1 ".a {\n  top: 1px;\n  & .b { left: 1px; }\n}" selectorText=".a" style="top: 1px;"
   CSSStyleRule t1 "& .b { left: 1px; }" selectorText="& .b" style="left: 1px;""###),
    (r###".a{.b{left:1px}top:1px}"###, r###" CSSStyleRule t1 ".a {\n  & .b { left: 1px; }\n  top: 1px;\n}" selectorText=".a" style=""
   CSSStyleRule t1 "& .b { left: 1px; }" selectorText="& .b" style="left: 1px;"
   CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;""###),
    (r###".a{.b{}}"###, r###" CSSStyleRule t1 ".a {\n  & .b { }\n}" selectorText=".a" style=""
   CSSStyleRule t1 "& .b { }" selectorText="& .b" style="""###),
    (r###".a{&{}> .c{}+ d{}.x &{} :hover{}&:hover{}}"###, r###" CSSStyleRule t1 ".a {\n  & { }\n  & > .c { }\n  & + d { }\n  .x & { }\n  & :hover { }\n  &:hover { }\n}" selectorText=".a" style=""
   CSSStyleRule t1 "& { }" selectorText="&" style=""
   CSSStyleRule t1 "& > .c { }" selectorText="& > .c" style=""
   CSSStyleRule t1 "& + d { }" selectorText="& + d" style=""
   CSSStyleRule t1 ".x & { }" selectorText=".x &" style=""
   CSSStyleRule t1 "& :hover { }" selectorText="& :hover" style=""
   CSSStyleRule t1 "&:hover { }" selectorText="&:hover" style="""###),
    (r###".a{@media all{top:1px}}"###, r###" CSSStyleRule t1 ".a {\n  @media all {\n  top: 1px;\n}\n}" selectorText=".a" style=""
   CSSMediaRule t4 "@media all {\n  top: 1px;\n}" conditionText="all" media="all"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;""###),
    (r###".a{@media (min-width:10px){top:1px;.b{left:1px}right:2px}bottom:1px}"###, r###" CSSStyleRule t1 ".a {\n  @media (min-width: 10px) {\n  top: 1px;\n  & .b { left: 1px; }\n  right: 2px;\n}\n  bottom: 1px;\n}" selectorText=".a" style=""
   CSSMediaRule t4 "@media (min-width: 10px) {\n  top: 1px;\n  & .b { left: 1px; }\n  right: 2px;\n}" conditionText="(min-width: 10px)" media="(min-width: 10px)"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;"
     CSSStyleRule t1 "& .b { left: 1px; }" selectorText="& .b" style="left: 1px;"
     CSSNestedDeclarations t0 "right: 2px;" style="right: 2px;"
   CSSNestedDeclarations t0 "bottom: 1px;" style="bottom: 1px;""###),
    (r###"@media screen and (min-width:10PX){.a{top:1px}.b{}}"###, r###" CSSMediaRule t4 "@media screen and (min-width: 10px) {\n  .a { top: 1px; }\n  .b { }\n}" conditionText="screen and (min-width: 10px)" media="screen and (min-width: 10px)"
   CSSStyleRule t1 ".a { top: 1px; }" selectorText=".a" style="top: 1px;"
   CSSStyleRule t1 ".b { }" selectorText=".b" style="""###),
    (r###"@media print{}"###, r###" CSSMediaRule t4 "@media print {\n}" conditionText="print" media="print""###),
    (r###"@media{.a{}}"###, r###" CSSMediaRule t4 "@media  {\n  .a { }\n}" conditionText="" media=""
   CSSStyleRule t1 ".a { }" selectorText=".a" style="""###),
    (r###"@supports (display:grid) and (not (color:red)){.a{top:1px}}"###, r###" CSSSupportsRule t12 "@supports (display:grid) and (not (color:red)) {\n  .a { top: 1px; }\n}" conditionText="(display:grid) and (not (color:red))"
   CSSStyleRule t1 ".a { top: 1px; }" selectorText=".a" style="top: 1px;""###),
    (r###"@supports not (foo:bar){}"###, r###" CSSSupportsRule t12 "@supports not (foo:bar) {\n}" conditionText="not (foo:bar)""###),
    (r###"@container x (width>1px){.a{top:1px}}"###, r###" CSSContainerRule t0 "@container x (width > 1px) {\n  .a { top: 1px; }\n}" conditionText="x (width > 1px)" containerName="x" containerQuery="(width > 1px)"
   CSSStyleRule t1 ".a { top: 1px; }" selectorText=".a" style="top: 1px;""###),
    (r###"@layer a{.a{}}"###, r###" CSSLayerBlockRule t0 "@layer a {\n  .a { }\n}" name="a"
   CSSStyleRule t1 ".a { }" selectorText=".a" style="""###),
    (r###"@layer a,b;"###, r###" CSSLayerStatementRule t0 "@layer a, b;" nameList=["a","b"]"###),
    (r###"@layer{}"###, r###" CSSLayerBlockRule t0 "@layer {\n}" name="""###),
    (r###"@scope (.a) to (.b){.c{top:1px}left:1px}"###, r###" CSSScopeRule t0 "@scope (.a) to (.b) {\n  .c { top: 1px; }\n  left: 1px;\n}" start=".a" end=".b"
   CSSStyleRule t1 ".c { top: 1px; }" selectorText=".c" style="top: 1px;"
   CSSNestedDeclarations t0 "left: 1px;" style="left: 1px;""###),
    (r###"@scope{}"###, r###" CSSScopeRule t0 "@scope {\n}" start=null end=null"###),
    (r###"@starting-style{.a{top:1px}}"###, r###" CSSStartingStyleRule t0 "@starting-style {\n  .a { top: 1px; }\n}"
   CSSStyleRule t1 ".a { top: 1px; }" selectorText=".a" style="top: 1px;""###),
    (r###".a{@starting-style{top:1px}}"###, r###" CSSStyleRule t1 ".a {\n  @starting-style {\n  top: 1px;\n}\n}" selectorText=".a" style=""
   CSSStartingStyleRule t0 "@starting-style {\n  top: 1px;\n}"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;""###),
    (r###".a{@layer x{top:1px}@scope(&){top:1px}@supports(top:1px){top:1px}@container (width>1px){top:1px}}"###, r###" CSSStyleRule t1 ".a {\n  @layer x {\n  top: 1px;\n}\n  @scope (&) {\n  top: 1px;\n}\n  @supports (top:1px) {\n  top: 1px;\n}\n  @container (width > 1px) {\n  top: 1px;\n}\n}" selectorText=".a" style=""
   CSSLayerBlockRule t0 "@layer x {\n  top: 1px;\n}" name="x"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;"
   CSSScopeRule t0 "@scope (&) {\n  top: 1px;\n}" start="&" end=null
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;"
   CSSSupportsRule t12 "@supports (top:1px) {\n  top: 1px;\n}" conditionText="(top:1px)"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;"
   CSSContainerRule t0 "@container (width > 1px) {\n  top: 1px;\n}" conditionText="(width > 1px)" containerName="" containerQuery="(width > 1px)"
     CSSNestedDeclarations t0 "top: 1px;" style="top: 1px;""###),
    (r###"@keyframes foo{from{top:1px}50.0%,TO{top:2px;left:1px}}"###, r###" CSSKeyframesRule t7 "@keyframes foo { \n  0% { top: 1px; }\n  50%, 100% { top: 2px; left: 1px; }\n}" name="foo"
   CSSKeyframeRule t8 "0% { top: 1px; }" keyText="0%" style="top: 1px;"
   CSSKeyframeRule t8 "50%, 100% { top: 2px; left: 1px; }" keyText="50%, 100%" style="top: 2px; left: 1px;""###),
    (r###"@-webkit-keyframes foo{}"###, r###" CSSKeyframesRule t7 "@-webkit-keyframes foo { \n}" name="foo""###),
    (r###"@keyframes "a b"{0%{}}"###, r###" CSSKeyframesRule t7 "@keyframes a\\ b { \n  0% { }\n}" name="a b"
   CSSKeyframeRule t8 "0% { }" keyText="0%" style="""###),
    (r###"@font-face{font-family:x;src:url(a.ttf)}"###, r###" CSSFontFaceRule t5 "@font-face { font-family: x; src: url(\"a.ttf\"); }" style="font-family: x; src: url(\"a.ttf\");""###),
    (r###"@font-face{font-family:"x y";src:url("a.ttf") format("truetype");font-weight:400 700;font-style:italic;unicode-range:U+0-7F;font-display:swap}"###, r###" CSSFontFaceRule t5 "@font-face { font-family: \"x y\"; src: url(\"a.ttf\") format(\"truetype\"); font-weight: 400 700; font-style: italic; unicode-range: U+0-7F; font-display: swap; }" style="font-family: \"x y\"; src: url(\"a.ttf\") format(\"truetype\"); font-weight: 400 700; font-style: italic; unicode-range: U+0-7F; font-display: swap;""###),
    (r###"@page{margin:1px}"###, r###" CSSPageRule t6 "@page { margin: 1px; }" selectorText="" style="margin: 1px;""###),
    (r###"@page :first{margin:1px;top:2px}"###, r###" CSSPageRule t6 "@page :first { margin: 1px; top: 2px; }" selectorText=":first" style="margin: 1px; top: 2px;""###),
    (r###"@page foo:left{}"###, r###" CSSPageRule t6 "@page foo:left { }" selectorText="foo:left" style="""###),
    (r###"@namespace "http://a";"###, r###" CSSNamespaceRule t10 "@namespace url(\"http://a\");" namespaceURI="http://a" prefix="""###),
    (r###"@namespace svg url(http://b);"###, r###" CSSNamespaceRule t10 "@namespace svg url(\"http://b\");" namespaceURI="http://b" prefix="svg""###),
    (r###"@import "x.css" layer(a) supports(top:1px) screen;"###, r###" CSSImportRule t3 "@import url(\"x.css\") layer(a) supports(top:1px) screen;" layerName="a" href="x.css" media="screen""###),
    (r###"@import url(y.css);"###, r###" CSSImportRule t3 "@import url(\"y.css\");" layerName=null href="y.css" media="""###),
    (r###"@charset "utf-8";.z{}"###, r###" CSSStyleRule t1 ".z { }" selectorText=".z" style="""###),
    (r###".a{top:var(--x);--y: 1;color:#FFF!important}"###, r###" CSSStyleRule t1 ".a { top: var(--x); --y: 1; color: rgb(255, 255, 255) !important; }" selectorText=".a" style="top: var(--x); --y: 1; color: rgb(255, 255, 255) !important;""###),
    (r###".a{color:red;;foo:bar;@foo{}}"###, r###" CSSStyleRule t1 ".a { color: red; }" selectorText=".a" style="color: red;""###),
    (r###".a{top:1px;.b{left:1px}top:2px;.c{}}"###, r###" CSSStyleRule t1 ".a {\n  top: 1px;\n  & .b { left: 1px; }\n  top: 2px;\n  & .c { }\n}" selectorText=".a" style="top: 1px;"
   CSSStyleRule t1 "& .b { left: 1px; }" selectorText="& .b" style="left: 1px;"
   CSSNestedDeclarations t0 "top: 2px;" style="top: 2px;"
   CSSStyleRule t1 "& .c { }" selectorText="& .c" style="""###),
    (r###".a{@media all{.b{top:1px}}}"###, r###" CSSStyleRule t1 ".a {\n  @media all {\n  & .b { top: 1px; }\n}\n}" selectorText=".a" style=""
   CSSMediaRule t4 "@media all {\n  & .b { top: 1px; }\n}" conditionText="all" media="all"
     CSSStyleRule t1 "& .b { top: 1px; }" selectorText="& .b" style="top: 1px;""###),
    (r###"@media all{@media print{.a{top:1px}}}"###, r###" CSSMediaRule t4 "@media all {\n  @media print {\n  .a { top: 1px; }\n}\n}" conditionText="all" media="all"
   CSSMediaRule t4 "@media print {\n  .a { top: 1px; }\n}" conditionText="print" media="print"
     CSSStyleRule t1 ".a { top: 1px; }" selectorText=".a" style="top: 1px;""###),
    (r###"::before , :is( .a , .b ):not(.c)  ~ i[ foo = "bar" i ]{}"###, r###" CSSStyleRule t1 "::before, :is(.a, .b):not(.c) ~ i[foo=\"bar\" i] { }" selectorText="::before, :is(.a, .b):not(.c) ~ i[foo=\"bar\" i]" style="""###),
    (r###".a{:is(&,.b) .c, .d{}}"###, r###" CSSStyleRule t1 ".a {\n  :is(&, .b) .c, & .d { }\n}" selectorText=".a" style=""
   CSSStyleRule t1 ":is(&, .b) .c, & .d { }" selectorText=":is(&, .b) .c, & .d" style="""###),
    (r###"*|*{}"###, r###" CSSStyleRule t1 "* { }" selectorText="*" style="""###),
    (r###".a::BEFORE:HOVER{}"###, r###""###),
    (r###"a:nth-child( 2N + 1 ),b:nth-child(even of .x),c:nth-last-child(3),d:nth-child(n),e:nth-child(-n+3){}"###, r###" CSSStyleRule t1 "a:nth-child(2n+1), b:nth-child(2n of .x), c:nth-last-child(3), d:nth-child(n), e:nth-child(-n+3) { }" selectorText="a:nth-child(2n+1), b:nth-child(2n of .x), c:nth-last-child(3), d:nth-child(n), e:nth-child(-n+3)" style="""###),
    (r###"#\31 a,.a\:b{}"###, r###" CSSStyleRule t1 "#\\31 a, .a\\:b { }" selectorText="#\\31 a, .a\\:b" style="""###),
    (r###"@property --x{syntax:"*";inherits:false}"###, r###" CSSPropertyRule t0 "@property --x { syntax: \"*\"; inherits: false; }" name="--x""###),
    (r###"@counter-style x{system:cyclic;symbols:a}"###, r###" CSSCounterStyleRule t11 "@counter-style x { system: cyclic; symbols: a; }" name="x" prefix="""###),
    (r###"@position-try --x{top:anchor(bottom);color:red;width:1px!important;position-area:top}"###, r###" CSSPositionTryRule t0 "@position-try --x { top: anchor(bottom); position-area: top; }" name="--x" style="top: anchor(bottom); position-area: top;""###),
    (r###"@position-try x{top:1px}"###, r###""###),
    (r###".a{top:1px;/*x*/.b{top:1px}/*y*/}"###, r###" CSSStyleRule t1 ".a {\n  top: 1px;\n  & .b { top: 1px; }\n}" selectorText=".a" style="top: 1px;"
   CSSStyleRule t1 "& .b { top: 1px; }" selectorText="& .b" style="top: 1px;""###),
    (r###"@unknown{}"###, r###""###),
    (r###".a{ {top:1px} color:red}"###, r###" CSSStyleRule t1 ".a { color: red; }" selectorText=".a" style="color: red;""###),
    (r###".a{& + &,&&{}}"###, r###" CSSStyleRule t1 ".a {\n  & + &, && { }\n}" selectorText=".a" style=""
   CSSStyleRule t1 "& + &, && { }" selectorText="& + &, &&" style="""###),
    (r###".a{.b{.c{top:1px}}}"###, r###" CSSStyleRule t1 ".a {\n  & .b {\n  & .c { top: 1px; }\n}\n}" selectorText=".a" style=""
   CSSStyleRule t1 "& .b {\n  & .c { top: 1px; }\n}" selectorText="& .b" style=""
     CSSStyleRule t1 "& .c { top: 1px; }" selectorText="& .c" style="top: 1px;""###),
    (r###"a{--x:{a:b}}"###, r###" CSSStyleRule t1 "a { --x: {a:b}; }" selectorText="a" style="--x: {a:b};""###),
    (r###"@media (width >= 10px) and (orientation:landscape),not all,only screen and (color){}"###, r###" CSSMediaRule t4 "@media (width >= 10px) and (orientation: landscape), not all, only screen and (color) {\n}" conditionText="(width >= 10px) and (orientation: landscape), not all, only screen and (color)" media="(width >= 10px) and (orientation: landscape), not all, only screen and (color)""###),
    (r###"@media(min-width:1px) or (max-width:2px){}"###, r###" CSSMediaRule t4 "@media (min-width: 1px) or (max-width: 2px) {\n}" conditionText="(min-width: 1px) or (max-width: 2px)" media="(min-width: 1px) or (max-width: 2px)""###),
    (r###"@media not (hover){}"###, r###" CSSMediaRule t4 "@media not (hover) {\n}" conditionText="not (hover)" media="not (hover)""###),
    (r###"@media (10px<width<=20px){}"###, r###" CSSMediaRule t4 "@media (10px < width <= 20px) {\n}" conditionText="(10px < width <= 20px)" media="(10px < width <= 20px)""###),
];

#[test]
fn the_texts_of_the_rules() {
    let mut h = harness(PAGE);
    let mut bad = Vec::new();
    for (css, wanted) in RULES {
        let got = eval(&mut h, &format!("texts({})", quote(css)));
        if got != *wanted {
            bad.push(format!("## {css}\n{got}\n-- Chrome:\n{wanted}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The text of a sheet, a script with the first rule `r` and the sheet `s`, its result, and the texts of the rules after it.
const OPERATIONS: &[(&str, &str, &str)] = &[
    (r###".a{color:red}"###, r###"r.insertRule(".b{}")"###, r###"0 | ".a {\n  color: red;\n  & .b { }\n}""###),
    (r###"@media all{}"###, r###"r.insertRule(".b{}")"###, r###"0 | "@media all {\n  .b { }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".b{}")"###, r###"0 | ".a {\n  @media all {\n  & .b { }\n}\n}""###),
    (r###""###, r###"s.insertRule(".b{}")"###, r###"0 | ".b { }""###),
    (r###"@scope{}"###, r###"r.insertRule(".b{}")"###, r###"0 | "@scope {\n  .b { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("top:1px")"###, r###"0 | ".a {\n  color: red;\n  top: 1px;\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("top:1px")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("top:1px")"###, r###"0 | ".a {\n  @media all {\n  top: 1px;\n}\n}""###),
    (r###""###, r###"s.insertRule("top:1px")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("top:1px")"###, r###"0 | "@scope {\n  top: 1px;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("top:1px;left:2px")"###, r###"0 | ".a {\n  color: red;\n  top: 1px; left: 2px;\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("top:1px;left:2px")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("top:1px;left:2px")"###, r###"0 | ".a {\n  @media all {\n  top: 1px; left: 2px;\n}\n}""###),
    (r###""###, r###"s.insertRule("top:1px;left:2px")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("top:1px;left:2px")"###, r###"0 | "@scope {\n  top: 1px; left: 2px;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("top:1px;.b{}")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("top:1px;.b{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("top:1px;.b{}")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("top:1px;.b{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("top:1px;.b{}")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("{")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("{")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("{")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("{")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("{")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(".b{}.c{}")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule(".b{}.c{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".b{}.c{}")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule(".b{}.c{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule(".b{}.c{}")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("foo:bar")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("foo:bar")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("foo:bar")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("foo:bar")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("foo:bar")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@media all{top:1px}")"###, r###"0 | ".a {\n  color: red;\n  @media all {\n  top: 1px;\n}\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("@media all{top:1px}")"###, r###"0 | "@media all {\n  @media all {\n}\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@media all{top:1px}")"###, r###"0 | ".a {\n  @media all {\n  @media all {\n  top: 1px;\n}\n}\n}""###),
    (r###""###, r###"s.insertRule("@media all{top:1px}")"###, r###"0 | "@media all {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@import \"x\";")"###, r###""!HierarchyRequestError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@import \"x\";")"###, r###""!HierarchyRequestError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@import \"x\";")"###, r###""!HierarchyRequestError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@import \"x\";")"###, r###"0 | "@import url(\"x\");""###),
    (r###"@scope{}"###, r###"r.insertRule("@import \"x\";")"###, r###""!HierarchyRequestError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@keyframes x{}")"###, r###""!HierarchyRequestError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@keyframes x{}")"###, r###"0 | "@media all {\n  @keyframes x { \n}\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@keyframes x{}")"###, r###""!HierarchyRequestError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@keyframes x{}")"###, r###"0 | "@keyframes x { \n}""###),
    (r###"@scope{}"###, r###"r.insertRule("@keyframes x{}")"###, r###"0 | "@scope {\n  @keyframes x { \n}\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@font-face{}")"###, r###""!HierarchyRequestError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@font-face{}")"###, r###"0 | "@media all {\n  @font-face { }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@font-face{}")"###, r###""!HierarchyRequestError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@font-face{}")"###, r###"0 | "@font-face { }""###),
    (r###"@scope{}"###, r###"r.insertRule("@font-face{}")"###, r###"0 | "@scope {\n  @font-face { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@layer a;")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@layer a;")"###, r###"0 | "@media all {\n  @layer a;\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@layer a;")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@layer a;")"###, r###"0 | "@layer a;""###),
    (r###"@scope{}"###, r###"r.insertRule("@layer a;")"###, r###"0 | "@scope {\n  @layer a;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("??{}")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("??{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("??{}")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("??{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("??{}")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("> .c{}")"###, r###"0 | ".a {\n  color: red;\n  & > .c { }\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("> .c{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("> .c{}")"###, r###"0 | ".a {\n  @media all {\n  & > .c { }\n}\n}""###),
    (r###""###, r###"s.insertRule("> .c{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("> .c{}")"###, r###"0 | "@scope {\n  > .c { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@foo{}")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@foo{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@foo{}")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@foo{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("@foo{}")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(".b{top:1px")"###, r###"0 | ".a {\n  color: red;\n  & .b { top: 1px; }\n}""###),
    (r###"@media all{}"###, r###"r.insertRule(".b{top:1px")"###, r###"0 | "@media all {\n  .b { top: 1px; }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".b{top:1px")"###, r###"0 | ".a {\n  @media all {\n  & .b { top: 1px; }\n}\n}""###),
    (r###""###, r###"s.insertRule(".b{top:1px")"###, r###"0 | ".b { top: 1px; }""###),
    (r###"@scope{}"###, r###"r.insertRule(".b{top:1px")"###, r###"0 | "@scope {\n  .b { top: 1px; }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("/*a*/.b{}")"###, r###"0 | ".a {\n  color: red;\n  & .b { }\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("/*a*/.b{}")"###, r###"0 | "@media all {\n  .b { }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("/*a*/.b{}")"###, r###"0 | ".a {\n  @media all {\n  & .b { }\n}\n}""###),
    (r###""###, r###"s.insertRule("/*a*/.b{}")"###, r###"0 | ".b { }""###),
    (r###"@scope{}"###, r###"r.insertRule("/*a*/.b{}")"###, r###"0 | "@scope {\n  .b { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(".b{};")"###, r###"0 | ".a {\n  color: red;\n  & .b { }\n}""###),
    (r###"@media all{}"###, r###"r.insertRule(".b{};")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".b{};")"###, r###"0 | ".a {\n  @media all {\n  & .b { }\n}\n}""###),
    (r###""###, r###"s.insertRule(".b{};")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule(".b{};")"###, r###"0 | "@scope {\n  .b { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@page{}")"###, r###""!HierarchyRequestError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@page{}")"###, r###"0 | "@media all {\n  @page { }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@page{}")"###, r###""!HierarchyRequestError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@page{}")"###, r###"0 | "@page { }""###),
    (r###"@scope{}"###, r###"r.insertRule("@page{}")"###, r###"0 | "@scope {\n  @page { }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("@property --x{syntax:\"*\";inherits:false}")"###, r###""!HierarchyRequestError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule("@property --x{syntax:\"*\";inherits:false}")"###, r###"0 | "@media all {\n  @property --x { syntax: \"*\"; inherits: false; }\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("@property --x{syntax:\"*\";inherits:false}")"###, r###""!HierarchyRequestError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule("@property --x{syntax:\"*\";inherits:false}")"###, r###"0 | "@property --x { syntax: \"*\"; inherits: false; }""###),
    (r###"@scope{}"###, r###"r.insertRule("@property --x{syntax:\"*\";inherits:false}")"###, r###"0 | "@scope {\n  @property --x { syntax: \"*\"; inherits: false; }\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(".a::foo{}")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule(".a::foo{}")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".a::foo{}")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule(".a::foo{}")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule(".a::foo{}")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(";top:1px")"###, r###"0 | ".a {\n  color: red;\n  top: 1px;\n}""###),
    (r###"@media all{}"###, r###"r.insertRule(";top:1px")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(";top:1px")"###, r###"0 | ".a {\n  @media all {\n  top: 1px;\n}\n}""###),
    (r###""###, r###"s.insertRule(";top:1px")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule(";top:1px")"###, r###"0 | "@scope {\n  top: 1px;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("top:1px !important")"###, r###"0 | ".a {\n  color: red;\n  top: 1px !important;\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("top:1px !important")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("top:1px !important")"###, r###"0 | ".a {\n  @media all {\n  top: 1px !important;\n}\n}""###),
    (r###""###, r###"s.insertRule("top:1px !important")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("top:1px !important")"###, r###"0 | "@scope {\n  top: 1px !important;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule("--x:1")"###, r###"0 | ".a {\n  color: red;\n  --x: 1;\n}""###),
    (r###"@media all{}"###, r###"r.insertRule("--x:1")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule("--x:1")"###, r###"0 | ".a {\n  @media all {\n  --x: 1;\n}\n}""###),
    (r###""###, r###"s.insertRule("--x:1")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule("--x:1")"###, r###"0 | "@scope {\n  --x: 1;\n}""###),
    (r###".a{color:red}"###, r###"r.insertRule(".b{} top:1px")"###, r###""!SyntaxError" | ".a { color: red; }""###),
    (r###"@media all{}"###, r###"r.insertRule(".b{} top:1px")"###, r###""!SyntaxError" | "@media all {\n}""###),
    (r###".a{@media all{}}"###, r###"r.cssRules[0].insertRule(".b{} top:1px")"###, r###""!SyntaxError" | ".a {\n  @media all {\n}\n}""###),
    (r###""###, r###"s.insertRule(".b{} top:1px")"###, r###""!SyntaxError" | """###),
    (r###"@scope{}"###, r###"r.insertRule(".b{} top:1px")"###, r###""!SyntaxError" | "@scope {\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"r.deleteRule(0)"###, r###"undefined | ".a {\n  top: 1px;\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"r.deleteRule(2)"###, r###""!IndexSizeError" | ".a {\n  top: 1px;\n  & .b { left: 1px; }\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"r.insertRule('.c{}',1)"###, r###"1 | ".a {\n  top: 1px;\n  & .b { left: 1px; }\n  & .c { }\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"r.insertRule('.c{}',9)"###, r###""!IndexSizeError" | ".a {\n  top: 1px;\n  & .b { left: 1px; }\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"{r.style.top='5px';return r.cssRules.length}"###, r###"2 | ".a {\n  top: 5px;\n  & .b { left: 1px; }\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"{r.style.cssText='';return r.cssRules.length}"###, r###"2 | ".a {\n  & .b { left: 1px; }\n  left: 2px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"{r.cssRules[1].style.left='7px';return r.cssRules[1].cssText}"###, r###""left: 7px;" | ".a {\n  top: 1px;\n  & .b { left: 1px; }\n  left: 7px;\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"{r.cssRules[1].style.cssText='';return r.cssRules[1].cssText}"###, r###""" | ".a {\n  top: 1px;\n  & .b { left: 1px; }\n}""###),
    (r###".a{top:1px;.b{left:1px}left:2px}"###, r###"{r.cssRules[0].selectorText='.c>.d,  i';return r.cssRules[0].selectorText}"###, r###""& .c > .d, & i" | ".a {\n  top: 1px;\n  & .c > .d, & i { left: 1px; }\n  left: 2px;\n}""###),
    (r###".a{.b{left:1px}}"###, r###"{r.cssRules[0].selectorText='&.c';return r.cssRules[0].selectorText}"###, r###""&.c" | ".a {\n  &.c { left: 1px; }\n}""###),
    (r###".a{.b{left:1px}}"###, r###"{r.cssRules[0].selectorText='>b';return r.cssRules[0].selectorText}"###, r###""& > b" | ".a {\n  & > b { left: 1px; }\n}""###),
    (r###".a{.b{left:1px}}"###, r###"{r.selectorText='>b';return r.selectorText}"###, r###"".a" | ".a {\n  & .b { left: 1px; }\n}""###),
    (r###".a{.b{left:1px}}"###, r###"{r.selectorText='.q>b';return r.cssRules[0].parentRule===r}"###, r###"true | ".q > b {\n  & .b { left: 1px; }\n}""###),
    (r###".a{.b{left:1px}}"###, r###"{r.cssRules[0].selectorText='??';return r.cssRules[0].selectorText}"###, r###""& .b" | ".a {\n  & .b { left: 1px; }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media.mediaText='print , foo';return [r.conditionText,r.media.length,r.media.item(1),r.media[0],r.media.constructor.name,String(r.media)]}"###, r###"["print, foo",2,"foo","print","MediaList","print, foo"] | "@media print, foo {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media.appendMedium('(width>1px)');r.media.deleteMedium('all');return r.conditionText}"###, r###""(width > 1px)" | "@media (width > 1px) {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media.deleteMedium('print')}"###, r###""!NotFoundError" | "@media all {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media='print';return r.conditionText}"###, r###""print" | "@media print {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.conditionText='print';return r.conditionText}"###, r###""all" | "@media all {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media.mediaText='';return r.conditionText}"###, r###""" | "@media  {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"{r.media.appendMedium('all');r.media.appendMedium('a,b');r.media.appendMedium('??');return r.conditionText}"###, r###""all, not all" | "@media all, not all {\n  .a { }\n}""###),
    (r###"@media all{.a{}}"###, r###"[r.media===r.media,r.cssRules===r.cssRules,r.cssRules.length]"###, r###"[true,true,1] | "@media all {\n  .a { }\n}""###),
    (r###"@keyframes k{from{top:1px}50%{top:2px}}"###, r###"{r.appendRule('to{top:9px}');return [r.length,r[2].keyText,r.cssRules.length]}"###, r###"[3,"100%",3] | "@keyframes k { \n  0% { top: 1px; }\n  50% { top: 2px; }\n  100% { top: 9px; }\n}""###),
    (r###"@keyframes k{from{top:1px}50%{top:2px}}"###, r###"{r.appendRule('foo{top:9px}');return r.length}"###, r###"2 | "@keyframes k { \n  0% { top: 1px; }\n  50% { top: 2px; }\n}""###),
    (r###"@keyframes k{from{top:1px}50%{top:2px}}"###, r###"{r.appendRule('10%{} 20%{}');return r.length}"###, r###"2 | "@keyframes k { \n  0% { top: 1px; }\n  50% { top: 2px; }\n}""###),
    (r###"@keyframes k{from{top:1px}50%{top:2px}}"###, r###"{r.deleteRule('0%');return r.length}"###, r###"1 | "@keyframes k { \n  50% { top: 2px; }\n}""###),
    (r###"@keyframes k{from{top:1px}50%{top:2px}}"###, r###"{r.deleteRule('from');return r.length}"###, r###"1 | "@keyframes k { \n  50% { top: 2px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}50%,60%{top:2px}0%{left:1px}}"###, r###"{return [r.findRule('0%').cssText,r.findRule('60%'),r.findRule('50%,60%').keyText,r.findRule('x')]}"###, r###"["0% { left: 1px; }",null,"50%, 60%",null] | "@keyframes k { \n  0% { top: 1px; }\n  50%, 60% { top: 2px; }\n  0% { left: 1px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}}"###, r###"{r.name='a b';return r.name}"###, r###""a b" | "@keyframes a\\ b { \n  0% { top: 1px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}}"###, r###"{r.name='none';return r.name}"###, r###""none" | "@keyframes none { \n  0% { top: 1px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}}"###, r###"{r[0].keyText='10%,20%';return r[0].keyText}"###, r###""10%, 20%" | "@keyframes k { \n  10%, 20% { top: 1px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}}"###, r###"{r[0].keyText='foo'}"###, r###""!SyntaxError" | "@keyframes k { \n  0% { top: 1px; }\n}""###),
    (r###"@keyframes k{0%{top:1px}}"###, r###"{r[0].style.top='3px';return [r[0].parentRule===r,r[0].style.parentRule===r[0],r[0] instanceof CSSKeyframeRule]}"###, r###"[true,true,true] | "@keyframes k { \n  0% { top: 3px; }\n}""###),
    (r###"@keyframes k{0%{top:1px!important;left:1px;animation-name:x;animation-timing-function:linear}101%{}-1%{}5{}}"###, r###"r.length"###, r###"1 | "@keyframes k { \n  0% { left: 1px; animation-timing-function: linear; }\n}""###),
    (r###"@font-face{font-family:x;src:url(a)}"###, r###"{r.style.fontFamily='y';r.style.setProperty('font-weight','700');return [r.style.constructor.name,r.style.getPropertyValue('font-family'),r.style.length,r.style[0],r.style.fontWeight,r.style.src]}"###, r###"["CSSStyleDeclaration","y",3,"font-family","700","url(\"a\")"] | "@font-face { font-family: y; src: url(\"a\"); font-weight: 700; }""###),
    (r###"@font-face{font-family:x;color:red;font-weight:foo;foo:1;size-adjust:90%;ascent-override:normal;font-stretch:50% 100%}"###, r###"r.style.cssText"###, r###""font-family: x; size-adjust: 90%; ascent-override: normal; font-stretch: 50% 100%;" | "@font-face { font-family: x; size-adjust: 90%; ascent-override: normal; font-stretch: 50% 100%; }""###),
    (r###"@page :first{margin:1px;color:red;}"###, r###"{const a=[r.selectorText,r.style.constructor.name,r.style.cssText,r instanceof CSSGroupingRule];r.selectorText='foo : left';a.push(r.selectorText);r.selectorText='x:left';a.push(r.selectorText);return a}"###, r###"[":first","CSSStyleDeclaration","margin: 1px; color: red;",true,":first","x:left"] | "@page x:left { margin: 1px; color: red; }""###),
    (r###"@namespace a "b";"###, r###"{const a=s.insertRule('@namespace "c";',0);return [a,s.cssRules.length]}"###, r###"[0,2] | "@namespace url(\"c\"); @namespace a url(\"b\");""###),
    (r###"@namespace a "b";.q{}"###, r###"s.insertRule('@namespace "c";',0)"###, r###""!InvalidStateError" | "@namespace a url(\"b\"); .q { }""###),
    (r###".q{}"###, r###"s.insertRule('@import "c";',0)+s.cssRules[0].href"###, r###""0c" | "@import url(\"c\"); .q { }""###),
    (r###".q{}"###, r###"s.insertRule('@import "c";',1)"###, r###""!HierarchyRequestError" | ".q { }""###),
    (r###"@import "c";.q{}"###, r###"s.insertRule('.x{}',0)"###, r###""!HierarchyRequestError" | "@import url(\"c\"); .q { }""###),
    (r###"@import "c" screen;"###, r###"{const i=r;return [i.media.mediaText,i.supportsText,i.layerName,i.href]}"###, r###"["screen",null,null,"c"] | "@import url(\"c\") screen;""###),
    (r###"@supports (top:1px){}"###, r###"[r instanceof CSSConditionRule,r instanceof CSSGroupingRule,r.type]"###, r###"[true,true,12] | "@supports (top:1px) {\n}""###),
    (r###".a{top:1px}"###, r###"{r.cssText='x{}';return [r.cssText,Object.prototype.toString.call(r),r instanceof CSSGroupingRule,r.cssRules.length]}"###, r###"[".a { top: 1px; }","[object CSSStyleRule]",false,0] | ".a { top: 1px; }""###),
    (r###".a{.b{} top:1px}"###, r###"{const n=r.cssRules[1];return [n instanceof CSSNestedDeclarations,n instanceof CSSStyleRule,n.parentRule===r,n.type,n.style.parentRule===n,n.style.constructor.name,Object.getOwnPropertyNames(CSSNestedDeclarations.prototype).sort().join()]}"###, r###"[true,false,true,0,true,"CSSStyleDeclaration","constructor,style"] | ".a {\n  & .b { }\n  top: 1px;\n}""###),
    (r###".a{.b{}}"###, r###"{const b=r.cssRules[0];r.deleteRule(0);b.style.top='1px';b.insertRule('.z{}');return [b.parentRule,b.parentStyleSheet,b.cssText]}"###, r###"[null,null,"& .b {\n  top: 1px;\n  & .z { }\n}"] | ".a { }""###),
    (r###".a{.b{top:1px}}"###, r###"{const b=r.cssRules[0];s.deleteRule(0);return [b.parentRule===r,b.parentStyleSheet,r.parentStyleSheet,b.cssText]}"###, r###"[true,null,null,"& .b { top: 1px; }"] | """###),
];

#[test]
fn the_operations_of_the_rules() {
    let mut h = harness(PAGE);
    let mut bad = Vec::new();
    for (css, js, wanted) in OPERATIONS {
        let body = if js.starts_with('{') { js.to_string() } else { format!("({js})") };
        let got = eval(&mut h, &format!("run({}, (r, s) => {body})", quote(css)));
        if got != *wanted {
            bad.push(format!("## {css} ## {js}\n{got}\n{wanted}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The colors of the elements `b` and `c`, after a frame.
fn colors(h: &mut Harness, js: &str) -> String {
    eval(h, js);
    h.page.pump();
    h.page.check_incremental().unwrap_or_else(|e| panic!("{js}: {e}"));
    eval(h, "['b', 'c'].map((id) => getComputedStyle(document.getElementById(id)).color.replace(/[^0-9,]/g, '')).join(' ')")
}

#[test]
fn a_change_of_a_rule_changes_the_page() {
    let mut h = harness(PAGE);
    let steps = [
        // The selector of the parent changes what `&` is.
        ("st.textContent = '.q { color: rgb(1,1,1); & .y { color: rgb(2,2,2) } }'; var s = st.sheet, r = s.cssRules[0]", "0,0,0 0,0,0"),
        ("r.selectorText = '.b'", "1,1,1 2,2,2"),
        ("r.selectorText = '.b, .q > b'", "1,1,1 2,2,2"),
        ("r.cssRules[0].selectorText = '> i'", "1,1,1 1,1,1"),
        ("r.cssRules[0].selectorText = '> span'", "1,1,1 2,2,2"),
        // The declarations after a nested rule.
        ("r.insertRule('color: rgb(3,3,3)', 1)", "3,3,3 2,2,2"),
        ("r.cssRules[1].style.color = 'rgb(4,4,4)'", "4,4,4 2,2,2"),
        ("r.style.color = 'rgb(5,5,5)'", "4,4,4 2,2,2"),
        ("r.deleteRule(1)", "5,5,5 2,2,2"),
        // The rules in a group rule of a style rule.
        ("r.insertRule('@media print { color: rgb(6,6,6); > span { color: rgb(7,7,7) } }', 1)", "5,5,5 2,2,2"),
        ("r.cssRules[1].media.appendMedium('screen')", "6,6,6 7,7,7"),
        ("r.cssRules[1].deleteRule(1)", "6,6,6 2,2,2"),
        ("r.cssRules[1].insertRule('& span { color: rgb(8,8,8) }', 1)", "6,6,6 8,8,8"),
        ("var m = r.cssRules[1]; r.cssRules[1].media.mediaText = 'tv'", "5,5,5 2,2,2"),
        // A rule that the script removed changes nothing.
        ("m.media = 'all'; r.deleteRule(1); m.cssRules[0].style.color = 'rgb(9,9,9)'", "5,5,5 2,2,2"),
        ("m.media = 'screen'; m.insertRule('i { }', 0)", "5,5,5 2,2,2"),
        // The texts that the parser does not accept change nothing.
        ("try { r.insertRule('.x {} .y {}') } catch { } try { r.insertRule('??') } catch { } r.selectorText = '??'", "5,5,5 2,2,2"),
        // A keyframe and the name of the keyframes.
        ("s.insertRule('@keyframes k { from, to { color: rgb(10,10,10) } }', 1); r.style.animation = 'n 1s infinite paused'", "5,5,5 2,2,2"),
        ("s.cssRules[1].name = 'n'", "10,10,10 2,2,2"),
        ("s.cssRules[1][0].style.color = 'rgb(11,11,11)'", "11,11,11 2,2,2"),
        ("s.cssRules[1].deleteRule('0%, 100%'); s.cssRules[1].appendRule('0%, 100% { color: rgb(12,12,12) }')", "12,12,12 2,2,2"),
        ("s.deleteRule(1)", "5,5,5 2,2,2"),
    ];
    for (js, wanted) in steps {
        assert_eq!(colors(&mut h, js), wanted, "{js}");
    }
    assert_eq!(eval(&mut h, "[m.parentRule, m.parentStyleSheet, m.cssRules[0].parentRule === m, m.cssRules[0].parentStyleSheet, r.parentStyleSheet === s].join()"), ",,true,,true");
}

#[test]
fn the_members_of_a_rule_need_a_rule_of_the_class() {
    let mut h = harness(PAGE);
    eval(&mut h, "st.textContent = '.a{.b{}} @media all{} @keyframes k{0%{}} @font-face{} @page{} @namespace \"u\";'; var rules = [...st.sheet.cssRules]");
    let classes = "[CSSStyleRule, CSSMediaRule, CSSKeyframesRule, CSSKeyframeRule, CSSFontFaceRule, CSSPageRule, CSSNamespaceRule, CSSNestedDeclarations, CSSSupportsRule, CSSGroupingRule, CSSConditionRule]";
    // Each getter with an object that is not a rule, and with the prototype.
    let got = eval(
        &mut h,
        &format!("{classes}.flatMap((C) => Object.entries(Object.getOwnPropertyDescriptors(C.prototype)).filter(([, d]) => d.get).flatMap(([n, d]) => [{{}}, C.prototype].map((o) => {{ try {{ d.get.call(o); return C.name + '.' + n; }} catch (e) {{ return e.name; }} }}))).filter((n) => n !== 'TypeError').join()"),
    );
    assert_eq!(got, "");
    // A member of one class with a rule of another class.
    let got = eval(
        &mut h,
        "const get = (C, n, r) => { try { return String(Object.getOwnPropertyDescriptor(C.prototype, n).get.call(r)); } catch (e) { return e.name; } };
         [get(CSSStyleRule, 'selectorText', rules[4]), get(CSSGroupingRule, 'cssRules', rules[0]), get(CSSConditionRule, 'conditionText', rules[2]), get(CSSPageRule, 'style', rules[3])].join()",
    );
    assert_eq!(got, "TypeError,TypeError,TypeError,TypeError");
    assert_eq!(eval(&mut h, &format!("{classes}.concat(MediaList).map((C) => {{ try {{ new C(); return C.name; }} catch (e) {{ return e.name; }} }}).filter((n) => n !== 'TypeError').join()")), "");
}

#[test]
fn rules_that_nest_deep_have_objects() {
    let mut h = harness(PAGE);
    h.page.set_step_budget(50_000_000);
    // The text of each level is made when a script reads it.
    let deep = "st.textContent = '@media all{'.repeat(3000); let r = st.sheet.cssRules[0], n = 0; while (r) { n++; r = r.cssRules[0]; } n";
    assert_eq!(eval(&mut h, deep), "3000");
    // The text of the whole nest needs one call for each level: the stack of the engine can end.
    let got = eval(&mut h, "let t; try { t = typeof st.sheet.cssRules[0].cssText; } catch (e) { t = e.name; } t");
    assert!(got == "string" || got == "RangeError", "{got}");
}
