//! The user-agent style sheet for HTML. It follows the "Rendering" section of the HTML standard.

use super::sheet::{parse_stylesheet, Stylesheet};
use std::rc::Rc;

const UA_CSS: &str = r#"
html, body, address, blockquote, center, dialog, div, figure, figcaption, footer, form, header, hr, legend, listing,
main, p, plaintext, pre, search, xmp, article, aside, h1, h2, h3, h4, h5, h6, hgroup, nav, section, dir, dd, dl, dt,
menu, ol, ul, fieldset, details, summary, optgroup, option { display: block; }

area, base, basefont, datalist, head, link, meta, noembed, noframes, noscript, param, rp, script, style, template, title,
[hidden]:not([hidden=until-found i]), dialog:not([open]), input[type=hidden i] { display: none; }
[hidden=until-found i] { content-visibility: hidden; }

dialog { position: absolute; inset-inline: 0; width: fit-content; height: fit-content; margin: auto; border: solid; padding: 1em;
  background-color: Canvas; color: CanvasText; }
dialog:-internal-modal-layer { position: fixed; inset-block: 0; overflow: auto; max-width: calc(100% - 6px - 2em); max-height: calc(100% - 6px - 2em); }
[popover]:not(:popover-open):not(dialog[open]) { display: none; }
dialog:popover-open { display: block; }
[popover] { position: fixed; inset: 0; width: fit-content; height: fit-content; margin: auto; border: solid; padding: 0.25em;
  overflow: auto; background-color: Canvas; color: CanvasText; }
::backdrop { display: block; position: fixed; inset: 0; }
dialog::backdrop { background: rgba(0, 0, 0, 0.1); }
:-internal-popover-layer::backdrop { pointer-events: none !important; background-color: transparent; }
:fullscreen:not(:root) { position: fixed !important; inset: 0 !important; margin: 0 !important; box-sizing: border-box !important;
  min-width: 0 !important; max-width: none !important; min-height: 0 !important; max-height: none !important;
  width: 100% !important; height: 100% !important; transform: none !important; object-fit: contain; }
iframe:fullscreen { border: none !important; padding: 0 !important; }
:fullscreen:not(:root)::backdrop { background: black; }

body { margin: 8px; }
p { margin-block: 1__qem; }
dl { margin-block: 1__qem 1em; }
blockquote { margin-block: 1__qem 1em; margin-inline: 40px; }
figure { margin-block: 1em; margin-inline: 40px; }
address, cite, dfn, em, i, var { font-style: italic; }
b, strong, th { font-weight: bolder; }
center { text-align: -webkit-center; }
pre, listing, plaintext, xmp { white-space: pre; margin-block: 1__qem; }
code, kbd, samp, tt, pre, listing, plaintext, xmp { font-family: monospace; }
big { font-size: larger; }
small { font-size: smaller; }
sub { vertical-align: sub; font-size: smaller; }
sup { vertical-align: super; font-size: smaller; }
u, ins { text-decoration: underline; }
s, strike, del { text-decoration: line-through; }
mark { background-color: yellow; color: black; }
abbr[title], acronym[title] { text-decoration: underline; }
nobr { white-space: nowrap; }
q::before { content: open-quote; }
q::after { content: close-quote; }
br { display: inline; }
wbr { display: inline; }
ruby { display: ruby; }
rb { display: ruby-base; white-space: nowrap; }
rt { display: ruby-text; }
rtc { display: ruby-text-container; }
ruby, rb, rt, rtc { unicode-bidi: isolate; }
rtc, rt { text-emphasis: none; white-space: nowrap; line-height: 1; }
rtc, :not(rtc) > rt { font-size: 50%; }
[lang|=zh] { text-emphasis-position: under right; }
[lang|=ja], [lang|=ko] { text-emphasis-position: over right; }

[dir]:dir(ltr), bdi:dir(ltr), input[type=tel i]:dir(ltr) { direction: ltr; }
[dir]:dir(rtl), bdi:dir(rtl) { direction: rtl; }
address, blockquote, center, div, figure, figcaption, footer, form, header, hr, legend, listing, main, p, plaintext,
pre, search, xmp { unicode-bidi: isolate; }
bdi, output, [dir] { unicode-bidi: isolate; }
bdo, bdo[dir] { unicode-bidi: isolate-override; }
input[dir=auto i]:is([type=search i], [type=tel i], [type=url i], [type=email i]), textarea[dir=auto i],
pre[dir=auto i] { unicode-bidi: plaintext; }

a:link { color: light-dark(#0000ee, #9e9eff); text-decoration: underline; cursor: pointer; }
a:link:active { color: #ff0000; }
svg a:link, svg a:link:active { color: inherit; text-decoration: none; }
foreignObject a:link { color: light-dark(#0000ee, #9e9eff); text-decoration: underline; }

h1 { font-size: 2em; margin-block: 0.67__qem 0.67em; font-weight: bold; }
h2 { font-size: 1.5em; margin-block: 0.83__qem 0.83em; font-weight: bold; }
h3 { font-size: 1.17em; margin-block: 1__qem 1em; font-weight: bold; }
h4 { font-size: 1em; margin-block: 1.33__qem 1.33em; font-weight: bold; }
h5 { font-size: 0.83em; margin-block: 1.67__qem 1.67em; font-weight: bold; }
h6 { font-size: 0.67em; margin-block: 2.33__qem 2.33em; font-weight: bold; }
:is(article, aside, nav, section) h1 { font-size: 1.5em; margin-block: 0.83__qem 0.83em; }
:is(article, aside, nav, section) :is(article, aside, nav, section) h1 { font-size: 1.17em; margin-block: 1__qem 1em; }

dir, menu, ul { list-style-type: disc; margin-block: 1__qem 1em; padding-inline-start: 40px; }
ol { list-style-type: decimal; margin-block: 1__qem 1em; padding-inline-start: 40px; }
:is(dir, menu, ol, ul) :is(dir, menu, ol, ul) { margin-block: 0; }
:is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: circle; }
:is(dir, menu, ol, ul) :is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: square; }
li { display: list-item; }
dd { margin-inline-start: 40px; }
summary { cursor: pointer; }
details > summary:first-of-type { display: list-item; counter-increment: list-item 0; list-style: disclosure-closed inside; }
details[open] > summary:first-of-type { list-style-type: disclosure-open; }
details::details-content { display: block; content-visibility: hidden; }
details[open]::details-content { content-visibility: visible; }
slot { display: contents; }

hr { color: gray; border: 1px inset; margin-block: 0.5em; margin-inline: auto; overflow: hidden; }
fieldset { margin-inline: 2px; border: 2px groove #c0c0c0; padding: 0.35em 0.75em 0.625em; min-width: min-content; }
legend { padding-inline: 2px; }
legend[align=left i] { justify-self: left; }
legend[align=center i] { justify-self: center; }
legend[align=right i] { justify-self: right; }
iframe { border: 2px inset; }
img, video, canvas, iframe, embed, object, svg { display: inline-block; }
video { object-fit: contain; }
audio { display: inline-block; }
audio:not([controls]) { display: none !important; }

table { display: table; box-sizing: border-box; border-spacing: 2px; border-collapse: separate; text-indent: initial;
  border-color: gray; }
caption { display: table-caption; text-align: -webkit-center; }
colgroup { display: table-column-group; }
col { display: table-column; }
thead { display: table-header-group; vertical-align: middle; }
tbody { display: table-row-group; vertical-align: middle; }
tfoot { display: table-footer-group; vertical-align: middle; }
tr { display: table-row; vertical-align: inherit; }
td, th { display: table-cell; vertical-align: inherit; padding: 1px; }
th { font-weight: bold; text-align: -webkit-center; }
table[border]:not([border="0"]) > :is(thead, tbody, tfoot) > tr > :is(td, th),
table[border]:not([border="0"]) > tr > :is(td, th) { border: 1px inset gray; }
table[rules] { border-collapse: collapse; }

input, select, textarea, button {
  display: inline-block; font-family: system-ui, sans-serif; font-size: 13.3333px; font-weight: normal; font-style: normal;
  line-height: normal; color: light-dark(#000000, #ffffff); text-align: start; text-transform: none; text-indent: 0; letter-spacing: normal;
  word-spacing: normal; margin: 0; cursor: default; box-sizing: border-box;
  writing-mode: horizontal-tb !important; text-combine-upright: none;
}
input, select, textarea { white-space: nowrap; }
input, select, textarea, button, progress, meter { appearance: auto; }
progress, meter { display: inline-block; box-sizing: border-box; block-size: 1em; vertical-align: -0.2em; }
progress { inline-size: 10em; }
meter { inline-size: 5em; }
input, textarea, select { background-color: light-dark(#ffffff, #3b3b3b); border: 1px solid light-dark(#767676, #858585); border-radius: 2px; }
input { padding: 1px 2px; cursor: text; box-sizing: content-box; overflow: hidden; }
input[type=hidden i] { display: none; }
textarea { padding: 2px; white-space: pre-wrap; overflow-wrap: break-word; font-family: monospace; cursor: text;
  overflow: auto; vertical-align: text-bottom; box-sizing: content-box; resize: both; }
textarea[wrap=off i] { white-space: pre; }
select { padding: 1px 20px 1px 4px; border-radius: 4px; overflow: hidden; }
select[multiple], select[size]:not([size="1"], [size="0"]) { padding: 0; border-radius: 2px; overflow-y: auto; white-space: nowrap; }
select[multiple] option:checked, select[size] option:checked { background-color: light-dark(#cecece, #5f5f5f); }
select[multiple]:focus option:checked, select[size]:focus option:checked { background-color: #1a73e8; color: #ffffff; }
option:disabled { color: #9a9a9a; }
button, input:is([type=button i], [type=submit i], [type=reset i]) {
  padding: 1px 6px; background-color: light-dark(#efefef, #6b6b6b); border: 1px solid light-dark(#767676, #858585); border-radius: 3px; text-align: center;
  cursor: default; box-sizing: border-box; overflow: visible;
}
button:hover, input:is([type=button i], [type=submit i], [type=reset i]):hover { background-color: light-dark(#e5e5e5, #7b7b7b); }
button:active, input:is([type=button i], [type=submit i], [type=reset i]):active { background-color: light-dark(#d6d6d6, #616161); }
input:is([type=checkbox i], [type=radio i]) {
  width: 13px; height: 13px; padding: 0; margin: 3px 3px 3px 4px; border: 1px solid light-dark(#767676, #858585);
  background-color: light-dark(#ffffff, #3b3b3b);
  cursor: default; box-sizing: border-box;
}
input[type=radio i] { margin: 3px 3px 0 5px; border-radius: 50%; }
input:is([type=checkbox i], [type=radio i]):checked { background-color: #0075ff; border-color: #0075ff; }
input[type=range i], input[type=color i], input[type=file i], input[type=image i] { border: none; padding: 0; }
input[type=range i] { background-color: transparent; }
input[type=file i] { background-color: transparent; border-radius: 0; cursor: default; white-space: pre; overflow: clip;
  text-overflow: ellipsis; }
input::file-selector-button { display: inline-block; padding: 1px 6px; margin-inline-end: 4px; background-color: light-dark(#efefef, #6b6b6b);
  border: 1px solid light-dark(#767676, #858585); border-radius: 3px; text-align: center; white-space: nowrap; box-sizing: border-box;
  cursor: default; overflow: clip; }
input:disabled, select:disabled, textarea:disabled, button:disabled { color: light-dark(#808080, #aaaaaa); background-color: light-dark(#f4f4f4, #2b2b2b);
  border-color: light-dark(#c4c4c4, #4f4f4f); }
input:is([type=checkbox i], [type=radio i]):disabled { background-color: light-dark(#e6e6e6, #4f4f4f); }
input[type=file i]:disabled { background-color: transparent; }
input:disabled::file-selector-button { color: light-dark(#808080, #aaaaaa);
  background-color: light-dark(#f4f4f4, #2b2b2b); border-color: light-dark(#c4c4c4, #4f4f4f); }
input:is([type=range i], [type=color i]) { cursor: default; }
input:is([type=range i], [type=color i]):disabled { background-color: transparent; }
:focus-visible { outline: 2px solid #1a73e8; outline-offset: 0; }
input:is([type=checkbox i], [type=radio i]):focus-visible { outline-offset: 2px; }
a:focus-visible, summary:focus-visible { outline-offset: 1px; }
input::placeholder, textarea::placeholder { color: #757575; }
label { cursor: default; }
option { white-space: nowrap; padding: 0 2px; }
optgroup { font-weight: bold; }
"#;

/// The rules for the elements of SVG, in a page and in an SVG file (`svg_sheet`). Only an `svg` element without an
/// element of SVG around it has the middle of its box as the origin of its transforms.
const SVG_CSS: &str = "
svg:not(:root), symbol, marker, pattern { overflow: hidden; }
g, path, rect, circle, ellipse, line, polyline, polygon, text, tspan, use, image, switch, clipPath, foreignObject, svg a,
svg svg { transform-origin: 0 0; }
foreignObject svg { transform-origin: 50% 50%; }
";

/// The rules of the user agent that apply only to a document in quirks mode.
const QUIRKS_CSS: &str = "
table { white-space: normal; line-height: normal; font-weight: normal; font-size: medium; font-style: normal;
  font-variant: normal; color: -internal-body-color; text-align: start; }
input:not([type=image i]), textarea { box-sizing: border-box; }
img[align=left i] { margin-right: 3px; }
img[align=right i] { margin-left: 3px; }
form { margin-block-start: 0__qem; margin-block-end: 1em; }
";

thread_local! {
    static SHEET: Rc<Stylesheet> = Rc::new(super::select::for_engine(|| parse_stylesheet(&[UA_CSS, SVG_CSS].concat(), false)));
    static QUIRKS_SHEET: Rc<Stylesheet> = Rc::new(super::select::for_engine(|| parse_stylesheet(QUIRKS_CSS, true)));
    static SVG_SHEET: Rc<Stylesheet> = Rc::new(parse_stylesheet(SVG_CSS, false));
}

/// The style sheet of the user agent. Nothing changes it, so the documents of a thread share one: a frame and a
/// navigation do not parse it again.
pub fn sheet() -> Rc<Stylesheet> {
    SHEET.with(Rc::clone)
}

/// The rules that a document in quirks mode has after the rules of `sheet`.
pub(crate) fn quirks_sheet() -> Rc<Stylesheet> {
    QUIRKS_SHEET.with(Rc::clone)
}

/// The style sheet of the user agent for an SVG file that is an image. It is small: most files have few elements, and the
/// cascade makes an index of the rules for each file.
pub(crate) fn svg_sheet() -> Rc<Stylesheet> {
    SVG_SHEET.with(Rc::clone)
}
