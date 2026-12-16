//! Nested style rules (CSS Nesting 1; docs/browser-design.md, section 5, "Nested rules"). The expected values of the tables
//! come from Chrome 159.

mod common;

use common::{harness, Harness};
use gloria::work::{items_done, nodes};

const PAGE: &str = "<!DOCTYPE html><style id=st></style><div id=root class=a><div id=b class='b x'>t<span id=c class='c y'>u</span></div><p id=p class=x>v</p></div>\
    <script>const st = document.getElementById('st'), by = (id) => document.getElementById(id);
    const tops = () => ['root', 'b', 'c', 'p'].map(i => getComputedStyle(by(i))).map(s => s.top + (s.left != '0px' ? '/' + s.left : '')).join(' ') + ' ' + getComputedStyle(document.documentElement).top;</script>";

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The text of the sheet, and `top` (and `left`) of the four elements and of the root element.
const MATCHES: &[(&str, &str)] = &[
    (r##".a{.b{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{& .b{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{&.b{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a{.b &{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a{> .x{top:1px}}"##, r##"0px 1px 0px 1px 0px"##),
    (r##".a{+ .x{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{+ .x{top:1px}}"##, r##"0px 0px 0px 1px 0px"##),
    (r##".b{~ p{top:1px}}"##, r##"0px 0px 0px 1px 0px"##),
    (r##".b{&{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{&&{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{& + &{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{.a > &{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{:is(&,p){top:1px}}"##, r##"0px 1px 0px 1px 0px"##),
    (r##".b{:not(&){top:1px}}"##, r##"1px 0px 1px 1px 1px"##),
    (r##".b{span{top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b{&span{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##"span{div &{top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b{&:hover,&.x{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{.b{.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a,.b{.c{top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"#b,.zz{.c{top:1px}} .b .b .b .c,.x .c.c.y{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"#b,.zz{.c{top:1px}} .x.x.x .c.c.y{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"#zz,.b{&{top:1px}} .b.b.b{top:2px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{top:1px;&{top:2px}top:3px}"##, r##"0px 3px 0px 0px 0px"##),
    (r##".b{&{top:2px}top:3px}"##, r##"0px 3px 0px 0px 0px"##),
    (r##"#b{&{top:2px}} .b{top:3px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".b::before,.b{& .c{top:1px}} .b .c{top:2px}"##, r##"0px 0px 2px 0px 0px"##),
    (r##"#b::before,.b{& .c{top:1px}} .b .c{top:2px}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".b::before{& .c{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b::before{&{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{@media all{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@media all{top:1px;.c{top:2px}}}"##, r##"0px 1px 2px 0px 0px"##),
    (r##".b{@media print{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{@supports (top:1px){top:1px;&.x{left:1px}}}"##, r##"0px 1px/1px 0px 0px 0px"##),
    (r##".b{@layer q{top:1px}top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".b{@layer q{top:1px}} .b{top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".b{@layer q{.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a{@scope (&){.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a{@scope (.b){:scope{top:1px}}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{@scope (& > .b) to (.c){*{top:1px}:scope{top:2px}}}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".a{@scope{.c{top:1px}}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a{@scope (.b){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{@scope (.b){&{top:1px} & .c{top:2px}}}"##, r##"0px 1px 2px 0px 0px"##),
    (r##"@scope (.a){.b{.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"@scope (.a){.b{& .c,&{top:1px}}}"##, r##"0px 1px 1px 0px 0px"##),
    (r##"@scope (.b){&{top:1px}} .b{top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##"@scope (.b){& {.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"@scope (.b){:scope .c{top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"&{top:1px}"##, r##"0px 0px 0px 0px 1px"##),
    (r##"& .b{top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"&.a .b{top:1px}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{@layer q;top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@keyframes k{}top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@font-face{}top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{color:red;b:c{} top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{foo top:1px;left:1px;top:2px}"##, r##"0px 2px/1px 0px 0px 0px"##),
    (r##".b{foo{top:9px}top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{a:hover{top:9px}top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{p::zz{top:9px} top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{zz&{top:2px}top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{--x:{top:1px};top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".b{--x:a{top:1px}top:2px}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{top:3px!important;&{top:1px!important}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{.c{top:1px} & .c{top:2px}}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".b{& .c{top:1px} .c{top:2px}}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".b{:scope &{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{:root &{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@starting-style{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{.c,??{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{.c,.zz:unknown{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{:is(.c,:unknown){top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b{html &{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{&div{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{div&{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{*&{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{.x:is(&){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{:where(&).x{top:1px}} .b{top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".a{:has(> &){top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".c{.b:has(&){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{:nth-child(1 of &){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".c{@scope (.b){:scope{top:1px}}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".c{@scope (& .b){:scope{top:1px}}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a{@scope (> .b){:scope{top:1px}}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@scope (.x){:scope{top:1px}}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{@scope (.x) to (&){:scope{top:1px} *{left:1px}}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a{@scope (.b){.c{& {top:1px}}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b::before{:not(&){top:1px}}"##, r##"1px 1px 1px 1px 1px"##),
    (r##".b{:is(&::before){top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{&::before &{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".b{@media all{& .c{top:1px} top:2px}}"##, r##"0px 2px 1px 0px 0px"##),
    (r##".b{@media all{@media all{@supports (top:1px){top:1px}}}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@foo{top:1px}top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".b{@media all{@layer z;top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@import "x";top:1px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{;;top:1px;;}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{.c{top:1px};left:2px}"##, r##"0px 0px/2px 1px 0px 0px"##),
    (r##".b{.c{top:1px}left:2px}"##, r##"0px 0px/2px 1px 0px 0px"##),
    (r##".b{{top:1px}left:2px}"##, r##"0px 0px/2px 0px 0px 0px"##),
    (r##".b{:is(:is(&)){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{& > .c, &{top:1px}}"##, r##"0px 1px 1px 0px 0px"##),
    (r##".b{&:not(.zz)>.c{top:1px}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b{+p,+ p{top:1px}}"##, r##"0px 0px 0px 1px 0px"##),
    (r##".b{&+p{top:1px}}"##, r##"0px 0px 0px 1px 0px"##),
    (r##".b{.c{top:1px}}.b{top:2px}"##, r##"0px 2px 1px 0px 0px"##),
    (r##".b{@container (width>0){top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##"html{container-type:inline-size}.b{@container (width>0){top:1px;.c{top:3px}}}"##, r##"0px 1px 3px 0px 0px"##),
    (r##".b{--q:1;@container style(--q:1){.c{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"@layer p,q;.b{@layer q{top:1px}@layer p{top:2px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{@layer p.r{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"@layer o{.b{top:1px;@layer p{top:2px}}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{.c{top:1px}} .a .c{top:2px}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".b{.c{top:1px}} .c{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".b{&{&{&{top:1px}}}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a{& .b,& p{&.x{top:1px}}}"##, r##"0px 1px 0px 1px 0px"##),
    (r##"#b{top:2px}#b{:is(&,.q){top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"#b{:is(&,.q){top:1px}}.b.b.x{top:2px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".b{:where(&).x{top:1px}}.b{top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".x{top:2px}.b{:where(&){top:1px}}"##, r##"0px 2px 0px 2px 0px"##),
    (r##"#root{:not(&).b{top:1px}}.b.x{top:2px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"#c{.b:has(&){top:1px}}.b.x.x{top:2px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"#b{:nth-child(1 of &){top:1px}}#b{top:2px}"##, r##"0px 1px 0px 0px 0px"##),
    (r##"#b{.a:not(.q,& .zz){top:1px}} #root.a{top:2px}"##, r##"1px 0px 0px 0px 0px"##),
    (r##".b{&{&{&{&{&{&{&{&{&{&{&{top:1px}}}}}}}}}}}}.b{top:2px}"##, r##"0px 2px 0px 0px 0px"##),
    (r##".a{.b{.c{top:1px}}}.a .b .c{top:2px}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".a .b{.c{top:1px}}.b .c.y{top:2px}"##, r##"0px 0px 2px 0px 0px"##),
    (r##".a{.b{.c{&.y{top:1px}}}}.a .b .c{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a{.b{.c{&.y{&:not(.zz){top:1px}}}}}.a .b .c.y{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##"div{span{&.c{top:1px}}}.c{top:2px}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a{*{span&{top:1px}}}"##, r##"0px 0px 1px 0px 0px"##),
    (r##".a{& &{top:1px}}"##, r##"0px 0px 0px 0px 0px"##),
    (r##".a,.b{& &{top:1px}}"##, r##"0px 1px 0px 0px 0px"##),
    (r##".a,.b{& &,.c{& &,&{top:1px}}}"##, r##"0px 1px 1px 0px 0px"##),
];

#[test]
fn the_selectors_and_the_order_of_nested_rules() {
    let mut h = harness(PAGE);
    let mut bad = Vec::new();
    for (css, wanted) in MATCHES {
        let got = eval(&mut h, &format!("st.textContent = {}; tops()", quote(&format!("*{{position:relative}}{css}"))));
        if got != *wanted {
            bad.push(format!("{css}: {got} (Chrome: {wanted})"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The text of the sheet, and `content` and `width` of `#b::before`. (A pseudo-element without a box has no style: Chrome
/// gives `none auto`.)
const PSEUDO: &[(&str, &str)] = &[
    (r##".b::before{content:"a";@media all{width:5px}}"##, r##""a" 5px"##),
    (r##".b::before{content:"a";@media all{&{width:5px}}}"##, r##""a" auto"##),
    (r##".b{&::before{content:"a";width:6px}}"##, r##""a" 6px"##),
    (r##".b{::before{content:"a";width:6px}}"##, r##" "##),
    (r##".a{::before{content:"a";width:6px}}"##, r##""a" 6px"##),
    (r##".b{&{&::before{content:"a"}}}"##, r##""a" auto"##),
    (r##".zz,.b::before{content:"a";@media all{width:5px}width:7px}"##, r##""a" 7px"##),
    (r##"#b::before,.b{@media all{content:"q"}} .b.b::before{content:"z"}"##, r##""q" auto"##),
];

#[test]
fn the_pseudo_element_of_a_parent() {
    let mut h = harness(PAGE);
    for (css, wanted) in PSEUDO {
        let got = eval(&mut h, &format!("st.textContent = {}; (s => s.content + ' ' + s.width)(getComputedStyle(by('b'), '::before'))", quote(css)));
        assert_eq!(got, *wanted, "{css}");
    }
}

/// The text of a sheet in a shadow tree, and `z-index` of the host, of a `div` in the tree, of a child of the host that is in
/// a slot, and of a child of this one.
const SHADOW: &[(&str, &str)] = &[
    (r##":host{&{z-index:1}}"##, r##"1 auto auto auto"##),
    (r##":host{.c{z-index:1}}"##, r##"auto 1 auto auto"##),
    (r##":host{& > .c{z-index:1}}"##, r##"auto 1 auto auto"##),
    (r##":host(.k){&{z-index:1}.c{z-index:2}}"##, r##"1 2 auto auto"##),
    (r##":host(.q){&{z-index:1}.c{z-index:2}}"##, r##"auto auto auto auto"##),
    (r##":host{&.k{z-index:1}}"##, r##"auto auto auto auto"##),
    (r##":host{&:hover,&{z-index:1}}"##, r##"1 auto auto auto"##),
    (r##":host{&(.k){z-index:1}}"##, r##"auto auto auto auto"##),
    (r##".c{::slotted(b){z-index:1}}"##, r##"auto auto 1 auto"##),
    (r##".c ::slotted(b){&{z-index:1}}"##, r##"auto auto auto auto"##),
    (r##"::slotted(b){@media all{z-index:1}}"##, r##"auto auto 1 auto"##),
    (r##"::slotted(b){z-index:1;&{z-index:2}z-index:3}"##, r##"auto auto 3 auto"##),
    (r##":host{::slotted(.l){z-index:1}}"##, r##"auto auto 1 auto"##),
    (r##":host,.c{&{z-index:1}}"##, r##"1 1 auto auto"##),
    (r##":host,.c{&.k{z-index:1}}"##, r##"auto auto auto auto"##),
    (r##":host{:is(&){z-index:1}}"##, r##"1 auto auto auto"##),
    (r##":host{.c &{z-index:1}}"##, r##"auto auto auto auto"##),
    (r##":host{:not(&){z-index:1}}"##, r##"auto 1 auto auto"##),
    (r##":host{& slot{z-index:1} &::before{z-index:1}}"##, r##"auto auto auto auto"##),
    (r##":host-context(.k){.c{z-index:1}}"##, r##"auto 1 auto auto"##),
    (r##"&{z-index:1}"##, r##"auto auto auto auto"##),
    (r##"& .c{z-index:1}"##, r##"auto auto auto auto"##),
    (r##":is(:host){z-index:1}"##, r##"1 auto auto auto"##),
    (r##":is(:host,.c){z-index:1}"##, r##"1 1 auto auto"##),
    (r##":host{&{&{z-index:1}.c{z-index:4}}}"##, r##"1 4 auto auto"##),
    (r##":host{@media all{z-index:1}}"##, r##"1 auto auto auto"##),
    (r##":host{@scope(&){.c{z-index:1}:scope{z-index:2}}}"##, r##"2 1 auto auto"##),
    (r##":host{@scope(.c){&{z-index:1}}}"##, r##"auto 1 auto auto"##),
];

#[test]
fn nested_rules_in_a_shadow_tree() {
    let mut h = harness(
        "<!DOCTYPE html><div id=h class=k><b id=s class=l><i id=n></i></b></div><script>
         const h = document.getElementById('h'), r = h.attachShadow({ mode: 'open' });
         const z = (css) => {
             r.innerHTML = '<style>*{position:relative}</style><style></style><div id=d class=c><slot></slot></div>';
             r.querySelectorAll('style')[1].textContent = css;
             return [h, r.getElementById('d'), document.getElementById('s'), document.getElementById('n')].map(e => getComputedStyle(e).zIndex).join(' ');
         };</script>",
    );
    let mut bad = Vec::new();
    for (css, wanted) in SHADOW {
        let got = eval(&mut h, &format!("z({})", quote(css)));
        if got != *wanted {
            bad.push(format!("{css}: {got} (Chrome: {wanted})"));
        }
        h.page.check_incremental().unwrap();
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Each level has two `&` with a list of two selectors. Without the answers of the matcher, the work multiplies with each
/// level. With them, the work is at most the number of the elements, times the ancestors of one, for each selector.
#[test]
fn the_work_does_not_multiply_with_the_depth() {
    let work = |open: &str, levels: usize| {
        let body = format!("{}<i class=a>x</i>{}", "<b class=a>".repeat(100), "</b>".repeat(100));
        let css = format!("b,.a{{{}top:1px{}}}", open.repeat(levels), "}".repeat(levels));
        let before = (items_done(), nodes());
        let mut h = harness(&format!("<!DOCTYPE html><style>{css}</style>{body}"));
        assert_eq!(eval(&mut h, "document.querySelectorAll('b').length"), "100");
        (items_done() - before.0, nodes() - before.1)
    };
    for open in ["& &,.q &{", "&&,&.q{", "& b{", ":is(&,& b):not(& .q,&.q){", "&:has(&,.q &){"] {
        let work = work(open, 60);
        println!("{open}: {work:?}");
        assert!(work.0 < 60 * 2 * 300 && work.1 < 60 * 2 * 100 * 100, "{open}: {work:?}");
    }
}

#[test]
fn rules_that_are_too_deep_are_dropped() {
    let css = |n: usize| format!(".b{{{}top:1px{}}}.c{{top:2px}}", "&{".repeat(n), "}".repeat(n));
    let mut h = harness(PAGE);
    for (levels, wanted) in [(1, "1px"), (9, "1px"), (64, "1px"), (65, "0px"), (3000, "0px")] {
        let got = eval(&mut h, &format!("st.textContent = {}; tops()", quote(&format!("*{{position:relative}}{}", css(levels)))));
        assert_eq!(got.split(' ').nth(1), Some(wanted), "{levels}");
        assert_eq!(got.split(' ').nth(2), Some("2px"), "{levels}");
    }
}

/// A change of a class, an id, an attribute, or the tree reaches the elements of a nested rule.
#[test]
fn the_incremental_update_knows_the_parents() {
    let deep = |inner: &str| format!(".k{{{}{inner}{}}}", "& i,& b,&.l,[t] &{".repeat(6), "}".repeat(6));
    for css in [
        ".k{& .l{color:red}&.l{top:1px}+b{color:blue}}".to_string(),
        ".k{.l{&:not(.m) i{color:red}}}".to_string(),
        "#i{.l &{color:red}&:has(.m){color:blue}}".to_string(),
        ".k{@media all{color:red;.l{color:blue}}}[t]{.m{color:green;& ~ &{color:tan}}}".to_string(),
        ".k::before{content:'a';@media all{color:red}}.l{&::after{content:'b'}}".to_string(),
        deep("color:red"),
        deep("&.m,& .m{color:red}"),
    ] {
        let mut h = harness(&format!(
            "<!DOCTYPE html><style>{css}</style><div id=r><b><i></i><b><i></i></b></b><b><i></i></b><i></i></div><script>
             let seed = 7; const n = (k) => (seed = (seed * 1103515245 + 12345) % 2147483648) % k;
             const step = () => {{
                 const all = r.querySelectorAll('*'), e = all[n(all.length)], o = n(5);
                 if (o < 3) e.classList.toggle('klm'[n(3)]);
                 else if (o == 3) e.toggleAttribute('t');
                 else {{ all.forEach(x => x.removeAttribute('id')); e.id = 'i' }}
             }};</script>"
        ));
        for _ in 0..60 {
            eval(&mut h, "step(); 0");
            h.page.pump();
            h.page.check_incremental().unwrap_or_else(|e| panic!("{css}: {e}"));
        }
    }
}

#[test]
fn css_supports_knows_the_nesting_selector() {
    let mut h = harness(PAGE);
    let js = "['&', '& > b', ':is(&)', '> b', '&b', '&::before'].map(s => CSS.supports('selector(' + s + ')')).join()";
    assert_eq!(eval(&mut h, js), "true,true,true,false,false,true");
}

/// A nested `@supports` rule and a nested `@container` rule with the properties of the paint and of the containment.
#[test]
fn nested_conditions_with_the_paint_properties() {
    let mut h = harness(
        "<!DOCTYPE html><style>html { font: 20px/30px x } body { margin: 0 }
         .box { width: 100px; height: 40px; container-type: inline-size;
           @supports (mask-image: linear-gradient(red, blue)) { --mask: yes; & .in { mask-image: linear-gradient(red, blue) } }
           @supports (zoom: 2) { &.z { zoom: 2 } }
           @supports (contain: paint) { contain: paint }
           @supports (scroll-snap-type: x mandatory) and (perspective: 10px) { > .in { scroll-snap-align: start; perspective: 10px } }
           @supports (shape-outside: circle(5px)) { & { shape-outside: circle(5px) } }
           @supports (nope: 1) { zoom: 3 }
           @container (width > 150px) { & .in { color: red } }
           @container (width = 100px) { & .in { width: 50cqw } }
         }
         .k { @media all { zoom: 2; & .in { font-size: 1rem; width: 2em } } }</style>
         <div class=box id=a><p class=in id=b style='margin: 0'></p></div><div class='box z' id=c><p class=in id=d style='margin: 0'></p></div><div class=k><p class=in id=e style='margin: 0'></p></div>",
    );
    let read = "const get = (i, ...p) => { const c = getComputedStyle(document.getElementById(i)); return p.map(n => c.getPropertyValue(n)).join(' ') };
        [get('a', '--mask', 'contain', 'shape-outside', 'zoom'), get('b', 'mask-image', 'scroll-snap-align', 'perspective', 'color', 'width'), get('c', 'zoom', 'width'), get('d', 'color', 'width')].join('; ')";
    // The results of Chrome.
    assert_eq!(
        eval(&mut h, read),
        "yes paint circle(5px) 1; linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255)) start 10px rgb(0, 0, 0) 50px; 2 100px; rgb(0, 0, 0) 50px"
    );
    let width = |h: &mut Harness, id: &str| eval(h, &format!("'' + document.getElementById('{id}').getBoundingClientRect().width"));
    assert_eq!(["b", "c", "d", "e"].map(|id| width(&mut h, id)).join(","), "50,200,100,80");
}
