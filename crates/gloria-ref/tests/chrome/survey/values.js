// The values of the survey: the names of the properties, `|`, and the values with `;` between them. A word with `@` is a list of
// `LISTS`. The values come from the grammars of the specifications, and some of them are not valid.
const LISTS = {
    wide: 'inherit; initial; unset; revert; revert-layer; INHERIT; default',
    len: '0; 1px; -1px; .5em; 1.50rem; 2ex; 1ch; 1vw; 1in; 2.54cm; 10mm; 40q; 6pc; 72pt; 1e2px; calc(1px + 1em); calc(-1 * 3px); min(1px, 2em); max(1px, 2px); clamp(1px, 2px, 3px); 1; 1foo; calc(1)',
    pct: '10%; -10%; calc(10% + 5px); calc(50% - 5px + 1em); min(10%, 20px); max(10%, 1em, 2px); clamp(1px, 5%, 9px); calc(5px); calc(10%)',
    color: 'red; RED; transparent; currentcolor; #123; #1234; #112233; #11223344; rgb(1, 2, 3); rgb(1 2 3 / 50%); rgba(1, 2, 3, .5); hsl(120, 50%, 50%); hsl(120deg 50% 50% / .3); Canvas; notacolor; #12',
    image: 'none; url(a.png); url("a.png"); linear-gradient(red, blue); radial-gradient(red, blue); conic-gradient(red, blue); image-set("a.png" 1x, "b.png" 2x); red',
    pos: 'center; left; top; right bottom; bottom right; 10px; 10% 20px; left 10px; left 10px top 5px; right 10px bottom 20%; top 5px left 1em; center top; 0 0; left right; calc(10% + 2px) 1em',
    time: '0s; 1s; 100ms; -1s; 1.5s; 1s, 2s; calc(1s + 100ms); 0; 1',
    easing: 'linear; ease; ease-in; ease-out; ease-in-out; step-start; step-end; steps(3); steps(3, start); steps(3, end); steps(3, jump-none); steps(3, jump-both); steps(1, jump-none); cubic-bezier(0.1, 0.7, 1, 0.1); cubic-bezier(2, 0, 0, 1); linear(0, 0.5, 1); linear(0, 0.25 75%, 1); ease, linear',
    line: 'none; hidden; dotted; dashed; solid; double; groove; ridge; inset; outset; auto; wavy',
    width: 'thin; medium; thick; 0; 1px; 1.5px; 0.4px; 2.7px; -1px; 1em; 5%; calc(1px + 2px)',
    size: 'auto; none; min-content; max-content; fit-content; fit-content(10px); fit-content(10%); stretch; -webkit-fill-available; -webkit-fit-content; -moz-fit-content; content; calc-size(auto, size * 2); calc-size(10px, size + 5px); intrinsic; min-intrinsic',
    box: 'border-box; padding-box; content-box; margin-box; fill-box; stroke-box; view-box; text; no-clip',
    break: 'auto; avoid; always; all; avoid-page; page; left; right; recto; verso; avoid-column; column; avoid-region; region',
    num: '0; 1; 2.5; -1; 50%; calc(1 + 1); calc(1.5); 1e1; 1px',
    int: '0; 1; 2.5; -1; +3; 99999999999; calc(1 + 1); calc(1.5); 1px; auto',
    flexalign: 'normal; auto; stretch; center; start; end; flex-start; flex-end; self-start; self-end; left; right; baseline; first baseline; last baseline; safe center; unsafe end; safe start; safe left; space-between; space-around; space-evenly; legacy; legacy left; anchor-center; safe baseline; safe',
    track: 'none; auto; 10px; 1fr; 1px 2fr auto; minmax(10px, 1fr); minmax(auto, max-content); fit-content(50%); repeat(2, 1fr); repeat(auto-fill, 10px); repeat(auto-fit, minmax(10px, 1fr)); [a] 1px [b c] 2px [d]; repeat(2, [a] 1px [b]); min-content max-content; subgrid; subgrid [a] [b]; -1px; minmax(1fr, 1px); calc(10% + 1px)',
    gridline: 'auto; 1; -1; a; a 2; 2 a; span 2; span a; span 2 a; span a 2; 2 span; 0; span 0; calc(1 + 1); span; AUTO',
    shape: 'none; inset(10px); inset(1px 2px 3px 4px round 5px); inset(10%); circle(); circle(50%); circle(10px at left top); circle(closest-side at 10px 20%); ellipse(); ellipse(10px 20%); ellipse(farthest-side closest-side at center); polygon(0 0, 10px 0, 50% 100%); polygon(evenodd, 0 0, 10px 0, 5px 5px); polygon(nonzero, 0 0, 1px 1px); path("M 0 0 L 10 10 Z"); path(evenodd, "M0,0h1v1z"); rect(1px 2px 3px 4px); rect(auto auto 5px 0 round 1px); xywh(1px 2px 3px 4px); xywh(1px 2px 3px 4px round 1px 2px); shape(from 0px 0px, line to 10px 10px, hline by 5px, close); url(#a); url("a.svg#b"); circle(10px) border-box; content-box circle(10px); margin-box',
    filter: 'none; blur(); blur(5px); blur(-1px); brightness(); brightness(50%); brightness(2); brightness(-1); contrast(1.5); drop-shadow(1px 2px); drop-shadow(1px 2px 3px red); drop-shadow(red 1px 2px); grayscale(); grayscale(2); hue-rotate(90deg); hue-rotate(0); hue-rotate(); invert(100%); opacity(.5); saturate(3); sepia(1); url(#a); blur(1px) sepia(50%); hue-rotate(1turn)',
    radius: '0; 1px; 10%; 1px 2px; 1px 1px; 1px / 2px; -1px; 1em 10%; calc(1px + 5%)',
    sticky: 'auto; 10px; 10% 5px; 1px 2px 3px 4px; -5px; 1px 1px',
    corner: 'round; scoop; bevel; notch; square; squircle; superellipse(2); superellipse(-1.5); superellipse(infinity); round bevel',
    inset: '0; 1px; 10%; overlap-join; auto; -1px',
};
const VALUES = `
all|@wide; red
accent-color|auto; @color
align-content|@flexalign
align-items|@flexalign
align-self|@flexalign
justify-content|@flexalign
justify-items|@flexalign
justify-self|@flexalign
place-content|center; start end; normal; baseline; space-between stretch; first baseline center; left; center left; safe center
place-items|center; start end; normal; baseline; legacy; auto; stretch legacy; center legacy left; safe center
place-self|center; start end; normal; auto; baseline start; center left; auto stretch
alignment-baseline|baseline; auto; before-edge; text-before-edge; middle; central; after-edge; text-after-edge; ideographic; alphabetic; hanging; mathematical; top
anchor-name|none; --a; --a, --b; a; --A
anchor-scope|none; all; --a, --b; a
animation|none; a 1s; 1s a; a 1s 2s ease-in 3 reverse both paused; a 1s, b 2s linear infinite; 1s; infinite 1s; ease ease 1s; a 1s steps(2); "a" 1s; inherit; 1s a b
animation-composition|replace; add; accumulate; add, replace; none
animation-delay transition-delay|@time
animation-direction|normal; reverse; alternate; alternate-reverse; normal, reverse; none
animation-duration|@time; auto
animation-fill-mode|none; forwards; backwards; both; both, none; auto
animation-iteration-count|1; 2.5; infinite; 0; -1; 1, infinite; calc(1 + 1)
animation-name|none; a; A-b; "a b"; "none"; a, b; initial; -a; 1a; --x; none, a
animation-play-state|running; paused; running, paused; stop
animation-range|normal; entry; entry 10% exit 90%; 10% 20%; cover; contain 0%
animation-range-start animation-range-end|normal; entry; entry 10%; 10%; cover; 1px
animation-timeline|auto; none; --a; scroll(); view(); scroll(root block); view(inline 10px)
animation-timing-function transition-timing-function|@easing
animation-trigger|none; --a play; --a play-forwards play-backwards
app-region|none; drag; no-drag
appearance|none; auto; base-select; button; textfield; searchfield; menulist; menulist-button; checkbox; radio; textarea; listbox; meter; progress-bar; slider-horizontal; push-button; square-button; inner-spin-button; foo
aspect-ratio|auto; 1; 16 / 9; 16/9; auto 1 / 2; 1 / 2 auto; 0 / 1; 1 / 0; 1.5; -1; calc(1 + 1) / 3; 1px
backdrop-filter filter|@filter
backface-visibility|visible; hidden; auto
background|none; red; url(a.png); url(a.png) no-repeat; red url(a.png) center / cover no-repeat fixed padding-box content-box; url(a.png) 10px 20px; left top; 0 0; linear-gradient(red, blue), red; red, red; transparent; url(a.png) left 10px top 5px / 10px auto repeat-x; border-box; none center; url(a.png) 0% 0% / auto, blue; text red
background-attachment|scroll; fixed; local; scroll, fixed; none
background-blend-mode|normal; multiply; screen; overlay; darken; lighten; color-dodge; color-burn; hard-light; soft-light; difference; exclusion; hue; saturation; color; luminosity; multiply, screen; plus-lighter
background-clip|@box; border-area; border-box, text; padding-box text
-webkit-background-clip|text; border-box; padding; content; border
background-color|@color
background-image border-image-source mask-image list-style-image|@image
background-image|none, none; url(a.png), linear-gradient(red, blue); cross-fade(url(a.png), url(b.png)); cross-fade(url(a.png), url(b.png), 50%); element(#a); image(red); paint(a); -webkit-linear-gradient(top, red, blue); -webkit-linear-gradient(red, blue); -webkit-radial-gradient(red, blue); -webkit-gradient(linear, left top, left bottom, from(red), to(blue)); -webkit-image-set(url(a.png) 1x); -webkit-cross-fade(url(a.png), url(b.png), .5); light-dark(url(a.png), url(b.png)); image-set(url(a.png) type("image/png") 1x, "b.avif" type("image/avif") 2dppx); url()
background-origin|@box
background-position mask-position object-position perspective-origin|@pos
background-position mask-position|center, left; 1px 2px, 3px 4px; left 10px center; center bottom 5px
background-position-x -webkit-mask-position-x|left; center; right; 10px; 10%; right 10px; left 10%; top; left, 5px; calc(10% + 1px); x-start
background-position-y -webkit-mask-position-y|top; center; bottom; 10px; 10%; bottom 10px; top 10%; left; top, 5px
background-repeat mask-repeat|repeat; repeat-x; repeat-y; no-repeat; space; round; repeat no-repeat; no-repeat repeat; space round; repeat repeat; repeat-x, round; none
background-size mask-size|auto; cover; contain; 10px; 10% auto; auto 5px; auto auto; 10px 10px; 1px, cover; -1px; calc(10% + 1px) 5em
baseline-shift|baseline; sub; super; 10px; 10%; 1em; -5px; top; center; bottom; 5
baseline-source|auto; first; last
block-size inline-size|@size; 10px; 10%; -1px
border|none; 1px solid red; solid; red; 2px; thick double currentcolor; red solid; 1px solid red solid; 0; medium none; inherit; 1px red; 5%
border-block border-inline border-top border-inline-start border-block-end|1px solid red; none; dotted 2px; blue; thin
border-block-color border-inline-color|red; red blue; currentcolor; red red; red blue green
border-block-style border-inline-style|solid; solid dotted; none none; solid solid
border-block-width border-inline-width|1px; 1px 2px; thin thick; 0; -1px
border-bottom-color border-inline-start-color column-rule-color text-emphasis-color outline-color|@color; auto; invert
border-bottom-style border-left-style border-inline-start-style column-rule-style outline-style|@line
border-bottom-width border-left-width column-rule-width outline-width|@width
border-collapse|collapse; separate; none
border-color|red; red blue; red blue green; red blue green transparent; red red red red; currentcolor; 1px
border-image|none; url(a.png); url(a.png) 30; url(a.png) 30 / 10px / 5px round; url(a.png) 30 fill stretch space; linear-gradient(red, blue) 1; 30 round; url(a.png) 30 / / 5px; repeat; url(a.png) 100%
border-image-outset|0; 1; 1px; 1px 2; 1px 2px 3px 4px; -1; 10%
border-image-repeat|stretch; repeat; round; space; stretch repeat; round round; none
border-image-slice|100%; 30; 30 fill; fill 30; 10% 20; 1 2 3 4 fill; 1px; -1; 30 30
border-image-width|1; auto; 10px; 10%; 1 auto 2px 3%; -1; 0; 1 1
border-radius|@radius; 1px 2px 3px 4px / 5px 6px; 1px 2px 1px 2px; 1px 2px 3px / 4px; 5px / 5px
border-top-left-radius border-start-end-radius|@radius
border-shape|none; circle(10px); inset(1px) circle()
border-spacing|0; 1px; 1px 2px; 1px 1px; -1px; 10%; 1em
border-style|none; solid; solid dotted; solid dotted dashed; none solid double inset; foo
border-width|0; 1px; 1px 2px; 1px 2px 3px; thin medium thick 4px; -1px; 10%
bottom left inset-inline-start inset-block-end|auto; @len; @pct; anchor(top); anchor(--a 50%); anchor(--a bottom, 5px); calc(anchor(top) + 1px); none
box-decoration-break|slice; clone; none
box-shadow|none; 1px 1px; 1px 2px 3px; 1px 2px 3px 4px red; inset 1px 1px; red 1px 2px inset; 1px 1px red, inset 0 0 5px blue; 1px; 1px 1px -1px; 0 0 1em currentcolor; 1px 1px 1px -1px rgba(0,0,0,.5); inset red 1px 1px
box-sizing|content-box; border-box; padding-box
break-after break-before|@break
break-inside|@break
page-break-after page-break-before|auto; always; avoid; left; right; page; recto
page-break-inside|auto; avoid; avoid-page; always
buffered-rendering|auto; dynamic; static
caption-side|top; bottom; left; block-start
caret-color|auto; @color
caret-animation|auto; manual
caret-shape|auto; bar; block; underscore
clear|none; left; right; both; inline-start; inline-end; all
clip|auto; rect(1px, 2px, 3px, 4px); rect(1px 2px 3px 4px); rect(auto, auto, 1px, -1px); inset(1px)
clip-path|@shape
clip-rule fill-rule|nonzero; evenodd; none
color stop-color flood-color lighting-color|@color
color-interpolation color-interpolation-filters|auto; srgb; linearrgb; sRGB; linearRGB
color-rendering shape-rendering|auto; optimizespeed; optimizeSpeed; crispedges; geometricPrecision; optimizequality
color-scheme|normal; light; dark; light dark; only light; dark only; foo; light foo; only; only foo
column-count|auto; 1; 3; 0; -1; 1.5; calc(1 + 1)
column-fill|auto; balance; balance-all
column-gap row-gap|normal; @len; @pct
column-height|auto; 10px; -1px; 10%
column-rule row-rule rule|none; 1px solid red; solid; thick dotted; red; 1px solid red, 2px dotted blue
column-rule-break row-rule-break rule-break|none; normal; intersection; spanning-item
column-rule-color column-rule-style column-rule-width|red, blue; solid, dotted; 1px, 2px; repeat(2, red); repeat(auto, 1px)
column-rule-inset row-rule-inset rule-inset|@inset; 1px / 2px; 1px 2px
column-rule-inset-cap column-rule-inset-junction column-rule-inset-start column-rule-inset-end|@inset; 1px 2px
column-rule-inset-cap-start column-rule-inset-junction-end|@inset
column-rule-visibility-items row-rule-visibility-items|all; around; between; none
row-rule-color|red; red, blue; repeat(2, red)
row-rule-style|solid; solid, dotted
row-rule-width|1px; thin; 1px, 2px
rule-overlap|row-over-column; column-over-row
column-span|none; all; 2
column-width|auto; 10px; 0; -1px; 1em; 10%
column-wrap|auto; nowrap; wrap
columns|auto; 3; 10px; 3 10px; 10px 3; auto auto; auto 3; 3 3; 2 auto; 10px / 5px
contain|none; strict; content; size; inline-size; layout; style; paint; layout paint; paint layout size; size size; inline-size size; layout style paint
contain-intrinsic-size|none; 10px; 10px 20px; auto 10px; auto 10px 20px; auto 10px auto 10px; auto none; 10%; -1px
contain-intrinsic-width contain-intrinsic-block-size|none; 10px; auto 10px; auto none; auto; -1px
container|none; a; a / size; a b / inline-size; / size; a / normal; none / size; a / scroll-state
container-name|none; a; a b; A; none a; and; not
container-type|normal; size; inline-size; scroll-state; size scroll-state; inline-size scroll-state; anchored; block-size; style
content|normal; none; "a"; "a" "b"; 'a'; attr(title); attr(title, "x"); attr(data-a string); counter(a); counter(a, upper-roman); counter(a, decimal); counters(a, "."); counters(a, ".", lower-alpha); open-quote; close-quote no-open-quote no-close-quote; url(a.png); url(a.png) / "alt"; "a" / "b"; "a" / ""; linear-gradient(red, blue); "a" counter(b) url(c); a; none "a"; "\\201C"
content-visibility|visible; auto; hidden
corner-shape|@corner; round bevel notch scoop
corner-top-left-shape corner-start-end-shape|@corner
corner-top-shape corner-inline-end-shape|round; round bevel
counter-increment counter-reset counter-set|none; a; a 2; a b 3; a -1; a 1.5; 1; a, b; none a; reversed(a); reversed(a) 5; calc(1)
cursor|auto; default; none; context-menu; help; pointer; progress; wait; cell; crosshair; text; vertical-text; alias; copy; move; no-drop; not-allowed; grab; grabbing; e-resize; n-resize; ne-resize; nw-resize; s-resize; se-resize; sw-resize; w-resize; ew-resize; ns-resize; nesw-resize; nwse-resize; col-resize; row-resize; all-scroll; zoom-in; zoom-out; hand; -webkit-grab; -webkit-grabbing; -webkit-zoom-in; url(a.cur), auto; url(a.cur) 1 2, pointer; url(a.cur); url(a.cur), url(b.cur) 3 4, text; image-set("a.png" 1x), auto
cx cy x y|auto; 10px; 10%; -5px; 5; calc(1px + 1%)
r rx ry|auto; 10px; 10%; -5px; 5
d|none; path("M 0 0 L 10 10"); path("M0 0h10z"); path(""); url(#a)
direction|ltr; rtl; auto
display|none; contents; block; inline; inline-block; flow-root; list-item; flex; inline-flex; grid; inline-grid; table; inline-table; table-row; table-row-group; table-header-group; table-footer-group; table-cell; table-column; table-column-group; table-caption; run-in; math; block flow; block flow-root; inline flow-root; inline flow; block flex; inline flex; flex block; inline grid; block table; inline table; inline flow-root list-item; flow list-item block; list-item flex; block math; inline math; ruby; ruby-text; block ruby; inline ruby; grid-lanes; inline-grid-lanes; -webkit-box; -webkit-inline-box; -webkit-flex; -webkit-inline-flex; -ms-flexbox; -moz-box; box; flow; compact; ruby-base
dominant-baseline|auto; alphabetic; middle; central; hanging; mathematical; text-before-edge; text-after-edge; text-top; text-bottom; ideographic; use-script; no-change; reset-size
dynamic-range-limit|no-limit; standard; constrained; constrained-high; dynamic-range-limit-mix(standard 50%, no-limit 50%)
empty-cells|show; hide; none
field-sizing|fixed; content; auto
fill stroke|none; red; currentcolor; url(#a); url(#a) red; url(#a) none; context-fill; context-stroke; rgb(0 0 0 / 50%); auto
fill-opacity stroke-opacity stop-opacity flood-opacity opacity|@num; 200%; calc(50%)
flex|none; auto; initial; 1; 0; 1 1; 1 2 3px; 1 10px; 10px; 10px 1 2; 0 0 auto; 1 1 0; 1 1 0%; 2 content; -1; 1 1 1; min-content; calc(1 + 1); 1 1 calc(10% + 1px); 10px 20px
flex-basis|@size; 10px; 10%; 0; -1px; calc(10% + 5px)
flex-direction|row; row-reverse; column; column-reverse; block
flex-flow|row; wrap; column wrap; wrap column-reverse; row nowrap; row row; balance; row balance
flex-grow flex-shrink|@num
flex-line-count|auto; 1; 3; 0
flex-wrap|nowrap; wrap; wrap-reverse; balance; none
float|none; left; right; inline-start; inline-end; both; center; top
font|12px serif; bold 12px/1.5 "A B", serif; italic small-caps 700 condensed 1em/normal a b; 12px; caption; icon; menu; message-box; small-caption; status-bar; larger serif; oblique 10deg 12px x; 12px/20px x; normal normal 12px x; 50% x; 12px "x"; -webkit-control; system-ui; 12px inherit; bolder 12px x; 12px/-1 x; ultra-expanded 12px x; 80% 12px x
font-family|serif; sans-serif, "A B"; A B; "serif"; a  b, c; system-ui; ui-monospace; -apple-system; BlinkMacSystemFont; emoji; math; fangsong; 1a; "A", serif, "B"; inherit, a; default; a-b; \\31 a; generic(fangsong)
font-feature-settings|normal; "kern"; "kern" 1; "kern" on; "kern" off; "kern" 0, "liga" 2; "ker"; kern; "kern" -1; "liga", "kern"; "kern" 1.5
font-kerning|auto; normal; none
font-language-override|normal; "ENG"; "en"; "abcde"; none
font-optical-sizing|auto; none; normal
font-palette|normal; light; dark; --a; a; palette-mix(in lab, --a, --b)
font-size|@len; @pct; xx-small; x-small; small; medium; large; x-large; xx-large; xxx-large; smaller; larger; math; -webkit-xxx-large
font-size-adjust|none; 0.5; ex-height 0.5; cap-height 0.5; ch-width 1; ic-width 1; ic-height 1; from-font; cap-height from-font; -1; 0
font-stretch font-width|normal; condensed; ultra-condensed; extra-condensed; semi-condensed; semi-expanded; expanded; extra-expanded; ultra-expanded; 50%; 75.5%; -5%; 0; narrower
font-style|normal; italic; oblique; oblique 10deg; oblique -20deg; oblique 14deg; oblique 0deg; oblique 100deg; oblique 0.1turn; italic 10deg; left
font-synthesis|none; weight; style; small-caps; weight style; small-caps weight; weight style small-caps; position; weight weight
font-synthesis-weight font-synthesis-style font-synthesis-small-caps|auto; none; oblique-only
font-variant|normal; none; small-caps; small-caps tabular-nums; common-ligatures no-contextual; ruby slashed-zero; sub; historical-forms; super small-caps; tabular-nums proportional-nums; none small-caps; emoji; text small-caps; stylistic(a)
font-variant-alternates|normal; historical-forms; stylistic(a); styleset(a, b); swash(a) historical-forms; character-variant(a); ornaments(a); annotation(a)
font-variant-caps|normal; small-caps; all-small-caps; petite-caps; all-petite-caps; unicase; titling-caps; none
font-variant-east-asian|normal; jis78; jis83; jis90; jis04; simplified; traditional; full-width; proportional-width; ruby; ruby jis78 full-width; jis78 jis83
font-variant-emoji|normal; text; emoji; unicode
font-variant-ligatures|normal; none; common-ligatures; no-common-ligatures; discretionary-ligatures; no-discretionary-ligatures; historical-ligatures; no-historical-ligatures; contextual; no-contextual; no-contextual common-ligatures; contextual no-contextual
font-variant-numeric|normal; lining-nums; oldstyle-nums; proportional-nums; tabular-nums; diagonal-fractions; stacked-fractions; ordinal; slashed-zero; slashed-zero ordinal tabular-nums; tabular-nums proportional-nums
font-variant-position|normal; sub; super; none
font-variation-settings|normal; "wght" 500; "wght" 500, "wdth" 75.5; wght 500; "wght"; "wdth" 1, "wdth" 2; "wght" calc(1 + 1)
font-weight|normal; bold; bolder; lighter; 100; 450; 1000; 1; 0; 1001; 450.5; calc(400 + 100); heavy
forced-color-adjust|auto; none; preserve-parent-color
frame-sizing|auto; content-width; content-height; content-block-size
gap|normal; 1px; 1px 2px; 1px 1px; normal 1px; 10%; -1px; 1px 2px 3px
grid|none; 10px / 20px; auto-flow / 1fr; auto-flow dense 10px / 1fr; 1fr / auto-flow 10px; "a b" "c d"; "a" 10px / 1fr; none / none; [a] "x" 1px [b] / auto; auto-flow 1px 2px / none; 10px / dense auto-flow
grid-area|auto; a; 1; 1 / 2; 1 / 2 / 3; 1 / 2 / 3 / 4; a / b; a / a / a / a; span 2 / 3; 1 / auto / 2 / auto
grid-auto-columns grid-auto-rows|auto; 10px; 1fr; 1px 2px; minmax(1px, 2fr); fit-content(10px); none; min-content; repeat(2, 1px); 10%
grid-auto-flow|row; column; dense; row dense; dense column; column dense; row column; normal
grid-column grid-row|auto; 1; 1 / 3; span 2; a; a / b; span 2 / 3; 1 / span 2; a / a; 1 / 1; auto / auto; 1 / 2 / 3; -1 / 1
grid-column-start grid-row-end|@gridline
grid-template|none; 10px / 20px; "a" "b"; "a" 1px "b" 2px / 1fr 2fr; [x] "a" 1px [y] [z] "b" [w] / auto; auto / auto; "a" auto; 10px; repeat(2, 1px) / subgrid; "a b" "a"
grid-template-areas|none; "a"; "a b" "c d"; "a a" "a a"; "a b" "b a"; ". a" "... b"; "a" "a b"; ""; a
grid-template-columns grid-template-rows|@track
hanging-punctuation|none; first; last; first last; allow-end; force-end; first allow-end last
height width|@size; @len; @pct; anchor-size(width); anchor-size(--a height, 5px)
hyphenate-character|auto; "-"; "\\2010"; ""; none
hyphenate-limit-chars|auto; 5; 5 2; 5 2 2; auto 3; 0; 5 auto; auto auto auto
hyphens|none; manual; auto; all
image-orientation|from-image; none; 90deg; 0deg
image-rendering|auto; pixelated; crisp-edges; smooth; high-quality; -webkit-optimize-contrast; optimizeSpeed
initial-letter|normal; 2; 2 1; 1.5; 2 drop; raise; 3 raise; 0
inset|auto; 1px; 1px 2px; 10% auto 1em; 1px 2px 3px 4px; 1px 1px 1px 1px; none
inset-block inset-inline|auto; 1px; 1px 2px; 1px auto
interactivity|auto; inert
interest-delay|normal; 1s; 1s 2s
interest-delay-start interest-delay-end|normal; 1s; -1s
interpolate-size|numeric-only; allow-keywords
isolation|auto; isolate
letter-spacing word-spacing|normal; @len; @pct
line-break|auto; loose; normal; strict; anywhere; after-white-space
line-clamp|none; 2; 0; 2 "x"; auto; no-ellipsis; -1
-webkit-line-clamp|none; 2; 0; 1.5
line-height|normal; 1; 1.5; 0; -1; 10px; 1em; 150%; calc(1 + .5); calc(10px + 1em); -10px; 120.5%
list-style|none; disc; inside; none inside; square inside url(a.png); url(a.png); "x"; none none; none none none; decimal outside; a inside; outside
list-style-position|inside; outside; left
list-style-type|none; disc; circle; square; decimal; decimal-leading-zero; lower-roman; upper-roman; lower-greek; lower-alpha; lower-latin; upper-alpha; upper-latin; armenian; georgian; cjk-decimal; hebrew; thai; hiragana; katakana-iroha; simp-chinese-informal; cjk-ideographic; disclosure-open; disclosure-closed; "x"; ""; symbols("a" "b"); symbols(cyclic "a"); foo; DISC; Foo; ethiopic-numeric; korean-hangul-formal; arabic-indic; persian
margin|auto; 0; 1px; 1px 2px; 1px auto; 1px 2px 3px; 1px 2px 3px 4px; -1px; 10%; 1px 2px 1px 2px; none; 0 auto
margin-block margin-inline|auto; 1px; 1px 2px; 1px 1px; auto 1px
margin-left margin-inline-end|auto; @len; @pct; anchor-size(width); none
margin-trim|none; block; inline; block-start; block-start inline-end; block inline; all
marker|none; url(#a)
marker-start marker-mid marker-end|none; url(#a); url("#a"); auto
mask|none; url(a.png); url(#a); linear-gradient(black, transparent); url(a.png) center / contain no-repeat; url(a.png) luminance; url(a.png) content-box; url(a.png) border-box no-clip; url(a.png) exclude, none; none intersect; url(a.png) 0% 0% / auto repeat
mask-clip|@box; border-box, content-box
mask-origin|@box
mask-composite|add; subtract; intersect; exclude; add, exclude; source-over; xor
-webkit-mask-composite|source-over; source-in; xor; source-out; destination-out; clear; copy; plus-lighter; add
mask-mode|match-source; alpha; luminance; alpha, luminance; auto
mask-type|luminance; alpha; auto
math-depth|0; 1; auto-add; add(2); -1; add(1.5)
math-shift|normal; compact
math-style|normal; compact
max-width max-height max-inline-size|@size; 10px; 10%; -1px; calc(10% + 1px); anchor-size(width)
min-width min-height min-block-size|@size; 10px; 10%; -1px; calc(10% + 1px)
mix-blend-mode|normal; multiply; screen; overlay; darken; lighten; color-dodge; color-burn; hard-light; soft-light; difference; exclusion; hue; saturation; color; luminosity; plus-lighter; plus-darker
object-fit|fill; contain; cover; none; scale-down; contain scale-down; auto
object-view-box|none; inset(10px); rect(1px 2px 3px 4px); xywh(0 0 10px 10px); circle()
offset|none; path("M 0 0 L 1 1"); path("M 0 0 L 1 1") 10px; ray(45deg) 10% auto; 10px 10px ray(1deg) / center; url(#a); auto
offset-anchor|auto; center; 10px 20%; left 1px top 2px
offset-distance|0; 10px; 10%; calc(10% + 1px); auto
offset-path|none; path("M 0 0 L 1 1"); ray(45deg); ray(45deg closest-side contain); ray(1rad farthest-corner at 10px 10px); url(#a); circle(10px); inset(1px) border-box; border-box; rect(0 1px 2px 3px); ray()
offset-position|normal; auto; center; 10px 20%; left 1px top 2px
offset-rotate|auto; reverse; 45deg; auto 45deg; 45deg auto; reverse 90deg; auto 0deg; 0deg; none
order|@int
orphans widows|1; 2; 0; -1; 1.5; auto
outline|none; 1px solid red; auto; auto 2px; red; thick double; 1px auto red; invert 1px solid; hidden; red auto 1px
outline-color|auto
outline-offset|@len; 10%
overflow|visible; hidden; clip; scroll; auto; overlay; hidden visible; auto scroll; clip visible; visible clip; hidden hidden; -webkit-paged-x; none
overflow-anchor|auto; none; visible
overflow-clip-margin|0; 10px; content-box; border-box 5px; 5px padding-box; padding-box; -1px; 10%
overflow-wrap word-wrap|normal; break-word; anywhere; break-all
overflow-x overflow-y overflow-inline overflow-block|visible; hidden; clip; scroll; auto; overlay; none
overlay|none; auto
overscroll-behavior|auto; contain; none; auto none; contain contain; chain
overscroll-behavior-x overscroll-behavior-block|auto; contain; none; chain
padding|0; 1px; 1px 2px; 1px 2px 3px 4px; 10%; -1px; auto; 1px 2px 1px
padding-left padding-block-end|@len; @pct; auto
padding-inline padding-block|1px; 1px 2px; 1px 1px; auto
page|auto; a; A
page-orientation|upright; rotate-left; rotate-right
paint-order|normal; stroke; fill; markers; stroke fill; markers stroke; fill stroke markers; stroke fill stroke; none
perspective|none; 10px; 0; -1px; 10%; 1em
pointer-events|auto; none; visiblepainted; visiblePainted; visibleFill; visibleStroke; visible; painted; fill; stroke; all; bounding-box
position|static; relative; absolute; fixed; sticky; -webkit-sticky; running(a); center
position-anchor|auto; normal; none; --a; a; match-parent
position-area|none; top; top left; left top; center; span-all; top span-left; block-start; start end; self-start; x-start y-end; inline-start block-end; span-top span-right; top bottom; left right; center center; span-block-start center; top center; self-block-start span-self-inline-end
position-try|none; --a; most-width --a; flip-block; normal none; flip-inline flip-block, --a
position-try-fallbacks|none; --a; flip-block; flip-inline; flip-start; flip-block flip-inline; --a flip-block; flip-block --a; top left; --a, flip-inline; flip-x; flip-y; flip-block flip-block
position-try-order|normal; most-width; most-height; most-block-size; most-inline-size
position-visibility|always; anchors-visible; no-overflow; anchors-valid; anchors-visible no-overflow
print-color-adjust|economy; exact
quotes|auto; none; "a" "b"; "a" "b" "c" "d"; "a"; match-parent
reading-flow|normal; source-order; flex-visual; flex-flow; grid-rows; grid-columns; grid-order
reading-order|0; 1; -1
resize|none; both; horizontal; vertical; block; inline; auto
rotate|none; 45deg; x 45deg; 45deg x; z 1rad; 1 2 3 45deg; 0 0 1 45deg; 1 0 0 45deg; 0deg; 0; 1turn; 45
scale|none; 2; 2 3; 2 2; 1 1 1; 2 2 2; 50%; 2 50% 1; -1; 1; 1px
translate|none; 10px; 10% 5px; 1px 2px 3px; 1px 0; 0 0 1px; 1px 2px 10%; 0; calc(10% + 1px) 1em
ruby-align|start; center; space-between; space-around; auto
ruby-overhang|auto; none
ruby-position|over; under; alternate; alternate over; under alternate; inter-character
scroll-axis-lock|auto; none
scroll-behavior|auto; smooth; instant
scroll-initial-target|none; nearest
scroll-margin|0; 1px; 1px 2px; 1px 2px 3px 4px; -1px; 10%
scroll-margin-top scroll-margin-inline-start|0; 1px; -1em; 10%; auto
scroll-margin-block scroll-margin-inline scroll-padding-block scroll-padding-inline|1px; 1px 2px
scroll-marker-group|none; before; after; before links; after tabs
scroll-padding|@sticky
scroll-padding-left scroll-padding-block-end|auto; 10px; 10%; -1px
scroll-snap-align|none; start; center; end; start end; start start; none center; left
scroll-snap-stop|normal; always
scroll-snap-type|none; x; y; block; inline; both; x mandatory; y proximity; both mandatory; mandatory; mandatory x
scroll-target-group|none; auto
scroll-timeline|none; --a; --a x; --a inline, --b; a
scroll-timeline-axis view-timeline-axis|block; inline; x; y; x, y
scroll-timeline-name view-timeline-name timeline-trigger-name|none; --a; --a, --b; a
scrollbar-color|auto; red blue; red; currentcolor transparent; dark; light
scrollbar-gutter|auto; stable; stable both-edges; both-edges stable; both-edges; always
scrollbar-width|auto; thin; none; 5px
shape-image-threshold|@num
shape-margin|@len; @pct
shape-outside|@shape; url(a.png); linear-gradient(red, blue); border-box; content-box
size|auto; a4; landscape
speak|auto; none; normal; spell-out; digits; literal-punctuation; no-punctuation
stroke-dasharray|none; 1; 1 2; 1px, 2%; 1, 2 3; -1; 0
stroke-dashoffset|0; 1; 1px; 1%; -1; calc(1px + 1px)
stroke-linecap|butt; round; square; none
stroke-linejoin|miter; round; bevel; miter-clip; arcs
stroke-miterlimit|4; 1; 0; 1.5; -1
stroke-width|0; 1; 1px; 1%; -1; calc(1px + 1em)
tab-size|8; 0; 2.5; 10px; -1; 1em; auto; 10%
table-layout|auto; fixed; none
text-align|start; end; left; right; center; justify; match-parent; -webkit-left; -webkit-right; -webkit-center; -webkit-match-parent; -webkit-auto; justify-all; auto
text-align-last|auto; start; end; left; right; center; justify; match-parent
text-anchor|start; middle; end; center
text-autospace|normal; no-autospace; auto; ideograph-alpha; ideograph-numeric; ideograph-alpha ideograph-numeric; insert
text-box|normal; none; trim-both cap alphabetic; trim-start text; cap alphabetic; trim-end; trim-both; auto; text
text-box-edge|auto; text; cap alphabetic; ex; ex text; text alphabetic; cap; text text; alphabetic
text-box-trim|none; trim-start; trim-end; trim-both; both
text-combine-upright|none; all; digits; digits 2
text-decoration|none; underline; underline red; underline wavy red 2px; line-through overline; underline from-font; red; dotted; underline underline; underline solid auto currentcolor; blink; spelling-error; overline 10%; inherit; none solid
text-decoration-color|@color
text-decoration-inset|0; auto; 1px; 1px 2px
text-decoration-line|none; underline; overline; line-through; blink; underline overline; overline underline; line-through underline overline; none underline; spelling-error; grammar-error; underline underline
text-decoration-skip-ink|auto; none; all
text-decoration-style|solid; double; dotted; dashed; wavy; none; -moz-none
text-decoration-thickness|auto; from-font; 1px; 10%; 1em; calc(1px + 5%); -1px
text-emphasis|none; dot; filled dot red; "x" blue; open; red; filled; sesame open; circle currentcolor
text-emphasis-position|over; under; over right; right over; under left; left; auto; over left
text-emphasis-style|none; filled; open; dot; circle; double-circle; triangle; sesame; filled dot; open sesame; dot open; "x"; "xy"; ""
text-fit|none; grow; shrink; grow consistent; shrink per-line 10%
text-indent|0; 1em; 10%; -5px; 1em hanging; hanging 1em; 1em each-line; hanging each-line 1em; hanging; calc(10% + 1px)
text-justify|auto; none; inter-word; inter-character; distribute
text-orientation|mixed; upright; sideways; sideways-right
text-overflow|clip; ellipsis; "x"; clip ellipsis; fade; ellipsis-word
text-rendering|auto; optimizespeed; optimizeLegibility; geometricPrecision; none
text-shadow|none; 1px 1px; 1px 1px 2px red; red 1px 1px; 1px 1px red, 2px 2px; 1px; 1px 1px 1px 1px; 1px 1px -1px; inset 1px 1px
text-size-adjust|auto; none; 100%; 50%; -1%; 0; calc(50%); 10px
text-spacing-trim|normal; space-all; space-first; trim-start; trim-both; trim-all; auto
text-transform|none; capitalize; uppercase; lowercase; full-width; full-size-kana; uppercase full-width; full-size-kana full-width lowercase; math-auto; uppercase lowercase
text-underline-offset|auto; 1px; 10%; -1em; calc(1px + 5%); from-font
text-underline-position|auto; under; left; right; under left; right under; from-font; from-font left; left right; alphabetic
text-wrap|wrap; nowrap; balance; pretty; stable; nowrap balance; balance wrap; auto; wrap auto
text-wrap-mode|wrap; nowrap; auto
text-wrap-style|auto; balance; pretty; stable; avoid-orphans
timeline-scope|none; --a; --a, --b; all
timeline-trigger|none; --a view()
top right|auto; 1px; 10%; calc(10% + 1px); max(1px, 10%)
touch-action|auto; none; manipulation; pan-x; pan-y; pan-left; pan-right; pan-up; pan-down; pinch-zoom; pan-x pan-y; pan-y pan-x pinch-zoom; pan-left pan-up; pan-x pan-left; none auto
transform|none; translate(10px); translate(10px, 20%); translate(10px, 0); translateX(1em); translatey(-5px); translateZ(1px); translate3d(1px, 2px, 3px); scale(2); scale(2, 3); scale(50%); scaleX(2); scaleY(.5); scaleZ(2); scale3d(1, 2, 3); rotate(45deg); rotate(0); rotate(.25turn); rotateX(1rad); rotateY(10grad); rotateZ(5deg); rotate3d(1, 1, 0, 45deg); skew(10deg); skew(10deg, 5deg); skewX(1deg); skewY(2deg); matrix(1, 0, 0, 1, 10, 20); matrix3d(1,0,0,0,0,1,0,0,0,0,1,0,5,6,7,1); perspective(10px); perspective(none); perspective(0); translate(1px) rotate(90deg) scale(2); translate(calc(10% + 1px)); rotate(45); translate(1px 2px); scale(1,2,3); matrix(1,0,0,1,1px,2)
transform-box|view-box; fill-box; border-box; content-box; stroke-box; padding-box
transform-origin|center; left; top; top left; 10px; 10% 20px; 10px 20px 30px; left 5px; 5px left; right bottom 1em; bottom; 50% 50% 0; 1px 2px 3%; left right; 0 0
transform-style|flat; preserve-3d; auto
transition|none; all 1s; width 1s; width 1s ease-in 2s; width 1s, height 2s; 1s; all; none 1s; none, width 1s; width 1s allow-discrete; allow-discrete display 1s normal; foo 1s; --a 1s; margin 1s linear; 1s 2s 3s; all 0s ease 0s; width 1s steps(2, start); opacity .3s cubic-bezier(.4,0,.2,1)
transition-behavior|normal; allow-discrete; normal, allow-discrete; none
transition-duration|@time; auto
transition-property|none; all; width; width, height; none, width; foo; --a; margin; WIDTH; all, opacity; "a"; -webkit-transform; inherit, width
trigger-scope|none; all; --a
unicode-bidi|normal; embed; isolate; bidi-override; isolate-override; plaintext; -webkit-isolate; -webkit-plaintext
user-select -webkit-user-select|auto; text; none; contain; all
vector-effect|none; non-scaling-stroke; non-scaling-size; fixed-position
vertical-align|baseline; sub; super; top; text-top; middle; bottom; text-bottom; 10px; 10%; -1em; -webkit-baseline-middle; calc(10% + 1px); center; 0
view-timeline|none; --a; --a x; --a inline 10px
view-timeline-inset|auto; 10px; 10% auto
view-transition-class|none; a; a b
view-transition-group|normal; contain; nearest; a
view-transition-name|none; a; auto; match-element; "a"
view-transition-scope|none; all
visibility|visible; hidden; collapse; none
white-space|normal; nowrap; pre; pre-wrap; pre-line; break-spaces; collapse; preserve nowrap; preserve; wrap; nowrap preserve; preserve-breaks; balance; collapse wrap; preserve-spaces nowrap
white-space-collapse|collapse; preserve; preserve-breaks; preserve-spaces; break-spaces; discard
will-change|auto; transform; transform, opacity; scroll-position; contents; foo; will-change; none; auto, transform; Transform; --a; inherit
window-drag|none; move
word-break|normal; break-all; keep-all; break-word; auto-phrase; manual
writing-mode|horizontal-tb; vertical-rl; vertical-lr; sideways-rl; sideways-lr; tb; tb-rl; lr; lr-tb; rl; rl-tb
z-index|@int
zoom|normal; 1; 2; 150%; 0; -1; reset; calc(1 + 1); 50.5%
-webkit-border-horizontal-spacing -webkit-border-vertical-spacing|1px; 1em; -1px
-webkit-box-align|stretch; start; center; end; baseline; flex-start
-webkit-box-decoration-break|slice; clone
-webkit-box-direction|normal; reverse
-webkit-box-flex|0; 1; 2.5; -1
-webkit-box-ordinal-group|1; 2; 0
-webkit-box-orient|horizontal; vertical; inline-axis; block-axis
-webkit-box-pack|start; center; end; justify; space-between
-webkit-box-reflect|none; below; below 10px; left 5% url(a.png); right 0 linear-gradient(red, blue)
-webkit-font-smoothing|auto; none; antialiased; subpixel-antialiased
-webkit-locale|auto; "en"; en
-webkit-mask-box-image|none; url(a.png) 10 stretch
-webkit-print-color-adjust|economy; exact
-webkit-rtl-ordering|logical; visual
-webkit-tap-highlight-color|@color
-webkit-text-combine|none; horizontal
-webkit-text-fill-color -webkit-text-stroke-color|@color
-webkit-text-security|none; disc; circle; square
-webkit-text-stroke|1px red; red; 2px; red thin; medium; none
-webkit-text-stroke-width|@width
-webkit-user-drag|auto; none; element
-webkit-user-modify|read-only; read-write; read-write-plaintext-only
-webkit-touch-callout -webkit-overflow-scrolling -moz-osx-font-smoothing -ms-overflow-style behavior -moz-appearance -ms-filter|none; default; touch; auto; grayscale; button
--a|1px; a b; ""; {a:b}; ;;  x  /**/ y ; inherit; var(--b)
`;
// The contexts of the other lists: a declaration, a selector, a rule, and a media query.
const COLORS = `aliceblue; rebeccapurple; grey; lightgoldenrodyellow; AccentColor; AccentColorText; ActiveText; ButtonBorder; ButtonFace; ButtonText; Canvas; CanvasText; Field; FieldText; GrayText; Highlight; HighlightText; LinkText; Mark; MarkText; SelectedItem; SelectedItemText; VisitedText; ActiveBorder; ActiveCaption; AppWorkspace; Background; ButtonHighlight; ButtonShadow; CaptionText; InactiveBorder; InactiveCaption; InactiveCaptionText; InfoBackground; InfoText; Menu; MenuText; Scrollbar; ThreeDDarkShadow; ThreeDFace; ThreeDHighlight; ThreeDLightShadow; ThreeDShadow; Window; WindowFrame; WindowText; -webkit-link; -webkit-focus-ring-color; -webkit-text; -webkit-activelink; #abc; #ABCD; #abcde; #gggggg; rgb(255 0 0); rgb(255, 0, 0); rgb(100%, 0%, 50%); rgb(100%, 0, 0); rgb(300, -5, 0); rgb(1.6 2.4 3.5); rgb(none 0 0); rgb(0 0 0 / none); rgb(1, 2, 3, 50%); rgb(1 2 3 4); rgb(10% 20 30); rgba(1 2 3 / .123); rgba(0,0,0,0); rgb(calc(1 + 1) 2 3); rgb(from red r g b); rgb(from red b g r / .5); rgb(from currentcolor r g b); rgb(from red calc(r / 2) g b); hsl(0 100% 50%); hsl(120, 100%, 25%, .5); hsl(1turn 50% 50%); hsl(100grad 50 50); hsl(none 50% 50%); hsl(0 200% 50%); hsl(from red h s l); hsl(from red calc(h + 120) s l); hwb(0 0% 0%); hwb(120deg 20% 30% / 50%); hwb(0 100% 100%); hwb(0, 0%, 0%); hwb(from red h w b); lab(50% 20 -30); lab(50 20 -30 / .5); lab(none 0 0); lab(150% 200 0); lab(-5 0 0); lab(50% 50% -50%); lab(from red l a b); lch(50% 30 120deg); lch(50 30 -60); lch(50 -5 0); lch(from red l c h); oklab(.5 .1 -.1); oklab(50% 20% 0 / 25%); oklab(from red l a b); oklch(.5 .1 120); oklch(150% .1 0); oklch(50% 50% none); oklch(from red l c h); oklch(from red calc(l * .5) c h); color(srgb 1 0 0); color(srgb 100% 0% 50% / .5); color(srgb 1 0); color(srgb-linear .5 .5 .5); color(display-p3 1 0 0); color(display-p3-linear 1 0 0); color(a98-rgb 1 0 0); color(prophoto-rgb 1 0 0); color(rec2020 1 0 0); color(xyz .1 .2 .3); color(xyz-d50 .1 .2 .3); color(xyz-d65 .1 .2 .3); color(foo 1 0 0); color(--a 1 0 0); color(srgb none 2 -1); color(from red srgb r g b); color(from red display-p3 r g b); color-mix(in srgb, red, blue); color-mix(in srgb, red 25%, blue); color-mix(in srgb, red 20%, blue 20%); color-mix(in srgb, red 0%, blue 0%); color-mix(in oklab, red, blue); color-mix(in lab, red, transparent); color-mix(in oklch, red, blue); color-mix(in lch longer hue, red, blue); color-mix(in hsl, red, blue); color-mix(in hsl shorter hue, red, 30% blue); color-mix(in hwb increasing hue, red, blue); color-mix(in xyz, red, blue); color-mix(in display-p3, red, blue); color-mix(in srgb, currentcolor, red); color-mix(red, blue); color-mix(in srgb, red, green, blue); color-mix(in srgb, red); light-dark(red, blue); light-dark(red); contrast-color(red); contrast-color(#eee); contrast-color(currentcolor); device-cmyk(0 1 1 0); color-contrast(red vs blue, green); alpha(from red / .5); color-layers(red, blue)`;
const GRADIENTS = `linear-gradient(red, blue); linear-gradient(to right, red, blue); linear-gradient(to bottom, red, blue); linear-gradient(to top left, red, blue); linear-gradient(to left top, red, blue); linear-gradient(45deg, red, blue); linear-gradient(0, red, blue); linear-gradient(180deg, red, blue); linear-gradient(.5turn, red, blue); linear-gradient(red); linear-gradient(red 10%, blue 20px); linear-gradient(red 10% 20%, blue); linear-gradient(red, 30%, blue); linear-gradient(red, 30%); linear-gradient(in oklab, red, blue); linear-gradient(in srgb, red, blue); linear-gradient(in hsl longer hue, red, blue); linear-gradient(to right in oklch, red, blue); linear-gradient(in oklch to right, red, blue); linear-gradient(top, red, blue); linear-gradient(red, calc(10% + 5px), blue); linear-gradient(currentcolor, transparent 1em); linear-gradient(color(display-p3 1 0 0), blue); repeating-linear-gradient(red, blue 10px); repeating-linear-gradient(90deg, red 0 1px, blue 1px 2px); radial-gradient(circle, red, blue); radial-gradient(ellipse, red, blue); radial-gradient(circle 10px, red, blue); radial-gradient(10px, red, blue); radial-gradient(10px 20%, red, blue); radial-gradient(closest-side, red, blue); radial-gradient(closest-corner circle, red, blue); radial-gradient(circle farthest-corner at center, red, blue); radial-gradient(ellipse farthest-corner, red, blue); radial-gradient(at left 10px, red, blue); radial-gradient(circle at 10px 20px in oklab, red, blue); radial-gradient(circle 10%, red, blue); radial-gradient(farthest-side at right 10px bottom 5px, red, blue); repeating-radial-gradient(red, blue 10px); conic-gradient(red, blue); conic-gradient(from 45deg, red, blue); conic-gradient(from 0deg, red, blue); conic-gradient(at 10px 20%, red, blue); conic-gradient(from 1rad at left top, red, blue); conic-gradient(red 0deg 90deg, blue 0); conic-gradient(red 25%, blue 50%); conic-gradient(red 10px, blue); conic-gradient(from 45deg in hsl, red, blue); repeating-conic-gradient(red, blue 10deg); repeating-conic-gradient(#000 0% 25%, #fff 0% 50%); -webkit-linear-gradient(left, red, blue); -webkit-linear-gradient(45deg, red, blue); -webkit-linear-gradient(top left, red, blue); -webkit-radial-gradient(center, circle cover, red, blue); -webkit-radial-gradient(50% 50%, 10px 20px, red, blue); -webkit-repeating-linear-gradient(top, red, blue 10px); -webkit-gradient(linear, 0 0, 0 100%, color-stop(0.5, red), color-stop(1, blue)); -webkit-gradient(radial, 10 10, 0, 10 10, 20, from(red), to(blue)); -moz-linear-gradient(red, blue)`;
const LENGTHS = `1px; 1em; 1rem; 1ex; 1rex; 1cap; 1rcap; 1ch; 1rch; 1ic; 1ric; 1lh; 1rlh; 1vw; 1svw; 1lvw; 1dvw; 1vh; 1svh; 1lvh; 1dvh; 1vi; 1svi; 1lvi; 1dvi; 1vb; 1svb; 1lvb; 1dvb; 1vmin; 1svmin; 1lvmin; 1dvmin; 1vmax; 1svmax; 1lvmax; 1dvmax; 1cqw; 1cqh; 1cqi; 1cqb; 1cqmin; 1cqmax; 1cm; 1mm; 1Q; 1in; 1pt; 1pc; 1PX; calc(1px * 2); calc(2 * 3em); calc(10px / 4); calc(10px / 0); calc(1px / 0 * 0); calc(1px * 1px); calc(1px + 1); calc((1px + 2px) * 3); calc(1px + (2em - 1px)); calc(100px - 2 * 10px); calc(1px+2px); calc(1px - -1px); calc(50% + 1px + 10%); calc(1px + calc(2px)); calc(-1px); calc(infinity * 1px); calc(pi * 1px); calc(e * 1em); calc(100vw / 1px * 1px); -webkit-calc(1px + 1px); min(1px, 2em, 3%); min(1px); min(); max(10px, 5px); max(1em, 10%); clamp(1px, 10px, 5px); clamp(none, 10px, 5px); clamp(1px, 50%, none); clamp(1px, 2px); round(10.4px, 1px); round(up, 11px, 5px); round(down, 14px, 5px); round(to-zero, -14px, 5px); round(nearest, 12.5px, 5px); round(1px, 0px); round(10%, 5px); mod(18px, 5px); mod(-18px, 5px); rem(-18px, 5px); mod(10%, 3px); calc(sin(30deg) * 10px); calc(cos(0) * 10px); calc(tan(45deg) * 10px); calc(asin(1) / 1rad * 1px); calc(atan2(1px, 1px) / 1deg * 1px); calc(pow(2, 3) * 1px); calc(sqrt(9) * 1px); hypot(3px, 4px); calc(log(8, 2) * 1px); calc(exp(0) * 1px); abs(-5px); calc(sign(-5px) * 1px); abs(10% - 5px); calc(1px * sign(1em - 5px)); progress(5px, 0px, 10px); calc(progress(5px, 0px, 10px) * 10px); calc(1px * sibling-index()); calc(1px * sibling-count()); random(1px, 1px); if(style(--a: 1): 1px; else: 2px); attr(data-a px, 3px); env(safe-area-inset-top); env(foo, 4px); anchor(top, 1px)`;
const SELECTORS = `*; a; A; #a; .a; a b; a > b; a + b; a ~ b; a || b; a, b; svg|a; *|a; |a; [a]; [a=b]; [a="b"]; [a~=b]; [a|=b]; [a^=b]; [a$=b]; [a*=b]; [a=b i]; [a=b s]; [a=b x]; [*|a]; &; & a; > a; :root; :scope; :empty; :first-child; :last-child; :only-child; :first-of-type; :last-of-type; :only-of-type; :nth-child(2); :nth-child(2n+1); :nth-child(odd); :nth-child(even); :nth-child(-n + 3); :nth-child(n of .a); :nth-last-child(2); :nth-of-type(2n); :nth-last-of-type(2); :nth-child(+ 2n); :nth-child(foo); :not(a); :not(a, b); :not(); :is(a, b); :is(); :is(a, :foo); :where(a); :has(a); :has(> a); :has(+ a, b); :has(:has(a)); :matches(a); :-webkit-any(a, b); :any(a); :hover; :active; :focus; :focus-visible; :focus-within; :link; :visited; :any-link; :-webkit-any-link; :local-link; :target; :target-within; :target-current; :target-before; :target-after; :lang(en); :lang("en", de); :lang(*-a); :dir(ltr); :dir(rtl); :dir(foo); :enabled; :disabled; :read-only; :read-write; :placeholder-shown; :default; :checked; :unchecked; :indeterminate; :valid; :invalid; :user-valid; :user-invalid; :in-range; :out-of-range; :required; :optional; :blank; :autofill; :-webkit-autofill; :defined; :host; :host(a); :host-context(a); :has-slotted; :state(a); :--a; :fullscreen; :-webkit-full-screen; :-webkit-full-page-media; :modal; :popover-open; :open; :closed; :picture-in-picture; :playing; :paused; :seeking; :buffering; :stalled; :muted; :volume-locked; :current; :past; :future; :active-view-transition; :active-view-transition-type(a); :interest-source; :interest-target; :heading; :heading(1, 2); :window-inactive; :horizontal; :vertical; :xr-overlay; :-internal-autofill-selected; :-webkit-drag; :foo; :-moz-focusring; :-ms-input-placeholder; :hover::before; ::before; :before; ::after; :after; ::first-line; :first-line; ::first-letter; :first-letter; ::marker; ::selection; ::placeholder; ::-webkit-input-placeholder; ::-moz-placeholder; ::-moz-selection; ::file-selector-button; ::-webkit-file-upload-button; ::backdrop; ::cue; ::cue(b); ::slotted(a); ::part(a); ::part(a b); ::highlight(a); ::target-text; ::spelling-error; ::grammar-error; ::search-text; ::details-content; ::picker(select); ::picker-icon; ::checkmark; ::select-fallback-button; ::column; ::column::scroll-marker; ::scroll-marker; ::scroll-marker-group; ::scroll-button(*); ::scroll-button(left); ::interest-hint; ::view-transition; ::view-transition-group(a); ::view-transition-old(*); ::view-transition-new(a); ::view-transition-image-pair(a); ::-webkit-scrollbar; ::-webkit-scrollbar-thumb; ::-webkit-scrollbar-track; ::-webkit-scrollbar-button; ::-webkit-scrollbar-corner; ::-webkit-scrollbar-track-piece; ::-webkit-resizer; ::-webkit-scrollbar-thumb:hover; ::-webkit-scrollbar-button:vertical:start:decrement; ::-webkit-scrollbar-track:not(:active); ::-webkit-scrollbar-corner:window-inactive; ::-webkit-resizer:hover; ::-webkit-scrollbar-thumb:focus; :start; :no-button; :corner-present; ::-webkit-search-cancel-button; ::-webkit-search-decoration; ::-webkit-inner-spin-button; ::-webkit-outer-spin-button; ::-webkit-slider-thumb; ::-webkit-slider-runnable-track; ::-webkit-progress-bar; ::-webkit-progress-value; ::-webkit-meter-bar; ::-webkit-meter-optimum-value; ::-webkit-details-marker; ::-webkit-calendar-picker-indicator; ::-webkit-datetime-edit; ::-webkit-color-swatch; ::-webkit-foo; ::-moz-range-thumb; ::foo; ::before::after; ::before::marker; ::before:hover; ::after:empty; ::slotted(a)::before; ::part(a):hover; ::part(a)::before; ::part(a) b; a:not(::before); ::first-line::first-letter; a b:nth-child(2 of .a, b); .\\31 a; #\\#; a.b#c[d]:e; a >> b; a /deep/ b; ..a; a{; a,; , a`;
const RULES = `@media screen { a { top: 0 } }; @media (min-width:1px) and (max-width : 5em) { a { top: 0 } }; @supports (display:grid) { a { top: 0 } }; @supports not (foo:bar) { a { top: 0 } }; @layer a; @layer a, b.c; @layer a { b { top: 0 } }; @layer { b { top: 0 } }; @container (min-width: 1px) { a { top: 0 } }; @container b (width > 1px) and style(--a: b) { a { top: 0 } }; @container not (width) { a { top: 0 } }; @container b { a { top: 0 } }; @container scroll-state(stuck: top) { a { top: 0 } }; @scope (a) to (b) { c { top: 0 } }; @scope { c { top: 0 } }; @starting-style { a { top: 0 } }; @keyframes a { from { top: 0 } 50%, 60% { top: 1px } to { top: 2px } }; @keyframes "a b" { }; @-webkit-keyframes a { }; @keyframes none { }; @font-face { font-family: a; src: url(b) }; @font-face { font-family: "a b"; src: local(c), url(d) format("woff2") tech(variations); font-weight: 100 900; font-display: swap; unicode-range: U+0-FF, u+4?? }; @font-face { }; @font-face { ascent-override: 90%; descent-override: normal; line-gap-override: 0%; size-adjust: 110%; font-stretch: 50% 100%; font-style: oblique 0deg 10deg; font-feature-settings: "kern"; font-variation-settings: "wght" 1; foo: bar }; @counter-style a { system: cyclic; symbols: "x" "y"; suffix: " " }; @counter-style a { system: extends decimal; prefix: "("; range: 1 5, 7 infinite; pad: 3 "0"; fallback: disc; negative: "-"; speak-as: auto; additive-symbols: 5 "V", 1 "I" }; @counter-style decimal { }; @property --a { syntax: "<length>"; inherits: false; initial-value: 1px }; @property --a { syntax: "*"; inherits: true }; @property a { }; @property --a { syntax: "<length>"; inherits: false }; @page { margin: 1cm }; @page a:first { size: A4 landscape; @top-left { content: "x" } }; @page :left, :right { margin: 0 }; @namespace url(a); @namespace a "b"; @import url(a); @import "a" layer(b) supports(display: grid) screen; @import "a" layer; @charset "a"; @font-feature-values a { @styleset { b: 1 } }; @font-palette-values --a { font-family: b; base-palette: 1; override-colors: 0 red }; @position-try --a { top: 0; color: red }; @position-try a { top: 0 }; @view-transition { navigation: auto }; @function --a(--b) { result: 1px }; @mixin --a { top: 0 }; @when (width) { }; @document url(a) { }; @color-profile --a { src: url(b) }; @custom-media --a (width); @custom-selector :--a b; @route a; @foo { a { top: 0 } }; a { top: 0; & b { left: 0 } }; a { color: red; foo: bar; COLOR: BLUE }; a { }; a,b>c { top: 0 !important }; a { --b:  c d ; }; a { @media print { top: 0 } }; a { @layer b { top: 0 } }; a { margin: 1px; margin-top: 2px }; a { background: red; background-image: none }; a { top: 0; top: foo; }; :foo { top: 0 }; a, :foo { top: 0 }; a:is(b, :foo) { top: 0 }`;
const MEDIA = `all; screen; print; only screen; not print; speech; tv; foo; (width); (width: 800px); (width = 800px); (width > 1px); (1px < width <= 800px); (min-width: 1px); (max-width: 1px); (min-width: 50em); (min-width: calc(1px + 1em)); (width: -1px); (height); (min-height: 1px); (aspect-ratio); (aspect-ratio: 4/3); (aspect-ratio > 1); (min-aspect-ratio: 1/1); (orientation: landscape); (orientation: portrait); (orientation); (resolution); (resolution: 1dppx); (min-resolution: 96dpi); (min-resolution: 2x); (max-resolution: 10dpcm); (resolution: infinite); (-webkit-min-device-pixel-ratio: 1); (-webkit-device-pixel-ratio: 1); (-webkit-max-device-pixel-ratio: 1.5); (min--moz-device-pixel-ratio: 1); (device-width); (min-device-width: 1px); (device-height); (device-aspect-ratio: 1); (color); (color: 8); (min-color: 1); (color-index); (color-index: 0); (monochrome); (monochrome: 0); (color-gamut: srgb); (color-gamut: p3); (color-gamut: rec2020); (dynamic-range: standard); (dynamic-range: high); (video-dynamic-range: standard); (grid); (grid: 0); (grid: 1); (scan: progressive); (update: fast); (update: none); (update); (overflow-block: scroll); (overflow-block: none); (overflow-inline: scroll); (hover); (hover: hover); (hover: none); (any-hover: hover); (pointer); (pointer: fine); (pointer: coarse); (any-pointer: fine); (prefers-color-scheme: light); (prefers-color-scheme: dark); (prefers-color-scheme); (prefers-reduced-motion); (prefers-reduced-motion: no-preference); (prefers-reduced-motion: reduce); (prefers-contrast); (prefers-contrast: no-preference); (prefers-contrast: more); (prefers-reduced-transparency); (prefers-reduced-transparency: no-preference); (prefers-reduced-data); (prefers-reduced-data: no-preference); (forced-colors); (forced-colors: none); (inverted-colors); (inverted-colors: none); (scripting); (scripting: enabled); (scripting: none); (display-mode: browser); (display-mode: standalone); (display-mode: fullscreen); (device-posture: continuous); (horizontal-viewport-segments: 1); (vertical-viewport-segments: 1); (-webkit-transform-3d); (transform-3d); (-webkit-transform-2d); (-webkit-animation); (-webkit-transition); (shape: rect); (environment-blending: opaque); (nav-controls); (video-color-gamut: srgb); (foo); (foo: bar); (width) and (height); (width) and (foo); (width) or (height); (width) or (foo); not (width); not (foo); not (width: 1px); ((width)); (not (width: 1px)); (width) and (height) or (color); screen and (width); screen, print; foo, (width); screen and; and (width); (width; ((width) and (height)) or (foo); only (width); not screen and (width: 1px); SCREEN AND (MIN-WIDTH: 1PX); (min-width:1px)and (height); env(foo); (width: env(foo))`;
