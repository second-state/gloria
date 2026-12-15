//! Cascade layers (CSS Cascade 5, section 6.4): `@layer`, `@import ... layer()`, `revert-layer`, and the rule
//! classes of the CSSOM.

mod common;

use common::{empty, harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The computed `margin-left` of each element with an id in `ids`, after the style sheet `css`.
fn margins(css: &str, body: &str, ids: &[&str]) -> Vec<String> {
    let mut h = harness(&format!("<style>{css}</style>{body}"));
    let list: Vec<String> = ids.iter().map(|id| format!("'{id}'")).collect();
    let out = eval(&mut h, &format!("return [{}].map((id) => getComputedStyle(document.getElementById(id)).marginLeft);", list.join(",")));
    h.page.check_incremental().unwrap();
    json_list(&out)
}

/// `["1px","2px"]` to a list of strings.
fn json_list(json: &str) -> Vec<String> {
    json.trim_start_matches('[').trim_end_matches(']').split(',').filter(|s| !s.is_empty()).map(|s| s.trim_matches('"').to_string()).collect()
}

#[test]
fn unlayered_styles_win_over_layered_styles() {
    let out = margins(
        "#a { margin-left: 1px } @layer x { #a { margin-left: 2px } #b { margin-left: 3px } }",
        "<p id=a></p><p id=b></p>",
        &["a", "b"],
    );
    // The specificity of a layered rule does not matter against an unlayered rule.
    assert_eq!(out, ["1px", "3px"]);
    let out = margins("p { margin-left: 1px } @layer x { #a.b#a { margin-left: 2px } }", "<p id=a class=b></p>", &["a"]);
    assert_eq!(out, ["1px"]);
}

#[test]
fn a_later_layer_wins_over_an_earlier_layer() {
    let out = margins(
        "@layer one { #a.c { margin-left: 1px } } @layer two { p { margin-left: 2px } } @layer one { #b { margin-left: 3px } }",
        "<p id=a class=c></p><p id=b></p>",
        &["a", "b"],
    );
    // `one` is first: the third block adds a rule to `one`, it does not make a new layer.
    assert_eq!(out, ["2px", "2px"]);
}

#[test]
fn a_statement_fixes_the_order_before_the_blocks() {
    let out = margins(
        "@layer two, one; @layer one { #a { margin-left: 1px } } @layer two { #a { margin-left: 2px } }",
        "<p id=a></p>",
        &["a"],
    );
    assert_eq!(out, ["1px"]);
}

#[test]
fn nested_layers_are_ordered_in_their_parent() {
    let css = "@layer a { @layer x { #p { margin-left: 1px } } #q { margin-left: 4px } }
               @layer b { #p, #q, #r { margin-left: 2px } }
               @layer a.y { #p, #q { margin-left: 3px } }
               @layer a { @layer x { #r { margin-left: 5px } } }
               @layer a.x { #r { margin-left: 6px } }";
    // The order is `a.x`, `a.y`, `a`, `b`: `b` wins everywhere. Without `b`, the unlayered rules of `a` win over
    // `a.y`, and `a.y` wins over `a.x`.
    assert_eq!(margins(css, "<p id=p></p><p id=q></p><p id=r></p>", &["p", "q", "r"]), ["2px", "2px", "2px"]);
    let without_b = css.replace("@layer b { #p, #q, #r { margin-left: 2px } }", "");
    assert_eq!(margins(&without_b, "<p id=p></p><p id=q></p><p id=r></p>", &["p", "q", "r"]), ["3px", "4px", "6px"]);
    // An anonymous layer is a new layer each time.
    let out = margins("@layer { #a { margin-left: 1px } } @layer { p { margin-left: 2px } }", "<p id=a></p>", &["a"]);
    assert_eq!(out, ["2px"]);
}

#[test]
fn important_declarations_reverse_the_order() {
    let out = margins(
        "@layer one, two;
         @layer one { #a { margin-left: 1px !important } #b { margin-left: 5px !important } }
         @layer two { #a { margin-left: 2px !important } }
         #a { margin-left: 3px !important } #b { margin-left: 4px !important }
         #c { margin-left: 7px !important } @layer two { #c { margin-left: 8px } }",
        "<p id=a></p><p id=b style='margin-left: 6px'></p><p id=c></p>",
        &["a", "b", "c"],
    );
    // An earlier layer wins over a later layer, and a layer wins over the unlayered rules. A normal declaration
    // of the `style` attribute loses against an important declaration.
    assert_eq!(out, ["1px", "5px", "7px"]);
    // An important declaration of the `style` attribute wins over the important declarations of the layers.
    let out = margins("@layer one { #a { margin-left: 1px !important } }", "<p id=a style='margin-left: 2px !important'></p>", &["a"]);
    assert_eq!(out, ["2px"]);
}

#[test]
fn layers_in_conditional_rules() {
    // The viewport of the harness is 400px wide.
    let css = "@media (min-width: 300px) { @layer b { #a, #b { margin-left: 1px } } }
               @media (min-width: 900px) { @layer c { #b { margin-left: 4px } } }
               @layer a { #a, #b { margin-left: 2px } }
               @layer c { #a { margin-left: 3px } }
               @layer a { @media (max-width: 100px) { #b { margin-left: 5px } } }
               @supports (display: grid) { @layer d { #c { margin-left: 6px } } }";
    // The order is `b`, `a`, `c`, `d`: the `@media` rule that does not match declares no layer.
    assert_eq!(margins(css, "<p id=a></p><p id=b></p><p id=c></p>", &["a", "b", "c"]), ["3px", "2px", "6px"]);
}

#[test]
fn revert_layer_rolls_back_to_the_layer_before() {
    let out = margins(
        "@layer one { p { margin-left: 1px } }
         @layer two { p { margin-left: 2px } #a { margin-left: revert-layer } #b { margin-left: 3px } #b { margin-left: revert-layer } }
         #c { margin-left: revert-layer }
         @layer one { dd { margin-left: 3px } #e { margin-left: revert-layer } }",
        "<p id=a></p><p id=b></p><p id=c></p><dd id=e></dd>",
        &["a", "b", "c", "e"],
    );
    // `#c` rolls back from the unlayered rules to `two`. The first layer rolls back to the style sheet of the
    // user agent: the margin of `dd` is 40px.
    assert_eq!(out, ["1px", "1px", "2px", "40px"]);
    let mut h = harness(
        "<style>@layer one { p { margin-left: 1px; margin-right: 5px } }
         @layer two { p { margin-left: 4px; margin-right: 6px } #x { margin-left: revert-layer !important } }
         p { margin-left: 9px } #x { margin-right: revert-layer !important }
         body { color: rgb(1, 2, 3) } @layer one { p { color: rgb(4, 5, 6) } } #y { color: revert }
         #z { margin-left: 7px; margin-left: revert-layer } #w { margin-left: 3px !important }</style>
         <p id=x></p><p id=y></p><p id=z style='margin-left: revert-layer'></p>
         <p id=w style='margin-left: 5px; margin-left: revert-layer !important'></p>",
    );
    let out = eval(
        &mut h,
        "const s = (id) => getComputedStyle(document.getElementById(id));
         return [s('x').marginLeft, s('x').marginRight, s('y').color, s('z').marginLeft, s('w').marginLeft];",
    );
    // `revert-layer` in an important declaration rolls back to the layers before the normal declarations of its
    // layer: `#x` gets the margins of `one` and of `two`. `revert` rolls back to the style sheet of the user
    // agent: `color` inherits. `revert-layer` in the `style` attribute rolls back to the rules of the sheet,
    // and there the unlayered `revert-layer` rolls back to `two`. An important `revert-layer` in the attribute
    // removes only the declarations of the attribute: the important rule of the sheet remains.
    assert_eq!(out, r#"["1px","6px","rgb(1, 2, 3)","4px","3px"]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn revert_layer_on_custom_properties_and_shorthands() {
    let mut h = harness(
        "<style>@layer one { p { --x: 1px; margin: 1px } } @layer two { p { --x: 2px; margin: 2px } #a { --x: revert-layer; margin: revert-layer } }</style>
         <p id=a></p>",
    );
    let out = eval(
        &mut h,
        "const s = getComputedStyle(document.getElementById('a'));
         return [s.getPropertyValue('--x'), s.marginTop, s.marginLeft];",
    );
    assert_eq!(out, r#"["1px","1px","1px"]"#);
}

#[test]
fn import_with_a_layer() {
    let mut h = empty();
    let css = |h: &mut Harness, name: &str, text: &str| {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), ScriptedResponse::new(200, "text/css", text.as_bytes()));
    };
    css(&mut h, "a.css", "#a { margin-left: 1px } #b { margin-left: 1px } @layer inner { #c { margin-left: 1px } }");
    css(&mut h, "b.css", "@import url(c.css); #a { margin-left: 2px } #b { margin-left: 2px }");
    css(&mut h, "c.css", "#d { margin-left: 3px } @layer z { #f { margin-left: 9px } }");
    css(&mut h, "anon.css", "#e { margin-left: 4px }");
    css(&mut h, "plain.css", "@layer other { #g { margin-left: 11px } } @layer second { #g { margin-left: 12px } }");
    h.page.load_html(
        "<style>@layer second, first;
                @import url(a.css) layer(first);
                @import url(b.css) layer(second);
                @import url(anon.css) layer;
                @import url(plain.css);
                #b { margin-left: 5px }
                @layer first.inner { #c { margin-left: 6px } }
                @layer first { @layer inner { #d { margin-left: 7px } } }
                @layer second { #e { margin-left: 8px } #f { margin-left: 10px } }</style>
         <p id=a></p><p id=b></p><p id=c></p><p id=d></p><p id=e></p><p id=f></p><p id=g></p>",
        &format!("{ORIGIN}/"),
    );
    h.settle();
    let out = eval(&mut h, "return ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id) => getComputedStyle(document.getElementById(id)).marginLeft);");
    // The order is `second.z`, `second` (with `b.css` and `c.css`), `first.inner`, `first` (with `a.css`), the
    // anonymous layer of `anon.css`, and `other`. In `first.inner`, the rule of the document comes after the rule
    // of `a.css`. `plain.css` has no layer: its new layer `other` comes after the layers of the document before
    // the import.
    assert_eq!(out, r#"["1px","5px","6px","7px","4px","10px","11px"]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn shadow_trees_have_their_own_layer_order() {
    let mut h = harness(
        "<style>@layer a, b; @layer b { p { margin-left: 2px } } @layer a { p { margin-left: 1px } }</style>
         <p id=doc></p><div id=host></div>
         <script>
           const root = document.getElementById('host').attachShadow({ mode: 'open' });
           root.innerHTML = '<style>@layer b, a; @layer b { p { margin-left: 3px } } @layer a { p { margin-left: 4px } } @layer a { :host { margin-left: 5px } } @layer b { :host { margin-left: 6px } }</style><p></p>';
         </script>",
    );
    let out = eval(
        &mut h,
        "const host = document.getElementById('host');
         const before = [document.getElementById('doc'), host.shadowRoot.querySelector('p'), host].map((e) => getComputedStyle(e).marginLeft);
         const sheet = new CSSStyleSheet();
         sheet.replaceSync('@layer c { p { margin-left: 7px } } @layer b { p { margin-left: 8px } }');
         host.shadowRoot.adoptedStyleSheets = [sheet];
         const after = getComputedStyle(host.shadowRoot.querySelector('p')).marginLeft;
         return [before, after];",
    );
    // The document has the order `a`, `b`; the shadow tree has `b`, `a`. The adopted sheet comes after the sheets
    // of the tree: `c` is the last layer of the tree.
    assert_eq!(out, r#"[["2px","4px","5px"],"7px"]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn keyframes_of_a_later_layer_and_of_no_layer_win() {
    let mut h = harness(
        "<style>@layer a { @keyframes k { from, to { margin-left: 1px } } }
         @keyframes k { from, to { margin-left: 2px } }
         @layer b { @keyframes k { from, to { margin-left: 3px } } }
         @layer a { @keyframes m { from, to { margin-left: 4px } } }
         @layer b { @keyframes m { from, to { margin-left: 5px } } }
         @layer a { @keyframes m { from, to { margin-left: 6px } } }
         @keyframes r { from, to { margin-left: revert-layer } } @keyframes v { from, to { margin-left: revert } }
         #a { animation: k 100s linear paused } #b { animation: m 100s linear paused }
         #c { margin-left: 9px; animation: r 100s linear paused } #d { margin-left: 9px; animation: v 100s linear paused }</style>
         <p id=a></p><p id=b></p><p id=c></p><p id=d></p>",
    );
    let out = eval(&mut h, "return ['a', 'b', 'c', 'd'].map((id) => getComputedStyle(document.getElementById(id)).marginLeft);");
    // In a keyframe, `revert-layer` acts as `revert`, and both give the value of `unset`.
    assert_eq!(out, r#"["2px","5px","0px","0px"]"#);
}

#[test]
fn a_change_of_the_layer_order_restyles() {
    let mut h = harness(
        "<style id=s>@layer one { p { margin-left: 1px } } @layer two { p { margin-left: 2px } }</style><p id=a></p>",
    );
    let out = eval(
        &mut h,
        "const m = () => getComputedStyle(document.getElementById('a')).marginLeft;
         const before = m();
         document.getElementById('s').sheet.insertRule('@layer two, one;', 0);
         return [before, m()];",
    );
    assert_eq!(out, r#"["2px","1px"]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_rule_classes_of_the_cssom() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/x.css"), ScriptedResponse::new(200, "text/css", b"p { color: red; }"));
    h.page.load_html(
        "<style id=s>@import url(x.css) layer(base.x);
                @import url(x.css) layer;
                @import url(x.css);
                @layer a,  b.c ;
                @layer a { p { color: red } @layer inner { i { color: blue } } }
                @layer { b { color: green } }</style>",
        &format!("{ORIGIN}/"),
    );
    h.settle();
    let out = eval(
        &mut h,
        "const rules = document.getElementById('s').sheet.cssRules;
         const block = rules[4];
         return [
           rules[0] instanceof CSSImportRule, rules[0].layerName, rules[1].layerName, rules[2].layerName,
           rules[3] instanceof CSSLayerStatementRule, rules[3].nameList, Object.isFrozen(rules[3].nameList),
           block instanceof CSSLayerBlockRule, block instanceof CSSRule, block.name, block.cssRules.length,
           block.cssRules[0].cssText, block.cssRules[0].parentRule === block, block.cssRules[1].name,
           block.cssRules[1].cssRules[0].selectorText, rules[5].name, block.cssRules === block.cssRules,
           Object.prototype.toString.call(block),
         ];",
    );
    assert_eq!(
        out,
        r#"[true,"base.x","",null,true,["a","b.c"],true,true,true,"a",2,"p { color: red; }",true,"inner","i","",true,"[object CSSLayerBlockRule]"]"#
    );
    let out = eval(&mut h, "try { new CSSLayerBlockRule(); return 'made'; } catch (e) { return e.name; }");
    assert_eq!(out, r#""TypeError""#);
}

#[test]
fn css_supports_has_no_at_rule_function() {
    let mut h = harness("");
    // `at-rule()` is not implemented: the answer is false, as for each other function.
    assert_eq!(eval(&mut h, "return CSS.supports('at-rule(@layer)');"), "false");
}
