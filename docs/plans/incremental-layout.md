# Incremental layout: measurements and plan

2026-12-18. This document has measurements and a plan. It changes no code of the engine.

## 1. The result

- A change that needs layout runs the box tree, the layout, and the display list of the full document. On a page
  whose styles are incremental, this is 61 % to 93 % of the time of the change (`hn`, `sina-news`, `bbc-news`,
  `login.html`).
- The layout visits all boxes. A change can touch 0.15 % to 24 % of them on the large pages (section 3.5).
- A key press in a text field runs a full layout. On `hn` it costs 4.7 ms, and a change of a color costs 0.29 ms.
- On 5 of the 8 saved real pages, each change computes all styles, and then a full layout follows. These pages
  have `:has()` in their style sheets. There the cascade is 27 % to 59 % of a change, and the layout only
  8 % to 33 %. An incremental layout alone saves little on these pages.
- In the layout, most time goes to inline layout and to intrinsic widths. On `hn` the intrinsic widths of
  nested table cells are 69 % of the time of a change.
- A scroll runs no layout in the engine. A scroll ran a layout on `sina-news` and `bbc-news` because the scripts of
  these pages change the document when it scrolls.
- The login pages are fast now: a change costs 80 to 390 microseconds on this machine. The first use does not
  need incremental layout. Normal web pages need it.

The recommendation is in section 7. In short: first make a key press in a text field and a full style pass
without a change of a layout property keep the fragment tree (small work). Then keep the intrinsic widths between
passes. Then keep the box tree and the results of `layout_box` between passes, with dirty marks. Do not start
with a layout in place with relayout boundaries: it touches each layout mode and has the highest risk.

## 2. Method

**Machine.** Apple M2 Ultra (24 cores), macOS, rustc 1.100.1, release build (`opt-level = 3`). Other work ran on the
machine: the load average was 6 to 28. A difference below 10 % between two runs is not a result. The device of
QingOS (riscv64 or arm64) is about 5 to 10 times slower. This document has no number from the device.

**Programs.**

- `cargo run --release -p gloria-ref --example update_time` (`docs/performance.md`, "The update of a page after a
  small change").
- `cargo run --release -p gloria-ref --example layout_measure -- --portal crates/gloria-ref/pages/*.html`
- `cargo run --release -p gloria-ref --example layout_measure -- --replay acceptance-pages/NAME ...` for the saved
  real pages of `docs/acceptance.md`. They are not in the repository.
- `/usr/bin/sample` for the split into stages (section 3.6): `layout_measure --width 480 --only CHANGE --seconds 10`,
  sampled for 5 seconds.

`layout_measure` (`crates/gloria-ref/examples/layout_measure.rs`) uses `CosmicText`. The clock does not move, so
no timer and no animation runs. The viewport is 480 by 800 and 1280 by 800. Each change has rounds: a round makes
the change or takes it back, calls `Page::pump`, and reads the display list. The tables show the median time of
the rounds that make the change, in microseconds.

**The changes.**

| Name | What the round does |
|---|---|
| `full` | The width of the viewport changes by one pixel. All styles, the box tree, the layout, and the display list are new. This is the first layout without the load. |
| `type` | `KeyDown`, `Text`, and `KeyUp` type one character into the first visible text field (the next round deletes it). |
| `color` | A class sets `color` on the deepest visible block element that has text. |
| `height` | A class sets `padding-bottom` on the same element. |
| `append` | A script appends a copy of the last child to the element with the most children (a list). |
| `hover` | The pointer moves between two points in different elements. |
| `scroll` | A wheel event scrolls the viewport by 100 pixels. |
| `clock` | A script changes the text of a `span` in the deepest block element (a clock). |

`portal` is the login page of `crates/gloria-ref/tests/portal.rs` with the form shown and without the script.

**The counters.** `boxes` is the change of `gloria::work::boxes()` in one round: the fragments that the layout made
plus its questions for intrinsic widths. `min` is the number of nodes that an incremental layout must visit at
least: the ancestors of the changed node, the siblings after each ancestor, and the nodes of the changed subtree.
`min` counts DOM nodes, also text nodes with white space. It is a lower bound, not a target.

**Limits of the method.** A saved page replays its files. On `sina-news` and `bbc-news` the key press did not
change the value of the field (the note line of the output), so their `type` numbers measure only the events.
`wikipedia-article` and `mdn-article` have no visible text field at 480.

## 3. The numbers

### 3.1 `update_time`

Three runs one after the other, load average about 6. Times in microseconds.

| Page | full | hover | class | class (pad) |
|---|---:|---:|---:|---:|
| `article.html` | 416, 417, 418 | 31, 31, 31 | 289, 294, 295 | |
| `chinese.html` | 315, 340, 338 | 26, 27, 27 | 253, 252, 250 | |
| `login.html` | 439, 383, 418 | 26, 25, 27 | 261, 252, 256 | |
| `grid.html` | 454, 454, 463 | 27, 27, 27 | 293, 294, 294 | |
| `features.html` | 397, 393, 371 | 35, 34, 34 | 257, 259, 263 | |
| `paint.html` | 283, 289, 286 | 42, 42, 42 | 148, 147, 149 | |
| `spinner.html` | 207, 209, 209 | 29, 29, 29 | 99, 100, 99 | |
| generated (5156 elements) | 27247, 28299, 27422 | 2998, 3201, 3267 | 1829, 1841, 1896 | 12147, 12080, 12028 |

On the generated page, `class (pad)` needs layout and costs 6.5 times `class`, which needs only paint.

### 3.2 Small pages, width 480

Median microseconds. `-`: the page has no such element, or it cannot scroll.

| Page | Elements | full | type | color | height | append | hover | scroll | clock |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `portal` | 10 | 117 | 108 | 29 | 79 | 111 | 12 | - | 90 |
| `login.html` | 38 | 452 | 327 | 46 | 309 | 386 | 25 | - | 316 |
| `article.html` | 55 | 439 | - | 40 | 323 | 403 | 30 | 48 | 349 |
| `features.html` | 48 | 469 | 345 | 59 | 298 | 388 | 33 | 74 | 322 |
| `grid.html` | 32 | 488 | 407 | 39 | 378 | 434 | 26 | - | 394 |
| `multicol.html` | 60 | 405 | - | 44 | 245 | 327 | 36 | 59 | 273 |
| `ruby.html` | 92 | 648 | - | 54 | 516 | 543 | 40 | - | 537 |
| `vertical.html` | 35 | 304 | - | 34 | 217 | 239 | 24 | - | 233 |
| `counters.html` | 130 | 838 | - | 72 | 584 | 634 | 65 | 104 | 604 |
| `linebreak.html` | 78 | 907 | - | 57 | 733 | 790 | 44 | 76 | 808 |

At width 1280 each number of these pages is within 10 % of the number at 480.

### 3.3 Saved real pages

Width 480, median microseconds:

| Page | Elements | full | type | color | height | append | hover | scroll | clock |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `github-login` | 130 | 5947 | 2658 | 2398 | 2439 | 2708 | 2384 | - | 2390 |
| `discourse-login` | 283 | 12607 | 20915 | 4885 | 4928 | 6472 | 5053 | - | 5442 |
| `hn` | 768 | 7799 | 4717 | 294 | 4672 | 4926 | 242 | 459 | 4779 |
| `sina-news` | 3780 | 38731 | 2180 | 2464 | 15061 | 36351 | 21951 | 20112 | 18741 |
| `wikipedia-article` | 4144 | 43708 | - | 43398 | 53172 | 52236 | 29606 | 1520 | 31331 |
| `python-docs` | 1769 | 9336 | 8862 | 8687 | 8731 | 9164 | 9063 | 766 | 9172 |
| `bbc-news` | 1250 | 19735 | 3272 | 3933 | 10718 | 15986 | 9616 | 36499 | 10689 |
| `mdn-article` | 3638 | 370663 | - | 309574 | 306398 | 321903 | 323953 | 85264 | 323879 |

Width 1280, median microseconds:

| Page | Elements | full | type | color | height | append | hover | scroll | clock |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `github-login` | 130 | 5964 | 2481 | 2261 | 2300 | 2577 | 2237 | - | 2420 |
| `discourse-login` | 254 | 11135 | 17648 | 4059 | 3878 | 4430 | 4006 | - | 4394 |
| `hn` | 768 | 8184 | 5674 | 278 | 4560 | 4844 | 207 | 416 | 4687 |
| `sina-news` | 3780 | 72614 | 3190 | 3725 | 31496 | 59683 | 3293 | 7830 | 25068 |
| `wikipedia-article` | 4144 | 41315 | 40758 | 40146 | 40136 | 41447 | 41055 | 1662 | 41197 |
| `python-docs` | 1769 | 13877 | 13633 | 13587 | 13550 | 13987 | 15062 | 1099 | 13846 |
| `bbc-news` | 1250 | 24015 | 3690 | 4425 | 12831 | 18209 | 10477 | 40683 | 13587 |
| `mdn-article` | 3638 | 366801 | - | 321874 | 322562 | 312175 | 312990 | 152170 | 306606 |

The load of the machine was high during some rounds. The minimum of `sina-news`, `full`, at 1280 is 38741, and the
minimum of `wikipedia-article`, `height`, at 480 is 36217. The output has the minimum in a column of its own.

The `styles` column of the output shows which pages compute all styles for each change: `github-login` (103 of 130
elements), `discourse-login` (250), `wikipedia-article` (3557), `python-docs` (1622), and `mdn-article` (14148),
also for `color` and `hover`. Their style sheets have `:has()`. The cascade computes all styles for a selector with
`:has()` (`docs/browser-design.md`, section 5, "The incremental update"), and after all styles a full layout runs
(`Core::update_pass` sets `layout_dirty` and drops the fragment tree).

### 3.4 The box tree and the layout, called directly

`layout_measure` calls `layout::tree::build` and `layout::layout_document` for the current tree (`split` lines of
the output; without the images of the page). Width 480, median microseconds:

| Page | Box tree | Layout | Boxes |
|---|---:|---:|---:|
| `portal` | 9 | 40 | 14 |
| `login.html` | 30 | 234 | 135 |
| `article.html` | 42 | 257 | 74 |
| `grid.html` | 27 | 322 | 296 |
| `linebreak.html` | 52 | 597 | 158 |
| `github-login` | 59 | 416 | 285 |
| `discourse-login` | 158 | 516 | 593 |
| `hn` | 304 | 3930 | 657 |
| `sina-news` | 2252 | 10619 | 2428 |
| `wikipedia-article` | 1933 | 6136 | 1721 |
| `python-docs` | 926 | 3136 | 333 |
| `bbc-news` | 509 | 5767 | 4072 |
| `mdn-article` | 13906 | 98626 | 50301 |

At 1280 these pages show more content: `wikipedia-article` has 2525 boxes and needs 15555 µs for the layout,
and `python-docs` has 715 boxes and needs 7701 µs.

### 3.5 The boxes that the layout visits

Width 480. Each cell is `boxes / min` for one round. `boxes` is the same as for a full layout: the layout does all
boxes for each change.

| Page | Boxes of one layout | type | height | append | clock |
|---|---:|---:|---:|---:|---:|
| `portal` | 14 | 14 / 14 | 14 / 18 | 15 / 5 | 14 / 16 |
| `login.html` | 135 | 135 / 29 | 147 / 28 | 141 / 16 | 135 / 26 |
| `article.html` | 74 | - | 74 / 31 | 77 / 19 | 74 / 29 |
| `counters.html` | 262 | - | 262 / 15 | 274 / 38 | 262 / 13 |
| `github-login` | 285 | 285 / 47 | 285 / 47 | 285 / 43 | 285 / 45 |
| `discourse-login` | 597 | 597 / 142 | 597 / 143 | 668 / 142 | 597 / 139 |
| `hn` | 657 | 657 / 12 | 657 / 36 | 663 / 16 | 663 / 33 |
| `sina-news` | 2451 | - | 2451 / 307 | 2458 / 202 | 2458 / 305 |
| `wikipedia-article` | 1721 | - | 1721 / 55 | 1723 / 79 | 1721 / 53 |
| `python-docs` | 333 | 333 / 27 | 333 / 59 | 333 / 45 | 333 / 54 |
| `bbc-news` | 4038 | - | 4038 / 48 | 4040 / 25 | 4040 / 46 |
| `mdn-article` | 50443 | - | 50301 / 77 | 50307 / 55 | 50301 / 68 |

`color` and `hover` made no fragment on the pages with incremental styles (`boxes` 0). `scroll` made no fragment on
`article.html`, `features.html`, `multicol.html`, `counters.html`, `linebreak.html`, `hn`, `wikipedia-article`,
`python-docs`, and `mdn-article`. On `sina-news` (480) a scroll made 2458 fragments and 1 new style; on `bbc-news`
4040 fragments and 1162 new styles. The scripts of these pages change the document after a scroll.

On the small pages, `min` is near the number of boxes: an incremental layout cannot save much there. On the large
pages, `min` is 0.15 % (`mdn-article`) to 24 % (`discourse-login`) of the boxes.

### 3.6 Where the time goes

`/usr/bin/sample`, width 480, 5 seconds of rounds of one change. Each sample goes to the innermost stage on its stack
(`Core::update_pass` and its parts). The script that splits the samples is not in the repository. Per cent of the samples of the
rounds.

- Cascade: `RuleSet::style_document` and `RuleSet::restyle`.
- Box tree: `layout::tree::build_all`.
- Layout: `layout::layout_document`.
- Display list: `paint::build::build_within`.
- Drop of the old tree: the drop of the old fragment tree.
- Scripts: the engine (`gloria_js`): the script of the change, the bindings, and the listeners and observers of the page.
- Input event: `Page::handle_event` outside of the stages above (the hit test, for example).
- Other: the remaining work of `Page::pump`, for example `metrics::measure_paint`, `paint_controls`, `input::boxes`,
  `Core::collect`, `load_style_images`.

| Page | Change | Cascade | Box tree | Layout | Display list | Drop of the old tree | Scripts | Input event | Other |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `portal` | full | 26 | 6 | 34 | 3 | 1 | 14 | 0 | 15 |
| `portal` | height | 4 | 9 | 48 | 5 | 1 | 16 | 1 | 16 |
| `portal` | type | 8 | 6 | 37 | 4 | 1 | 25 | 7 | 12 |
| `login.html` | full | 26 | 5 | 47 | 3 | 2 | 9 | 0 | 8 |
| `login.html` | height | 1 | 7 | 69 | 4 | 3 | 7 | 0 | 9 |
| `login.html` | type | 3 | 7 | 62 | 4 | 2 | 11 | 3 | 7 |
| `hn` | full | 28 | 3 | 48 | 3 | 3 | 12 | 0 | 4 |
| `hn` | height | 0 | 4 | 79 | 4 | 6 | 3 | 0 | 4 |
| `hn` | type | 0 | 5 | 78 | 5 | 5 | 4 | 2 | 2 |
| `hn` | scroll | 0 | 0 | 0 | 40 | 0 | 10 | 39 | 10 |
| `sina-news` | height | 0 | 11 | 57 | 10 | 3 | 6 | 0 | 13 |
| `sina-news` | scroll | 0 | 10 | 50 | 9 | 3 | 14 | 8 | 5 |
| `bbc-news` | height | 0 | 4 | 50 | 3 | 4 | 32 | 0 | 6 |
| `bbc-news` | scroll | 11 | 1 | 15 | 1 | 1 | 67 | 2 | 2 |
| `github-login` | height | 59 | 2 | 14 | 1 | 2 | 19 | 0 | 2 |
| `discourse-login` | height | 55 | 3 | 8 | 2 | 1 | 28 | 0 | 3 |
| `wikipedia-article` | height | 57 | 3 | 15 | 3 | 1 | 16 | 0 | 5 |
| `wikipedia-article` | scroll | 0 | 0 | 0 | 50 | 0 | 9 | 32 | 9 |
| `python-docs` | height | 36 | 8 | 33 | 3 | 1 | 12 | 0 | 7 |
| `mdn-article` | full | 21 | 3 | 28 | 3 | 3 | 34 | 0 | 8 |
| `mdn-article` | height | 27 | 4 | 29 | 3 | 3 | 27 | 0 | 7 |
| `mdn-article` | scroll | 0 | 0 | 0 | 12 | 0 | 61 | 18 | 9 |

The parts of the layout for `height` (per cent of all samples of the rounds; one stack can be in more than one part):

| Page | Layout | Intrinsic widths (`compute_intrinsic`) | Inline layout | Table | Flex | Grid |
|---|---:|---:|---:|---:|---:|---:|
| `portal` | 49 | 0 | 42 | 0 | 0 | 0 |
| `login.html` | 71 | 23 | 52 | 0 | 69 | 0 |
| `hn` | 84 | 69 | 75 | 83 | 0 | 0 |
| `sina-news` | 59 | 27 | 53 | 0 | 1 | 0 |
| `bbc-news` | 53 | 21 | 24 | 0 | 11 | 47 |
| `wikipedia-article` | 15 | 3 | 13 | 2 | 4 | 0 |
| `python-docs` | 33 | 0 | 29 | 0 | 30 | 0 |
| `mdn-article` | 32 | 9 | 18 | 2 | 10 | 30 |

## 4. What the numbers say

1. **A layout change costs about one full layout.** `height` costs 39 % to 68 % of `full` on the pages with
   incremental styles (`sina-news` 15061 of 38731, `bbc-news` 10718 of 19735, `hn` 4672 of 7799, `login.html` 309
   of 452). The difference is the cascade and, on `sina-news` and `bbc-news`, the listeners of `resize`. The box
   tree, the layout, the drop of the old tree, and the display list are always for the full document.
2. **The layout does all boxes, and it does inline layout three times.** If a table, a flex container, or a grid
   asks for the intrinsic widths of a block of text, the block gets an inline layout at the width 0, one at an
   infinite width (`compute_intrinsic`), and its real layout. The intrinsic widths live for one pass
   (`LayoutCx::intrinsic`), so each pass does this work again for each box. On `hn` this is 69 % of a change.
3. **A key press in a text field runs the full layout.** `Change::Value` sets `layout` in `css::invalidate`. The box
   of the field has a text child with the value for its baseline (`Builder`, `layout/tree.rs`). The page paints the
   text of the field from `input::text`, not from that fragment. On `hn` a key press costs 4717 µs; a change of a
   color costs 294 µs.
4. **A full style pass always runs a full layout.** With `:has()` in a sheet each change computes all styles. Then
   `update_pass` drops the fragment tree and lays out again, also if no layout property changed (`color`, `hover`).
   On `github-login` a change of a color costs 2398 µs, and the layout part of it (box tree, layout, drop) is 20 %.
   The cascade is the larger cost on these pages: 55 % to 59 % of `height` on `github-login`, `discourse-login`,
   and `wikipedia-article`.
5. **Scripts of the page are a large part on some pages.** `bbc-news` (32 % of `height`), `mdn-article` (27 %),
   `discourse-login` (28 %). These are observers and listeners that run after a change. On `discourse-login` a key
   press costs 20915 µs, more than `full`, and 79 % of it is the scripts of the page. An incremental layout does
   not change this work.
6. **A scroll is cheap in the engine** (`hn` 459 µs, `python-docs` 766 µs, `wikipedia-article` 1520 µs). It builds the
   full display list again. `mdn-article` is the exception: 85 ms, of which 61 % are the scripts of the page and
   12 % the display list.
7. **The first layout of a large page is slow, and an incremental layout does not change it.** `mdn-article` needs
   371 ms for `full` and 99 ms only for `layout_document`, with 50301 boxes and intrinsic-width questions for 3638
   elements. Grid is 30 % of its `height`. Section 12 has the investigation.

## 5. The options

### O1. A key press in a text field keeps the layout

When the value of an `input` changes, and its box cannot change size, lay out only the box of the field and keep
the rest of the fragment tree. The box cannot change size if it has `cols` (no `field-sizing: content`), it is not
a `textarea` with `field-sizing: content`, and no new style of the pass has a layout difference. Lay out the box
again with the containing block of its last layout. The box tree does not stay after a pass, so the builder makes
the box of the field alone (a new function of `layout::tree`). Compare the outer size and the baselines of the new
fragment with the old fragment. If they are the same, put the new fragment in the place of the old one. Else run
the full layout.

- Saving (from the stage split of `type`): `hn` 4717 µs to about 600 µs; `login.html` 327 µs to about 100 µs;
  `portal` 108 µs to about 60 µs.
- Risks: a fallback font can make the line of the value higher, so the baseline changes (the comparison catches
  this). `:placeholder-shown` and `:invalid` can change the style of the field: then the normal rule applies.
  The selection, the caret, and the scroll of the field read `input::text`, not the fragment. `check_incremental`
  compares the result with a full update.
- Work: small. 2 to 3 days with tests (`incremental.rs` cases for each kind of field).

### O2. A full style pass without a layout difference keeps the fragment tree

Before a full pass of the cascade, keep the old style of each element (one `Rc` for each element). After the pass,
compare old and new with `ComputedStyle::same_layout`, as `restyle_roots` does. If all are the same, call
`patch_styles` and do not lay out. A change of the viewport or of the fonts needs layout in each case.

- Saving for `color` and `hover` on the pages with `:has()`: the box tree, the layout, and the drop. That is 20 %
  on `github-login` (2398 µs to about 1900 µs), 19 % on `wikipedia-article`, 42 % on `python-docs`, and 38 % on
  `mdn-article`.
- Risks: a pseudo-element that comes or goes, `display` changes, and the derived styles (`patch_styles` handles
  them). A container query that reads a size needs the layout of the pass before. Today the pass drops the
  fragment tree first, so that the old styles and the new styles are not in memory at the same time: the old tree
  must now stay until the comparison ends, and the layout limit must count both.
- Work: small. 1 to 2 days.

### O3. `:has()` without a full style pass (outside of layout)

This option is for the cascade, not for the layout. It is in this list because on 5 of the 8 real pages the cascade
is a larger cost than the layout. With an index of the arguments of `:has()` (the classes, the ids, the element
names, and the states that they read), a change finds the anchors that it can reach and gives new styles only to
them and to their descendants. Chrome and WebKit do this.

- Saving: most of the cascade part on `github-login`, `discourse-login`, `wikipedia-article`, `python-docs`, and
  `mdn-article` (27 % to 64 % of each change).
- Work: medium. It needs its own plan.

### O4. Keep the intrinsic widths between passes

Keep the results of `LayoutCx::intrinsic` in `Core` after the pass. The key is the element (and its pseudo-element),
not the address of the box. A change marks its node and the ancestors of the node: their entries go away. A new
style of an element (from the cascade or from a container query) marks the element. A new font and a new viewport
clear the table. A full style pass marks only the elements whose style changed (the comparison of O2). An anonymous
box has no entry.

- Saving: most of the intrinsic-width part of a change: up to 69 % on `hn`, 27 % on `sina-news`, 21 % on
  `bbc-news`, 23 % on `login.html`. A table, a flex container, and a grid ask for the intrinsic widths of their
  children in each pass, also for children far from the change.
- Risks: an intrinsic width can read things outside of the subtree: percentages against the containing block
  (the key has the definite height already), the units of a container query (a new style marks the element),
  `anchor()`, the first-line style of an ancestor, the counters (text of a marker), `text-autospace` and other
  text that comes from a neighbor. Each such input needs a mark or must be in the key. The layout limit (`meter`)
  must count the bytes of the kept table.
- Work: medium. 1 to 2 weeks with tests.

### O5. Keep the box tree and the layout results between passes

1. Keep the box tree (`tree::Boxes`) in `Core`. Build it again only for the subtrees of the changed nodes. The
   builder keeps state that a change far away can change: counters, the depth of quotation marks, `::first-letter`,
   `::first-line`, the anonymous boxes of tables and of inline content, ruby pairs, the top layer, and the boxes with
   two parents (`tree::Kids`, anchors). A change that touches such state rebuilds the subtree of its owner (for
   counters: the scope of the counter).
2. Keep the table of `LayoutCx::layout_box` (`boxes`, with `BoxKey`) between passes. The address of a box is then a
   stable key. A box that changed, and each ancestor of it, loses its entries. The layout runs from the root, but
   each clean box that `layout_box` lays out (a formatting context root: a flex item, a grid item, a table cell, a
   float, an inline block, a box with `overflow` other than `visible`, an absolutely positioned box) comes from
   the table. The blocks in the flow of a block formatting context do not go through `layout_box`: they run again
   when their formatting context runs.
3. A hit in the table copies the fragment (`Fragment::clone`). This copy is less work than a layout, but it is not
   free. A later step can share subtrees with `Rc`.

- Saving (upper bound; the layout part that remains is `min / boxes` of it, the box tree is gone, and the copies
  cost about as much as the display list): `hn` `height` 4672 µs to about 900 µs; `sina-news` 15061 µs to about
  7000 µs; `bbc-news` 10718 µs to about 4900 µs; `login.html` 309 µs to about 120 µs; `portal`: no saving. The real
  saving depends on the size of the formatting context that has the change. On a page with one large block
  formatting context (an article), each paragraph of that context runs again.
- Risks: see section 6.
- Work: large. 4 to 6 weeks with tests.

### O6. Layout in place with relayout boundaries

Keep the fragment tree. Mark dirty boxes. Lay out only the dirty subtrees, from relayout boundaries (a box with a
fixed size, `contain: layout` or `contain: size`, a scroll container, an absolutely positioned box), and move the
siblings after them. Update `store_rects`, the display list, and the dirty region only for the parts that changed.

- Saving: the most of all options, also for the display list and the work of `Other` (`measure_paint`,
  `input::boxes`, `paint_controls` walk the full document today).
- Risks: each layout mode needs a path for a partial layout. The fragments have positions relative to their
  parent, but `flip::reframe`, the multi-column `Cutter`, `sticky::update`, the anchors, and the margin collapse
  change fragments after the layout. The layout of a box reads its siblings (floats, collapsed margins, line boxes,
  table columns, flex lines, grid tracks).
- Work: very large. 2 to 3 months. Do not start with it.

## 6. Risks with the existing features

| Feature | What can go wrong in O4 and O5 | Guard |
|---|---|---|
| `Page::check_incremental` | Nothing: it is the oracle. It lays out from nothing and compares the dump, the styles of the fragments, and the display list. | Call it after each round in `tests/incremental.rs`; add changes that move text, lists, and fields. |
| Floats | A float in a block formatting context moves the lines of the blocks after it. | Blocks in the flow do not go through `layout_box` (they run again). A kept result is only for a formatting context root, whose content does not see outer floats. Its own position can change: the parent places it again. |
| Margin collapse | A change can make an empty block not empty, and margins collapse through it. | The parent runs again. `through` and `top_margins` stay tables of one pass. |
| Multi-column layout | The container lays out a strip, then cuts it into columns (`Cutter`). A spanner records itself in `LayoutCx::spanners`. | A multi-column container and a box with `column-span: all` are not hits of the table: they run again. The formatting context roots in their content can be hits. |
| Anchor positioning | `anchor()` reads the place of another box. A box moves with its anchor (`sticky::update`). | A box with an anchor function never comes from the table. A change of an anchor marks the boxes that name it (`AnchorInput`). |
| Container queries | A new size of a container gives new styles; the pass runs again (`MAX_PASSES`). | A new style marks its element. The sizes are read after each pass as now. |
| `::first-line` | The style of the first line of a block reaches into its first child (`mark_first_line`, `first::resume`). | A change in the first line of a block marks the block. A box with `LayoutBox::line` is not a hit. |
| Ruby | A base and its annotations are one pair (`RubyPair`) in the line of the base. | The pair is inline content: its block runs again. No special case. |
| Vertical writing | A vertical formatting context lays out in logical space and `flip::reframe` makes the fragments physical. A box of another mode is `Orthogonal`. | Keep the result before `reframe`, or keep it only for boxes in a horizontal context. Start with the second. |
| Tables | The column widths read all cells. | A change in a cell marks the table. The intrinsic widths of the other cells come from O4. |
| Flex and grid | An item can have two layouts (content size, used size). | The existing key has the width, the height, and the mode. |
| Scroll bars that take space | `bars::settle` can ask for one more pass. | The second pass marks the boxes whose bars changed. |
| The layout limit | `meter::begin` counts one pass. Kept results stay in memory. | The kept tables own a `Charge` of the layout limit, and a refused pass clears them. |
| Collected nodes | A kept box has a `NodeId`. A removed node can be freed. | Clear the entries of removed nodes (`Page::forget_removed_nodes`); `tests/removed_nodes.rs` gets a case. |
| Stack depth | A walk that marks ancestors is a loop, not a recursion. | No new recursive function, or `guard::stack_low()` and a case in `stack_probe.rs`. |

## 7. Recommendation

1. **O1 now.** It is small, and it removes the full layout from each key press: the first use (the login page) types
   text. Expected: `hn` `type` 4717 µs to about 600 µs; `login.html` 327 µs to about 100 µs.
2. **O2 now.** It is small. Expected: 19 % to 42 % less for `color` and `hover` on the pages with `:has()`.
3. **O3 next, as a plan of the cascade.** On 5 of 8 real pages it is the largest part of each change.
4. **O4 after O1 and O2.** It needs no box tree that stays, and it removes the largest part of the layout on pages
   with tables, flex, or grid. Expected: `hn` `height` 4672 µs to about 1800 µs (69 % of the time is intrinsic
   widths; only the ancestors of the change compute them again, so about 90 % of that part goes away).
5. **O5 after O4, with a measurement first.** Run `layout_measure` again after O4. Start O5 only if the remaining
   layout part is above 40 % of `height` on the large pages with incremental styles.
6. **Not O6.** Revisit it only if O5 is done and the display list and the walks of `Other` are the largest part.

Expected saving on the measured changes at width 480 (from section 3.6; the numbers are estimates, not
measurements of an implementation):

| Change | Now (µs) | After O1, O2, O4 | After O5 too |
|---|---:|---:|---:|
| `hn` `type` | 4717 | about 600 | about 600 |
| `hn` `height` | 4672 | about 1800 | about 900 |
| `login.html` `type` | 327 | about 100 | about 100 |
| `login.html` `height` | 309 | about 240 | about 120 |
| `sina-news` `height` | 15061 | about 11500 | about 7000 |
| `bbc-news` `height` | 10718 | about 8700 | about 4900 |
| `github-login` `color` | 2398 | about 1900 | about 1900 (O3 removes most of the rest) |
| `wikipedia-article` `color` | 43398 | about 35000 | about 35000 (O3 removes most of the rest) |

On the device these times are 5 to 10 times longer. A frame has 16 ms. After O1 a key press on `hn` fits in a frame
on the device (3 to 6 ms). After O4 a change of a class that needs layout on `hn` is 9 to 18 ms, and after O5 5 to
9 ms. `sina-news`, `wikipedia-article`, and `mdn-article` do not
fit with any of these options; there the cascade (O3), the scripts of the page, and the first layout are the costs.

## 8. Work estimate

| Option | Size | Time | Tests |
|---|---|---|---|
| O1 | small | 2 to 3 days | `incremental.rs` (fields of each kind, fallback fonts, placeholder), `dom_input_*` |
| O2 | small | 1 to 2 days | `incremental.rs` with `:has()` and `:focus-within` sheets |
| O3 | medium | 2 to 3 weeks | `css_review.rs` random test, `incremental.rs` with `:has()` |
| O4 | medium | 1 to 2 weeks | `incremental.rs` with tables, flex, grid; `layout_time.rs`; `layout_memory.rs` |
| O5 | large | 4 to 6 weeks | the above, `removed_nodes.rs`, `stack_probe.rs`, `chrome_pages.rs`, `flex_grid.rs` |
| O6 | very large | 2 to 3 months | each test of layout |

After each option: `cargo run --release -p gloria-ref --example layout_measure` with the same pages, and
`update_time`, and a new table in `docs/performance.md`.

## 9. `:has()` invalidation

2026-12-18. Option O3 is done for the cascade (`css::invalidate`, "The anchors of `:has()`"; `docs/browser-design.md`,
section 5, "The incremental update"). A change that an argument of `:has()` reads gives new styles only to the
anchors that it reaches. A change that no argument reads gives no new style for `:has()`.

**Method.** `layout_measure` with the 6 saved pages below, widths 480 and 1280, 2 seconds for each change. Two builds:
the base (`d6a0c0f5`) and the change. Three runs of each build, one after the other, in the order before, after,
before, after, before, after. The tables show the median of the three medians, in microseconds. The load average
was 6 to 30 during the runs (1 minute). `styles` is the count of one round (`work::styles`), the same in each run.
`hn` has no `:has()`; it is the control.

Width 480:

| Page | Change | Before | After | Difference | Styles before | Styles after |
|---|---|---:|---:|---:|---:|---:|
| `github-login` | `full` | 6164 | 6046 | -2 % | 103 | 103 |
| `github-login` | `type` | 2667 | 971 | -64 % | 103 | 2 |
| `github-login` | `color` | 2432 | 142 | -94 % | 103 | 2 |
| `github-login` | `height` | 2448 | 664 | -73 % | 103 | 1 |
| `github-login` | `append` | 2773 | 2758 | -1 % | 104 | 104 |
| `github-login` | `hover` | 2389 | 896 | -62 % | 103 | 78 |
| `github-login` | `clock` | 2617 | 823 | -69 % | 103 | 2 |
| `discourse-login` | `full` | 14172 | 13837 | -2 % | 251 | 251 |
| `discourse-login` | `type` | 23323 | 22949 | -2 % | 250 | 250 |
| `discourse-login` | `color` | 5432 | 337 | -94 % | 250 | 2 |
| `discourse-login` | `height` | 5483 | 1200 | -78 % | 250 | 2 |
| `discourse-login` | `append` | 7133 | 6635 | -7 % | 280 | 280 |
| `discourse-login` | `hover` | 6603 | 6280 | -5 % | 279 | 279 |
| `discourse-login` | `clock` | 7044 | 7069 | +0 % | 279 | 279 |
| `wikipedia-article` | `full` | 33336 | 33074 | -1 % | 3557 | 3557 |
| `wikipedia-article` | `color` | 29633 | 1822 | -94 % | 3557 | 2 |
| `wikipedia-article` | `height` | 29602 | 8821 | -70 % | 3557 | 1 |
| `wikipedia-article` | `append` | 30581 | 13716 | -55 % | 3573 | 736 |
| `wikipedia-article` | `hover` | 32924 | 25469 | -23 % | 3573 | 3568 |
| `wikipedia-article` | `clock` | 32256 | 9223 | -71 % | 3573 | 1 |
| `python-docs` | `full` | 9546 | 9588 | +0 % | 1622 | 1622 |
| `python-docs` | `type` | 9168 | 5364 | -41 % | 1622 | 2 |
| `python-docs` | `color` | 8953 | 561 | -94 % | 1622 | 3 |
| `python-docs` | `height` | 8942 | 5130 | -43 % | 1622 | 1 |
| `python-docs` | `append` | 9101 | 5756 | -37 % | 1623 | 68 |
| `python-docs` | `hover` | 9271 | 4272 | -54 % | 1623 | 1522 |
| `python-docs` | `clock` | 9346 | 5181 | -45 % | 1623 | 1 |
| `mdn-article` | `full` | 366285 | 373953 | +2 % | 14310 | 14310 |
| `mdn-article` | `color` | 301806 | 70771 | -77 % | 14148 | 5 |
| `mdn-article` | `height` | 289226 | 202766 | -30 % | 14148 | 1 |
| `mdn-article` | `append` | 300371 | 328803 | +9 % | 14153 | 14153 |
| `mdn-article` | `hover` | 296954 | 62633 | -79 % | 14148 | 10 |
| `mdn-article` | `clock` | 293898 | 214673 | -27 % | 14148 | 1 |
| `hn` | `full` | 8454 | 8079 | -4 % | 772 | 772 |
| `hn` | `type` | 5104 | 4892 | -4 % | 1 | 1 |
| `hn` | `color` | 305 | 301 | -1 % | 3 | 3 |
| `hn` | `height` | 4980 | 4766 | -4 % | 1 | 1 |
| `hn` | `append` | 5302 | 5048 | -5 % | 97 | 97 |
| `hn` | `hover` | 260 | 249 | -4 % | 10 | 9 |
| `hn` | `clock` | 5202 | 4906 | -6 % | 1 | 1 |

Width 1280:

| Page | Change | Before | After | Difference | Styles before | Styles after |
|---|---|---:|---:|---:|---:|---:|
| `github-login` | `full` | 6633 | 6524 | -2 % | 103 | 103 |
| `github-login` | `type` | 2693 | 984 | -63 % | 103 | 2 |
| `github-login` | `color` | 2449 | 143 | -94 % | 103 | 2 |
| `github-login` | `height` | 2488 | 677 | -73 % | 103 | 2 |
| `github-login` | `append` | 2797 | 2778 | -1 % | 104 | 104 |
| `github-login` | `hover` | 2429 | 878 | -64 % | 103 | 79 |
| `github-login` | `clock` | 2627 | 766 | -71 % | 103 | 1 |
| `discourse-login` | `full` | 12584 | 12283 | -2 % | 239 | 239 |
| `discourse-login` | `type` | 19732 | 17110 | -13 % | 239 | 23 |
| `discourse-login` | `color` | 4267 | 289 | -93 % | 239 | 2 |
| `discourse-login` | `height` | 4283 | 1131 | -74 % | 239 | 2 |
| `discourse-login` | `append` | 4879 | 4866 | -0 % | 241 | 241 |
| `discourse-login` | `hover` | 4423 | 2793 | -37 % | 239 | 136 |
| `discourse-login` | `clock` | 4888 | 2170 | -56 % | 239 | 4 |
| `wikipedia-article` | `full` | 42811 | 45759 | +7 % | 3530 | 3530 |
| `wikipedia-article` | `type` | 41865 | 21605 | -48 % | 3530 | 7 |
| `wikipedia-article` | `color` | 41519 | 1335 | -97 % | 3530 | 2 |
| `wikipedia-article` | `height` | 41201 | 20771 | -50 % | 3530 | 1 |
| `wikipedia-article` | `append` | 42855 | 26110 | -39 % | 3546 | 736 |
| `wikipedia-article` | `hover` | 42463 | 25014 | -41 % | 3546 | 3525 |
| `wikipedia-article` | `clock` | 41901 | 21849 | -48 % | 3546 | 1 |
| `python-docs` | `full` | 14177 | 14271 | +1 % | 1676 | 1676 |
| `python-docs` | `type` | 14052 | 10033 | -29 % | 1676 | 1 |
| `python-docs` | `color` | 13784 | 589 | -96 % | 1676 | 3 |
| `python-docs` | `height` | 13754 | 9805 | -29 % | 1676 | 1 |
| `python-docs` | `append` | 14614 | 10374 | -29 % | 1677 | 68 |
| `python-docs` | `hover` | 14650 | 4302 | -71 % | 1676 | 1673 |
| `python-docs` | `clock` | 14199 | 10518 | -26 % | 1676 | 1 |
| `mdn-article` | `full` | 441173 | 379601 | -14 % | 15220 | 15220 |
| `mdn-article` | `color` | 343844 | 67151 | -80 % | 15058 | 5 |
| `mdn-article` | `height` | 331024 | 198178 | -40 % | 15058 | 1 |
| `mdn-article` | `append` | 345538 | 315587 | -9 % | 15062 | 15062 |
| `mdn-article` | `hover` | 352350 | 55908 | -84 % | 15058 | 9 |
| `mdn-article` | `clock` | 340019 | 209852 | -38 % | 15058 | 1 |
| `hn` | `full` | 8222 | 7861 | -4 % | 772 | 772 |
| `hn` | `type` | 5047 | 4826 | -4 % | 1 | 1 |
| `hn` | `color` | 292 | 281 | -4 % | 3 | 3 |
| `hn` | `height` | 4958 | 4727 | -5 % | 1 | 1 |
| `hn` | `append` | 5259 | 4992 | -5 % | 97 | 97 |
| `hn` | `hover` | 224 | 214 | -4 % | 6 | 5 |
| `hn` | `clock` | 5094 | 4853 | -5 % | 1 | 1 |

`scroll` computes no style on these pages; its numbers are within 8 % before and after.

**What the numbers say.**

1. On the 5 pages with `:has()`, a change of `color` and `height` computes 1 to 5 styles in place of 103 to 15058.
   `type` and `clock` compute 1 to 23 styles, except on `discourse-login` at 480 (item 6). `color` is 77 % to 97 % faster: without a full style pass, the layout does not run either
   (`github-login` 2432 µs to 142 µs, `wikipedia-article` 29633 µs to 1822 µs, `mdn-article` 301806 µs to 70771 µs).
   The rest of a `color` change on `mdn-article` is the scripts of the page (section 3.6).
2. `height` and `clock` need layout. `height` is 29 % to 78 % faster, and `clock` 26 % to 71 % (not
   `discourse-login` at 480); the full layout is the rest (O4, O5).
3. The control `hn` is the same before and after (the differences are below 10 %).
4. A full pass (`full`) costs the same: the differences are 7 % or less. `mdn-article` at 1280 is 14 % faster after
   the change, because one run before the change was slow (836201 µs). The marks of the anchors do not cost time that the numbers show.
5. `append` on `github-login`, `discourse-login`, and `mdn-article` still computes all styles. These pages have
   `:focus-within`, and a child that comes or goes then computes all styles (`Invalidation::children`). This is not
   `:has()`.
6. These changes still compute many styles, and the cause was not examined: `type` on `discourse-login` at 480
   (250), `hover` and `clock` on `discourse-login` at 480 (279), `hover` on `wikipedia-article` (3568), `python-docs` (1522 and
   1673), and `github-login` (78), and `append` on `wikipedia-article` (736). They are not full passes for `:has()`,
   because `color` on the same pages computes 2 to 5 styles.

**The cases that still compute all styles for `:has()`.** `:has()` in the argument of `:has()` (the parser does not
accept it), `:nth-child(... of S)` anywhere, `:focus-within` in an argument when the focus or the tree changes, a
child of the document, and the cases of the table of section 5 of the design for the things that the arguments
read (for example a validity pseudo-class in an argument and a change of `type`). The number of features has no
limit: each lookup is in a hash table. A universal subject (`:has(.x)` alone) marks each element as an anchor, so
each ancestor of a change that the argument reads gets a new style, but not its descendants.
## 10. Results of steps 1 and 2

2026-12-18. O1 and O2 are done: commit a0a040df (O1) and commit 24deb906 (O2). The method is the method of section 2:
`layout_measure --width 480` with the same pages and `update_time`, release build, on the same machine. Each program
ran 3 times for each build, and the tables show the median of the 3 medians. The three builds ran one after the
other, with no other work of this task on the machine. Load average: 5.2 to 8.6 (before), 5.3 to 17.7 (after O1),
5.7 to 23.4 (after O1 and O2). A difference below 10 % is not a result.

**`layout_measure`, width 480, median microseconds.**

| Page | Change | Before | After O1 | After O1 and O2 |
|---|---|---:|---:|---:|
| `portal` | `type` | 108 | 63 | 62 |
| `login.html` | `type` | 355 | 87 | 87 |
| `hn` | `type` | 5131 | 404 | 407 |
| `github-login` | `type` | 2673 | 2688 | 2150 |
| `github-login` | `color` | 2418 | 2458 | 1870 |
| `github-login` | `hover` | 2402 | 2385 | 1769 |
| `discourse-login` | `type` | 23199 | 23211 | 22111 |
| `discourse-login` | `color` | 5330 | 5318 | 4591 |
| `discourse-login` | `hover` | 5483 | 5949 | 5704 |
| `python-docs` | `type` | 9700 | 9735 | 5092 |
| `python-docs` | `color` | 9550 | 9621 | 4920 |
| `python-docs` | `hover` | 9913 | 9261 | 4671 |
| `wikipedia-article` | `color` | 31677 | 28754 | 24175 |
| `wikipedia-article` | `hover` | 32682 | 30727 | 25041 |
| `mdn-article` | `color` | 301868 | 325978 | 179225 |
| `mdn-article` | `hover` | 297767 | 320308 | 147794 |
| `sina-news` | `type` | 2418 | 2450 | 2238 |
| `bbc-news` | `type` | 2993 | 3236 | 3128 |

Each other number after O1 and O2 is within 10 % of the number before. After O1 alone, at a load average up to 17.7,
five numbers were 11 % to 14 % slower (`sina-news` `color` and `append`, `mdn-article` `append`, `scroll`, and
`clock`); O1 does not run for these changes, and after O1 and O2 the five numbers are within 10 % again.

**`update_time`, median microseconds.** The pages of `update_time` have no text field and no `:has()`: O1 and O2 do
not change them. Each number after O1 and O2 is within 10 % of the number before (after O1 alone, the hover of
the generated page was 13 % slower at a high load).

| Page | full | hover | class | class (pad) |
|---|---:|---:|---:|---:|
| `login.html` before | 419 | 27 | 260 | |
| `login.html` after O1 and O2 | 413 | 27 | 258 | |
| generated before | 28034 | 3601 | 2095 | 12504 |
| generated after O1 and O2 | 27949 | 3542 | 2126 | 12306 |

**What the numbers say.**

- O1: a key press makes no layout on `portal`, `login.html`, and `hn` (`boxes` is 1 in each round: the layout of the
  content of the field). `hn` `type` is 12.6 times faster, `login.html` 4.1 times. The estimate of section 7 was
  about 600 µs and about 100 µs.
- O2: on the pages with `:has()`, a change of a color, of the hover, and a key press keep the fragment tree
  (`boxes` is 0 or 1). The cascade for all elements stays (O3). The saving is 20 % to 26 % on `github-login`,
  48 % to 53 % on `python-docs`, 23 % to 24 % on `wikipedia-article`, 41 % to 50 % on `mdn-article`, and 14 % for
  `discourse-login` `color`. The estimate of section 7 was 19 % to 42 %.
- `discourse-login` `type` stays at 22 ms: the layout is gone, so the time is in the scripts of the page and in the
  cascade. `discourse-login` `hover` still makes a layout (`boxes` 668): the hover changes a layout property.
- O1 alone did not change `type` on `github-login`, `sina-news`, and `bbc-news`. On `github-login` the key press made
  a full style pass, and O2 removed its layout. On `sina-news` and `bbc-news` the key did not change the field
  (section 2, "Limits of the method").

## 11. Focus and hover invalidation

2026-12-18. Commits bed7f177, d246ca1a, f72f949a, 1f521c2c, and 243f1f4e. Section 10, items 5 and 6, lists the
changes that computed many styles. A temporary print of the roots of each pass gave the causes.

**The causes.**

| Page and change | Styles before | Cause |
|---|---:|---|
| `github-login`, `discourse-login`, `mdn-article` `append` | 104, 280, 14153 | The page has `:focus-within`. Each child that came or went computed all styles. |
| `wikipedia-article` `hover` | 3568 | `:hover` at the left of a combinator (`.cdx-checkbox__wrapper:hover > ...`, `input:hover + ...`). Each element that got or lost `:hover` (`html`, `body`, and the others on the path) got new styles for all its descendants. |
| `python-docs` `hover` | 1522 | The same (`h1:hover > a.headerlink`, `dt:hover > ...`). |
| `github-login` `hover` | 78 | The same (`:is(.Link--secondary, .Link--primary, .Link--muted):hover [class*="color-fg"]`). |
| `discourse-login` `type`, `hover`, `clock` at 480 | 250, 279, 279 | `html` is an anchor of a `:has()` at the left of a combinator (`html.mobile-tab-bar-visible:has(.ai-bot-conversations-index) #main-outlet`). A change that an argument reads reached `html`, and `html` got new styles for all its descendants. |

**The changes.**

1. `:focus-within` is the state `ElementState::FOCUS_WITHIN`. The tree sets it on the element with the focus and on
   its ancestors in the composed tree (`dom::focus_within`), also when a node with the focus in it comes or goes.
   A child that comes or goes gives no new style for `:focus-within`, and the match reads one bit. Blink keeps the
   same flag.
2. A state or a `:has()` at the left of a combinator records two keys (`invalidate::Key`): an id, a class, a name,
   `:host`, or the items of an `:is()` of its own compound selector, and the same of the subject. A change at an
   element that does not match the first key gives a new style only to the element. Else only the descendants (and
   the later siblings with `+` or `~`) that match the second key get new styles (`Invalidation::spread`). This is a
   simple form of the invalidation sets of Blink. A selector without a key of the subject gives new styles to all
   descendants, as before.
3. Only a selector that can have a state or a `:has()` at the left of a combinator gets keys (`needs_keys`): the
   first form made the full pass of `github-login` and `discourse-login` about 10 % slower.
4. In a document with a `form` attribute, a child that came or went computed all styles. Now this happens only if
   the subtree can hold a control, a form, a custom element, or an id (`dom::may_hold_controls`).

**Tests.** `crates/gloria/tests/state_invalidation.rs` counts the styles of each case (each test failed before its
change). `incremental.rs` has `focus_cases` (rules with `:focus-within`, `:focus`, and `:hover` at the left of
combinators, in `:is()`, and in `:has()`; random focus moves and changes of the tree around the element with the
focus), and the shadow tree test moves the focus in shadow trees. `focus_cases`, `shadow_trees`, and
`selector_cases` passed with `GLORIA_INCREMENTAL_ROUNDS=25`. The shadow tree test with 8 rounds found one defect
(d246ca1a): a node with the focus moved while the old hosts kept `FOCUS`, and the walk took `FOCUS_WITHIN` away
from the common ancestors.

**Method.** `layout_measure --width 480 --width 1280 --replay` with the saved pages, release build, the build before
(a48e451c) and after (243f1f4e). Each build ran 3 times, one after the other, and the table shows the median of the
3 medians. Load average: 4.7 to 10.1. A difference below 10 % is not a result.

**`layout_measure`, median microseconds (styles).** Only the rows with another number of styles and the full pass.

| Page | Width | Change | Before | After |
|---|---:|---|---:|---:|
| `github-login` | 480 | `append` | 2821 (104) | 1406 (20) |
| `github-login` | 480 | `hover` | 893 (78) | 141 (5) |
| `github-login` | 480 | `full` | 6101 (103) | 6450 (103) |
| `github-login` | 1280 | `append` | 2784 (104) | 1376 (19) |
| `github-login` | 1280 | `hover` | 910 (78) | 123 (4) |
| `discourse-login` | 480 | `type` | 22118 (250) | 19062 (18) |
| `discourse-login` | 480 | `hover` | 5697 (279) | 2947 (19) |
| `discourse-login` | 480 | `clock` | 6205 (279) | 2740 (6) |
| `discourse-login` | 480 | `full` | 13847 (251) | 14700 (251) |
| `discourse-login` | 1280 | `hover` | 2796 (136) | 736 (7) |
| `wikipedia-article` | 480 | `hover` | 24213 (3568) | 2836 (16) |
| `wikipedia-article` | 1280 | `hover` | 23845 (3525) | 1895 (8) |
| `python-docs` | 480 | `hover` | 4131 (1522) | 425 (8) |
| `python-docs` | 1280 | `hover` | 4336 (1673) | 475 (5) |
| `mdn-article` | 480 | `append` | 307591 (14153) | 213196 (889) |
| `mdn-article` | 1280 | `append` | 333733 (15062) | 232576 (545) |

Each other number is within 10 % of the number before, except `mdn-article` `color` at 1280 (66550 to 74771, 5 styles
in both; the time of this page is in its scripts, section 3.6). The full pass of `github-login` and
`discourse-login` is 6 % slower (5 runs one after the other at a load of 5 to 8: 3 %): the scan of the selectors
for the keys.

**`update_time`, median of 3 runs, microseconds.** Each number is within 5 % of the number before, except `class`
of the generated page: 1858 before and 2116 after. 5 more runs gave 2093 and 2213 (6 %; the ranges overlap:
2074 to 2329 before, 2187 to 2244 after). The class change does not use the new code.

**What stays.**

- `discourse-login` `append` still computes all styles (280): the copied list item has a `button`, and the document
  has an element with a `form` attribute. A control that comes or goes can change the form of other controls. A
  precise rule needs the forms that the `form` attributes and the ids of the subtree name.
- `wikipedia-article` `append` computes 736 styles: the list has `+` or `~` in the rule set, and all later siblings
  get new styles.
- `discourse-login` `type` at 480 is still 19 ms: the time is in the scripts of the page.
- `:focus-within` in an argument of `:has()` is now a state, and a change of the focus no longer computes all styles
  (section 9, last paragraph).

## 12. The first layout of mdn-article

2026-12-18. Commits 017d542f and 2641392d. Before them, a full update of `mdn-article` at width 480 needed 369 ms, and
`wikipedia-article` 34 ms.

**The result.**

1. The page is larger than the `elements` column shows. That column counts the elements in the body of the document
   tree (3638). The page has 16331 elements: 3690 in the document tree and 12641 in 90 shadow trees. The shadow tree
   of one component (a table of the browser support) has 10665 elements. A full pass computes 14310 styles;
   `wikipedia-article` computes 3557. This explains about 4 times of the 10 times.
2. The scripts of the page read the boxes of elements after each change of the viewport. Each read walked the full
   fragment tree to find the offsets of the sticky boxes (`Core::update_sticky`). These walks were 18 % of a full
   update. Now the page keeps the result of the last walk until the fragment tree, the viewport, or a scroll offset
   changes (commit 2641392d).
3. The main content is a grid item that stretches. A stretched grid item gets a second layout if its content reads
   its height (`LayoutCx::reads_height`). The check went through each block with an automatic height, and it counted
   `flex-basis` in a row. One `flex: 1` (a `flex-basis` of 0 %) and one `height: 100%`, each below blocks with an
   automatic height, gave the full article a second layout in each pass. A percentage below such a block reads the
   height of that block, and `flex-basis` in a row reads a width. Now the check stops at a block child in the flow
   of a block container, in standards mode, and it counts `flex-basis` only in a column (commit 017d542f). The
   article has one layout now. `bbc-news` had the same second layout.

The loop of the container queries does not run on this page: it has no container. It has no `@property` rule, 8
rules with `:has()`, 210 names of custom properties (the substitution of `var()` is less than 1 % of the samples), 593
rules in the sheets of the document and 9020 in the sheets of the shadow trees, 2 sticky boxes, and 4819 elements
in a subtree with `display: none`.

**Method.** `/usr/bin/sample` for 12 seconds of rounds of `layout_measure --width 480 --only full`. The counts of the
layout come from counters that were in the code only for the measurement (not committed), for one call of
`layout_document`. The counts of the page come from scripts with `gloria-ref --replay DIR --eval`. The tests that
show the two costs without the content of the page:
`a_percentage_below_a_block_with_an_automatic_height_does_not_lay_out_the_item_again` in
`crates/gloria/tests/layout_time.rs` (`work::boxes`: 1314 before, 609 for the same page without the percentages), and
`a_read_of_a_box_beside_a_sticky_box_does_not_walk_the_document` in `crates/gloria/tests/dom_time.rs` (the work of
2000 reads: 4344019, of 8000 reads: 65376019 before the change; quadratic).

**The counts of one layout of the document.**

| Count | Before | After |
|---|---:|---:|
| Calls of `layout_box` | 29041 | 19133 |
| Layouts of a grid | 2893 | 1450 |
| Inline layouts | 24095 | 19214 |
| Intrinsic widths that the layout computed | 4325 | 4323 |
| Layouts of the table of the browser support | 2 | 1 |
| `work::boxes` | 50301 | 35482 |

**Where the time goes.** Per cent of the samples of `Page::pump` in the rounds of `full`. The sample after the change
ran at a load average of about 20.

| Stage | Before | After |
|---|---:|---:|
| Cascade (`style_document`) | 25 | 35 |
| Box tree | 4 | 5 |
| Layout | 31 | 29 |
| Grid layout (part of layout) | 26 | 24 |
| Walks for the sticky offsets | 18 | 0 |
| Other work of the scripts | 3 | 3 |
| Display list | 5 | 7 |
| Child frames | 5 | 6 |
| `Core::collect` | 3 | 5 |
| Images of the styles | 2 | 3 |

**`layout_measure`, width 480, median microseconds.** The method of section 10: two builds (`a48e451c` and
2641392d), three runs of each, in the order before, after, before, after, before, after. The table shows the median
of the three medians. Load average: 5.3 to 11.7. A difference below 10 % is not a result.

| Page | Change | Before | After | Difference | Boxes before | Boxes after |
|---|---|---:|---:|---:|---:|---:|
| `mdn-article` | `full` | 368686 | 272148 | -26 % | 50443 | 35621 |
| `mdn-article` | `color` | 68891 | 37612 | -45 % | 0 | 0 |
| `mdn-article` | `height` | 193976 | 121051 | -38 % | 50301 | 35482 |
| `mdn-article` | `append` | 314008 | 230609 | -27 % | 50307 | 35486 |
| `mdn-article` | `hover` | 58749 | 23640 | -60 % | 0 | 0 |
| `mdn-article` | `scroll` | 74804 | 37943 | -49 % | 0 | 0 |
| `mdn-article` | `clock` | 200841 | 128366 | -36 % | 50301 | 35482 |
| `bbc-news` | `full` | 20029 | 12607 | -37 % | 4066 | 2913 |
| `bbc-news` | `type` | 3412 | 876 | -74 % | 0 | 0 |
| `bbc-news` | `color` | 4102 | 1502 | -63 % | 0 | 0 |
| `bbc-news` | `height` | 11356 | 6366 | -44 % | 4066 | 2913 |
| `bbc-news` | `append` | 16640 | 11050 | -34 % | 4068 | 2915 |
| `bbc-news` | `hover` | 10067 | 6618 | -34 % | 0 | 0 |
| `bbc-news` | `scroll` | 38116 | 27551 | -28 % | 4066 | 2913 |
| `bbc-news` | `clock` | 11773 | 6736 | -43 % | 4066 | 2913 |
| `python-docs` | `scroll` | 889 | 792 | -11 % | 0 | 0 |
| `python-docs` | `clock` | 5872 | 4980 | -15 % | 333 | 333 |
| `wikipedia-article` | `full` | 33968 | 33773 | -1 % | 1721 | 1589 |
| `wikipedia-article` | `height` | 9131 | 8810 | -4 % | 1721 | 1589 |

Each other number of `github-login`, `discourse-login`, `hn`, `sina-news`, `wikipedia-article`, and `python-docs`
is within 10 % of the number before (from -10 % to +4 %). `color`, `hover`, and `scroll` make no layout, so their
saving on `mdn-article` and `bbc-news` is the walks for the sticky offsets: the scripts of these pages read boxes
after each change.

**`update_time`, median microseconds.** Each number after the change is within 10 % of the number before, except the
`hover` of the generated page (3160 before, 3600 after). That page has no sticky box and no grid, and its runs before
the change were 3028 to 3886: this is the spread of the runs, not a result.

| Page | full | hover | class | class (pad) |
|---|---:|---:|---:|---:|
| `login.html` before | 413 | 27 | 259 | |
| `login.html` after | 416 | 27 | 257 | |
| generated before | 27783 | 3160 | 1904 | 12152 |
| generated after | 28679 | 3600 | 2036 | 12696 |

**What stays.** After the change, a full update of `mdn-article` costs 19 µs for each style that it computes;
`wikipedia-article` costs 9.5 µs and `sina-news` 14 µs. The rest of the difference is in these parts. They are not
done; each one needs its own change:

- The 4819 elements in a subtree with `display: none` get a style in each full pass. A style that a script reads
  could come at its read. This is about 30 % of the elements, and it touches each reader of `DomTree::style`.
  (Section 13: this item is not correct. The cascade computes no style for these elements.)
- The table of the browser support is a grid with about 960 items, and each item is a subgrid on the columns. The
  layout still has 1450 layouts of a grid for the 956 grids of the page, and grid layout is 24 % of a full update.
- `Core::collect` finds the shadow root of each of the 16331 nodes with a walk to the root, and it compares the key of
  each sheet with the list of the old sheets (5 %).
- The 27 frames of the live examples have their own updates (6 %).

## 13. Styles under `display: none`

2026-12-18. Commits a592c8c9 and the commits after it.

**The result.** The cascade did not compute the styles of the descendants of an element with `display: none` before
this work. The last item of section 12 is not correct. Since the first cascade (commit dea62f63), `style_self` stops at
an element whose style has `display: none`, and `Cx::clear` empties the style slots of its descendants. A script gets
the style of such an element on demand (`Core::style_of`, `RuleSet::hidden_style`), and the page keeps these styles until
the tree, the styles, or the time of the animations changes. This is the model of Blink and WebKit. Thus there is no
time to save on `mdn-article`.

**The counts of `mdn-article`.** A diagnostic that was in the code only for the measurement (not committed) read the
style slots of the composed tree after a full pass at width 480.

| Count | Elements |
|---|---:|
| Elements of the composed tree | 16333 |
| Elements whose own style has `display: none` | 2722 |
| Elements in the flat tree below such an element | 2135 |
| Elements below such an element that have a style | 0 |
| Other elements of the composed tree without a style | 50 |

The 4819 of section 12 is 2722 plus 2135 (the counts change a little with the state of the page). The 2722 elements
must keep a style: their own style says `display: none`. The 50 elements without a style are outside of the flat tree:
the children of a shadow host that no slot takes, and their descendants.
The full pass computes 14310 styles (`work::styles`): the elements of the document with a style, and the styles of
the documents of the frames.

**The readers of a style.** About 175 places read the style slot outside the cascade. None of them fails on an element
without a style. Three readers for scripts were not correct for such an element, and they are correct now:

1. `focus()` gave the focus to a control in a subtree with `display: none`, with its events; the next update took it
   away. Now the binding updates the styles, and an element without a box does not get the focus, as in Chrome.
2. `ctx.font` of a canvas in such a subtree used the default font of a context. Now it uses the style that the page
   makes on demand (`2em` of a canvas below an element with `font-size: 40px` is `80px`, as in Chrome).
3. `getComputedStyle` did not give the effects of the animations of scripts to such an element, or to an element with
   `display: none`. Now `Animator::sample` adds them. Chrome does this too.

Each other reader for scripts already used `Core::style_of`, or it takes the element as an element without a box. The
readers of the layout, the box tree, and the paint read only elements with a box. `innerText` of an element without a
box is its `textContent`. The text search skips it. A CSS animation and a transition do not run on it, and an element
that gets a box starts its transitions from its starting style. The content of a closed `details` element has styles:
the box tree hides it, not the cascade.

Differences from Chrome that stay:

- `getComputedStyle` of an element with a CSS animation in a subtree with `display: none` gives the value of the
  cascade. Chrome gives the value of the animation at its start, but `getAnimations()` is empty. CSS Animations 1 says
  that `display: none` ends the animation; Gloria follows the standard.
- `currentColor` in `fillStyle` of a canvas in such a subtree is black in Chrome and in Gloria.
- The on-demand style has no custom properties of the animations of scripts, and the style of `::highlight()` of
  such an element has no rules (`RuleSet::highlight` reads the slots).
- `queryCommandValue` and `queryCommandState` read the slots: a selection in such a subtree gives empty values.

**`layout_measure`, width 480, median microseconds.** Two builds (af6341cb and this change), three runs of each, in
the order before, after, before, after, before, after. The table shows the median of the three medians. Load average:
21.4 at the first run, 8.3 at the last. The change adds no work to the cascade, the layout, or the paint, and the
counts of `work::styles` (14310 and 3557 for `full`) and `work::boxes` are the same. The differences are the fall of the
load during the runs: each run after the change came after a run before it. They are not a result.

| Page | Change | Before | After | Difference |
|---|---|---:|---:|---:|
| `mdn-article` | `full` | 287325 | 270039 | -6 % |
| `mdn-article` | `color` | 42586 | 35530 | -17 % |
| `mdn-article` | `height` | 137965 | 125569 | -9 % |
| `mdn-article` | `append` | 159975 | 149083 | -7 % |
| `mdn-article` | `hover` | 27140 | 24562 | -9 % |
| `mdn-article` | `scroll` | 45081 | 39854 | -12 % |
| `mdn-article` | `clock` | 148068 | 139315 | -6 % |
| `wikipedia-article` | `full` | 33655 | 32114 | -5 % |
| `wikipedia-article` | `height` | 8871 | 8231 | -7 % |
| `wikipedia-article` | `append` | 13810 | 13011 | -6 % |
| `wikipedia-article` | `clock` | 8964 | 8951 | 0 % |

**Tests.** `crates/gloria/tests/display_none_styles.rs` (8 tests; the tests of the three readers failed before the
change). The random test of `crates/gloria/tests/incremental.rs` has a new change: it hides an element around a
random element, reads the styles of the element and of a descendant, shows the element again, and compares the two
reads when no animation runs.

## 14. Grid passes and intrinsic widths

2026-12-18. Commits 724657b2, c500d534, and 7bb79088. Section 12 left two costs: the 1450 layouts of a grid on
`mdn-article`, and the intrinsic widths of text, which were 69 % of a change on `hn` (section 3).

**The result.**

1. The 1450 layouts of a grid are 901 first layouts and 549 second layouts. Each item of the table of the browser
   support is a subgrid on the columns. A subgrid shares its row with other items, so it stretches to the height
   of the row and gets a second layout. The two keys of `layout_box` differ in two parts: the height of the
   containing block (none, then the height of the row) and the height (`Style`, then `Fixed`). The width, the mode,
   and the number of the subgrid are the same. The results differ too, so the second layouts stay.
2. The content of a subgrid did not change in its second layout: the same boxes got the same keys. The table of
   `layout_box` stores a result only at the second layout with a key, so each such box had a full layout again,
   down to the text. Now a grid item that can get a second layout tells `layout_box` to store the results of its
   children at their first layout (`LayoutCx::layout_box_keeping`). Such an item has a percentage height, or it
   stretches and shares a row with another item or is in a grid with a definite height or in a grid that can get a
   second layout. The other boxes still store a result only at their second layout.
3. A block of text whose intrinsic widths a table, a flex container, or a grid asks for got two full inline
   layouts: at the width 0 and at an infinite width. Each layout made the units again and built the fragments of
   each line, and the result was only the width of the widest line. Now one list of units gives both widths
   (`layout/inline/intrinsic.rs`): the module breaks the lines as the loop of `layout_inline` does and adds the
   widths as `build_line` does. An atomic inline gets its second layout only if its two widths differ.
4. Content that needs more rules keeps the two layouts: floats, tabs, soft hyphens, ruby, `::first-line`, cloned
   inline boxes, hanging punctuation, `text-autospace`, and the spaces of `break-spaces`. The first layout uses the
   units that were made. The breaks of `overflow-wrap: anywhere` cut a word only on a line that is too narrow, so
   such content gets only the layout at the width 0. `hn` sets `overflow-wrap: anywhere` on its text.

**Correctness.** The test `the_intrinsic_widths_of_inline_content_are_the_widths_of_the_lines` compares the two ways
for 44 kinds of content. For the measurement only (not committed), a check ran both ways and compared the bits of the
widths: in all tests of `gloria`, in `flex_grid.rs`, in `chrome_pages.rs`, and on the 48 saved pages at the widths 480
and 1280. No width was different. `flex_grid.rs` (297 cases) and `chrome_pages.rs` pass without a change of a
reference.

**The tests that count.** `the_content_of_a_stretched_grid_item_keeps_its_first_layout` (`work::boxes`: 2164 before,
1284 after; the limit is the count of the same grid with `align-items: start` plus 80).
`the_intrinsic_widths_of_inline_content_need_no_lines` counts the line boxes with the new counter `work::lines()`:
20 boxes with `fit-content` made 160 lines before and 20 after, the same as 20 boxes with a given width.

**The counts of one layout of the document.** The counters were in the code only for the measurement (not
committed). "Repeated layouts" are calls of `layout_box` with a key that the pass had and with no stored result.
"Inline layouts for intrinsic widths" are the inline layouts at the width 0 and at an infinite width for an
intrinsic width.

| Page | Count | Before | After the grid step | After both |
|---|---|---:|---:|---:|
| `mdn-article` | Layouts of a grid | 1450 | 1450 | 1450 |
| `mdn-article` | Repeated layouts | 5130 | 1128 | 54 |
| `mdn-article` | Inline layouts of the real lines | 11788 | 8430 | 8430 |
| `mdn-article` | Inline layouts for intrinsic widths | 5566 | 5566 | 18 |
| `hn` | Inline layouts for intrinsic widths | 199 | 199 | 32 |
| `bbc-news` | Inline layouts for intrinsic widths | 492 | 492 | 0 |
| `sina-news` | Inline layouts for intrinsic widths | 626 | 626 | 28 |
| `wikipedia-article` | Inline layouts for intrinsic widths | 272 | 272 | 22 |

The repeated layouts that stayed after the grid step were atomic inlines: the layout at the width 0 and the
layout at an infinite width laid out each one with the same key. The step for intrinsic widths removed them.

**`layout_measure`, width 480, median microseconds.** The method of section 10: three builds (`af6341cb`, 724657b2,
and 7bb79088), three runs of each, in the order before, grid step, both, before, grid step, both, before, grid step,
both. The table shows the median of the three medians. `layout_document` is the time of the box tree and the layout
in the `split` line. Load average: 4.7 to 8.5. A difference below 10 % is not a result.

| Page | Change | Before | After the grid step | After both | Difference | Boxes before | Boxes after |
|---|---|---:|---:|---:|---:|---:|---:|
| `mdn-article` | `layout_document` | 62793 | 60319 | 45971 | -27 % | 35482 | 28129 |
| `mdn-article` | `full` | 266983 | 254012 | 245098 | -8 % | 35621 | 28268 |
| `mdn-article` | `height` | 130372 | 112093 | 97688 | -25 % | 35482 | 28129 |
| `mdn-article` | `append` | 150621 | 129694 | 114894 | -24 % | 35486 | 28133 |
| `mdn-article` | `clock` | 142056 | 124841 | 106188 | -25 % | 35482 | 28129 |
| `hn` | `layout_document` | 4225 | 4312 | 3083 | -27 % | 657 | 655 |
| `hn` | `full` | 8505 | 8256 | 6989 | -18 % | 657 | 655 |
| `hn` | `height` | 4997 | 4892 | 3785 | -24 % | 657 | 655 |
| `hn` | `append` | 5284 | 5142 | 4052 | -23 % | 663 | 661 |
| `hn` | `clock` | 5127 | 4990 | 3907 | -24 % | 657 | 655 |
| `bbc-news` | `layout_document` | 4332 | 4315 | 3136 | -28 % | 2947 | 2934 |
| `bbc-news` | `full` | 13042 | 12628 | 11604 | -11 % | 2913 | 2906 |
| `bbc-news` | `height` | 6996 | 6711 | 5903 | -16 % | 2913 | 2906 |
| `bbc-news` | `append` | 7715 | 7451 | 6521 | -15 % | 2915 | 2908 |
| `bbc-news` | `clock` | 7342 | 7059 | 5852 | -20 % | 2915 | 2908 |
| `sina-news` | `layout_document` | 10281 | 10277 | 6892 | -33 % | 2428 | 2387 |
| `sina-news` | `full` | 42866 | 40530 | 37020 | -14 % | 2451 | 2410 |
| `sina-news` | `height` | 16573 | 14972 | 12424 | -25 % | 2451 | 2410 |
| `sina-news` | `append` | 39911 | 35778 | 34593 | -13 % | 2458 | 2417 |
| `sina-news` | `scroll` | 19172 | 18073 | 15714 | -18 % | 2458 | 2410 |
| `sina-news` | `clock` | 17414 | 16114 | 12906 | -26 % | 2458 | 2410 |

The other numbers of these pages, of `wikipedia-article`, `python-docs`, `github-login`, and `discourse-login` are
from -15 % to +5 % of the number before. They are not results: the runs of one build are in two groups on this
machine. For example `wikipedia-article` `full` took 29.1 to 29.8 ms or 32.4 to 33.1 ms in each build, also in a
build that does not change the page. `mdn-article` `color`, `hover`, and `scroll` (-10 % to -12 %) make no layout. A first series of runs with the build of c500d534 in place of 7bb79088 gave
the same picture (`mdn-article` `layout_document` -28 %, `height` -19 %; `hn` `height` -13 %: there `hn` still had
the two layouts for its text with `overflow-wrap: anywhere`).

**What the numbers say.**

- The grid step alone gives no clear result. `layout_document` of `mdn-article` went from 62.8 ms to 60.3 ms (-4 %).
  Its `height` change was 14 % faster in this series and 4 % in the first one. The repeated layouts were mostly the
  content of the small subgrids, and these layouts are cheap.
- The two steps together save 27 % to 33 % of `layout_document` on `mdn-article`, `hn`, `bbc-news`, and `sina-news`,
  and 13 % to 26 % of a change that needs layout on these pages. Most of it comes from the intrinsic widths.
- On `hn` a change that needs layout went from 5.0 ms to 3.8 ms. Section 7 expected about 1.8 ms from O4 (keep the
  intrinsic widths between passes). O4 would still remove the questions for the intrinsic widths, but each
  question is now much cheaper. The rest of the time was not profiled.

**What stays.**

- The 549 second layouts of the grids on `mdn-article`. A grid could skip the second layout of an item whose result
  does not read its height. This needs the check `LayoutCx::reads_height` for grids and subgrids; it is not done.
- The intrinsic widths of text with floats (`sina-news`: 14 blocks in each layout) and with `break-spaces`
  (`mdn-article`, the code examples). Each rule of the list in the result, item 4, can move into the module, but
  each one copies more of the loop of `layout_inline`. `count_lines` and the new module already copy it: a fourth
  copy is a risk. A better step is one function for the decisions of the loop that the three callers share
  (section 15 does this).
- The min-content width of text with `overflow-wrap: anywhere` needs the layout at the width 0, because a word
  breaks between the characters and each part needs its own width from the host.

## 15. One line breaker

2026-12-18. Section 14 left three copies of the decisions of the line breaks: the loop of `layout_inline`,
`count_lines`, and `intrinsic::lines`. Now `layout/inline/breaker.rs` has them (`Breaker::step`), and the three
loops call it. The loops keep only their own cases: the floats, the move below a float, and the cuts of
`overflow-wrap` are in the loop of `layout_inline`. `intrinsic::line_width` stays a copy of the widths of
`build_line`, so the list of content that gets the full layout did not change.

**Correctness.** A trace (not committed) wrote one line for each call of `layout_prepared` (a hash of the start, the
end, and the forced break of each line, the width of its content, the rectangle of its fragment, the place and the
width of each child, and the width and the height of the flow), of `count_lines` (the result), and of `intrinsic::widths` (the
bits of the two widths). The old code and the new code ran the tests of `gloria` (5183353 lines), the tests of
`gloria-ref` with `flex_grid.rs` and `chrome_pages.rs` (24909 lines), and the 48 saved pages at the widths 480 and
1280 (649650 lines). The sorted lines are the same, and the pictures of the saved pages are the same. The only
difference: at the end of a deep tree, `tests/stack.rs` and `tests/text_clip.rs` made 4 inline layouts and 1
intrinsic width fewer. Each of their lines is a line of the old trace too; the count is different because the
stack permits another number of levels (see below). Two
runs of the new code gave the same trace.

**The stack.** The change moved functions between the code units of the compiler. In one build the compiler put
`fieldset::layout` into `LayoutCx::layout_box_now`, whose frame grew from 544 to 768 bytes, and a deep tree showed
5 % to 9 % fewer levels. `fieldset::layout` is now `#[inline(never)]`. A tree of 5000 levels of `div` elements
(the cases of `tests/stack.rs`, default stack budget) shows these levels:

| Style | Before | After |
|---|---:|---:|
| none | 314 | 314 |
| `display: flex` | 172 | 169 |
| `display: grid` | 120 | 120 |
| `display: table` | 70 | 70 |
| `float: left` | 148 | 148 |
| `position: absolute` | 166 | 166 |
| `display: inline-block` | 95 | 122 |

**`layout_measure`, width 480, median microseconds.** Four rounds, each with the build before (7fa1f8d2) and the
build after, one after the other. Load average: 3.9 to 6.2. A first series with three rounds of all pages of
section 14 (load average 4.4 to 12.5) gave `sina-news` `layout_document` +7 % and `mdn-article` `height` +10 %; this
series did not repeat them.

| Page | Change | Before | After | Difference |
|---|---|---:|---:|---:|
| `sina-news` | `layout_document` | 6685 | 6847 | +2 % |
| `sina-news` | `height` | 12422 | 12556 | +1 % |
| `sina-news` | `full` | 37121 | 37112 | 0 % |
| `mdn-article` | `layout_document` | 42748 | 43656 | +2 % |
| `mdn-article` | `height` | 104592 | 104902 | 0 % |
| `mdn-article` | `append` | 118942 | 122703 | +3 % |
| `mdn-article` | `full` | 239371 | 236312 | -1 % |
| `discourse-login` | `layout_document` | 509 | 505 | -1 % |

The other numbers of the two series are from -5 % to +6 %. The ones above +5 % are changes without an inline layout
(`mdn-article` `scroll`, `discourse-login` `color`, the `class` change of the generated page of `update_time`) and
the `class` change of `article.html` in `update_time` (251 and 264 µs). A third build with the same code of the
line breaker and other places of the functions in the code units gave +1 % for `article.html` and +3 % for the
generated page. In a profile of the `height` change of `mdn-article` (`/usr/bin/sample`, 6 seconds), the loops of
the lines and the line breaker have 2.1 % of the samples before and 1.8 % after.

## 16. Insertions and removals

2026-12-19. An `append` of one element gave new styles to all 280 elements of `discourse-login` and to 736 elements of
`wikipedia-article`. Four causes:

1. A run of sibling combinators (`+`, `~`) gave new styles to all children of the parent and to their descendants.
2. The rule `details > summary:first-of-type` of the style sheet of the engine gave new styles to all children for each
   structural pseudo-class.
3. In a document with a `form` attribute, a subtree with an element (a control, or an element with an id) gave new
   styles to all elements.
4. A selector that reads the value of a control at the left of a combinator (`:placeholder-shown ~ div li`) gave the
   parent and all its descendants new styles.

Now a run reaches only the later siblings within its reach that match the key of its right end, and their descendants
only if a combinator follows the run. A structural pseudo-class reaches only the children on the side that it reads
that match the key of its compound selector. The `form` attribute reaches only the controls and forms whose form owner
can change (`dom::form_names`), and their radio button groups. The value reaches the parent only for a `textarea`, a
`select`, or an `optgroup`. `docs/browser-design.md`, section 5, "The incremental update", has the rules. A defect
went away too: a required radio button that came or went did not give the other buttons of its group new styles.

**`layout_measure`.** Three rounds, each with the build before (7c5c77c5) and the build after, one after the other.
The time is the median of the three medians, in microseconds; "min" is the smallest time of the three rounds. Load
average: 4.6 to 8.5. `remove` is a new change of `layout_measure`: a script removes the middle child of the list of
`append`. Width 480:

| Page | Change | Styles before | Styles after | Before | After | Min before | Min after |
|---|---|---:|---:|---:|---:|---:|---:|
| `discourse-login` | `append` | 280 | 164 | 6902 | 6505 | 6655 | 5986 |
| `discourse-login` | `remove` | 76 | 70 | 6427 | 12066 | 5954 | 6075 |
| `discourse-login` | `full` | 251 | 251 | 14420 | 14908 | 14009 | 14470 |
| `wikipedia-article` | `append` | 736 | 18 | 12874 | 9354 | 11722 | 8672 |
| `wikipedia-article` | `remove` | 704 | 14 | 12599 | 9292 | 11423 | 8471 |
| `wikipedia-article` | `full` | 3557 | 3557 | 32774 | 31874 | 29853 | 30588 |
| `hn` | `append` | 97 | 4 | 4439 | 4277 | 4177 | 3942 |
| `hn` | `remove` | 92 | 0 | 4390 | 4229 | 4143 | 3883 |
| `hn` | `full` | 772 | 772 | 7866 | 7578 | 7551 | 7008 |
| `github-login` | `append` | 20 | 18 | 1363 | 1349 | 1271 | 1233 |
| `github-login` | `remove` | 18 | 16 | 1155 | 1148 | 1075 | 1046 |
| `github-login` | `full` | 103 | 103 | 6271 | 6618 | 5941 | 6008 |

Width 1280:

| Page | Change | Styles before | Styles after | Before | After |
|---|---|---:|---:|---:|---:|
| `discourse-login` | `append` | 241 | 135 | 4689 | 4206 |
| `discourse-login` | `remove` | 238 | 132 | 4648 | 4201 |
| `wikipedia-article` | `append` | 736 | 18 | 14602 | 10800 |
| `wikipedia-article` | `remove` | 704 | 14 | 14407 | 10726 |
| `hn` | `append` | 97 | 4 | 4358 | 4245 |
| `hn` | `remove` | 92 | 0 | 4309 | 4182 |
| `github-login` | `append` | 19 | 17 | 1340 | 1324 |
| `github-login` | `remove` | 17 | 15 | 1136 | 1122 |

The `remove` of `discourse-login` at 480 has two times: some rounds of both builds take 6400 µs, others 12100 µs. The
layout is most of the time of these changes, so fewer styles make them only 1 % to 27 % faster. In `discourse-login` the list is
`section#main`, and its children are `div` elements. Its style sheets have `:empty` and a structural pseudo-class with
the key `div` at the left of a combinator, so the list and its children still get new styles with their descendants.

**`update_time`.** The same before and after: `article.html` full 374 and 379 µs, the generated page full 28734 and
27705 µs, `class` 1994 and 2020 µs.

## 17. Kept intrinsic widths (O4)

2026-12-19. The page keeps the results of `LayoutCx::intrinsic_in` between the layout passes (`layout/kept.rs`,
`Core::widths`; `docs/browser-design.md`, section 6, "The intrinsic widths between passes").

**The key.** The element, the kind of the box, the definite height, and the state of the layout around the box that
the result reads (`LayoutCx::context`: `in_item`, `base_passed`, and `cell`). The table of one pass has the same key.
Before, the first question for a box decided its widths in the pass, and the state of the layout around the box was
not in the key. A kept width changes the order of the questions, so the key needs that state. A result that did not
read the state (`LayoutCx::read_context`) is the result for each state (`ANY_CONTEXT`): with the state in each key,
the full layout of `hn` made 726 boxes instead of 655 and took 37 % more time. A search with a check that compared
the two results found no box on `hn`, `bbc-news`, `sina-news`, and the pages of the tests whose widths differ
between two states. The key is a guard, not a fix of a known defect.

**What removes an entry.** A change of the tree removes the entries of its nodes and of their ancestors in the
composed tree and in the flat tree. A new style in a layout property, or a new style of a pseudo-element, removes the
entries of the element and its ancestors (`dom::StyleLog`; the setters of the style slots record them). A new
viewport, new fonts, a new image, a video size, a scroll bar that takes space, and a change of `lang` clear the table.
A box with content of other elements (counters, quotation marks, the text of a marker from a counter,
`::first-letter`, `::first-line`) and its ancestors have no entry. A result that read the tracks of a subgrid, a shape
image, the trim of an outer box, or the places of anchors, or that the stack guard cut, stays only for its pass.

**Anchor functions.** The first version kept nothing if the thread had read a style sheet with an anchor function
(`css::math::has_anchor_functions`). That flag stays true for the thread: after `github-login`, no later page in
`layout_measure` kept a width. Only an absolutely positioned box reads the places of anchors, and an intrinsic width
does not lay out such boxes. Now only a box that anchor positioning places, or that has an anchor function, has no
entry.

**Memory.** The table counts in the layout limit. After a change at the width 480: `hn` 16 KB (222 elements),
`sina-news` 22 KB (312), `bbc-news` 57 KB (792), `wikipedia-article` 27 KB (380), `mdn-article` 298 KB (4202),
`github-login` 1 KB (13).

**The check.** `Page::check_incremental` compares each kept width with the width of an update from nothing.
`tests/incremental.rs` has random changes on pages with tables, flex, grid, inline blocks, floats, `::first-line`,
`::first-letter`, counters, quotation marks, container queries, percentages, shadow trees, `display: contents`,
anchors, and vertical text (`kept_intrinsic_widths`), a font and an image that arrive, and a count of the computed
widths (`work::intrinsics`): a change in one cell of a table with 40 rows computes less than a tenth of the widths of
the full layout, and a change of `color` computes none. Without the removal of the entries of a new style, the check
fails; without the clear for a new image, it fails too.

**`layout_measure`.** Width 480. The machine is shared (load average 4 to 18), and the times of one build move by
up to 10 % between runs. Thus the table gives instructions, a number that the load does not change: `--rounds N`
runs exactly N rounds of one change (`--only`), and the instructions of the process (`/usr/bin/time -l`, "instructions
retired") with N rounds, less the instructions with 0 rounds, divided by N, are the instructions of one round. Each
number is the median of three runs (two for the small changes); the runs are within 1 % of each other, and a
difference below 1 % changes sign between sessions. The unit is millions of instructions for one round. "Before" is 2f81d941, "first" is dbf730d6 (the first version of
O4), and "after" is the version with the two changes below.

| Page | Change | Before | First | After | After/before |
|---|---|---:|---:|---:|---:|
| `hn` | `full` | 121.0 | 117.9 | 117.0 | −3.3 % |
| `bbc-news` | `full` | 173.4 | 173.8 | 173.4 | 0.0 % |
| `sina-news` | `full` | 610.1 | 609.1 | 607.3 | −0.5 % |
| `mdn-article` | `full` | 2883 | 2818 | 2810 | −2.5 % |
| `github-login` | `full` | 80.9 | 81.0 | 80.6 | −0.4 % |
| `login.html` | `full` | 6.06 | 6.05 | 6.00 | −1.0 % |
| `hn` | `height` | 62.7 | | 23.5 | −62 % |
| `hn` | `append` | 64.5 | | 26.0 | −60 % |
| `hn` | `clock` | 64.7 | | 26.0 | −60 % |
| `bbc-news` | `height` | 82.4 | | 69.0 | −16 % |
| `bbc-news` | `append` | 88.7 | | 75.9 | −14 % |
| `bbc-news` | `clock` | 87.8 | | 74.8 | −15 % |
| `sina-news` | `height` | 181.8 | | 171.1 | −6 % |
| `sina-news` | `append` | 206.3 | | 189.5 | −8 % |
| `sina-news` | `clock` | 204.9 | | 190.7 | −7 % |
| `login.html` | `height` | 3.96 | | 3.77 | −5 % |
| `login.html` | `append` | 4.38 | | 4.16 | −5 % |
| `login.html` | `clock` | 4.08 | | 3.92 | −4 % |

**The cost of the full layout.** A first report gave the full layout 2 % (`hn`) to 11 % (`bbc-news`) more time. That
was the load of the machine. With instructions, in two sessions, the first version was 0.2 % and 0.7 % above the build
before on `bbc-news`, within 0.3 % on `github-login` and `login.html`, and 0.1 % to 2.6 % below it on the other pages. The pass table of intrinsic widths uses the `FastMap` of
the engine in place of the SipHash of `HashMap`, and that saves more than the kept table costs. A build with a switch
for each part of O4 gave the cost of each part on a full layout of `bbc-news`:

1. The setters of the style slots read the document of the node for each call, to see if the style log is on. The
   cascade calls `set_pseudo_style` for each pseudo-element of each element. This was 1.6 M instructions (0.9 %). Now a
   setter reads the document only if the slot gets another style object (`dom::other_style`).
2. The fill of the kept table (`kept_key`, `owners`, `KeptWidths::put`): 0.7 M instructions (0.4 %). It stays: the
   saving of the `FastMap` is larger, and without the fill the first change after a load or a new viewport has no gain.
3. `tree::mark_outside` walked each box tree two times with a list of all boxes: 0.3 M instructions (0.2 %). Now a walk
   that only reads returns first if no box has content from other elements.

The times agree. Six runs of each build, one after the other, `--only full`, the smallest median and the smallest time
of the rounds in µs: `hn` 7406 and 6945 before, 7235 and 6874 after; `bbc-news` 11732 and 11358 before, 11927 and 11482
after; `github-login` 6347 and 6000 before, 6279 and 5977 after; `login.html` 427 and 405 before, 425 and 404 after.
The cycles of the process (six runs) for one round of `bbc-news` are 40.6 M before and 40.1 M after.

What the numbers say:

1. `hn` gets the saving of section 3.6: its table asks for the intrinsic widths of all rows in each pass. A change
   now costs 40 % of its instructions before.
2. `bbc-news`: 14 % to 16 % fewer instructions for a small change; a third of the boxes go away. The rest is the
   cascade and the block layout, which O4 does not change.
3. `sina-news` and `login.html`: few intrinsic widths, so 4 % to 8 % less. `github-login` keeps the widths of only 13
   elements.
4. The full layout fills the table again and costs no more than before. The cascade before a layout with a new
   viewport records no style.

**`update_time`.** Five runs of each build, one after the other; the smallest mean time in µs. `full`: `article.html`
374 before and 373 after, `login.html` 374 and 373, the generated page 27790 and 27712. `class`: `article.html` 258 and
236, `login.html` 220 and 208, the generated page 2043 and 2073 (color) and 12321 and 11322 (padding). `hover` is the
same (31, 26, and 3368 before; 31, 26, and 3405 after).

## 18. After O4: where the time goes

2026-12-19. Step 5 of section 7 says: measure again after O4, and start O5 only if the layout part is above 40 % of
`height` on the large pages with incremental styles. This section has the measurement. The build is 2119fee7.

**Method.** Width 480. The instructions of one round come from the method of section 17 (`--rounds N`, `/usr/bin/time -l`).
N gives about 3 seconds of rounds (20 to 20000 rounds). Each number is the median of two runs; the two runs are
within 1 % of each other (`discourse-login` `hover`: 7 %). A round makes the change or takes it back, so a number is
the mean of the two. The split comes from `/usr/bin/sample`: 6 seconds of rounds of `layout_measure --only CHANGE
--seconds 12`. Each sample goes to the innermost stage on its stack. The split is a split of samples, thus of time;
the table applies it to the instructions. A stage with fewer instructions for each cycle than the mean gets a share
that is a little too large. The script that splits the samples is not in the repository. The stages:

- Cascade: `RuleSet::style_document`, `RuleSet::restyle`, `RuleSet::hidden_style`.
- Box tree: `layout::tree::build_all`, `tree::text_control_box`.
- Layout: `layout::layout_document_kept`, `layout::relayout_control`, without the intrinsic widths.
- Intrinsic widths: `LayoutCx::intrinsic_in`.
- Drop: the drop of the old fragment tree (`Core::drop_layout`).
- Display list: `paint::build::build_within`.
- Scripts: the engine (the script of the change, the bindings, and the listeners and observers of the page).
- Hit test: `paint::build::hit_path` and `hit_list`.
- Paint metrics: `Core::measure_paint` (the walk for `largest-contentful-paint` and `layout-shift`).
- Control boxes: `Page::boxes`, the walk that finds the boxes of the form controls for `paint_controls` and `box_of`.
- Other: the remaining work of `Page::pump` and of the input event (for example the text layout of
  `paint_text_controls`).

**The changes, millions of instructions for one round, and per cent of the samples.** `wikipedia-article` and
`mdn-article` have no visible text field at 480. On `bbc-news` and `sina-news` the key press does not change the
value of the field (section 2).

| Page | Change | M instructions | Cascade | Box tree | Layout | Intrinsic widths | Drop | Display list | Scripts | Hit test | Paint metrics | Control boxes | Other |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `hn` | `full` | 117 | 36 | 3 | 10 | 34 | 3 | 3 | 8 | 0 | 2 | 0 | 1 |
| `hn` | `height` | 23.8 | 0 | 17 | 47 | 2 | 4 | 12 | 9 | 0 | 6 | 3 | 1 |
| `hn` | `append` | 25.9 | 1 | 16 | 43 | 2 | 3 | 11 | 15 | 0 | 6 | 2 | 1 |
| `hn` | `remove` | 26.0 | 1 | 16 | 43 | 2 | 3 | 11 | 15 | 0 | 6 | 2 | 1 |
| `hn` | `color` | 6.58 | 3 | 0 | 0 | 0 | 0 | 47 | 16 | 0 | 21 | 9 | 4 |
| `hn` | `type` | 6.04 | 3 | 0 | 1 | 0 | 0 | 51 | 17 | 0 | 0 | 23 | 5 |
| `hn` | `hover` | 4.19 | 10 | 0 | 0 | 0 | 0 | 0 | 12 | 71 | 0 | 0 | 6 |
| `bbc-news` | `full` | 173 | 32 | 5 | 17 | 10 | 1 | 3 | 26 | 0 | 1 | 2 | 2 |
| `bbc-news` | `height` | 69.2 | 0 | 11 | 42 | 2 | 3 | 6 | 27 | 0 | 3 | 4 | 3 |
| `bbc-news` | `append` | 75.1 | 0 | 11 | 40 | 2 | 2 | 5 | 30 | 0 | 2 | 3 | 4 |
| `bbc-news` | `remove` | 77.6 | 3 | 10 | 39 | 2 | 2 | 5 | 30 | 0 | 2 | 3 | 3 |
| `bbc-news` | `color` | 23.4 | 1 | 0 | 0 | 0 | 0 | 16 | 58 | 0 | 7 | 10 | 7 |
| `bbc-news` | `type` | 14.4 | 0 | 0 | 0 | 0 | 0 | 0 | 80 | 0 | 0 | 10 | 10 |
| `bbc-news` | `hover` | 40.3 | 4 | 0 | 0 | 0 | 0 | 9 | 52 | 18 | 4 | 7 | 7 |
| `sina-news` | `full` | 609 | 42 | 6 | 15 | 3 | 1 | 5 | 24 | 0 | 3 | 1 | 0 |
| `sina-news` | `height` | 169 | 0 | 17 | 44 | 1 | 3 | 13 | 9 | 0 | 8 | 4 | 1 |
| `sina-news` | `append` | 192 | 1 | 16 | 40 | 1 | 2 | 12 | 16 | 0 | 7 | 4 | 1 |
| `sina-news` | `remove` | 190 | 0 | 15 | 41 | 1 | 3 | 12 | 17 | 0 | 7 | 3 | 1 |
| `sina-news` | `color` | 53.1 | 0 | 0 | 0 | 0 | 0 | 43 | 15 | 0 | 26 | 12 | 4 |
| `sina-news` | `type` | 34.6 | 0 | 0 | 0 | 0 | 0 | 68 | 9 | 0 | 0 | 18 | 5 |
| `sina-news` | `hover` | 34.0 | 2 | 0 | 0 | 0 | 0 | 0 | 22 | 61 | 0 | 13 | 2 |
| `wikipedia-article` | `full` | 474 | 60 | 4 | 12 | 2 | 1 | 3 | 15 | 0 | 2 | 0 | 0 |
| `wikipedia-article` | `height` | 97.6 | 0 | 15 | 47 | 1 | 4 | 11 | 12 | 0 | 7 | 1 | 1 |
| `wikipedia-article` | `append` | 113 | 2 | 14 | 42 | 0 | 3 | 10 | 21 | 0 | 7 | 1 | 1 |
| `wikipedia-article` | `remove` | 113 | 2 | 14 | 42 | 0 | 4 | 10 | 19 | 0 | 6 | 1 | 1 |
| `wikipedia-article` | `color` | 26.1 | 1 | 0 | 0 | 0 | 0 | 44 | 17 | 0 | 30 | 5 | 3 |
| `wikipedia-article` | `hover` | 37.1 | 5 | 0 | 0 | 0 | 0 | 31 | 17 | 19 | 20 | 3 | 3 |
| `mdn-article` | `full` | 2809 | 34 | 5 | 18 | 5 | 2 | 6 | 23 | 0 | 1 | 3 | 3 |
| `mdn-article` | `height` | 944 | 0 | 13 | 35 | 1 | 5 | 13 | 25 | 0 | 2 | 5 | 2 |
| `mdn-article` | `append` | 1060 | 0 | 11 | 31 | 1 | 4 | 11 | 35 | 0 | 2 | 4 | 1 |
| `mdn-article` | `remove` | 1066 | 0 | 12 | 30 | 1 | 5 | 12 | 34 | 0 | 2 | 4 | 1 |
| `mdn-article` | `color` | 296 | 0 | 0 | 0 | 0 | 0 | 34 | 45 | 0 | 5 | 12 | 4 |
| `mdn-article` | `hover` | 165 | 0 | 0 | 0 | 0 | 0 | 0 | 41 | 46 | 0 | 9 | 3 |
| `github-login` | `full` | 80.6 | 24 | 1 | 6 | 1 | 1 | 4 | 62 | 0 | 0 | 0 | 1 |
| `github-login` | `height` | 10.9 | 2 | 7 | 41 | 1 | 6 | 3 | 36 | 0 | 2 | 1 | 2 |
| `github-login` | `append` | 16.6 | 28 | 5 | 26 | 0 | 4 | 2 | 31 | 0 | 1 | 0 | 3 |
| `github-login` | `remove` | 16.2 | 25 | 4 | 26 | 0 | 5 | 2 | 34 | 0 | 1 | 0 | 3 |
| `github-login` | `color` | 2.05 | 11 | 0 | 0 | 0 | 0 | 11 | 62 | 0 | 5 | 2 | 8 |
| `github-login` | `type` | 6.30 | 10 | 0 | 1 | 0 | 0 | 4 | 73 | 0 | 2 | 2 | 8 |
| `github-login` | `hover` | 2.08 | 19 | 0 | 0 | 0 | 0 | 0 | 56 | 17 | 0 | 0 | 8 |
| `discourse-login` | `full` | 193 | 25 | 1 | 3 | 1 | 0 | 4 | 65 | 0 | 0 | 0 | 1 |
| `discourse-login` | `height` | 34.0 | 1 | 7 | 15 | 1 | 2 | 4 | 67 | 0 | 1 | 0 | 1 |
| `discourse-login` | `append` | 80.3 | 57 | 3 | 8 | 1 | 1 | 2 | 26 | 0 | 0 | 0 | 1 |
| `discourse-login` | `remove` | 227 | 18 | 2 | 3 | 0 | 1 | 1 | 74 | 0 | 0 | 0 | 1 |
| `discourse-login` | `color` | 4.29 | 7 | 0 | 0 | 0 | 0 | 27 | 56 | 0 | 3 | 3 | 4 |
| `discourse-login` | `type` | 346 | 5 | 0 | 0 | 0 | 0 | 1 | 94 | 0 | 0 | 0 | 0 |
| `discourse-login` | `hover` | 32.3 | 40 | 7 | 17 | 1 | 2 | 4 | 24 | 3 | 1 | 0 | 2 |
| `login.html` | `full` | 6.03 | 30 | 6 | 35 | 8 | 2 | 3 | 9 | 0 | 0 | 1 | 5 |
| `login.html` | `height` | 3.75 | 1 | 10 | 57 | 7 | 3 | 5 | 9 | 0 | 1 | 1 | 6 |
| `login.html` | `append` | 4.18 | 5 | 8 | 50 | 4 | 3 | 5 | 14 | 0 | 1 | 1 | 8 |
| `login.html` | `remove` | 3.79 | 3 | 9 | 57 | 4 | 3 | 4 | 13 | 0 | 1 | 1 | 7 |
| `login.html` | `color` | 0.71 | 8 | 0 | 0 | 0 | 0 | 21 | 35 | 0 | 5 | 4 | 27 |
| `login.html` | `type` | 1.19 | 12 | 1 | 5 | 0 | 0 | 13 | 38 | 0 | 0 | 7 | 24 |
| `login.html` | `hover` | 0.43 | 0 | 0 | 0 | 0 | 0 | 0 | 15 | 57 | 0 | 0 | 27 |

The layout still makes most boxes of a full layout for a `height` change (`work::boxes` of one round, and of one full
layout in the `split` line): `hn` 587 of 660, `bbc-news` 1987 of 2934, `sina-news` 2355 of 2387, `wikipedia-article`
1211 of 1561, `mdn-article` 21827 of 28129. `min` (section 2) is 36, 48, 307, 55, and 77.

**The first load.** `layout_measure --loads N` (a new option) makes the page and loads it N times with one Text
interface. A first load is the instructions with N = 1 less the instructions with N = 0 (only `CosmicText::new`: 174 M
instructions, 271 M for `github-login` with its replay files). A later load is the instructions with N = 11 less N = 1,
divided by 10: the caches of the Text interface are full then. The instructions include the drop of the page. The
median of three runs. `portal-fetch` and
`portal-xhr` are the first pages of the two tests of `crates/gloria-ref/tests/portal.rs`, as saved pages with their
`fetch` and `XMLHttpRequest` answers (not in the repository). The time is the time of the first load in the run.

| Page | First load (M instructions) | Later load (M instructions) | First load (ms) | Two installs of the bindings | Parse and compile of the bindings, part of an install |
|---|---:|---:|---:|---:|---:|
| `login.html` | 1691 | 1108 | 150 | 96 % | 83 % |
| `portal-fetch` | 1585 | 1123 | 145 | 95 % | 83 % |
| `portal-xhr` | 1636 | 1118 | 145 | | |
| `github-login` | 6225 | 5657 | 508 | 21 % | 83 % |

The two right columns come from samples of later loads (`--loads 2000`, 6 seconds). Each load makes two engines and
installs the bindings in each (`js::install`): one for the first empty document in `Page::new` (`new_engine`), and
one for the document of the response (`Page::commit`). One install is about 530 M instructions. 83 % of an install is
`Vm::compile_source_at` for the files of `js/*.js` (parse 43 %, compile 51 % of it): the cache of shared code
(`Vm::shared_code`) belongs to one engine, so each engine parses and compiles all files again. The cascade, the box
tree, the layout, and the display list of a login page are less than 1 % of its load. The full layout of
`login.html` is 6 M instructions; its load is 1108 M to 1691 M.

**What the numbers say.**

1. The rule of step 5 is true. On the five large pages with incremental styles, the layout and the intrinsic widths
   are 36 % (`mdn-article`) to 49 % (`hn`) of `height`, and with the box tree and the drop of the old tree 54 % to
   70 %. `append` and `remove` have nearly the same parts. O4 removed the intrinsic widths: they are 1 % to 2 % of
   these changes now. The layout still makes 68 % to 99 % of the boxes of a full layout, and `min` is 0.3 % to 13 % of
   them.
2. The first load of a login page is about 180 to 280 times the cost of its full layout. 95 % of it is the two installs of
   the bindings. On the device (5 to 10 times slower) the load of `portal-fetch` is 0.7 to 1.5 s, and the full
   layout of `login.html` (448 µs here) 2 to 5 ms.
3. A change without layout (`color`, `type`, `hover`) is mostly paint and walks: the display list (31 % to 68 % on
   `hn`, `sina-news`, `wikipedia-article`), the paint metrics (20 % to 30 % of `color` on the same pages, until the
   first input of the user ends `largest-contentful-paint`), the control boxes (9 % to 23 % on `hn` and `sina-news`;
   `box_of` makes the map of all boxes for one box), and the hit test (46 % to 71 % of `hover` on `hn`,
   `sina-news`, `mdn-article`, and `login.html`; a pointer move tested the point two times).
4. The scripts of the page are the largest part on `github-login` and `discourse-login` (24 % to 94 %), and a large
   part on `bbc-news` and `mdn-article` (23 % to 80 %). An incremental layout does not change them.
5. A full pass is still mostly the cascade (24 % to 60 %), and on `hn` the intrinsic widths of the first layout
   (34 %): a full pass fills the kept table again.

**Recommendation.**

1. **Next: the first load.** It is the cost of the first use, and it is two orders of magnitude larger than each change.
   Two steps, each with its own plan:
   - Do not install the bindings into the engine of the first empty document of `Page::new` until something needs
     them (a script of that document, or a host call that needs its window). Expected: one install less, about
     530 M instructions, 47 % of a later load and 33 % of a first load of `portal-fetch`.
   - Compile the files of `js/*.js` one time for the thread, and give the code to each new engine. The code has
     references into the heap of its engine (the interned names, the constants), so this needs a form of the code
     without them, or a copy into the new heap. Expected: 83 % of each install after the first one, about 440 M
     instructions; with the first step, a later load of `portal-fetch` goes from 1123 M to about 150 M. The first
     load of the process still compiles one time (about 1055 M after the first step). Only a form of the code that
     the build makes (a snapshot) removes that too.
2. **Then O5 for the large pages, box tree first.** Keep the box tree between passes (step 1 of O5): it is 11 % to
   17 % of `height`, `append`, and `remove` on the five large pages, and the table of `layout_box` (step 2) needs a
   stable address of each box. The upper bound of the full O5 (box tree, layout, and drop go away; the copies of the
   fragments cost about the display list): `hn` `height` 23.8 M to about 10 M, `bbc-news` 69 M to about 33 M,
   `sina-news` 169 M to about 81 M, `wikipedia-article` 98 M to about 43 M, `mdn-article` 944 M to about 560 M. The
   blocks in the flow of the changed block formatting context run again, so the real saving is smaller on an article.
3. **Small steps for the changes without layout.** `box_of` can walk to the one box, or `paint_controls` and `box_of`
   can share one map for one layout and one set of scroll offsets: up to 23 % of `type` on `hn` and 18 % on
   `sina-news`. The search of the paint metrics can skip the subtrees that did not change: up to 30 % of `color`.
   The display list stays the largest part of these changes; a partial display list is part of O6.

**One hit test for a pointer move.** A pointer move tested the point before its events (their target) and again in
its default action (the hover state). Each test walks the fragments in paint order. Now the default action uses the
first result if no listener changed a fact that the test reads (`Core::hit_facts`: the version of the tree and of the
states, the layout, the styles, the scroll offsets, and the visual viewport). The test
`a_pointer_move_tests_the_point_again_only_after_a_change` (`crates/gloria/tests/elements_from_point.rs`) counts the
tests with the new counter `work::hits`: 2 before and 1 after for a move whose listeners change nothing, and 2 after
a listener changes the layout, a style, the scroll offset of an element or of the viewport, or the tree. `hover`,
millions of instructions for one round, the method above:

| Page | Before | After | Difference |
|---|---:|---:|---:|
| `hn` | 4.195 | 2.552 | −39 % |
| `bbc-news` | 40.29 | 37.55 | −7 % |
| `sina-news` | 33.97 | 25.71 | −24 % |
| `wikipedia-article` | 37.06 | 33.16 | −11 % |
| `mdn-article` | 164.9 | 142.6 | −14 % |
| `github-login` | 2.081 | 1.874 | −10 % |
| `discourse-login` | 32.3 | 31.3 | −3 % |
| `login.html` | 0.435 | 0.298 | −31 % |

The `discourse-login` runs differ by 7 % before the change. `full`, `height`, `color`, and `type` of `hn` and
`login.html` are within 0.7 % of the numbers before.

## 19. The first load: one install of the bindings

2026-12-19. Section 18, recommendation 1, has two steps for the first load. This section has the result of the first
step and the design of the second step, with the measured split of an install. The second step needs a large
change of the engine, so it is not done.

**Step 1: the first empty document gets its bindings when it is used.** `Page::new` makes the engine of its empty
document without the bindings, and the first task in that document installs them (`Page::bindings`): a script of
`Page::eval`, an event, or a callback. A navigation before such a task makes the engine of the new document with the
bindings, as before, so a load installs the bindings one time. The event dispatch (`Page::dispatch_event`,
`dispatch_window_event`), the `MediaQueryList` update, and the `visualViewport` events of `Page::pump` skip the
document while it has no bindings: no script ran in it, so no listener and no object can see them. Without these
three, the first `pump` before the response installed the bindings (the `MediaQueryList` update runs in the first
frame of each document). A later install gets the settings of the host at that time, as a new document does: with
`Page::set_touch_points(1)` before the first script, the empty document has `TouchEvent` now; before, it had the
setting of the time of `Page::new`.

The tests are `crates/gloria/tests/first_document.rs`. The new counter `work::installs` counts the calls of
`js::install`. A load with `Page::load_html`, a navigation, and a navigation whose response comes after 20 frames
with taps, a resize, and `Page::set_viewport` install the bindings one time. A host that calls the setters, the
input events, `Page::find`, the clipboard functions, and `pump` on the empty document installs nothing. A script of
`Page::eval` in the empty document sees the window, the interfaces, and the events that the host dispatches after
the script; a second script installs nothing more. A frame without a source still has an empty document with its
bindings.

**Method.** The method of section 18, "The first load": `layout_measure --loads N`, width 480, instructions retired
(`/usr/bin/time -l`), the median of three runs. Before is the build 1dd6ecf0, after is the build of step 1. A first
load is I(1) − I(0), and I(0) (only the Text interface) differs by up to 96 M between runs; thus a first load has a
spread of about 15 %. A later load is (I(11) − I(1)) / 10; its three runs are within 2 %. The time is the time of the
first load of one run, with other work on the machine.

| Page | First load, before (M) | First load, after (M) | Later load, before (M) | Later load, after (M) | Later load, difference | First load, before (ms) | First load, after (ms) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `login.html` | 1717 | 1142 | 1108 | 568 | −540 M (−49 %) | 145 | 109 |
| `portal-fetch` | 1516 | 1113 | 1122 | 577 | −545 M (−49 %) | 138 | 97 |
| `portal-xhr` | 1580 | 1107 | 1118 | 574 | −544 M (−49 %) | 146 | 99 |
| `github-login` | 6241 | 5796 | 5663 | 5126 | −537 M (−9 %) | 514 | 476 |

One install is thus about 540 M instructions. On the device (5 to 10 times slower), a later load of `portal-fetch`
goes from 0.7 to 1.5 s to about 0.4 to 0.8 s by the ratio of the instructions.

**The split of an install.** The samples of later loads after step 1 (`--loads 2000`, 6 seconds of `/usr/bin/sample`).
A sample counts for the outermost function of each class on its stack. `parse` is `parser::parse_eval`; `parse and
compile` is `Vm::compile_source_at` (the parse is in it); `later functions` is `compiler::compile_later` in the
install (the first call of a function of the bindings parses the function again and compiles it); `collections` is
`Vm::collect_after` in `run_parts`. The rest runs the files and the Rust part of `js::install` (the interface objects).

| Page | Install, part of a later load | Parse and compile | Parse | Compile | Later functions | Collections | Rest |
|---|---:|---:|---:|---:|---:|---:|---:|
| `login.html` | 92 % | 82.5 % | 35.3 % | 47.2 % | 2.5 % | 6.3 % | 8.7 % |
| `portal-fetch` | 90 % | 83.9 % | 35.8 % | 48.1 % | 2.4 % | 6.1 % | 7.6 % |

The percentages after the first column are parts of the install. Thus of the 568 M of a later load of `login.html`,
the parse and the compile of the files of `js/*.js` are about 430 M, and the instantiation (the run of the files,
the later functions, and the collections) is about 90 M.

**Step 2: compile the bindings one time for the thread (design, not done).** `Vm::shared_code` keeps the compiled
program of each file for one engine. Each engine, thus each load and each worker, parses and compiles all files
again. The code cannot go to another engine as it is:

- An `Atom` is the number of an interned name in the table of one heap. The instructions (28 of the 142 variants of
  `Instr` have an `Atom`: `LoadStr`, the property and the variable instructions), `FunctionProto::name`,
  `LaterCode::outer` and `LaterCode::name`, and the scopes of `EvalSite` have such numbers. The same text gives other
  numbers in another heap, because the host and the scripts intern names in another order.
- `FunctionProto::caches` has the inline caches. An entry names a shape and an epoch of one heap. An entry of heap A
  that is read in heap B can match a shape of B with other properties: a property read gives a wrong value. The
  caches must never go from one heap to another.
- `Origin` counts the bytes of the code in the counters of one heap (`CodeCounters`), and `LaterCode::code` keeps the
  code of a later function for the realms of one heap.

The options, with the measured parts:

1. **Keep the parse result for the thread.** The AST has no value of a heap (`ast::Name` is `Rc<str>`, a string
   literal is UTF-16), and `parse_eval` does not read the heap. A table of the thread (key: the address and the
   length of the static text) keeps the `Program` of each file, and `compile_source_at` uses it for a trusted
   shared text. Gain: the parse, 35 % of an install, about 185 M of each later load. Cost: the AST of all files
   (688 KB of text) stays in memory for the life of the thread, also the bodies of the functions that compile at
   their first call; its size is not measured. The change of the engine is small.
2. **A form of the code without the heap, and a copy into each heap.** After the first engine compiles a file, the
   engine makes a form of the program in which each `Atom` is an index into a list of strings of the program, with
   no caches and no counters. A table of the thread keeps this form. A new engine interns the strings of the list
   (one call for each name), copies the tree of functions with the numbers of its own heap, makes new cells for the
   caches, and counts the bytes in its own counters. The later functions stay later: the copy has an empty
   `LaterCode::code`, and the first call compiles the function in the heap that calls it, as now. Gain: the parse
   and the compile, 83 % of an install, about 430 M of each later load, less the cost of the copy (the code of the
   page has 381 KB of instructions, 197 KB of constants, and 454 KB of function records: docs/performance.md, "The
   size of a new document"; the cost of the copy is not measured). A later load of `login.html` goes from 568 M to
   about 140 M plus the copy; a worker starts faster too (most of its start is the same parse and compile). The
   first load of the process still compiles one time. Cost: a function that maps each variant of `Instr` and each
   other structure with an `Atom` in both directions. The match must have no `_` arm, so that the compiler stops a
   new variant with an `Atom` that the map does not know. A wrong map gives the trusted code a wrong property name,
   so the change needs a test that compares the two forms of each file (the copy and a new compile give the same
   instructions after the map), and the checks of the engine (Test262 and `GLORIA_GC_STRESS=1`).
3. **A snapshot that the build makes.** It removes the first compile of the process too, but it needs a stable
   format of the code and a build step. Not now.

**Recommendation.** Do option 2, with its comparison test, as its own plan. Option 1 saves less than one half of
option 2, and it keeps memory that is not measured. Measure the cost of the copy first: if it is above 10 % of the
parse and compile, find the large parts before the map is written.

## 20. The parse and the compile of the bindings

2026-12-19. Section 19 measured that the parse and the compile of the files of `js/*.js` are 83 % of an install of
the bindings, and an install is 92 % of a later load of `login.html`. This section has three steps against that
cost, in this order: make the compile smaller, parse less, and compile one time for each thread. Each step is a
commit.

**Method.** The method of section 19: `layout_measure --loads N`, width 480, instructions retired (`/usr/bin/time
-l`), the median of three runs. A first load is I(1) − I(0); I(0) differs by up to 100 M between runs, so a first
load has a spread of about 15 %. A later load is (I(11) − I(1)) / 10; its three runs are within 9 %. The splits come
from `/usr/bin/sample` on `--loads 3000` or more. "Before" is the build of 4038f452.

| Page | Later load, before (M) | After step 1 (M) | After step 2 (M) | After step 3 (M) | Difference |
|---|---:|---:|---:|---:|---:|
| `login.html` | 568 | 512 | 373 | 124 | −444 M (−78 %) |
| `portal-fetch` | 583 | 524 | 381 | 131 | −452 M (−78 %) |
| `portal-xhr` | 580 | 517 | 386 | 129 | −451 M (−78 %) |
| `github-login` | 5123 | 4915 | 4772 | 4523 | −600 M (−12 %) |

| Page | First load, before (M) | After step 1 (M) | After step 2 (M) | After step 3 (M) |
|---|---:|---:|---:|---:|
| `login.html` | 1115 | 1176 | 1039 | 1005 |
| `portal-fetch` | 1037 | 885 | 845 | 869 |
| `portal-xhr` | 1029 | 1042 | 904 | 911 |
| `github-login` | 5746 | 5441 | 5449 | 5337 |

Step 1 helps the scripts of a page too, so `github-login` gets more than an install from it. Steps 1 and 2 make the
install of a first load smaller too, but the spread of a first load hides most of the difference. Step 3 does not
change a first load (see below).

**Step 1: why the compile was 47 %.** The functions that compile at their first call did not make the compile
small, because most of the compile was the scope analysis (`scope.rs`), not the code. The analysis walked each file
three times: the walk of the program, `captured_names` of the function of the file, and `outer_names` of each
function in it, which walked the tree of that function again. In the samples, `scope::` was 29 % of a later load,
and the code generation was about 12 %. Each `ast::Function` now keeps the set of all names that it and its inner
functions mention (`Function::names`, `scope::all_names`), so the analysis walks each function one time.

The code that compiles at once is small. The 32 functions of the files have 34185 instructions, and the other
functions that compile at once have about 9000: functions with less than 40 bytes of text (getters, arrow
functions) and 79 class field initializers. A function of a file runs one time at the install, so it gains nothing
from a later compile. No other part of the compile can wait without a change of the semantics: the compiler must
know which variables go into boxes before it makes the code of the outer function.

**Step 2: parse less (a feature of trusted static texts only).** After step 1 the parse was the largest part of an
install. Most of the parse read the bodies of functions that compile at their first call, and the compiler needs
only the names that such a body mentions. For a trusted static text, the parser now reads only the tokens of a body
of a function in a function, and it collects the names (js-engine-design.md, section 2c, "The bodies of inner
functions"). In the files of the bindings, the parser skips 3515 bodies with 905580 of 1318518 bytes (69 %; the
count has the files of the workers too). The sets of the skipped bodies have 7.5 % more names than a full parse
finds; a name too many costs a box or an upvalue, never a wrong result.

The step is limited to trusted static texts:

- The parser does not find a syntax error or an early error in a skipped body at the load.
- The rule that decides if `/` starts a regular expression looks at one token, and it is wrong for some texts.
- Thus the text must be fixed, so that a test can compare the skip with a full parse:
  `each_file_of_the_bindings_parses_in_full` calls `parser::check_skipped_bodies` for each file. Scripts of a page,
  `eval`, and Test262 parse as before (Test262: pass to fail 0).

**Step 3: one compilation for each thread.** The rule of the task: do this step only if steps 1 and 2 leave more than
about 300 M for an install. After step 2, the install was 88.6 % of the samples of a later load of `login.html`, so
about 330 M. Thus the step is done as option 2 of section 19 (js-engine-design.md, section 2c, "One compilation for
each thread"). The first engine of a thread compiles a static text and keeps a copy without the values of its heap
in a table of the thread. The next engine copies the code into its heap, with its own names, new empty inline caches,
and its own counters. The tests compare the copy of each file with a new compile in the same heap
(`the_copy_of_each_file_is_its_compile`), and check that the inline caches of the copy are empty.

- The cost of the copy: 8.5 % of the samples of a later load, about 10 M, which is 4 % of the parse and the compile
  that it replaces (section 19 asked for less than 10 %). One third of it interns the names.
- The cost for the first load: the table copies the code one time. 20 extra copies (with their drop) added 279 M,
  thus about 14 M for one copy (1 % of a first load).
- The memory: the table holds 1.5 MB of code (3843 functions) and 0.2 MB of names for the bindings of a document,
  for the life of the thread.
- The first version filled the table with the files that an engine ran. Then the first worker of a thread compiled
  `scope.js`, the one file that only a worker uses, and a page could measure if an earlier page of the thread had
  started a worker. Now the first install puts each file of the bindings into the table. 500 extra compiles of
  `scope.js` (with the copy for the table) added 929 M to a first load, thus the full table costs about 2 M more
  (0.2 % of a first load).

**Where a later load goes now.** The samples of later loads of `login.html` after step 3 (124 M): the install is
71.5 %. Its parts: the collections of `js::run_parts` 24 %, the later functions 10 %, the copy of the code 8.5 %,
and the run of the files and the interface objects of Rust 29 %. The collections are the next largest part.

**A snapshot that the build makes (done: section 21).** Step 3 does not help the first load of a process: the first engine
still parses and compiles each file, about 250 M (the difference of a later load between step 2 and step 3). A
snapshot would put the form of the table of the thread into the binary. It needs:

- A stable encoding of the form of the table: each variant of `Instr` with its fields, the fields of
  `FunctionProto` and `LaterCode`, the position tables, the numbers, the BigInt literals, and the list of names.
  A regular expression literal can keep its pattern and flags and compile again at the load (the parser does this
  now). The bindings have no direct `eval`; the snapshot can refuse a text that has an `EvalSite`.
- A build step: a `build.rs` of `gloria` that compiles the files of `js/*.js` with `gloria-js` (a build dependency)
  and writes the bytes into `OUT_DIR`, and `include_bytes!` in `js/mod.rs`. The decoder reads safe slices, so it needs
  no `unsafe`.
- A check of the key: a hash of each text and a version of the encoding. A snapshot that does not match makes the
  engine compile the text, as now.
- A test that decodes the snapshot and compares it with a new compile (the comparison of step 3 does this for a
  copy). Each change of `Instr` changes the encoding, and the test finds a decoder that was not changed.
- The size of the binary grows by the encoded code; the table holds 1.5 MB of records in memory, and the code
  part of it (instructions and constants) is about 0.6 MB (docs/performance.md, "The size of a new document"). By
  the difference of step 3, a first load of `login.html` would go from about 1005 M to about 760 M plus the decode.

**The first load against a later load.** After step 3, a first load of `login.html` is about 1005 M and a later
load is 124 M. The other 880 M are work that a process or a thread does one time. A scratch program (not in the
repository) did parts of a load in one process, and each number is the median of five runs of instructions
retired. In this program, a first load is 1007 M and a later load 113 M. The parts:

| Part | Owner | M instructions | How it was measured |
|---|---|---:|---|
| The work of a later load | both | 113 | two loads less one load, in one process |
| The first font query of the text host: `cosmic_text::FontMatchKey::new` opens and reads each font file of the system | host (`gloria-ref`) | 432 | the rest (a check: a load with a new text host in a warm thread costs 472 M more than a later load) |
| The time zones of `engine_setup`: `gloria_tzif::ZoneInfo::system()` reads the TZif files of the system, one time for each process | host (`gloria-ref`) | 175 | `ZoneInfo::system()` alone; a second call costs 0 |
| The locale data of `engine_setup` (`gloria_locale_data::Cldr`) | host (`gloria-ref`) | below 3 | `Engine::new` with and without it; the engine reads the tables when a script asks |
| The first install of a thread | Gloria | 273 | with the text host of the tests (`FixedText`) and no `engine_setup`: a load in a new thread less a later load in the same thread |
| The first load of a process, without the first install of a thread | Gloria | 14 | with `FixedText`: the first load less a load in a new thread |

`CosmicText::new` (the scan of the font directories, about 135 M) is in I(0), so it is not in the 1005 M. The
host thus owns about 610 M of a first load, and Gloria about 290 M. QingOS has its own text host and its own
time zone data, so the 610 M of `gloria-ref` say nothing about the device. On the device, a first load is about
124 M plus the 290 M of Gloria plus the first work of the hosts of QingOS.

**The largest part that Gloria owns** is the first build of the table of the thread. The samples of 60 loads, each
in a new thread (`FixedText`, 395 M for each load), less the samples of 150 later loads in one thread, give the 273 M:

| Part of the first install of a thread | M instructions |
|---|---:|
| The parse of the files of `js/*.js` (`parse_eval`, with the skipped bodies) | 113 |
| The compile of the files (`compile_program`, with the scope analysis) | 98 |
| The copy for the table (`thread_code::keep`), less the copy that a later engine makes | 2 |
| The style sheet of the engine (`css/ua.rs`, a table of the thread) and other sheets | 9 |
| The rest of the install and of the load, not split further | 51 |

No part of this is a clear, small, and safe change. The parse and the compile need the snapshot of the build
(above). The style sheet of the engine is a table of the thread, and a table of the process would need data that
threads can share; it is about 5 M. The 14 M of the process are not split further.

## 21. The code of the bindings from the build

2026-12-19. After section 20, Gloria did about 290 M instructions of one-time work in the first load of a process.
The parse (113 M) and the compile (98 M) of the files of `js/*.js` were the largest parts. The first use of Gloria is
the first login page of a network after a device starts, so this work is on the path to that page. Now the build
compiles the files, and the engines decode the code (js-engine-design.md, section 2c, "The code from the build").
No engine parses or compiles the bindings at run time.

**The two choices.**

1. `build.rs` of `gloria`, with `gloria-js` as a build dependency, compiles the files and writes the bytes to
   `OUT_DIR`. `js/mod.rs` includes them with `include_bytes!`.
2. A generated file in the repository, and a test that fails when the file is not current (as `embedding_doc.rs`
   does for the embedding guide).

The decision is choice 1. The facts:

- **The repository.** The bytes of the 32 files (933768 bytes of text) are 672036 bytes, 209616 bytes after
  `gzip -9`. With choice 2, a change of a file of `js/*.js` changes the entry of that file, and a change of the
  compiler or of `Instr` changes each entry. Git keeps each new version of the binary file. Two branches that change
  files of `js/*.js` both change the one generated file, so their merge has a conflict that only a new run of the
  generator solves. A change of the compiler needs a second step before its tests pass. Choice 1 has no generated
  file, and the bytes always come from the engine and the texts of the same build.
- **The build time** (measured with `cargo build --release -p gloria --timings`). The build script runs in 0.16 s
  when it is started directly (1.7 G instructions: Cargo builds a build dependency without optimization in a release
  build); in the build, its run is 0.6 s and its compile 0.4 s. After a change of one file of `js/*.js`, the build
  compiles `gloria` again (41.4 s), as it did before, and runs the script first: 45.5 s in all. After a change of
  `gloria-js`, Cargo compiles `gloria-js` a second time for the script, without optimization: 5.1 s, in parallel with
  the optimized `gloria-js` (11.1 s). `gloria` then starts at 6.2 s, after the run of the script. Without the
  script, it starts when the front end of the optimized `gloria-js` ends, at 5.6 s. Thus a clean build has one more
  crate of 5 s on one core, and about 0.6 s more on the critical path.
- **Cross-compilation.** The build script runs on the build machine. The encoding has no part that depends on the
  machine: fixed little-endian sizes, no `usize`, the bytes of a function calculated by the decoder, and a compile
  that does not depend on the numbers of the names in the heap (the test `the_encoding_does_not_depend_on_the_heap`).
  A cross build of `gloria` for `x86_64-apple-darwin` on this arm64 machine compiles, and its build script runs
  on the build machine. This machine cannot run the x86_64 tests (it has no Rosetta), so no test ran on a second
  architecture.
- **The dependencies.** `gloria-js` is a crate of the workspace. No third-party crate is new, and `Cargo.lock` does
  not change.

**The key and the fallback.** The bytes have a format number, a fingerprint of the engine (the list of the
instructions and of the fields of the records, and the version of `gloria-js`), and for each text the hash and the
length of the text and a hash of its bytes. If one of them does not match, the engine compiles the text as before.
The test `the_first_install_compiles_no_file` of `gloria` loads a page in a new thread and checks that no engine of
the thread compiled a file (`Vm::thread_code_compiles` is 0). `the_snapshot_of_each_file_is_its_compile` compares
the decoded code of each file with a new compile, with the names of the heap, the bytes that each function holds,
and the inline caches (none is filled).

**The first loads.** The method of section 20: `layout_measure --loads N`, width 480, instructions retired, the
median of three runs. Before is the build 52c68e0a. The later loads do not change (the differences are below the
spread of 9 %).

| Page | First load, before (M) | First load, after (M) | Difference | Later load, before (M) | Later load, after (M) | First load, before (ms) | First load, after (ms) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `login.html` | 985 | 738 | −247 M (−25 %) | 125.8 | 120.5 | 97 | 74 |
| `portal-fetch` | 865 | 617 | −248 M (−29 %) | 130.6 | 131.0 | 85 | 56 |
| `portal-xhr` | 920 | 667 | −253 M (−28 %) | 128.2 | 129.3 | 78 | 56 |
| `github-login` | 5344 | 5054 | −290 M (−5 %) | 4525 | 4510 | 461 | 410 |

The times are the times of the first load of one run, with other work on the machine.

**The parts that Gloria owns.** A scratch program (not in the repository) as in section 20: the text host
`FixedText`, no `engine_setup`, `login.html`, the median of five runs of instructions retired.

| Part | Before (M) | After (M) |
|---|---:|---:|
| A later load | 120.9 | 120.7 |
| A load in a new thread | 394.6 | 148.8 |
| The first install of a thread (a load in a new thread less a later load) | 273.6 | 28.2 |
| The first load of the process | 407.9 | 157.4 |
| The part of the process (the first load less a load in a new thread) | 13.3 | 8.6 |

Thus the one-time work of Gloria goes from about 287 M to about 37 M. On the device, a first load is now about
120 M plus 37 M plus the first work of the hosts of QingOS.

**The decode.** A second scratch program puts all 32 files into the table of a new thread, ten times, and subtracts
the start of an engine in a new thread (4.4 M). The median of three runs, for each thread:

| Way to fill the table | M instructions |
|---|---:|
| Parse, compile, and keep (before) | 280 |
| Decode from the bytes of the build (after) | 21 |
| For comparison: the copy of the table into the heap of an engine | 15 |

The decode is 7.5 % of the compile that it replaces. In the samples of the program (the decode and the start of the
engines), the decoder of the functions and of the instructions has 38 %, the allocations 39 %, the two hashes (of the
texts and of the bytes) 7 %, and the start of the engines 15 %.

**The size of the binary.** The stripped binaries grow by 693728 bytes (the scratch program) and 710112 bytes
(`layout_measure`): the 672036 bytes of the snapshot and the decoder. The texts stay in the binary: the engine needs them for
the hash, for the functions that compile at their first call, and for `Function.prototype.toString`.

**Not done.**

- The engines could decode each text into their heap, without the table of the thread. This saves the 1.7 MB of the
  table for each thread, but each later load then decodes (21 M) and does not copy (15 M): about 6 M more for each
  later load (5 %).
- A smaller encoding: the names are UTF-16, and each field has a fixed size. Variable-length numbers, or the DEFLATE
  of `gloria`, would make the bytes smaller and the decode slower. Not measured.
- The text of `Array.fromAsync` in the engine (`FROM_ASYNC`, 3.3 KB, not trusted) still compiles one time for each
  thread: `Engine::new` runs it before a host can give bytes.

**The checks.** `cargo test --release` of `gloria-js` (482 tests), `gloria` (3864 tests), and `gloria-ref` (83 tests)
pass. Test262: 49081 of 49083 tests pass, pass to fail 0. Each run of `scripts/stack-probe.sh` ends with "ok".

## 22. The changes without a layout: the walks of the paint

2026-12-19. Section 18, recommendation 3, names the walks that a change without a layout (`color`, `type`, `hover`)
makes over the full document or the full fragment tree. This section has the changes and the measurement. The base is
5cb7497a.

**What changed.**

1. **The full URLs of the style images.** A first sample of `hn` `color` gave 26 % of the samples to
   `navigate::resolve`: the display list (`background` in `Page::update`) and the walk of the paint metrics
   (`Core::style_image`) resolve the reference of each background image in each paint, with two parses of a URL.
   `navigate::UrlMemo` keeps the full URL of each reference for one base URL (`Core::url_memo`, at most 256 KiB of
   text). Section 18 did not name this cost: its split counted it in the display list and in the paint metrics.
2. **The boxes of the elements.** `Page::boxes` keeps its map (`Core::boxes_memo`) while the facts of
   `Core::boxes_key` stay: the layout count, the scroll moves, the scroll offset of the viewport, the size of the
   viewport, and the state of the position options. `Core::patch_styles` forgets the map if a new style has or had a
   transform, a space of three dimensions, or if a box has a motion path. `box_of` reads the kept map, so a second
   call in one task does not walk. A text control that gets a new value relays out only its children
   (`Core::relayout_controls`): its box and the boxes of the other elements stay, so the map stays.
3. **The lists of elements.** `paint_controls` and `sync_frames` walked the full composed tree in each paint and
   after each change of an attribute (`sync_frames` two times). `page::ElementList` keeps the list of the controls and the list
   of the `iframe` elements for one document and one `DomTree::structure_version`: only an insertion or a removal
   changes them. A new engine (`Page::install_document`) starts the versions again, so the page forgets the lists and
   the map of the boxes there. The first version did not: `dom_interaction.rs` found a node of the old engine.
4. **The walk of the paint metrics.** After the first contentful paint and without an observer of the layout shifts,
   `Core::measure_paint` skips the walk if the layout, the images, and the scroll offsets are the same as at the last
   walk, the host took the last paint, and no new style changed a fact that the walk reads
   (`metrics::reads_change`: `opacity <= 0`, `visibility`, `font-size <= 0`, a transparent color of the glyphs,
   `object-fit`, the background images, and the transforms). Such a walk finds what the last walk found: each text
   that showed has the flag `PAINTED`, and each image is in `Metrics::images`. A scroll still starts a walk at the
   next new style, as before. `work::searches` counts the walks.
5. **Two costs for each box.** `border_radii` resolved eight lengths for each box, more than one time in a paint: a
   box without a radius now returns first (`LP::is_zero`). `tree::patch_styles` looked up the style of each fragment
   in a map with SipHash; it uses the `FastMap` of the engine now.

**The checks.** `Page::check_incremental` compares the kept map of the boxes and the two kept lists with a new walk
(through `Page::boxes` and `ElementList::get`, so a wrong key fails too). The test
`the_kept_boxes_and_elements_follow_the_changes` of `tests/incremental.rs` changes a transform (with and without a
layout), a space of three dimensions, the scroll offset of an element and of the viewport, a value, the focus, a shadow
tree with a control and a frame, and removes a control. Without the line that forgets the map in `patch_styles`, the
test fails at the change of the transform; without the scroll moves in the key, at the scroll; with a fixed version in
the key of the lists, at the new `textarea`. `a_new_style_shows_a_text_that_did_not_show` (`tests/page_metrics.rs`)
shows four texts with a new style without a layout (a color that is not transparent, `visibility: visible`,
`opacity: 1`, and a scroll and a new color), and counts no walk for a new color of a text that shows. Its entries
are the entries of the build before the change. `cargo test --release` of `gloria` (3868 tests) and `gloria-ref` (83
tests) pass.

**The numbers.** The method of section 17: width 480, `layout_measure --only CHANGE --rounds N` with N for about
2.5 seconds of rounds, the instructions of the process less the instructions with 0 rounds, divided by N. The median
of two runs; the two runs are within 1 % (`wikipedia-article` `height` after: 2 %). N of the two builds is not the same
(it comes from the time of a round). Millions of instructions for one round:

| Page | Change | Before | After | Difference |
|---|---|---:|---:|---:|
| `hn` | `color` | 6.58 | 3.06 | −53 % |
| `bbc-news` | `color` | 23.3 | 20.3 | −13 % |
| `sina-news` | `color` | 53.0 | 14.4 | −73 % |
| `wikipedia-article` | `color` | 26.0 | 6.75 | −74 % |
| `mdn-article` | `color` | 294 | 159 | −46 % |
| `github-login` | `color` | 2.04 | 1.62 | −21 % |
| `login.html` | `color` | 0.711 | 0.603 | −15 % |
| `hn` | `type` | 6.02 | 3.26 | −46 % |
| `bbc-news` | `type` | 14.4 | 12.8 | −11 % |
| `sina-news` | `type` | 34.5 | 13.6 | −61 % |
| `github-login` | `type` | 6.30 | 5.80 | −8 % |
| `login.html` | `type` | 1.19 | 1.07 | −10 % |
| `hn` | `hover` | 2.55 | 2.31 | −9 % |
| `bbc-news` | `hover` | 37.5 | 34.0 | −9 % |
| `sina-news` | `hover` | 25.7 | 18.9 | −27 % |
| `wikipedia-article` | `hover` | 33.2 | 14.1 | −58 % |
| `mdn-article` | `hover` | 144 | 93.3 | −35 % |
| `github-login` | `hover` | 1.88 | 1.71 | −9 % |
| `login.html` | `hover` | 0.303 | 0.290 | −4 % |
| `hn` | `height` | 23.7 | 21.6 | −9 % |
| `bbc-news` | `height` | 69.3 | 67.2 | −3 % |
| `sina-news` | `height` | 170 | 135 | −20 % |
| `wikipedia-article` | `height` | 97.5 | 81.3 | −17 % |
| `mdn-article` | `height` | 943 | 824 | −13 % |
| `github-login` | `height` | 10.9 | 10.5 | −3 % |
| `login.html` | `height` | 3.75 | 3.73 | −1 % |

`wikipedia-article` and `mdn-article` have no visible text field at 480 (section 2). The steps on `hn` `color` (one run
each, 5995 rounds): 6.58 before, 4.66 with the URLs, 4.05 with the boxes and the lists, 3.42 with the skip of the walk of
the metrics, 3.26 with the radii, 3.12 with `FastMap`, and 3.06 with the order of the frames.

**What is left: the display list.** Samples of the build after the change (6 seconds of `--only CHANGE`) give the
display list (`paint::build::build_within`) 63 % of `hn` `color`, 57 % of `hn` `type`, 79 % of `sina-news` `color`,
86 % of `sina-news` `type`, 70 % of `wikipedia-article` `color`, and 71 % of `mdn-article` `color`. The control boxes are
1.6 % to 3.3 %, and the walk of the metrics does not show. The display list has no single large part. The painter visits
each box in each phase of the paint order: `children` and `collect` read the clip (`clip_of`), the scroll offset
(`DomTree::scroll_offset`, a lookup of the node in the heap), and `ComputedStyle::stacks` of each box more than one
time; `box_decorations`, `background`, `text_part` (a copy of the text of each text item), and `Edge::of` follow. The
display list does not shape text: the layout did that, and the text items copy the strings.

A display list in proportion to the change needs the items of each stacking context again (part of O6):

1. The builder keeps the items of each stacking context as one range, with the offset, the clips, and the scroll
   offsets at its entry.
2. A mark of change for each stacking context. `tree::patch_styles` walks all fragments: its walk can return the
   contexts with a new style. A scroll of an element marks the contexts in its container; a scroll of the viewport
   marks the contexts with fixed or sticky boxes and the contexts that read the viewport.
3. Each input of `PaintInput` that is not in the fragments needs its own version or its own mark: the selection, the
   text ranges and the caret (`control_items`, a new picture for each blink), the highlights, the marks of the text
   search, the ready images (`background`), the drawings of SVG and the canvases, the lists of the child frames, the
   looks of the scroll bars, and the state of the parts under the pointer.
4. The kept items count in the layout limit (`list_charge` counts the list now).
5. `Page::check_incremental` already compares the display list with a full build, and `tests/incremental.rs` makes random
   changes: a missing mark shows there.

Upper bound: most of the 57 % to 86 % above. The risk is in step 3: each input that has no mark gives an old picture.
Two smaller steps without this risk: a text item with a shared string (`Rc<str>`) in place of a copy (about 5 % of the
display list on `hn`; it changes `DisplayItem`, a type of the host interface), and one read of the clip, the scroll
offset, and `stacks` for each box in a pass in place of one for each phase.

**The second small step: one read for each box in a build.** The base is 1f3bab5f. The builder walks the children of a
box one time for each of the three paint phases (`Builder::children`), and `collect` walks them one more time to find
the stacking contexts. Each walk read `ComputedStyle::stacks`, the clip decision, the scroll offset, and the map of the
text controls again. Now the first walk of a build reads these facts of a box (`paint::build::Facts`), and the box keeps
them with the number of the build (`BoxFrag::paint`). The other walks of the build compare the number and use them. Each
build and each hit test gets a new number (`next_build`), so a new style or a new scroll offset without a layout gives
new facts at the next build. A copy of a fragment has no facts. `BoxFrag` is 24 bytes larger, and the layout meter
counts them.

A first version kept the facts in a map of the builder (key: the address of the style, the node, `inline`). It made
`hn` `color` 15 % slower: it filled the map again in each build, and a lookup cost more than the reads.

The test `the_facts_of_the_paint_follow_the_changes` of `tests/incremental.rs` changes the scroll offset of an element,
`opacity`, `isolation`, `z-index`, and `overflow` without a layout. With a check that does not compare the number of the
build, it fails at the first scroll. `cargo test --release` of `gloria` (3869 tests) and `gloria-ref` (83 tests) pass.

The numbers, with the method above (millions of instructions for one round; before is 1f3bab5f; the two runs are within
2 %):

| Page | Change | Before | After | Difference |
|---|---|---:|---:|---:|
| `hn` | `color` | 3.06 | 2.98 | −2.5 % |
| `bbc-news` | `color` | 20.3 | 19.9 | −1.7 % |
| `sina-news` | `color` | 14.3 | 13.8 | −3.7 % |
| `wikipedia-article` | `color` | 6.75 | 6.73 | −0.4 % |
| `mdn-article` | `color` | 159 | 159 | −0.1 % |
| `github-login` | `color` | 1.63 | 1.61 | −0.8 % |
| `login.html` | `color` | 0.601 | 0.591 | −1.8 % |
| `hn` | `type` | 3.26 | 3.17 | −2.7 % |
| `bbc-news` | `type` | 12.8 | 12.8 | −0.4 % |
| `sina-news` | `type` | 13.6 | 13.1 | −3.9 % |
| `github-login` | `type` | 5.78 | 5.80 | +0.4 % |
| `login.html` | `type` | 1.06 | 1.06 | −0.5 % |
| `hn` | `hover` | 2.30 | 2.21 | −3.9 % |
| `bbc-news` | `hover` | 34.0 | 32.9 | −3.1 % |
| `sina-news` | `hover` | 18.9 | 17.8 | −5.8 % |
| `wikipedia-article` | `hover` | 14.1 | 14.1 | −0.4 % |
| `mdn-article` | `hover` | 92.6 | 91.9 | −0.7 % |
| `github-login` | `hover` | 1.70 | 1.70 | −0.5 % |
| `login.html` | `hover` | 0.286 | 0.272 | −5.0 % |
| `hn` | `height` | 21.5 | 21.4 | −0.3 % |
| `bbc-news` | `height` | 67.0 | 66.9 | −0.2 % |
| `sina-news` | `height` | 135 | 135 | +0.1 % |
| `wikipedia-article` | `height` | 81.4 | 81.4 | 0.0 % |
| `mdn-article` | `height` | 828 | 825 | −0.4 % |
| `github-login` | `height` | 10.5 | 10.5 | +0.1 % |
| `login.html` | `height` | 3.73 | 3.74 | +0.3 % |

The gain is 2.5 % to 5.8 % on `hn`, `sina-news`, and the `hover` of `bbc-news` and `login.html`, and under 2 % on the
other rows. A sample of `hn` `color` after the change gives `Builder::facts` 24 % of the samples of the build, and the walks themselves (`children`, `collect`, `inline`) stay. The rest of the display list is
the cost of the items: the decorations, the backgrounds, and the copies of the text.

## 23. The box tree between passes (O5, step 1)

2026-12-19. The base is ba0de0fe. O5, step 1: the page keeps the box tree, and a layout pass builds again only the boxes
of the elements that a change can reach. The layout results do not stay (that is step 2). The design is in
`docs/browser-design.md`, section 6, "The box tree between passes".

**What changed.**

1. `Core::kept_boxes` holds the box tree of the last pass. The changed nodes come from the style log
   (`dom::StyleLog::boxes`: each element with another style object, also with the same values) and from the changes of
   the tree (`Core::note_box_changes`).
2. `tree::update` maps the changed nodes to elements (`tree::targets`). An element under a reader of its descendants
   (`::first-letter`, `::first-line`, `select`) gives the outermost reader, and the child of a `fieldset` or of a ruby
   container gives its parent. `tree::find` finds the one box of each element, the builder walks the element again,
   and the new box takes the place of the old one if it is one box of the same kind, `display`, and level
   (`same_place`). Else the next round walks the element around it, for at most 8 rounds.
3. The walk takes the box of each child that did not change from the old box (`take_children`), if the child has one
   box that is not a part of an inline box, and if the parent reads and changes no boxes of its children
   (`reuses_children`, `LayoutBox::outside`). Without this, a change of one item of a long list built the boxes of all
   items again: `hn` `append` was 3 % slower than before the change, not faster.
4. The tree is built from nothing if a counter or a quotation mark shows, an element is in the top layer, a box is
   vertical, the sheets have an anchor function, the stack guard stopped the walk, the root or `lang` changed, or the
   rules, the base URL, the viewport, the fonts, the images, or the scroll bars changed. A page with such a tree does
   not keep it, and it does not sweep the records of its derived styles.
5. Each box holds the bytes of the styles of its element (`LayoutBox::held`; with `own_outside`, a box is 16 bytes
   larger), and each record of a derived style holds its bytes. The kept tree is in the layout limit
   (`Core::boxes_charge`). The meter does not count the styles of an element without a box now.
6. `Page::forget_removed_nodes` takes the nodes that left the document out of the boxes (`Boxes::forget_nodes`), and a
   new engine drops the tree.

**The checks.** `Page::check_incremental` brings the kept tree up to date and compares it with a build of the current
styles (`tree::compare`), and the bytes of each tree with the count of the page. New tests: `the_kept_box_tree` (12
pages with random changes: counters, first letters and lines, anonymous table and inline boxes, ruby, the top layer,
`display: contents`, shadow trees and slots, `details`, form controls, list markers, column spans),
`the_kept_box_tree_and_the_root`, `the_kept_boxes_of_children` (`tests/incremental.rs`), and
`the_kept_box_tree_after_a_collection` (`tests/removed_nodes.rs`). The random tests found these errors in the first
versions:

- A child box in a first letter of the old style of its parent stayed (`css_survey_review.rs`): now a box with
  `outside` gives no child box.
- A grid with size containment lost its `empty` box: the update ran no `modes` for the new boxes.
- An inline box with a block in it has more than one box: the old part stayed (`batched_tree_changes`).
- `targets` walked the ancestors of each node: `nested_containers_have_a_limit_of_work` found the square time.
- The first check compared the kept tree with the tree of the page after the update from nothing. That tree waits
  for the styles of a change without a layout (`patch_styles`), so the check had false differences.

`cargo test --release` of `gloria` (3873 tests) and `gloria-ref` (83 tests) pass, and each of the 360 lines of
`scripts/stack-probe.sh` ends with "ok". `selector_cases` fails at seed 3122 with `GLORIA_INCREMENTAL_ROUNDS=10` (a
style slot of discrete transitions): ba0de0fe has the same failure.

**The numbers.** The method of section 17 with the same number of rounds in the two builds: width 480,
`layout_measure --only CHANGE --rounds N`, the instructions of the process less the instructions with 0 rounds,
divided by N. The mean of two runs. Millions of instructions for one round:

| Page | Change | Before | After | Difference |
|---|---|---:|---:|---:|
| `hn` | `height` | 21.4 | 16.9 | −20.8 % |
| `hn` | `append` | 23.7 | 19.7 | −16.9 % |
| `hn` | `remove` | 23.7 | 19.9 | −16.1 % |
| `hn` | `color` | 2.97 | 2.95 | −1.0 % |
| `hn` | `full` | 117 | 118 | +1.0 % |
| `bbc-news` | `height` | 66.7 | 58.5 | −12.3 % |
| `bbc-news` | `append` | 72.8 | 64.6 | −11.3 % |
| `bbc-news` | `remove` | 75.5 | 67.2 | −11.0 % |
| `bbc-news` | `color` | 19.7 | 20.0 | +1.9 % |
| `bbc-news` | `full` | 171 | 172 | +0.7 % |
| `sina-news` | `height` | 135 | 137 | +1.4 % |
| `sina-news` | `append` | 159 | 160 | +1.1 % |
| `sina-news` | `remove` | 156 | 159 | +1.8 % |
| `sina-news` | `color` | 13.8 | 13.5 | −1.6 % |
| `sina-news` | `full` | 571 | 575 | +0.8 % |
| `wikipedia-article` | `height` | 81.4 | 82.5 | +1.4 % |
| `wikipedia-article` | `append` | 98.1 | 99.0 | +0.8 % |
| `wikipedia-article` | `remove` | 98.2 | 98.8 | +0.6 % |
| `wikipedia-article` | `color` | 6.71 | 6.71 | −0.1 % |
| `wikipedia-article` | `full` | 485 | 480 | −1.2 % |
| `mdn-article` | `height` | 823 | 824 | +0.1 % |
| `mdn-article` | `append` | 973 | 981 | +0.8 % |
| `mdn-article` | `remove` | 969 | 978 | +0.9 % |
| `mdn-article` | `color` | 158 | 158 | 0.0 % |
| `mdn-article` | `full` | 2732 | 2727 | −0.2 % |
| `github-login` | `height` | 10.5 | 10.5 | 0.0 % |
| `github-login` | `append` | 16.7 | 16.8 | +0.5 % |
| `github-login` | `remove` | 16.3 | 16.4 | +0.5 % |
| `github-login` | `color` | 1.61 | 1.62 | +0.9 % |
| `github-login` | `full` | 80.7 | 80.6 | −0.2 % |
| `login.html` | `height` | 3.70 | 3.38 | −8.8 % |
| `login.html` | `append` | 4.15 | 3.92 | −5.7 % |
| `login.html` | `remove` | 3.76 | 3.52 | −6.3 % |
| `login.html` | `color` | 0.591 | 0.595 | +0.6 % |
| `login.html` | `full` | 6.05 | 6.06 | +0.2 % |

The two runs of a row are within 1 % (`sina-news` `full`: 1.5 %), so a difference under 1 % is noise. The first load of
`login.html` (`--loads 1` less `--loads 0`) has two modes in both builds, about 927 and about 982 millions of
instructions; the smallest of 12 runs is 927.0 before and 912.1 after. `update_time` (three runs, microseconds):
`login.html` `class` 206 before, 183 after; the generated page `class (pad)` 10806 to 12214 before, 8827 to 9249 after;
the other cells are within the noise.

**What the numbers say.** The gain is 11 % to 21 % on `hn` and `bbc-news` and 6 % to 9 % on `login.html`. The other
four pages build the tree from nothing in each pass, and the bookkeeping costs them up to 2 %: `sina-news` and
`wikipedia-article` show counters (`ol` lists), the document of `mdn-article` shows counters and has a vertical box, and
the sheets of `github-login` have an anchor function. The layout is the larger part of each pass that remains (sections
17 and 18), so step 2 (the results of `layout_box`) is the next large gain. A page with an `ol` list can keep its tree
only after the counters get a mark for the scope of each counter.
