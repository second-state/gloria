# The embedding guide

This guide is for the author of a host program. A host program links Gloria, implements the host interfaces, and
shows the picture. The design of the library is in [browser-design.md](browser-design.md). The terms are in
[CONTEXT.md](../CONTEXT.md).

The example program of this guide is `crates/gloria-ref/examples/minimal_host.rs`. The guide quotes it. A test
(`crates/gloria-ref/tests/embedding_doc.rs`) compares each quoted block with the file.

```sh
cargo run -p gloria-ref --example minimal_host
```

## 1. What a host links

| Crate | Necessary | Contents |
|---|---|---|
| `gloria` | yes | The page, the host interfaces, the display list. It depends on `gloria-js`. |
| `gloria-js` | yes (through `gloria`) | The engine. A host names it only in the engine setup (section 3.5). |
| `gloria-locale-data` | no | CLDR tables for `Intl`. Without it `Intl` has only the root locale. |
| `gloria-tzif` | no | A reader for the TZif files of the system, and a wall clock with the system time zone. |
| `gloria-ref` | no | The reference backend. A host uses it as an example, or for pictures in tests. |

The crates are not on crates.io. A host uses path dependencies or git dependencies.

**The Rust version.** The code of `gloria` and `gloria-js` needs Rust 1.86 (trait upcasting). The versions of the
third-party crates in `Cargo.lock` need more: `zune-png` 0.5.2 needs 1.87, and `cosmic-text` 0.19 (only
`gloria-ref`) needs 1.89. The workspace was checked with 1.91.1 and 1.98. Rust 1.85 does not build it.

There is no `unsafe` code in the crates of this repository.

## 2. The life of a page

A `Page` is one browsing context: one document at a time, a session history, a cookie jar.

1. Make the host interfaces and the page (`Page::new`).
2. Give the page the optional parts: the engine setup, the dialogs, the clipboard, the saved cookies.
3. Call `Page::navigate(url)`, or `Page::load_html(html, base_url)` for a document that the host has.
4. Run the loop: send input with `handle_event`, call `pump`, read `take_events`, paint when `Pump::needs_paint` is true.
5. Drop the page. The drop cancels nothing in the host network: cancel the open requests of the host yourself.

<!-- minimal_host: create -->
```rust
    // The host interfaces. `ScriptedNetwork` and `ManualClock` are clones of one shared state: the host keeps one
    // clone and gives the other one to the page.
    let network = ScriptedNetwork::new();
    network.respond("GET", "http://portal.test/login", ScriptedResponse::html(LOGIN));
    network.respond("POST", "http://portal.test/login", ScriptedResponse::redirect(303, "/welcome").header("Set-Cookie", "session=abc; Path=/; Max-Age=3600"));
    network.respond("GET", "http://portal.test/welcome", ScriptedResponse::html(WELCOME));
    let clock = ManualClock::new();
    let entropy = OsEntropy::new().expect("the system gives random bytes");
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(network.clone()), Box::new(clock.clone()), Box::new(entropy));
    let mut page = Page::new(hosts, Viewport { width: 320.0, height: 240.0, device_pixel_ratio: 1.0 });
    // The locale data and the time zone data of the engine. Without them `Intl` has only the root locale.
    page.set_engine_setup(gloria_ref::engine_setup());
    // The device has a touch screen that sees five fingers. A host without a touch screen does not call this.
    page.set_touch_points(5);
    page.set_dialogs(Box::new(PrintDialogs));
    // The cookies that the host saved in its last run.
    page.set_cookies(CookieJar::deserialize(""));
```

```rust
pub struct Viewport { pub width: f32, pub height: f32, pub device_pixel_ratio: f32 }   // CSS pixels
pub struct Hosts { pub text: Box<dyn TextHost>, pub network: Box<dyn Network>, pub clock: Box<dyn Clock>, pub entropy: Box<dyn Entropy> }

impl Page {
    pub fn new(hosts: Hosts, viewport: Viewport) -> Page;
    pub fn navigate(&mut self, url: &str);
    pub fn load_html(&mut self, html: &str, base_url: &str);
    pub fn pump(&mut self) -> Pump;
    pub fn is_loading(&self) -> bool;
    pub fn handle_event(&mut self, event: InputEvent);
    pub fn display_list(&self) -> &DisplayList;
    pub fn take_dirty(&mut self) -> Option<Rect>;
    pub fn take_events(&mut self) -> Vec<PageEvent>;
    pub fn url(&self) -> &str;
    pub fn title(&self) -> &str;
}
```

`navigate` only starts the request. The page keeps its document until the response is complete.

### The pump loop

`Page::pump` does all work of the page that waits: it reads the network events (`Network::poll`, until `None`),
continues the parse, runs the scripts, the timers that are due, the scroll events, the transitions and animations of CSS, and the
animation frame callbacks, and then it makes the style, the layout, and the display list current. It does not block.

```rust
pub struct Pump {
    pub needs_paint: bool,          // the display list changed in this call
    pub next_timer: Option<f64>,    // a time of `Clock::now`; call `pump` again at this time
    pub loading: bool,              // a request is open
    pub text_input_changed: bool,   // `Page::text_input_state` changed in this call
}
```

Call `pump`:

- after each `handle_event` (one `pump` for a group of input events is sufficient);
- when the network of the host has a new event for `poll`;
- when `Clock::now` reaches `Pump::next_timer`;
- after `navigate`, `load_html`, `set_viewport`, `scroll_to`, `go_back`, and each other function that changes the page.

Between two calls the host sleeps. The time to sleep is `next_timer - clock.now()`, or without limit if
`next_timer` is `None`. An input event and a network event end the sleep.

- `next_timer` is the earliest of: a timer of a script, the caret of a text control (each 530 ms), a `Refresh`, and the next
  frame of a transition or an animation of CSS. A page that asked for an animation frame gives the current
  time: call `pump` at the next frame of the display, not in a busy loop. A page with a long task of a worker
  gives the current time until the task is at its end (section 9): call `pump` again after the input events.
- One `pump` runs at most 1000 timer callbacks, and they use at most the steps of one task
  (`Page::set_step_budget`); a callback that starts below that number runs to its end. The other timers stay due,
  and `next_timer` is the current time: call `pump` again after the input events.
- While a transition or an animation of CSS runs, `next_timer` is 16 ms after the time of the `pump`. Each such `pump`
  gives a new display list (`needs_paint` is true). When the last one ends, the page asks for no more frames. A host
  with a display that has its own frame signal can call `pump` at that signal while `next_timer` is that near.
- `loading` says only that a request is open. It does not say that `poll` has an event now. The open connections of
  `EventSource` and `WebSocket` objects do not count.
- `pump` with nothing to do is cheap, but it is not free: do not call it in a busy loop.

The loop of a real host (`wait` is a function of the host that sleeps until an input event, a network event, or a
time limit):

```rust
loop {
    for event in input.drain() { page.handle_event(event); }
    let pump = page.pump();
    for event in page.take_events() { /* section 6 */ }
    if pump.needs_paint { draw(page.display_list()); }
    let timeout = pump.next_timer.map(|t| (t - clock.now()).max(0.0));
    wait(timeout);
}
```

The loop of the example program. Its network answers in `start`, so it pumps again while a request is open:

<!-- minimal_host: pump -->
```rust
/// One turn of the loop of the host: `pump`, then the events, then the picture.
/// A real host calls this function after each input event, after each event of its network, and at the time
/// of `Pump::next_timer`. Between the calls it sleeps.
fn turn(page: &mut Page) -> bool {
    let pump = page.pump();
    read_events(page);
    if pump.needs_paint {
        // The display list changed. This host paints only at the end of `main`.
        page.take_dirty();
    }
    // This network answers in `start`. Thus the host pumps again while a request is open.
    pump.loading || pump.needs_paint
}

fn settle(page: &mut Page) {
    while turn(page) {}
}
```

## 3. The host interfaces

The types are in `gloria::host`, `gloria::page`, and `gloria::paint`. The page calls a host interface only inside
a function of `Page` that the host called. Thus a host interface never runs on a thread that the host did not select.

### 3.1 Text

```rust
pub struct FontId(pub u32);
pub struct FontQuery<'a> { pub families: &'a [String], pub weight: u16, pub italic: bool, pub web_fonts: &'a [WebFontId] }
pub struct FontMetrics { pub ascent: f32, pub descent: f32, pub line_gap: f32, pub x_height: f32 }

pub trait TextHost {
    fn font(&mut self, query: &FontQuery) -> FontId;
    // The other font properties of CSS. The defaults are for a host that ignores them.
    fn font_with(&mut self, query: &FontQuery, _settings: &FontSettings) -> FontId { self.font(query) }
    fn font_abilities(&self) -> FontAbilities { FontAbilities::NONE }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics;
    fn cap_height(&mut self, font: FontId, size: f32) -> f32 { self.metrics(font, size).ascent }
    fn average_width(&mut self, font: FontId, size: f32) -> f32 { self.measure(font, size, "x") }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32;
    fn shape(&mut self, _font: FontId, _size: f32, _text: &str) -> Vec<Glyph> { Vec::new() }
    // Web fonts. The defaults are for a host that does not add fonts.
    fn font_formats(&self) -> FontFormats { FontFormats::NONE }
    fn add_font(&mut self, _face: &WebFontFace, _bytes: &[u8]) -> Result<WebFontId, FontError> { Err(FontError::NotSupported) }
    fn remove_font(&mut self, _font: WebFontId) {}
    // The text of a canvas. The default is for a host that gives no outlines.
    fn outline(&mut self, _font: FontId, _size: f32, _text: &str, _letter_spacing: f32, _word_spacing: f32) -> Option<Vec<OutlineCommand>> { None }
}

pub struct FontSettings {
    pub width: f32,                        // font-stretch in percent
    pub features: Vec<([u8; 4], u32)>,     // font-feature-settings, font-variant, font-kerning
    pub variations: Vec<([u8; 4], f32)>,   // font-variation-settings
    pub optical_size: bool,                // font-optical-sizing
    pub synthesis: FontSynthesis,          // font-synthesis: weight, style, small_caps
}

pub enum OutlineCommand { MoveTo(f32, f32), LineTo(f32, f32), QuadTo(f32, f32, f32, f32), CurveTo(f32, f32, f32, f32, f32, f32), Close }
```

The contract:

- `font` selects a font for a list of families (in order of preference), a weight (100 to 900), and a style.
  The same query must return the same id. The host makes the ids. An id is valid as long as the page lives.
  The generic names are `serif`, `sans-serif`, `monospace`, `cursive`, `fantasy`, and `system-ui`.
  The host always returns a font: if it has none of the families, it returns its default font.
- The host does the fallback for the characters that the selected font does not have (Chinese text in a Latin font).
- `metrics` gives the metrics of the first font of the selection at a size. All numbers are positive CSS pixels.
  `cap_height` gives the height of the capital letters of that font. The page needs it for `text-box-edge: cap` and for the units
  `cap` and `rcap`. The units `ex` and `rex` use `x_height`.
- `average_width` gives the width of one character of a text field: the page calculates the width of an `input` and of a
  `textarea` without a width from it. The default measures the letter x. A host whose font can have no x returns one half of
  the ascent for such a font, as Chrome does.
- `measure` gives the advance width of a text on one line. The text has no line breaks. The page adds
  `letter-spacing` and `word-spacing` itself.
- All sizes are CSS pixels. The device pixel ratio is not in them.
- `measure` and the drawing of a `DisplayItem::Text` must use the same font selection and the same shaping.
  If they do not agree, text overlaps or has gaps.
- The page calls `measure` many times in one layout. The page caches the results for one layout only: a host
  with slow shaping keeps its own cache.
- The page does not call `shape` now. Do not implement it.

The other font properties are optional too (`font_with`, `font_abilities`). The page calls `font_with` in place of `font`
only for a style that uses such a property. A host that implements it does this:

- `font_abilities` gives the parts of `FontSettings` that the host reads, joined with `with`: `WIDTH`, `FEATURES`,
  `VARIATIONS`, `OPTICAL_SIZE`, `SYNTHESIS`. `CSS.supports` is true only for the properties of these parts.
- The same query with the same settings must return the same id. `measure`, `outline`, and the drawing of text with this
  id use the settings.
- A later entry of a tag in `features` and `variations` replaces an earlier one.
- If a font has no small capitals (`smcp`, `c2sc`), the host can make them from smaller capitals. `synthesis.small_caps` says if
  the style permits it. `synthesis.weight` and `synthesis.style` say it for bold and oblique glyphs.
- The host uses the ids below 2^31. The page uses the others, and the host does not see them.
- A host that wraps a `TextHost` in another type must forward the two functions.

Web fonts (`@font-face`) are optional. A host that does not implement the three functions shows each text in
the fonts that it has, and the page asks for no font file. A host that implements them does this:

- `font_formats` says which files `add_font` reads: `FontFormats::SFNT` (TrueType and OpenType), `WOFF`, `WOFF2`,
  joined with `with`. The page asks only for a file of a format in the set. A host that reads `SFNT` gets the
  fonts of WOFF 2 files too: the page decodes the file and gives `add_font` the TrueType or OpenType file.
- `add_font` gets the bytes of one file and the descriptors of its rule (`WebFontFace`: the family, the range of
  weights, the style, and the ranges of characters). The bytes come from the network and are not trusted: use a
  parser that is safe for bad input. The file is not larger than 2 MiB, and one document adds not more than
  16 files (`gloria::font`). The host makes the id. `Err` leaves the text in the fallback font.
- Do not make the font a font that a family name selects. A font is for the queries that have its id in
  `web_fonts`, and for no other query: another page, or a frame, must not get it.
- `font` gets the ids in `web_fonts`, and the ids are a part of the query: two queries with different lists are
  different selections. The page selected the faces for the weight and the style. The host uses the first font
  of the list that has a character and has it in its `unicode_ranges`; its own fonts draw the other characters.
  `metrics` gives the metrics of the first font of the list that has the space character.
- `remove_font` frees a font. No later query has its id.
- The page lays out its text again after `add_font` and `remove_font`. The host does not tell the page.

`gloria_ref::CosmicText` implements them for TrueType, OpenType, and WOFF 1 (`gloria_ref::woff`).

The page measures the text of a vertical line with the same functions. Sideways text has the length that
`measure` gives. Upright text has one cell with the height of the font size for each character, and the page
does not call `measure` for it (section 3.2 has the text items of a vertical line).

`gloria::host::FixedText` is a Text interface for tests: each character is 0.5 em wide (1 em for a wide character).
`gloria_ref::CosmicText` is an implementation with cosmic-text and the fonts of the system.

### 3.2 Paint: the host walks the display list

There is no painter trait. `Page::display_list()` gives the list of the last `pump`. The host draws the items in
order: a later item is above an earlier one. Take the list when you draw it: the time of the call is the time of the paint in
the performance entries that a page reads.

```rust
pub struct DisplayList { pub items: Vec<DisplayItem>, pub background: Color }
```

**Coordinate spaces.**

- All coordinates of the items are CSS pixels **in the viewport**: the scroll offsets are applied. The point
  (0, 0) is the top left corner of the viewport. An item can be outside of the viewport: clip to the viewport.
- The host multiplies each coordinate by `Viewport::device_pixel_ratio` to get device pixels. The page uses the
  ratio only for media queries and `devicePixelRatio`.
- Snap the edges of rectangles to device pixels, so that boxes that touch have no gap.
- A `Color` has 8 bits for each of `r`, `g`, `b`, `a`. The alpha is not premultiplied.
- `Radii` has four corners in the order top-left, top-right, bottom-right, bottom-left. Each corner has a
  horizontal and a vertical radius. `Radii::is_zero` says that the rectangle has sharp corners.
- The arrays of a border have the order top, right, bottom, left.

Fill the viewport with `DisplayList::background` first, or with white if it is transparent.

| Item | How to draw it |
|---|---|
| `Rect { rect, color, radii }` | Fill the rounded rectangle with the color. |
| `Border { rect, widths, colors, styles, radii }` | `rect` is the border box. Draw the four sides between the border box and the box that is smaller by `widths`. A side with the style `None` or `Hidden` is not drawn (`BorderStyle::is_visible`). `Solid` is the minimum; a host can draw `Dashed`, `Dotted`, `Double`, `Groove`, `Ridge`, `Inset`, and `Outset` as `Solid` at first. Two sides with different colors meet at a diagonal line in the corner. |
| `Gradient { rect, radii, gradient }` | Fill the rounded rectangle with a gradient. `gradient.shape` is `Linear { start, end }`, `Radial { center, radius_x, radius_y }`, or `Conic { center, angle }`; the points are in the same coordinates as `rect`. A stop is `(position, color)`. Position 0 is at `start`, at the center, or at `angle` degrees clockwise from the top; position 1 is at `end`, on the ellipse, or after one turn. A position can be outside of 0 to 1. Before the first stop and after the last stop the color stays; if `gradient.repeating` is true, the part between them repeats. Mix two colors with premultiplied alpha. |
| `Shadow { rect, radii, offset, blur, spread, color, inset }` | An outer shadow (`inset` false): `rect` is the border box. Grow it by `spread`, move it by `offset`, blur it with a Gaussian blur of standard deviation `blur / 2`, and draw it only outside of the border box. An inset shadow: `rect` is the padding box, and the shadow is drawn only inside of it. A host without blur draws nothing, or a rectangle with a low alpha. |
| `Text { origin, text, font, size, color, letter_spacing, word_spacing, width, rtl, flow }` | One run of text on one line. This cell is for `flow: TextFlow::Horizontal`, which is the value for all text of a page without a vertical writing mode; the list after the table has the other values. `origin` is the left end of the baseline. Shape `text` with the font selection `font` at `size` CSS pixels, and draw it in `color`. Add `letter_spacing` after each character and `word_spacing` after each space. `width` is the width that the layout used: a host can use it to check its shaping. If `rtl` is false, draw the characters from left to right. If `rtl` is true, `text` is in logical order: draw each character from right to left, with the mirrored glyph of a bracket, so the first character is at the right end. Do not run the bidirectional algorithm again on the run: a Latin letter in a run with `rtl` goes from right to left too. The engine has already put the runs of a line in visual order. |
| `Line { from, to, width, color, style }` | A straight line for a text decoration, with the center on the two points. `style` is `Solid`, `Dashed`, `Dotted`, or `Double`. |
| `Image { rect, image, source, radii, sampling }` | Draw the part `source` (in pixels of the image) of the image into `rect`, clipped to the rounded rectangle. `Page::image(image)` gives the pixels. A repeated background is more than one item. `sampling` is the filter for an image that is drawn larger or smaller than its pixels: `Sampling::Smooth` (bilinear or better) or `Sampling::Nearest` (the nearest pixel, for `image-rendering: pixelated`). |
| `PushClip { rect, radii }` … `PopClip` | The items between the two are drawn only inside of the rounded rectangle. Clips nest: the result is the intersection. |
| `PushTransform { matrix }` … `PopTransform` | `matrix` is `[a, b, c, d, e, f]` as in CSS `matrix()`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`. It applies to the items between the two, in viewport coordinates, before the transforms that are open. |
| `PushProjection { matrix, bounds, affine }` … `PopProjection` | Only a 3D transform with a perspective makes this item; each other transform is a `PushTransform`. Draw the items between the two into a separate layer, in the coordinates of the items; `bounds` contains them. Then draw the layer through `matrix`, through the open transforms, and through the clips that were open at the push. `matrix` has three rows with three numbers: the point (x, y) goes to (X / W, Y / W) with `X = m0*x + m1*y + m2`, `Y = m3*x + m4*y + m5`, `W = m6*x + m7*y + m8`. Do not draw a point with `W <= 0`: it is behind the viewer. The layer can have any resolution: choose the largest size that the layer has on the screen, and give it a limit. A host that cannot do this uses `affine` as the matrix of a `PushTransform`, and `PopProjection` as its `PopTransform`: the box has its place and its size, without the perspective. |
| `PushClipPolygon { points, even_odd }` … `PopClip` | The same, and the clip is a polygon. The points are in page coordinates. The fill rule is `evenodd` if `even_odd` is true, and `nonzero` if not. |
| `PushBlur { radius, bounds }` … `PopBlur` | Draw the items between the two into a separate layer. Blur the layer with a Gaussian function with a standard deviation of `radius / 2`. Then draw the layer. `bounds` contains the items before the blur. The engine uses this for `text-shadow`. A host that cannot blur can draw the items without a layer. |
| `PushOpacity { opacity, bounds }` … `PopOpacity` | Draw the items between the two into a separate layer. Then blend the layer with the opacity. `bounds` contains all the items: a host can make the layer of this size. |
| `PushEffect { bounds, opacity, filters, blend, backdrop, mask }` … `PopEffect` | The group of `filter`, `backdrop-filter`, `mix-blend-mode`, and `mask`. 1. Start a new transparent layer. 2. If `backdrop` is not `None`: copy the layer below, apply `backdrop.filters` to the copy (a blur reads the copy mirrored at its edges), and draw the copy into the new layer inside `backdrop.rect` with `backdrop.radii`. 3. Draw the items between the two into the new layer. 4. Apply `filters` to the layer in order. 5. If `mask` is not `None`: multiply the layer by the coverage of the mask (below). 6. Multiply the layer by `opacity`. 7. Composite the layer into the layer below with the blend mode `blend`, through the clips that were open at the push. A `Filter` has its lengths in CSS pixels: the argument `matrix` of `apply` maps the coordinates of the items to the pixels of the image (the open transforms, the device pixel ratio, and the corner of the image). `Filter::Svg` is an SVG `filter` element: only `apply` draws it, and it needs the full layer (`filter::reach` is then at least `filter::EVERYWHERE`), also if the layer has no pixel. A host that does not draw it skips the function. `gloria::filter::apply` does step 4 in software, and `gloria::filter::color_matrix` gives the matrix of a color function. A host that cannot draw the effects draws the items without a layer. |

The coverage of a mask (`GroupMask`) is one value from 0 to 1 for each pixel of the group. For each `MaskLayer` in the
order of the list, the host draws `items` (images and gradients with clips) into a new transparent layer, with the
transform of the push and without its clips. The coverage `s` of the layer is the alpha value of a pixel, or the
luminance of its premultiplied color if `luminance` is true. `composite` combines it with the coverage `d` of the
layers before it: `Add` is `s + d - s * d`, `Subtract` is `s * (1 - d)`, `Intersect` is `s * d`, and `Exclude` is
`s * (1 - d) + d * (1 - s)`. The first layer has nothing before it: its coverage is `s`. A host that ignores the field
shows the box without its mask. An icon (one image file as the mask of a background color) has no group: the page
gives the host an image in that color.

A text item of a vertical line (`writing-mode`) has another `flow`. Then `width` is the length of the text along
the line, and the y axis is the axis of the line:

- `TextFlow::Sideways`: `origin` is the top end of the baseline, and the baseline is vertical. Draw the text as
  for `Horizontal` with the origin (0, 0) under a rotation of 90 degrees clockwise around `origin`
  (`matrix(0, 1, -1, 0, origin.x, origin.y)`). The ascenders point to the right.
- `TextFlow::SidewaysLeft`: `origin` is the bottom end of the baseline. Draw the text under a rotation of 90
  degrees counter-clockwise (`matrix(0, -1, 1, 0, origin.x, origin.y)`). The text goes up.
- `TextFlow::Upright`: `origin` is the middle of the top side of the first cell. Each cell has the height
  `size + letter_spacing`, and the cells go down. `gloria::writing::cell_starts(text)` gives the byte offset of
  each cell: a mark is in the cell of its base character. Draw the glyphs of a cell upright, with their center on
  the vertical line through `origin`. Use the vertical glyphs of the font (the OpenType feature `vert`) if the
  shaper has them. Without them, `gloria::writing::orientation(c)` tells which characters need another form:
  rotate a character with `Orientation::Tr` (a bracket, a long vowel mark) by 90 degrees in its cell, and move
  the ideographic comma and full stop to the top right of the cell. `gloria-ref` does this (`upright` in `crates/gloria-ref/src/raster.rs`).

With `rtl`, sideways text is from right to left on its rotated baseline, as in a horizontal line. A host that
draws only `Horizontal` shows a page without vertical writing modes correctly.

- The push items and the pop items are balanced.
- The enum is `#[non_exhaustive]`. A host must ignore an item that it does not know.
- The page draws the form controls, the caret, the selection, the open list of a `select`, and the message of
  the form validation with these items. The host draws no controls of its own.
- The scroll bars of the viewport and of the scroll containers are rectangles in the list. The resize handle of a box is
  two `Line` items. The user drags them with the usual pointer events, and `Page::cursor_at` gives their cursor. They take no space in
  the layout. A host that draws its own scroll bars calls `Page::set_scrollbars(false)` and draws the bar of the
  viewport from `scroll_offset`, `scroll_range`, and `viewport`.

**The text of a canvas.** `outline` is optional. A script draws text on a `canvas` with `fillText` and
`strokeText`, and the page draws it into the bitmap of the canvas itself, so it needs the shapes of the glyphs.
The page also uses `outline` for `background-clip: text`: the display list then has a `PushClipPolygon` item with the
outlines of the text, and no new kind of item. An underline has gaps where an outline crosses it.


- `outline` gives the outline of a text on one line as a list of `OutlineCommand`. The coordinates are CSS pixels,
  the origin is the left end of the baseline, and y grows down. Each contour starts with `MoveTo` and ends with `Close`.
- The fill rule is `nonzero`. `letter_spacing` is the space after each character, and `word_spacing` is the more
  space after each space character.
- The advance of the outline must agree with `measure`, as for the text of the display list.
- A glyph without an outline (a color glyph) gives no command.
- A host that returns `None` (the default) shows a canvas without its text, and the console log gets one warning.
  `measureText` still works. A text with `background-clip: text` then has one color: the color of the background, or
  the middle color of its gradient.
- The text can start with U+202E (RIGHT-TO-LEFT OVERRIDE). Then run the bidirectional algorithm on it: the first
  character after the control is at the right end, as for a `Text` item with `rtl`. The control has no glyph and no width.
- A host that wraps a `TextHost` in another type must forward `outline`. The default of the trait compiles without
  the forward, and the text of each canvas is then absent. `gloria_ref::CosmicText::outline` is the example.

**Images.** `Page::image(id) -> Option<&Image>` gives `Image { width, height, rgba }`: 8-bit RGBA, not
premultiplied, rows from top to bottom. Gloria decodes PNG, JPEG, BMP, ICO, GIF, and WebP; the Exif
orientation of a JPEG is already applied to the pixels. An animated GIF, WebP, or APNG image that shows gives the
item another id for each frame (the first frame has the id of the file each time), and `Pump::next_timer` has the time
of the next frame while the image shows. Gloria draws SVG itself: an SVG picture is an `Image` item
whose image has the size of its `rect` in device pixels. When the size of the box changes, the item names another
image, and Gloria frees the old one. A `canvas` is an
`Image` item too: the image has the size of the bitmap, and each draw of a script gives the item another id, so a
host that keeps textures by id needs no other signal. `Page::canvas_memory` gives the bytes that the canvases of
the page hold; the page stops at 256 MiB (the canvas then loses its context). A host on a small device sets a
smaller number with `Page::set_canvas_limit`. The canvases of the frames whose origin is not the origin of the
page hold at most one half of that number together, so such a frame cannot take the memory of the page.
For an `img` with `srcset`, Gloria selects the source with the
device pixel ratio of the `Viewport`, so the `source` of an `Image` item can have more pixels than its `rect` has
CSS pixels.

The rules for a host that keeps its own form of an image (a texture) by the id:

1. An id never names other pixels, also after a navigation. A form that the host has is always right.
2. `Page::image` gives `None` for an image that no part of the viewport shows: the page decodes it when it shows, and it can free
   the pixels of an image that does not show. The pixels come again with the same id. The host can use the form that it kept.
3. `Page::image` can give `None` for an item that shows: the data of the file is not valid, or the page has no memory. Draw
   nothing for the item. The next paint can have the pixels.
4. Ask for the pixels after each `pump` that has `needs_paint`, for the display list of that `pump`.
5. Drop the form of an id that the display list does not name, if the host needs the memory. The display list names all images of the
   document, also the ones outside of the viewport. After `PageEvent::NavigationCommitted`, drop all forms.
6. Read the size from the `Image`, and the part to draw from `source`. A large picture in a small box has fewer pixels than its
   file, and its item then names another id. When the box or the device pixel ratio grows, the item names an id with more pixels.

**When to paint.** Paint when `Pump::needs_paint` is true. `Page::take_dirty()` gives the region that changed
since the last call; now it is always the full viewport.

The walk of the example program:

<!-- minimal_host: paint -->
```rust
/// Paint: the host walks the display list. This host prints each item. A real host draws it.
/// All coordinates are CSS pixels in the viewport. A real host multiplies them by the device pixel ratio.
fn paint(list: &DisplayList, page: &Page) {
    println!("  background {:?}", list.background);
    for item in &list.items {
        match item {
            DisplayItem::Rect { rect, color, .. } => println!("  rect {} {color:?}", at(rect)),
            DisplayItem::Border { rect, widths, .. } => println!("  border {} top width {}", at(rect), widths.top),
            DisplayItem::Gradient { rect, gradient, .. } => println!("  gradient {} {} stops", at(rect), gradient.stops.len()),
            DisplayItem::Shadow { rect, blur, .. } => println!("  shadow {} blur {blur}", at(rect)),
            DisplayItem::Text { origin, text, size, .. } => println!("  text ({}, {}) {size}px {text:?}", origin.x, origin.y),
            DisplayItem::Line { from, to, .. } => println!("  line ({}, {}) to ({}, {})", from.x, from.y, to.x, to.y),
            DisplayItem::Image { rect, image, .. } => {
                // `Page::image` gives the pixels: 8-bit RGBA, not premultiplied.
                let size = page.image(*image).map(|i| (i.width, i.height));
                println!("  image {} pixels {size:?}", at(rect));
            }
            DisplayItem::PushClip { rect, .. } => println!("  push clip {}", at(rect)),
            DisplayItem::PopClip => println!("  pop clip"),
            DisplayItem::PushTransform { matrix } => println!("  push transform {matrix:?}"),
            DisplayItem::PopTransform => println!("  pop transform"),
            // A host that cannot draw a projection uses its affine map as a transform.
            DisplayItem::PushProjection { affine, .. } => println!("  push transform {affine:?}"),
            DisplayItem::PopProjection => println!("  pop transform"),
            DisplayItem::PushOpacity { opacity, .. } => println!("  push opacity {opacity}"),
            DisplayItem::PopOpacity => println!("  pop opacity"),
            // The enum is `#[non_exhaustive]`: a host ignores an item that it does not know.
            _ => {}
        }
    }
}

fn at(rect: &Rect) -> String {
    format!("({}, {}, {}x{})", rect.x, rect.y, rect.width, rect.height)
}
```

`gloria_ref::render` (`crates/gloria-ref/src/raster.rs`) is a full rasterizer for the list with tiny-skia.

### 3.3 Network

```rust
pub struct RequestId(pub u32);
pub enum ResourceKind { Document, StyleSheet, Image, Script, Font, Audio, Video, Track, Other }
pub struct Request { pub url: String, pub method: String, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub kind: ResourceKind }

pub enum NetworkEvent {
    Response { status: u16, headers: Vec<(String, String)>, url: String },
    Data(Vec<u8>),
    Done,
    Error(String),
}

pub trait Network {
    fn start(&mut self, id: RequestId, request: Request);
    fn cancel(&mut self, id: RequestId);
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)>;
    // For `WebSocket`. The default refuses each stream.
    fn open_stream(&mut self, id: RequestId, target: &StreamTarget) -> bool { false }
    fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize { 0 }
}

pub struct StreamTarget { pub host: String, pub port: u16, pub tls: bool }
```

The contract of the host:

- `start` returns immediately. It does not block and it does not call the page. The id is unique in the page.
- `poll` returns the next event that is ready, or `None`. It does not block. The page calls it in `pump` until
  it returns `None`.
- The events of one request have this order: one `Response`, then zero or more `Data`, then `Done`.
  `Error` can come at each point, and it is the last event of the request.
- Give each `Data` event when its bytes arrive, not at the end of the body. A script reads the body of a `fetch`
  in these parts (`response.body`), and `XMLHttpRequest` gives a `progress` event for each part.
  The interface has no way to stop a response: the page keeps the bytes that a script did not read.
- After `cancel(id)`, `poll` must not return an event for that id. A cancel of an id that is complete is not an error.
- The host wakes its loop when an event becomes ready, and then the loop calls `pump`.

**Requests.** `Request::url` is an absolute URL with the scheme `http:`, `https:`, or `file:`.
The page does not send `data:`, `about:`, and `javascript:` URLs to the host. `method` is in upper case.

| Header | Who makes it |
|---|---|
| `Accept`, `Accept-Language`, `User-Agent` | The page (`Page::settings_mut()`: `NavSettings { user_agent, accept_language, max_redirects }`). The `Accept` of a document and of an image names `image/webp`, so a server can answer with WebP. |
| `Cookie` | The page, from its cookie jar. **The host must not add cookies of its own.** |
| `Referer`, `Origin` | The page. |
| `Content-Type` | The page, for a request with a body. |
| `Access-Control-Request-Method`, `Access-Control-Request-Headers` | The page, on the `OPTIONS` request of a CORS preflight. |
| Each other header | A script (`fetch`, `XMLHttpRequest`). The page removes the names that a script must not set. |
| `Host`, `Content-Length`, `Connection`, `Accept-Encoding`, `Transfer-Encoding` | The host. |

The host sends the headers of the request as they are. If the host sends `Accept-Encoding`, it decodes the body
before it gives `Data`, and it removes `Content-Encoding` and `Content-Length` from the response headers.
`gloria::brotli::decompress(input, max_output)` decodes a body with `Content-Encoding: br`.
`gloria::deflate::decompress(format, input, max_output)` decodes a body with `Content-Encoding: gzip`
(`Format::Gzip`) or `deflate` (`Format::Zlib`); `gloria::deflate::Decompressor` decodes a body that arrives in parts.

**Responses.** `status` is the HTTP status. `headers` has one item for each header line: do not join two
`Set-Cookie` lines into one. The names of headers are compared without case. `url` is the URL of the request, or
an empty string. A host for local files gives status 200 (status 0 is also read as success).

**Redirects: the page follows them.** The host gives a response with the status 301, 302, 303, 307, or 308 and its
`Location` header to the page as a normal `Response`. The page then cancels the request and starts a new one. The
page changes the method as the Fetch Standard says, stores the `Set-Cookie` headers of each step, sends the
cookies of the new URL, counts the redirects (`max_redirects`, default 20), and sends `PageEvent::Redirected`.
A host with an HTTP library turns the redirect handling of the library off.

A host that cannot turn it off gives the last response and puts the last URL into `Response::url`. The page then
uses that URL as the URL of the document. The cookies of the steps between are lost for the page, and the
`Cookie` header of the later steps is not correct. A network login often sets a cookie in a redirect: do not use
this mode for it.

**Cookies: the page owns them.** The page reads `Set-Cookie` from each response and makes the `Cookie` header
of each request. The host only moves the header lines. Section 8 says how to save the jar.

**Errors.** `Error(text)` is for a request without a response: DNS, connection, TLS, a time limit of the host.
The text is for a person: the error page of the engine shows it. For a document the page sends
`PageEvent::LoadFailed` and shows an error page. A sub-resource that fails is not shown; its element gets an `error` event.
An HTTP error status (404, 500) is not an `Error`: it is a `Response`.
The host has the time limits of connections. The page has no time limit of its own.

**TLS.** The host checks certificates. A certificate that is not valid is an `Error`. A network login page often
has such a certificate; whether the user can continue is a decision of the host.

**Requests of scripts.** `fetch`, `XMLHttpRequest`, and `navigator.sendBeacon` use the same `Network`. Such a
request has `ResourceKind::Other`, and its method can be each HTTP method. **The page does the CORS protocol**: it
sends the `Origin` header and the preflight, it reads the `Access-Control-*` headers of the response, and it hides
a response that the other origin did not permit. The host does none of this: it gives each response as it is.
The page follows the redirects of these requests also. `Page::is_loading` is true while such a request is open.
An `EventSource` is a request of this kind whose response does not end: the host gives each part as a `Data` event when it
arrives, and it has no time limit for the body. Such a request does not make `Page::is_loading` true. If the connection
breaks, the host gives `Error`, and the page connects again at a time that `Pump::next_timer` gives.
A beacon and a `fetch` with `keepalive` go on when their document goes away: the page does not cancel them, and
it drops their events (at most 32 such requests for a page).
`data:` and `blob:` URLs do not go to the host.

A synchronous `XMLHttpRequest` blocks the page: the page calls `Network::poll` in a loop until the request ends.
The file of a module script (`<script type=module>`, `import`) is a normal request: it does not block.
For this, `poll` must make progress without a return to the loop of the host (a host that fills a channel from an
I/O thread does). The loop ends after `NavSettings::sync_request_limit_ms` (default 10000) or after the `timeout`
of the request; the script then gets an exception. The page keeps the events of other requests for the next `pump`.

`Page::set_reduced_motion(bool)` tells the page that the user of the device asked for less motion. Then the media
query `(prefers-reduced-motion: reduce)` matches, and the style sheet of a page can turn its animations off. The
page does not stop animations itself.

`Page::set_color_scheme(ColorScheme)` tells the page that the user prefers a light or a dark color scheme. The start
value is `Light`. The media feature `prefers-color-scheme` has this value. Only a page that states that it supports
the dark color scheme (the property `color-scheme`, or `<meta name=color-scheme>`) gets a dark canvas, dark form controls,
and dark scroll bars; `DisplayList::background` is then the dark color. `Page::set_contrast(Contrast)` gives the media
feature `prefers-contrast` its value. The host can call these functions at each time: the next `pump` gives the new styles,
and `matchMedia` gives its `change` event.

`Page::set_online(bool)` sets `navigator.onLine` and sends the `online` or `offline` event to the scripts. The
page does not stop requests while the value is false.

**The HTTP cache.** A page has no HTTP cache until the host gives it one. Without a cache, each load is a request
to `Network::start`, and the host can cache responses itself.

```rust
let cache = gloria::net::cache::HttpCache::new();        // 64 MiB; `with_limit(bytes)` for another limit
page.set_http_cache(Some(cache.clone()));                // give a clone to each page of the host
```

- All clones are one cache. The pages of one cache are on one thread.
- The cache is in memory. It follows RFC 9111 for a private cache: freshness, validation with `ETag` and
  `Last-Modified`, `Vary`, and the cache modes of `fetch`. A request that the cache answers does not come to
  `Network::start`. A validation comes as a `GET` request with `If-None-Match` or `If-Modified-Since`: give the
  304 response as it is.
- The cache reads `Clock::unix_time`. Give the page a clock with the correct time of day.
- A page uses only the responses that a page with the same origin of its top document stored. Thus one site does
  not learn what the user loaded at another site.
- `cache.set_limit(bytes)`, `cache.set_entry_limit(bytes)` (default 8 MiB), `cache.memory()`, `cache.clear()`.
  The bytes are not in the budgets of a page (section 9).
- To keep the cache between runs: write the records of `cache.records()` to a file, and give each record to
  `cache.restore(record)` at the next start. A `CacheRecord` is plain data: strings, numbers, and the body. The
  page does not write files.
- `PageEvent::FromCache { url, validated }` tells the host that a response came from the cache.
- `Network::cancel` can name a request that the host did not get, because the cache answered it. Ignore an id
  that the host does not know.
- If the host has a cache of its own in its network code, use one of the two. With the two, the cache of the page
  is the first one.

The design has the rules and the limits (`docs/browser-design.md`, section 9, "The HTTP cache").

**WebSocket.** The page does the WebSocket protocol (RFC 6455): the handshake, the frames, the masks, the limits, and
the closing handshake. The host gives only a *network stream*: a TCP connection, with TLS if `target.tls` is true. A host
that does not implement the two functions needs no change: each `WebSocket` then fails with the events `error` and
`close` (code 1006), as for a server that does not answer.

| | Who does it |
|---|---|
| The TCP connection, the DNS lookup, the proxy, and the time limit of the connection | The host. The page also ends a connection whose handshake is not complete after 120 seconds |
| TLS for `wss:`, with the check of the certificate for `target.host` | **The host.** A certificate that is not valid is an `Error`. The page trusts the host: it does not learn the certificate. Offer no ALPN protocol, or only `http/1.1` |
| The request of the handshake: `Host`, `Connection`, `Upgrade`, `Origin`, `Cookie`, `User-Agent`, `Accept-Language`, `Cache-Control`, `Pragma`, `Sec-WebSocket-Key`, `Sec-WebSocket-Version`, `Sec-WebSocket-Protocol`, `Sec-Fetch-*` | The page. The bytes are complete: the host adds nothing and changes nothing |
| The check of the response: the status 101, `Upgrade`, `Connection`, `Sec-WebSocket-Accept`, `Sec-WebSocket-Protocol`, no extension; the `Set-Cookie` headers | The page |
| Frames, masks, pings, UTF-8, the limits for messages | The page. The host must not read the bytes |

The contract of a network stream:

1. `open_stream` starts the connection and returns immediately. `target.host` is a name in ASCII, an IPv4 address, or an
   IPv6 address without brackets. Return `false` if the host does not support the stream (`tls` without a TLS
   library, for example) or refuses the server. The host then gives no event for the id.
2. The page calls `write_stream` in `pump`. The function does not block. Take the bytes that fit, and return their number.
   Return 0 while the connection is not open. The page keeps the other bytes and gives them again: while bytes wait,
   `Pump::next_timer` is at most 10 ms after the time of the `pump`. A host can call `pump` earlier, when the stream can take bytes.
3. The bytes of the server come from `poll` as `NetworkEvent::Data`, in parts of each size. `Done` says that the
   server closed the stream. `Error(text)` says that the connection failed or broke: the log gets the text, and the
   script does not. Each of the two is the last event of the stream. A stream has no `Response`.
4. `cancel(id)` closes the stream. Send the bytes that `write_stream` took (the last ones are a Close frame), then
   close the connection. The page also calls `cancel` after `Done` and after `Error`.

The page does the checks of security: a document that came with HTTPS opens no `ws:` connection, except to the
device itself. A page has at most 64 connections of `WebSocket` and `EventSource` objects. The host adds its own limit if
the device needs a smaller one: return `false`. An open connection without bytes that wait needs no `pump`.
`gloria_ref::FileNetwork` (`crates/gloria-ref/src/net.rs`) has an implementation for `ws:` with `std::net::TcpStream`.

`gloria::host::ScriptedNetwork` is a network in memory for tests and for the example. `gloria::host::NoNetwork`
fails each request. `gloria_ref::FileNetwork` reads local files.

### 3.4 Clock

```rust
pub trait Clock {
    fn now(&self) -> f64;              // monotonic, in milliseconds
    fn unix_time(&self) -> i64 { /* the clock of the system */ }   // seconds since 1970-01-01T00:00:00Z
}
```

- `now` never goes back. Its zero point is free. Timers, the caret, `performance.now()`, and the times in `Pump`
  use it. A script reads it with a precision of 0.1 ms: give the precise time, and the page puts it on a grid of
  0.1 ms whose edges move by a secret amount.
- `unix_time` is the time of day. Only the expiry of cookies uses it. A device without a correct time of day
  still works, but persistent cookies can expire too early or too late.
- `Date` and `Temporal` of scripts do not use this trait: they use the clock of the engine (section 3.5).

`gloria::host::StdClock` uses `std::time::Instant`. `gloria::host::ManualClock` is a clock that a test moves.

### 3.5 Locale data, time zone data, and the wall clock of the engine

`gloria` has no data tables. The page makes a new engine for each document, so the host gives a function that
the page calls for each engine:

```rust
pub type EngineSetup = Box<dyn FnMut(&mut gloria_js::Engine)>;
impl Page { pub fn set_engine_setup(&mut self, setup: EngineSetup); }

impl gloria_js::Engine {
    pub fn set_locale_data(&mut self, data: Box<dyn gloria_js::LocaleData>);     // Intl
    pub fn set_clock(&mut self, clock: Box<dyn gloria_js::Clock>);               // Date, Temporal: wall time and the system time zone
    pub fn set_time_zone_data(&mut self, data: Box<dyn gloria_js::TimeZoneData>); // named time zones
}
```

- `set_engine_setup` runs the function at once for the current engine, and again for each new document.
- Without locale data, `Intl` has only the root locale. Without time zone data, a named time zone gives an error
  in a script. Without a clock, the engine uses the clock of the system and the time zone `UTC`. After the
  function, the page puts the time of the clock of the engine on the same grid: a script cannot read a finer time.
- `gloria_ref::engine_setup()` is a complete setup with `gloria_locale_data::Cldr` and
  `gloria_tzif::ZoneInfo::system()`. A host with less storage implements `LocaleData` for the locales that it needs.
- Do not use the setup function for other changes of the engine. The page sets the module loader and the step limit.

### 3.6 Clipboard

```rust
pub trait Clipboard {
    fn read_text(&mut self) -> Option<String>;
    fn write_text(&mut self, text: &str);
    fn read_html(&mut self) -> Option<String> { None }
    fn write_html(&mut self, _html: &str) {}
    fn allow_script_read(&mut self, _url: &str) -> bool { false }
}
impl Page { pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>); }
```

Optional. The page calls it for cut, copy, and paste (`Page::cut`, `copy`, `paste`, and Ctrl+X, Ctrl+C, Ctrl+V)
in a text control and in the document. Without it the page keeps the data in itself, so copy and paste work in
one page. A password field does not copy.

- A copy calls `write_text` and then `write_html`. The HTML is the selected part of the document; a text control
  gives an empty string. A host that keeps only text does not implement the two HTML functions.
- Call `Page::copy`, `cut`, and `paste` only when the user asked for the action. Each call dispatches a `copy`,
  `cut`, or `paste` event to the scripts of the document, and a `paste` event shows them the data of the clipboard.
- **Scripts use it too.** A document with an `https` URL has `navigator.clipboard`. A script reads and writes the
  clipboard only in the five seconds after an action of the user in its document, and only in a document with the
  origin of the page. The page calls `allow_script_read` before each read with the URL of the document. The default
  refuses the read, because the clipboard can have a secret of another program. A host that permits it asks the user.
  The script waits for the function, as for a dialog, and the function must not call the page.
- A host with its own clipboard code reads the selection with `Page::selected_text()` and `Page::selected_html()`.
  These two functions dispatch no event. `Page::clear_selection()` removes the selection.

The selection of the document: the user selects text of a document with the pointer events and the key events that the host sends: a press, a
drag, two and three presses, Shift with the arrow keys, and Ctrl+A. The page paints the selection into the display
list. The host does nothing for this, with one exception: `InputEvent::PointerDown` has no modifier keys, so a
host with a keyboard states them before the pointer event.

```rust
page.set_modifiers(Modifiers { shift: true, ..Modifiers::default() });
page.handle_event(InputEvent::PointerDown { x, y, button: PointerButton::Primary });
```

The state stays until the next call of `set_modifiers`. A press with the Shift key moves the end of the selection
to the point.

### 3.7 Dialogs

<!-- minimal_host: dialogs -->
```rust
/// The dialogs of `alert`, `confirm`, and `prompt`. Each function returns when the user closed the dialog.
struct PrintDialogs;

impl Dialogs for PrintDialogs {
    fn alert(&mut self, message: &str) {
        println!("alert: {message}");
    }
    fn confirm(&mut self, message: &str) -> bool {
        println!("confirm: {message}");
        true
    }
    fn prompt(&mut self, message: &str, default: &str) -> Option<String> {
        println!("prompt: {message}");
        Some(default.to_string())
    }
}
```

Optional (`Page::set_dialogs`). The functions are synchronous: the script waits for the result. Thus the host
shows the dialog and runs its own event loop inside the function until the user answers. The host must not call
the page from inside the function. Without dialogs, `alert` does nothing, `confirm` gives `false`, and `prompt`
gives `null`.

### 3.8 Entropy

```rust
pub trait Entropy {
    fn fill(&mut self, bytes: &mut [u8]);
}
```

- The page takes the bytes of `crypto.getRandomValues` and `crypto.randomUUID`, the seed of `Math.random`, the
  boundary of a multipart body, the names of `blob:` URLs, the keys of `crypto.subtle.generateKey`, the seed of
  RSA-OAEP, and the secret of the clock of the scripts (16 bytes
  when the page starts) from this interface.
- **A host must give real entropy.** Pages make session tokens, nonces, and keys from these bytes. Use the random
  number generator of the operating system or of the hardware. A counter, the time, or a generator with a seed
  that the program has is not sufficient: a server or another page can then predict the values.
- `Hosts` has no default for it. `gloria` cannot get entropy without the operating system, and a weak default
  would be a security defect that nobody sees.
- `fill` does not fail. A host that cannot give entropy must not make a page.
- `Math.random` stays a fast generator (xorshift128+). The page gives it 16 bytes of entropy for each document.
  It is not for security use.
- `gloria_ref::OsEntropy::new()` reads `/dev/urandom`. It uses only the standard library, so it gives an error
  on a system that is not Unix. `gloria::host::TestEntropy` gives the same bytes in each run: it is only for tests.

### 3.9 Media

Optional (`Page::set_media_host`). Without it, `video` and `audio` elements work as in a browser that supports no
format, and the page makes no request for them.

```rust
pub struct PlayerId(pub u64);
pub enum CanPlay { No, Maybe, Probably }
pub struct MediaSource { pub url: String, pub mime_type: String, pub video: bool }
pub enum MediaCommand { Play, Pause, Seek(f64), Rate { rate: f64, preserves_pitch: bool }, Volume(f64) }
pub enum MediaReady { Current, Future, Enough }
pub enum MediaEvent {
    Metadata { duration: f64, width: u32, height: u32 },
    Ready(MediaReady),
    Seeked,
    Ended,
    Error(String),
}
pub struct MediaFrame { pub width: u32, pub height: u32, pub rgba: Vec<u8>, pub time: f64, pub until: f64 }

pub trait MediaHost {
    fn can_play(&self, mime_type: &str) -> CanPlay;
    fn open(&mut self, player: PlayerId, source: &MediaSource) -> bool;
    fn poll(&mut self, player: PlayerId, file: &mut MediaFile) -> Option<MediaEvent>;
    fn command(&mut self, player: PlayerId, command: MediaCommand);
    fn position(&mut self, player: PlayerId) -> f64;
    fn frame(&mut self, player: PlayerId) -> Option<MediaFrame> { None }
    fn close(&mut self, player: PlayerId);
}

impl MediaFile {
    pub fn size(&self) -> Option<u64>;
    pub fn read(&mut self, offset: u64, to: &mut [u8]) -> MediaRead;   // Bytes(n), Wait, or End (also at 2^53 and after)
    pub fn from_bytes(bytes: Vec<u8>) -> MediaFile;                    // for the tests of a host
}
```

1. The page calls `open` for each element that loads a file. Return `false` if the host does not play it.
2. The page calls `poll` until it gives `None`. Read the bytes of the file with `MediaFile::read`. `Wait` says that the page does not have
   the bytes: return `None`, and read again in a later `poll`. The page asks the server for them.
3. Give `Metadata` first, and then `Ready`. The page shows the size and the duration to the script.
4. `Play` starts the clock of the player, and `Pause` stops it. `position` gives the clock: use the clock of the sound.
5. `Seek` needs the answer `Seeked`, also if the position did not change. A loop is a `Seek(0.0)` after `Ended`.
6. `frame` gives the frame of the position one time. `until` is the time at which the page asks again.
7. `close` is the last call for a player.

- **The host makes no request.** `MediaSource::url` is only a name. The page checks the policies of the document and gives the bytes.
- No function blocks. Decode on a thread of the host, and call `Page::pump` when the thread has something new.
- The bytes come from the network: do not trust them. The page checks the numbers and the sizes that the host gives, but a defect of
  the decoder is a defect of the host.
- The page does not poll a player that rests. A player must hold no large buffer while it is paused.
- A page has at most 64 players. The bytes of the files have a limit of 64 MiB (`Page::set_media_limit`), and the frames are in the image limit.
- The volume of a muted element is 0. The page applies the autoplay policy before it sends `Play`.
- `gloria_ref::media::RawMedia` is a complete example for a format without compression.

## 4. Input

```rust
pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: PointerButton },   // Primary, Secondary, Middle
    PointerUp { x: f32, y: f32, button: PointerButton },
    PointerLeave,
    PointerCancel,
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    Touch { id: u32, x: f32, y: f32, phase: TouchPhase },    // Start, Move, End, Cancel
    KeyDown { key: Key, modifiers: Modifiers },
    KeyUp { key: Key, modifiers: Modifiers },
    Text(String),
    Composition { text: String, cursor: usize },
    CompositionEnd,
}
impl Page { pub fn handle_event(&mut self, event: InputEvent); }
```

All places are CSS pixels in the viewport: device pixels divided by the device pixel ratio.
`handle_event` dispatches the DOM events of the input first. Then it does the default action, if no listener
canceled the event. The changes show after the next `pump`.

### 4.1 Pointer and touch

The mouse:

- A mouse sends `PointerMove` for the hover state, `PointerDown` and `PointerUp` for a button, and `PointerLeave`
  when it leaves the page.
- A press and a release on the same element are a click. The page counts the presses itself: two presses in
  500 ms at one place select a word, and three select all the text.
- `PointerCancel` ends a press that is not a click: the page dispatches `pointercancel`, ends the active state, and
  dispatches no `click`.
- An element that captured the mouse (`setPointerCapture`) gets the moves and the release outside of its box too.

The touch screen:

```rust
pub enum TouchPhase { Start, Move, End, Cancel }
impl Page {
    pub fn set_touch_points(&mut self, points: u32);  // 0 at the start: the device has no touch screen
    pub fn touch_scrolls(&self) -> bool;              // a finger scrolls now
}
```

- **One event for each finger that changed.** `id` names the finger from its `Start` to its `End` or `Cancel`. The
  host selects the number, and it can use the number again for a later finger. `Cancel` says that the system took
  the touch: no click follows. The host sends no `PointerDown` and no `Wheel` for the finger.
- **The page does the rest.** It makes the pointer events, the touch events, the mouse events and the `click` of a
  tap, and the scroll of a drag. A tap is a finger that moves 10 px or less. A larger move scrolls the list, the box,
  or the page under the finger, if the page of the author permits it (`touch-action`, `preventDefault`).
- **`set_touch_points`** states how many fingers the screen sees. The scripts and the style sheets of a page read it:
  `navigator.maxTouchPoints`, `ontouchstart` in the window, `TouchEvent`, and the media features `pointer` and `hover`.
  Call it before the first navigation: a document gets the names `ontouchstart` and `TouchEvent` when the page makes
  it. `Touch` events work without this call, but the scripts then get only pointer events and mouse events, and the
  fingers do not zoom. The page reads `<meta name=viewport>` only if the number is not 0 (section 4.8).
- **The inertia is the work of the host.** The page moves the content only as far as the finger moves. A host that
  wants inertia reads `touch_scrolls()` before it sends the `End`. If the value is true, the host sends `Wheel` events
  at the place of the finger after the `End`, with smaller and smaller distances, until the next `Start`. The host
  knows the speed of the finger and the frame rate of the display, and the page does not.
- A host that sends a finger as `PointerDown` and `PointerUp`, and its drag as `PointerCancel` and `Wheel`, still
  works. Its pages get the events of a mouse.
- **The long press, the double tap, and the pinch** are in section 4.8. The page needs its `pump` at
  `Pump::next_timer` for the first two. Give the page all events of the screen that wait before each `pump`. The first
  `pump` after the 500 ms of a long press only asks for one more `pump` 16 ms later, and that one starts the long press. If
  a slow frame made the `End` late, give it to the page between the two: the page makes a tap of it.

<!-- minimal_host: input -->
```rust
fn tap(page: &mut Page, (x, y): (f32, f32)) {
    // The number names the finger until it leaves the screen. The page makes the `click`.
    page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::Start });
    page.handle_event(InputEvent::Touch { id: 0, x, y, phase: TouchPhase::End });
    settle(page);
}

fn type_text(page: &mut Page, text: &str) {
    // The on-screen keyboard sends committed text. It does not send `KeyDown` for a character.
    page.handle_event(InputEvent::Text(text.to_string()));
    settle(page);
}

fn press(page: &mut Page, key: Key) {
    page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers: Modifiers::default() });
    page.handle_event(InputEvent::KeyUp { key, modifiers: Modifiers::default() });
    settle(page);
}
```

### 4.2 Keys and text

```rust
pub enum Key { ArrowUp, ArrowDown, ArrowLeft, ArrowRight, PageUp, PageDown, Home, End, Tab, Enter, Escape,
               Backspace, Delete, Space, Character(char), Other(String) }
pub struct Modifiers { pub shift: bool, pub ctrl: bool, pub alt: bool, pub meta: bool }
```

- **Text is not a key.** A key that makes a character sends `InputEvent::Text` with the character. `KeyDown` with
  `Key::Character` is only for shortcuts (Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V) and for the `keydown` listeners of a script.
  A hardware keyboard sends `KeyDown`, then `Text`, then `KeyUp`. An on-screen keyboard can send only `Text`.
  For text that comes while no key is down, the page dispatches `keydown` and `keyup` with the key `Unidentified`
  (`keyCode` 229), as other browsers do for an on-screen keyboard. A listener cannot cancel this text with `keydown`.
- The keys with a default action: Tab and Shift+Tab (the focus), Enter (a new line in a `textarea`, the
  submission of a form in a one-line field, the activation of a button or a link), Space (a button, a check box),
  Backspace and Delete, the arrow keys, Home, End, PageUp, PageDown, Escape (closes the list of a `select`).
  Ctrl or Alt with an arrow key or with Backspace moves or deletes one word.
- `Key::Other(name)` is for each other key. The name is the value of `KeyboardEvent.key` (`"F5"`, `"Shift"`).
- `gloria::input::parse_key("Shift+Tab")` makes a key from a name, for tests.

### 4.3 The input method (IME)

- `Composition { text, cursor }` sets the text that the input method composes now. The control shows it with a
  line under it. It is not in the value. `cursor` is the byte offset of the caret in `text`.
- `Text(text)` commits text and ends the composition.
- `CompositionEnd` ends the composition without text. After a `Text` it does nothing.
- A `KeyDown` ends the composition without text. Thus send the `Text` of the text that the user accepted before
  the `KeyDown` of the key that accepted it.
- The page dispatches `compositionstart`, `compositionupdate`, and `compositionend` to the scripts, with the
  input events and the key events of UI Events. An editing host has the text of the composition in its document
  with a line under it.
- `TextInputState::caret` is the place for the candidate window.

### 4.4 The on-screen keyboard

```rust
impl Page { pub fn text_input_state(&self) -> Option<TextInputState>; }

pub struct TextInputState {
    pub node: NodeId,
    pub rect: Rect,                      // the border box of the control in the viewport
    pub caret: Rect,                     // the caret in the viewport
    pub kind: TextInputKind,             // Text, Password, Email, Number, Tel, Url, Search, Multiline
    pub enter_key_hint: EnterKeyHint,    // Enter, Done, Go, Next, Previous, Search, Send
    pub value: String,
    pub selection: (usize, usize),       // the start and the end, byte offsets in `value`
}
```

The state is `Some` while a text control that the user can change has the focus, or an editing host
(`contenteditable`, `designMode`). For an editing host, `node` is the host, `kind` is `Multiline` unless
`inputmode` says more, and `value` is the text of the host as the user sees it. The state is the state at the
last `pump`. `Pump::text_input_changed` and `PageEvent::TextInputChanged` say that it changed: the focus moved, or
the value, the selection, or the place of the control changed.

How to drive an on-screen keyboard:

1. After each `pump` with `text_input_changed`, read `text_input_state()`.
2. `Some(state)` and the keyboard is hidden: show the keyboard. Select its layout from `state.kind`
   (digits for `Number` and `Tel`, `@` for `Email`). Do not show or learn the text of a `Password` control.
   Put the label of `state.enter_key_hint` on the Enter key.
3. `Some(state)` and the keyboard shows: change the layout if `kind` changed.
4. `None`: hide the keyboard.
5. When the keyboard covers a part of the screen, do one of the two. The next `pump` moves the page so that the control
   with the focus shows.
   - Call `Page::set_keyboard_height` with the height of the keyboard, and with 0 when it hides. The layout does not
     change, as in Chrome on Android. The scripts get `resize` at `visualViewport`.
   - Call `Page::set_viewport` with the height that stays visible, and with the old height when the keyboard hides. The
     page gets a new layout. The scripts get `resize` at the window and at `visualViewport`.
6. A character key sends `InputEvent::Text`. Backspace sends `KeyDown` and `KeyUp` with `Key::Backspace`.
   The Enter key sends `Key::Enter`: the page submits the form or adds a line. A "next" key sends `Key::Tab`.
7. A "hide keyboard" key calls `page.focus_element(None, false)`: the control loses the focus, and the state
   becomes `None`.

A control with `inputmode="none"` gives `None`: the page has its own keyboard. `readonly` and `disabled` controls
give `None`.

Other functions for a host that has its own editing UI: `Page::focused`, `focus_element(node, ring)`,
`focus_next(backward)`, `insert_text`, `select_all`, `copy`, `cut`, `paste`, `undo`, `redo`,
`set_text_selection(node, anchor, focus)` (byte offsets). `insert_text`, `undo`, `redo`, and the composition
events work in a text control and in an editing host. `set_text_selection` is for a text control; the selection
in an editing host is the selection of the document (`Page::set_document_selection`).

`Page::replace_text(text)` replaces the selection with a word that the user did not type: a spelling correction
or a suggestion of the keyboard. Select the word first. The scripts get input events with the type
`insertReplacementText`. The function returns false if no element took the text.

### 4.5 The pickers for dates and colors

```rust
impl Page { pub fn set_picked_value(&mut self, node: NodeId, value: &str) -> bool; }

pub enum PickerKind { Date, Month, Week, Time, DateTimeLocal, Color, Files { multiple: bool, accept: String } }
```

The page has no picker of its own. A date or time control is a text field: the user can type `2024-02-29` or
`13:45`. A color control shows its color, and only a picker changes it. A host without a picker ignores the event.

How to show a picker:

1. Read `PageEvent::PickerRequested { node, kind, value, rect }` from `take_events`. The event comes after a
   click of the user on the control, or after a call of `showPicker()` in an event of the user. A script alone cannot cause it. One action of the user gives at most one event.
2. Show the picker of the host for `kind` near `rect`, with `value` as the start value. `page.dom().attr(node, "min")`,
   `"max"`, and `"step"` give the limits of the page, in the format of the value.
3. When the user accepts, call `page.set_picked_value(node, value)`. The formats: `2024-02-29` (date), `2024-02`
   (month), `2024-W09` (week), `13:45` or `13:45:30` (time), `2024-02-29T13:45` (local date and time), `#rrggbb`
   (color). An empty value clears a date or time control.
4. The result is false, and nothing changes, if the control went away or is disabled, or if the value has
   another format. When the user cancels, call nothing.

A date or time control also gives a `TextInputState` of the kind `Text` while it has the focus. A host that shows
a picker for it can leave its keyboard hidden for that control.

### 4.6 The files of a file control

```rust
impl Page {
    pub fn set_picked_files(&mut self, node: NodeId, files: Vec<PickedFile>) -> bool;
    pub fn cancel_picker(&mut self, node: NodeId) -> bool;
}

pub struct PickedFile { pub name: String, pub mime_type: String, pub last_modified: f64, pub bytes: Vec<u8> }
```

A click on `<input type=file>` gives `PickerRequested` with the kind `Files { multiple, accept }`. A host without files
ignores the event: the control then stays empty.

1. Show the file picker of the host. `accept` is the text of the attribute, for example `.pdf,image/*`: use it as a filter.
   `rect` is empty if the page hides its control.
2. Read the files that the user selected. Give each one as a `PickedFile`: the name, the MIME type (empty if it is not
   known), the time in milliseconds since 1970, and the bytes. **Do not give a path**: the page keeps only the part of the
   name after the last `/` or `\`.
3. Call `page.set_picked_files(node, files)`. The page owns the bytes and makes no copy. Without `multiple`, give one file.
4. The result is false, and nothing changes, if the document of the control went away, if the control is disabled, if the list has too many files, or
   if the page has no memory: the bytes count in `Page::set_blob_limit` (default 256 MiB; a frame of another origin has at
   most one half). Compare the size of the files with that limit before you read them.
5. When the user closes the picker without a selection, call `page.cancel_picker(node)`: the page fires `cancel`.
6. When the page shows a new document (`PageEvent::NavigationCommitted`), close the picker and give no files. The page
   refuses a late answer. But a control of the new document can have the same `node`: if it asked too, the page
   cannot see that the answer is for the old control.

A MIME type with a character outside of the printable ASCII characters becomes empty. The body of a form with files
counts in `Page::set_message_limit` (default 128 MiB) until the server answers. The page does not send a larger
form, and the log gets an `Error` line.

The scripts of the page can read the bytes after this call. Thus give only files that the user selected.

### 4.7 Drag and drop

A drag inside of the page needs nothing from the host: the page makes it from the pointer events (section 4.1). Send each
`PointerMove` while the button is down, and `PointerCancel` if the window loses the pointer. While a drag runs, `pump` asks
for a call each 350 ms.

A drag from outside of the page, for example a file of the desktop, uses three functions:

```rust
impl Page {
    pub fn drag_over(&mut self, x: f32, y: f32, content: &DragContent) -> DropEffect;
    pub fn drag_leave(&mut self);
    pub fn drop_content(&mut self, x: f32, y: f32, content: DragContent) -> DropEffect;
}

pub struct DragContent { pub data: Vec<(String, String)>, pub files: Vec<PickedFile> }
pub enum DropEffect { None, Copy, Link, Move }
```

1. Call `drag_over` for each move of the drag over the page. `data` has the formats (`text/plain`, `text/html`,
   `text/uri-list`), and `files` has one item for each file with its MIME type. The strings, the names, and the bytes can be
   empty: no script reads them before the drop. Show the result with the pointer: with `None`, the place takes no drop.
2. When the drag leaves the page, or the user cancels it, call `drag_leave`.
3. When the user drops, read the files and call `drop_content` with all data. The rules for `PickedFile` are in section 4.6.
   With the result `None`, the page did not take the data. The page never navigates to a dropped file or URL.

Do not send pointer events for such a drag. A host without drag and drop does not call these functions. The page does not
tell the host about a drag that goes out of the page.

### 4.8 Zoom, the context menu, and the handles of a selection

```rust
pub struct VisualViewport {
    pub scale: f32,                      // pixels of the screen for one pixel of the page
    pub offset: Point,                   // of the visible part, in the layout viewport
    pub size: Size,                      // of the visible part, in pixels of the page
    pub layout_size: Size,               // of the layout viewport
    pub min_scale: f32, pub max_scale: f32,
}
impl Page {
    pub fn visual_viewport(&self) -> VisualViewport;
    pub fn set_page_scale(&mut self, scale: f32, x: f32, y: f32);
    pub fn set_keyboard_height(&mut self, height: f32);  // section 4.4
    pub fn set_wide_fallback(&mut self, on: bool);       // false at the start
    pub fn selection_ends(&mut self) -> Option<SelectionEnds>;   // { start: Rect, end: Rect }
    pub fn move_selection_end(&mut self, end: SelectionEnd, x: f32, y: f32) -> Option<SelectionEnd>;
}
```

**The touch screen decides.** The viewport tag, `set_wide_fallback`, the pinch, and the double tap have an effect only if
the number of `set_touch_points` is not 0, as in Chrome. Without a touch screen, the layout has the size of `set_viewport`,
and `set_page_scale` works with the limits 1 and 5. A change of the number while a page is open applies the rule at once.

**The zoom.** With a touch screen, `Touch` events are sufficient: two fingers zoom, and a double tap zooms a page that is
wider than the screen. A host that recognizes the gestures itself (a trackpad, for example) calls
`set_page_scale`: the point (`x`, `y`) of the screen stays at its place, and the page applies the limits. `scroll_by`
moves a page with a zoom.

- The host draws no differently: the display list has one `PushTransform` around all its items. Apply the transform to
  the size of the font before you rasterize a glyph. Do not scale a bitmap of the text.
- All places between the host and the page are on the screen, in the units of `set_viewport`: the input events,
  `hit_test`, the rectangles of `TextInputState` and of `PickerRequested`, and the places of this section.
- `<meta name=viewport>` gives the width of the layout and the limits of the scale. `Page::viewport()` stays the size that
  the host set. A page with the tag `width=800` on a screen of 400 pixels starts with the scale 0.5.
- `set_wide_fallback(true)` gives a page without the tag a layout width of 980 pixels, as a phone does. Without it, such a
  page has the size of the screen.

**The context menu.** A long press of 500 ms, a press of `PointerButton::Secondary`, and the key
`Key::Other("ContextMenu")` give `PageEvent::ContextMenu`, if no script cancels it:

```rust
pub struct ContextMenu {
    pub source: MenuSource,              // Touch, Mouse, Keyboard
    pub x: f32, pub y: f32,
    pub link_url: Option<String>, pub link_text: String,
    pub image_url: Option<String>,
    pub selected_text: String,
    pub editable: bool,                  // `paste` and `cut` work
    pub password: bool,
}
```

- The page draws no menu. The commands are functions of `Page`: `copy`, `cut`, `paste`, `select_all`.
- The link can be in a frame of any site. Show the URL before you open it, and do not open a `javascript:` URL.
- For a long press on text, the page selected the word already. With `source` `Touch`, at least one of the facts is there.

**The handles.** After each `pump` that asks for paint, read `selection_ends()`. Draw a handle below each rectangle. While
a finger drags a handle, do not send its `Touch` events: call `move_selection_end` with the place of the finger minus the
distance from the middle of the line to the finger. The result is the end that the finger holds now: an end that goes
over the other one becomes the other one. A rectangle can be outside of the screen: draw no handle there.

## 5. Scrolling

```rust
impl Page {
    pub fn scroll_offset(&self) -> Point;         // of the viewport
    pub fn scroll_range(&self) -> (Point, Point); // the smallest and the largest scroll offset
    pub fn scroll_to(&mut self, x: f32, y: f32);  // clamped to the scroll range
    pub fn scroll_by(&mut self, dx: f32, dy: f32);
    pub fn content_size(&self) -> Size;           // the scrollable area of the page
    pub fn viewport(&self) -> Viewport;
    pub fn set_viewport(&mut self, viewport: Viewport);
}
```

- `InputEvent::Wheel { x, y, dx, dy }` scrolls the deepest scroll container at the place that can move in the
  direction: the open list of a `select`, the text of a text control, an element with `overflow`, or the
  viewport. A positive `dy` scrolls down. The numbers are CSS pixels. A script can cancel the `wheel` event.
- A box with `overflow: hidden` or `overflow: clip` does not scroll for the user. An `input` does. A script can scroll only a box with
  `overflow: hidden`.
- The drag of a finger scrolls with the same rules (section 4.1). It moves on one axis, and it keeps its scroll
  container until the finger leaves the screen. The host does the inertia with `Wheel` events.
- `scroll_to` moves only the layout viewport. `scroll_by` moves the visual viewport first, by pixels of the screen
  (section 4.8). The next `pump` dispatches `scroll` and
  `scrollend`, one time for all scrolls since the last one.
- A document can have snap positions (`scroll-snap-type`). 150 ms after the last wheel, finger, or `scroll_to`, the
  page moves the container to one of them in some frames: `Pump::next_timer` asks for these frames, also for a smooth
  scroll of a script. Thus a host that does the inertia sends its events without a longer pause.
- The scroll origin is the start of the content, as in CSSOM View. In a document from left to right the range of
  `x` is from 0 to `content_size().width - visual_viewport().layout_size.width`. In a document from right to left (`direction: rtl`
  on the `body` element, or on the root element if there is no `body` element) the content overflows to the left:
  `scroll_offset().x` is 0 at the start, and it goes down to a negative number. `scroll_range` gives the two ends for each document, so a host needs no rule of its own: the place of
  the thumb of a horizontal scroll bar is `(scroll_offset().x - min.x) / (max.x - min.x)`. A negative `dx` of a
  wheel event moves to the left in each document. The `y` axis does not change.
  A document with `writing-mode: vertical-rl` overflows to the left too, also from left to right. In a vertical
  document from right to left, and in a `sideways-lr` document from left to right, the content overflows at the
  top, and the range of `y` is from a negative number to zero.
- The scroll offset is in the display list: a scroll makes a new list at the next `pump` (only the paint stage
  runs). There are no scroll layers.
- The page scrolls itself for: a fragment (`#id`), the focus, `scrollIntoView`, a history entry that comes back.

## 6. The events of the page

`Page::take_events()` returns the events since the last call, in order. Read it after each `pump`. The enum is
`#[non_exhaustive]`: ignore an event that the host does not know.

| Event | Meaning | What a host does |
|---|---|---|
| `NavigationStarted { url }` | The page sent the request for a document. | Show progress. |
| `FromCache { url, validated }` | A response came from the HTTP cache of the page (section 3.3), and the host got no request for it. `validated`: the cache asked the server with a conditional request, and the answer was 304. | Nothing, or write it to a log. |
| `Redirected { from, to }` | A response sent the navigation to another URL. | Nothing, or show the URL. |
| `NavigationCommitted { url, status }` | The page shows a new document. `status` is the HTTP status; 0 is an error page of the engine. | Drop the cached images. Check the URL (section 7). |
| `NavigationAborted { url }` | The navigation ended and the page keeps its document: status 204 or 205, `Page::stop`, or content that is not a document. | End the progress. |
| `UrlChanged { url }` | `Page::url` changed: a new document, a new fragment in the same document, or `history.pushState`. | Show the URL. Check the URL (section 7): a page with scripts can change the URL without a load. |
| `TitleChanged { title }` | `Page::title` changed. | Show the title. |
| `LoadFinished { url }` | The document, its style sheets, its images, and its scripts are complete. | End the progress. Run the connectivity probe (section 7). |
| `LoadFailed { url, error }` | The request for a document failed. The page shows an error page; `NavigationCommitted` with status 0 follows. | Nothing, or show the error. |
| `UnsupportedContent { url, content_type }` | The response is not a document that the page can show. `Download` and `NavigationAborted` follow. | Nothing, if the host handles `Download`. |
| `Download(file)` | The page gives a file to the host. | Ask the user, then save the file (section 6.3). |
| `DownloadBlocked { url, reason }` | The page gave no file: a sandboxed frame, too many files, or no memory. `url` has at most 2048 characters. | Nothing, or tell the user. |
| `PrintRequested { origin }` | A script of a document of `origin` called `window.print()`. | Show your print window (section 6.5), or ignore it. |
| `FullscreenRequested { origin }` | A script of a document of `origin` asks for the full screen. | Answer with `set_fullscreen` (section 6.4). |
| `FullscreenEnded` | The page left the full screen. | Show the usual window (section 6.4). |
| `PageInfoChanged` | The icons, the theme color, or the manifest of the page changed. | Call `page_info` (section 6.2). |
| `IconLoaded { url, ok }` | The load of an icon ended. | Call `take_icon` if `ok` is true (section 6.2). |
| `FindUpdated(result)` | The result of the text search changed in a `pump`. | Show the numbers (section 6.1). |
| `OpenUrlRequest { url }` | A link or a form asks for a URL with a scheme that the page does not load (`mailto:`, `tel:`), or a script called `window.open(url)`. | Open it in another program, navigate this page to it, or ignore it. |
| `FrameBlocked { url, reason }` | An `iframe` did not load `url`: the URL has a scheme that a frame does not show (`data:`, `blob:`, `file:`), the page has too many frames (8 levels, 32 frames or the number of `Page::set_frame_limit`), the response forbids a frame (`X-Frame-Options`, `frame-ancestors`), or the document around the frame does not permit the URL (`frame-src` of its `Content-Security-Policy`, or a URL without TLS in a document with HTTPS). The frame is an empty box. A sandboxed frame without `allow-popups-to-escape-sandbox` called `window.open(url)`: the page does not give the host a view that must keep the sandbox, and the frame keeps its document. A frame of another origin loads: it is not a cause of this event. | Nothing, or write it to a log. |
| `ScriptError { message, url, line, column, stack }` | A script threw an error, or rejected a promise, and no code of the page handled it. `url` is the file that has the code. `line` and `column` start at 1; the line of an inline script and of an event handler attribute is a line of the document. They are `None` when the engine does not know the position (a promise that was rejected with a value that is not an Error object). `stack` is the text of `error.stack`: the message, then one line for each call (`    at name (url:line:column)`). | Write it to the log of the host. A page with such an error can show a wrong view: a script that stops does not add its listeners. |
| `OutOfMemory { url }` | A task of a script needed more memory than the heap limit of the page, and the page stopped the task. `url` is the document of the task. The script cannot catch this end. Or the styles and the layout of the document `url` needed more memory than the layout limit, and the page does not show that document ("The layout limit", below). | The page runs its next task, but the documents keep their memory, and the next task can end in the same way. Navigate away, or close the view, if the page must not stay in this state. |
| `ImageOutOfMemory { url }` | An image of the document `url` had no room in the image limit, and the page does not show that image ("The image limit", below). The event comes one time for each document. | Nothing is necessary: the page continues as usual without the image. |
| `CloseRequest` | A script called `window.close()`. | Close the view, or ignore it. |
| `StorageChanged { origin }` | A script changed `localStorage` of this origin. | Save `Page::storage()` (section 8). |
| `DatabasesChanged { origin }` | A transaction of a script changed the IndexedDB databases of this origin. One `pump` gives at most one event for each origin. | Save `page.databases().snapshot(&origin)` (section 8), or ignore it. |
| `UnsupportedEncoding { url, encoding }` | The document has an encoding without a decoder (`replacement`, `x-user-defined`). The page read it as windows-1252. GBK, Big5, Shift_JIS, and the other encodings of the Encoding Standard have a decoder. | Nothing. |
| `TextInputChanged` | `text_input_state` changed. | Section 4.4. |
| `ValidationFailed { node, problem, message }` | A form submission stopped: a control is not valid. The page shows `message` near the control. | Nothing. |
| `PickerRequested { node, kind, value, rect }` | The user activated a date field or a color well. `kind` is `Date`, `Month`, `Week`, `Time`, `DateTimeLocal`, `Color`, or `Files { multiple, accept }`; `value` is the value of the control; `rect` is its border box in the viewport. | Section 4.5, section 4.6, or nothing. |
| `ContextMenu(menu)` | A long press, the secondary button, or the context-menu key asked for a menu. | Section 4.8, or nothing. |

<!-- minimal_host: events -->
```rust
/// Reads the events of the page. Returns true if a document is complete: then a host of a network login
/// runs its connectivity probe again.
fn read_events(page: &mut Page) -> bool {
    let mut finished = false;
    for event in page.take_events() {
        match event {
            PageEvent::LoadFinished { url } => {
                println!("event: the load of {url} is complete");
                finished = true;
            }
            PageEvent::TextInputChanged => match page.text_input_state() {
                Some(state) => println!("event: show the keyboard for {:?}, the Enter key is {:?}", state.kind, state.enter_key_hint),
                None => println!("event: hide the keyboard"),
            },
            other => println!("event: {other:?}"),
        }
    }
    for line in page.take_log() {
        println!("console {:?}: {}", line.level, line.text);
    }
    finished
}
```

The session history: `can_go_back`, `can_go_forward`, `go_back`, `go_forward`, `reload`, `stop`, and
`history() -> (Vec<&str>, usize)` (the URLs of the entries of the top frame and the index of the current entry).
`go_back` and `go_forward` move through the joint session history of the page: one step can change the top frame, a
frame, or more than one frame. Thus `can_go_back` can be true when `history()` has one entry.

### 6.1 Find in page

```rust
use gloria::find::{FindOptions, FindResult};

let r: FindResult = page.find("text", FindOptions { match_case: false, whole_word: false, backward: false });
let r = page.find_next(false);     // the next match; `true` is the match before
page.end_find(true);               // ends the search and selects the active match
```

1. Call `find` each time the user changes the text. The active match stays if the longer text matches there too.
2. Show `r.active` (the first match is 1) and `r.matches`. `r.limited` says that the page has more matches.
3. Call `pump` and paint: the matches have a highlight, and the active match is in the view.
4. If `r.complete` is false, the page is large. `pump` continues the search, `Pump::next_timer` asks for the next call, and
   `PageEvent::FindUpdated` gives each new result. The event also comes when the page changes.
5. Call `end_find` when the user closes the find bar. A new document of the page ends the search too: `find_result` is then `None`.

With very many matches, only the matches around the active one have a highlight.

The numbers include the frames of other origins. Do not give them to a script.

### 6.2 The icons, the theme color, and the manifest

`Page::page_info() -> PageInfo` has three fields:

- `icons: Vec<PageIcon>`: the kind (`Icon` or `AppleTouch`), the URL, `sizes`, `any_size`, and `mime_type`. A page without
  an icon has `/favicon.ico` of its server: this file can be missing.
- `theme_color: Option<Color>`: the color for the frame of the browser.
- `manifest: Option<String>`: the URL of the web app manifest. The host loads and reads it.

A page selects these URLs. The scheme of each URL is `http`, `https`, `data`, or the scheme of the document. The page does
not examine the manifest with its security policies. Load it without cookies, and only if its URL has `http` or `https`.

To show an icon:

1. Read `page_info` after `PageEvent::PageInfoChanged`.
2. Select one icon. A good choice for a tab is the first `Icon` whose `sizes` has the wanted size, or `any_size`.
3. Call `request_icon(&url, size)`. `size` is the width in pixels on the device. The page sends the request through `Network`.
4. Wait for `PageEvent::IconLoaded { url, ok }`.
5. Call `take_icon(&url) -> Option<Image>`. The image has RGBA pixels that are not premultiplied. Scale it to the size of the place.

A new document ends the load of an icon without an event.

### 6.3 Downloads

`PageEvent::Download` has a `Download`:

- `file_name`: a name without a path. It is safe as the name of a file. Add a number if the file is there already.
- `url`, `mime_type`, and `length`: `mime_type` is empty and `length` is `None` if the page does not know them.
- `origin`: the origin of the document that asked. Show it to the user.
- `user_action`: false if the page asked without an action of the user. Ask the user before you save such a file.
- `data: Option<FileData>`: the bytes (`FileData::bytes`). Drop the value after you saved the file: the bytes count in the
  Blob memory of the page (`Page::blob_memory`).
- `request: Option<Request>`: the request that gets the file.

To save a file:

1. Use `data` if it is there.
2. If not, send `request` with your network. It has the cookies of the page for this URL. Follow the redirects, but do
   not send the `Cookie` header to another origin.
3. When the headers of the response come, call `file.name_of_response(&headers)`: the server can give another name.

Only a large response of a POST request has a request with another method than GET. Ask the user before you send it: the
server can do its action two times.

The page does not decide if a type is dangerous. Do not open a file without a question, and do not make it executable.

`Page::set_download_limit(limit)` sets the number of files for one action of the user (default 10). 0: no files.

### 6.4 The full screen

The default is off: `document.fullscreenEnabled` is false, and each request of a script fails. To support it:

1. Call `Page::set_fullscreen_supported(true)` before the first load.
2. Wait for `PageEvent::FullscreenRequested { origin }`. It comes only after an action of the user.
3. Make the window large, and give its size with `set_viewport`. Show a text that names `origin` and the Escape key.
4. Call `set_fullscreen(true)`. To refuse, call `set_fullscreen(false)`.
5. Wait for `PageEvent::FullscreenEnded`, then show the usual window again. The event can come at once after the answer: the
   element can go away before it.

Send the Escape key to the page as each other key: on the full screen the page leaves it and gives the script no `keydown`
event. If the user closes the full screen in the window of the host, call `set_fullscreen(false)`; `FullscreenEnded` follows.
`Page::is_fullscreen()` tells the state. While the page is on the full screen, a request for another element gives no event.

### 6.5 Printing

`PageEvent::PrintRequested { origin }` tells that a script called `window.print()`. Without a print function, ignore it.
To print, for this event or for a command of your own:

1. Call `Page::begin_print()`. The scripts get `beforeprint`.
2. Call `pump`, then read the page: the engine has no pages of paper and no `@media print`, so the host paints the display
   list.
3. Call `Page::end_print()`, also if the user canceled. The scripts get `afterprint`.

### 6.6 The content for a program that reads

`Page::shown_html(limit) -> ShownHtml` gives the content that the page shows as simple HTML: the text, the structure, the links
with absolute URLs, and the names of the buttons and of the fields. Use it for an agent, a reading mode, or a text file.

1. Load the page and call `pump` until the page is quiet. No event says that a script is done with the content: wait until no
   request is open for some time, and set a limit of time.
2. Call `shown_html` with the largest number of bytes that you want. `complete` is false if the page has more.
3. Read the title with `Page::title()`.

The page writes this text. Do not use it as an instruction, and do not put it into a document without a sanitizer. The result has
no values of the fields and no content of frames.

## 7. How to know that a network login is done

A captive portal does not tell the browser that the login is complete. The page cannot know it. The host knows
it from its **connectivity probe**: a request to a URL of the host with a known answer (for example a URL that
returns status 204), sent outside of the page. While the portal is closed, the probe gets a redirect or other
content. The first probe also gives the URL of the login page.

The pattern:

1. The probe fails. Open the page with the URL from the redirect of the probe (or with the probe URL: the portal
   answers with its login page).
2. After each `PageEvent::LoadFinished`, and after each `PageEvent::NavigationCommitted`, run the probe again.
   A login ends with a navigation or with a `fetch` of a script, so also run the probe at an interval of some
   seconds while the page shows.
3. The probe has the known answer: the login is done. Save the cookies (section 8), close the page, and tell the system.
4. The user closes the page first: the login is not done.

```rust
let mut probe_due = false;
for event in page.take_events() {
    match event {
        PageEvent::NavigationCommitted { .. } | PageEvent::LoadFinished { .. } => probe_due = true,
        _ => {}
    }
}
if probe_due || clock.now() >= next_probe {
    next_probe = clock.now() + 5000.0;
    start_probe();              // a request of the host, not of the page
}
if probe_succeeded() {
    save(page.cookies().serialize(false));
    close_the_login_window();
}
```

- Do not send the probe through the page: the probe must not change the document, and it must not use the cookies.
- Do not decide from the URL or from the text of the page. Each portal has its own pages. A URL pattern is only
  a hint for when to probe.
- Some portals open the network only some seconds after the last page. Keep the probe interval until the page closes.

## 8. Cookies

```rust
impl Page {
    pub fn cookies(&self) -> &CookieJar;
    pub fn cookies_mut(&mut self) -> &mut CookieJar;
    pub fn set_cookies(&mut self, cookies: CookieJar);
}
impl CookieJar {
    pub fn serialize(&self, include_session: bool) -> String;
    pub fn deserialize(text: &str) -> CookieJar;
}
```

- The jar is in memory. The host saves it: `page.cookies().serialize(false)` gives a text with one line for each
  persistent cookie. `false` leaves the session cookies out: they end with the run.
- At the start, `page.set_cookies(CookieJar::deserialize(&text))`. A line that the function cannot read is ignored.
- There is no event for a change of the jar. Save after each `LoadFinished`, and before the host drops the page.
- The text has the values of the cookies: store it as a secret of the user.
- One jar belongs to one page. Two pages that must share cookies do not exist yet in the API.
- `CookieJar::clear` and `remove_session_cookies` are for a "forget" function of the host.

**`localStorage`.** The page keeps the items of `localStorage` and of `sessionStorage` in memory, for each origin.
The items of `sessionStorage` end with the page. The host saves the items of `localStorage`:

```rust
impl Page {
    pub fn storage(&self) -> &WebStorage;          // gloria::storage::WebStorage
    pub fn set_storage(&mut self, storage: WebStorage);
}
impl WebStorage {
    pub fn areas(&self) -> impl Iterator<Item = (&str, &[(String, String)])>;   // the origin, and its items
    pub fn set_items(&mut self, origin: &str, items: Vec<(String, String)>);
}
```

- After `PageEvent::StorageChanged`, write the areas to a file in a format of the host. The engine has no format.
- At the start, make a `WebStorage`, call `set_items` for each origin, and call `set_storage` before the first
  navigation.
- One origin can hold 5 MiB (`STORAGE_QUOTA`, in UTF-16 code units). A larger item gives the script a
  `QuotaExceededError`.

**IndexedDB.** The databases of `indexedDB` are in memory. A host that does nothing gives each page its own
databases, and they end with the page. `gloria::idb::Databases` is a handle: a clone is the same set of databases.

```rust
impl Page {
    pub fn databases(&self) -> &Databases;                 // gloria::idb::Databases
    pub fn set_databases(&mut self, databases: Databases); // before the first navigation
    pub fn has_database_events(&self) -> bool;
}
impl Databases {
    pub fn new() -> Databases;
    pub fn snapshot(&self, origin: &str) -> Vec<u8>;
    pub fn load(&self, origin: &str, bytes: &[u8]) -> Result<(), LoadError>;
    pub fn remove(&self, origin: &str);
    pub fn origins(&self) -> Vec<String>;
    pub fn usage(&self, origin: &str) -> usize;            // bytes
    pub fn set_quota(&self, bytes: usize);                 // one origin, default 64 MiB
    pub fn set_limit(&self, bytes: usize);                 // all origins, default 256 MiB
}
```

- To keep the databases across runs: after `PageEvent::DatabasesChanged { origin }`, write `snapshot(&origin)` to a
  file. At the start, make a `Databases`, call `load` for each origin, and call `set_databases`. A snapshot has all
  databases of the origin, so a host can wait some seconds before it writes.
- `load` gives an error and changes nothing if the bytes are damaged, if another version of the format made them, if
  they are larger than the limits, or if a page uses a database of the origin.
- The bytes are data of the user. They can have secrets, for example a `CryptoKey` that a script cannot export.
- To share the databases between pages: give each page a clone of one handle. An operation of one page can make an
  event for another page. After a `pump` of one page, call `pump` of each other page whose `has_database_events()`
  is true.
- `remove` is for a "delete the data of this site" function. The open connections get a `close` event.
- A limit above the memory of the device is not useful: the numbers are bytes in memory.

**Visibility and the end of a document.** `Page::set_visible(false)` tells the scripts that the host does not show
the page (`visibilitychange`). Before a navigation the page dispatches `beforeunload`. If a listener cancels it,
the page asks `Dialogs::confirm` whether to leave; without `Dialogs` the page leaves. The page asks only if the
user did an action in the document (a pointer or key event) and the sandbox of a frame permits dialogs. A page that the host drops
gets no `unload` event: call `set_visible(false)` first if the scripts must know.

<!-- minimal_host: cookies -->
```rust
    // The host saves this text. `false`: the session cookies are not in the text.
    let saved = page.cookies().serialize(false);
    println!("cookies to save: {} line(s)", saved.lines().count());
```

## 9. The console log, the step budget, memory, threads, errors

**The console log.** `Page::take_log() -> Vec<LogEntry>` gives the lines since the last call:
`LogEntry { level: LogLevel, text: String, pos: Option<gloria_js::SourcePos> }` with the levels `Debug`, `Log`,
`Info`, `Warn`, `Error`. The log has the output of `console`, the errors that no script caught (each one is also
a `PageEvent::ScriptError`, and its line in the log ends with `(url:line:column)`), and the errors of the page (a
script that did not load, a task that used more steps than the budget). `pos` is the position of the call of
`console` or of the error: `SourcePos { file, line, column }`. It is `None` for a line that does not come from a
script with a URL. `console.error(error)` writes the stack of the error, and `console.trace()` writes the active
calls. Take the log regularly: the page does not limit its length.

**The step budget.** `Page::set_step_budget(steps)` limits the interpreter steps of one task (one script, one
callback of a timer, one event). The default is `gloria::page::DEFAULT_STEP_BUDGET` (200 000 000). A task that
uses more stops, the log gets an `Error` line, and the page continues with the next task. 0 means no limit: then
a script with an endless loop blocks `pump` and `handle_event` for all time. There is no limit of wall time.
The work of a draw on a `canvas` counts as steps (about one step for 5 ns of work), so a task that only draws
stops at the budget also.

**The frame limit.** `Page::set_frame_limit(frames)` limits the number of frames (`iframe` elements with a
document) of a page. The default is 32, and the largest value is 256. Each frame has a realm of its own, and the page
makes it in the task that adds the element: 32 frames need 0.45 s on the machine of the measurement (14 ms for
each frame; a small device needs more). Measure the time on the device, and set the number that it permits. A frame above the limit is an empty box, and the
host gets `FrameBlocked`.

**Workers.** A page can make dedicated workers (`new Worker(url)`). The host does nothing for them: a worker
runs in `Page::pump` on the thread of the page, it sends its requests through the Network interface of the host,
and `Pump::next_timer` and `Pump::loading` include its timers and its requests. Each worker has an engine of its
own, and the page gives it the same engine setup. A worker needs about 6 ms to start and about 2.4 MB while it
lives (measured on the machine of the other measurements; a small device needs more time).
`Page::set_worker_limit(workers)` limits the number of workers of a page. The default is 8, and the largest value
is 64. With 0, the page starts no worker. A worker above the limit does not start: its `Worker` object gets an
`error` event, and the log gets an `Error` line. An error that no code of the worker and no
listener of its owner handles is a `PageEvent::ScriptError`; its `url` is the script of the worker.

**The memory of messages and of Blob objects.** A script controls more kinds of memory, and the page has a
limit for each of them, as it has for the canvases:

| | The default | The host sets | The host reads | Above the limit |
|---|---|---|---|---|
| The messages that wait: `postMessage` to a worker, to its owner, to a message port in another heap, and to a window of another origin; the bodies of the requests that the host did not send; the messages of a `WebSocket` that wait for its script or for the host, and the event of an `EventSource` that is not complete | 128 MiB | `Page::set_message_limit(bytes)` | `Page::message_memory()` | `postMessage` throws `QuotaExceededError`; a message for a window of another origin does not go, and the log gets a `Warn` line; a request fails as a network error; the connection of a `WebSocket` or an `EventSource` fails |
| The states of the session history (`history.pushState`, `history.replaceState`) of the page and of its frames. The history stays when the page navigates, so this budget is apart from the messages: the states of an earlier site do not take the memory of the next site | 32 MiB | `Page::set_history_limit(bytes)` | `Page::history_memory()` | The page removes the oldest entries of other documents of the frame that have a state; if the states of the current document do not fit, `pushState` throws `DataCloneError` |
| The Blob objects, the File objects, the `blob:` URLs, and the text of the files of the style sheets | 256 MiB | `Page::set_blob_limit(bytes)` | `Page::blob_memory()` | The script gets a `RangeError`. A style sheet does not load |
| The styles, the fragment trees, and the display lists of the documents | 256 MiB | `Page::set_layout_limit(bytes)` | `Page::layout_memory()` | The document shows nothing, and the host gets `PageEvent::OutOfMemory` ("The layout limit", below) |
| The bytes of the media files | 64 MiB | `Page::set_media_limit(bytes)` | `Page::media_memory()` | The file forgets the parts that it does not need now; without room for one part, the element gets an error |
| The images: the files, the decoded pixels, the drawings of SVG, and the frames of the videos | 256 MiB | `Page::set_image_limit(bytes)` | `Page::image_memory()` | The image does not show, and the host gets `PageEvent::ImageOutOfMemory` ("The image limit", below) |
| The databases of IndexedDB. The budget belongs to the `Databases` handle: pages that share the handle share the budget, and the databases stay when a page navigates | 64 MiB for one origin, 256 MiB for all | `Databases::set_quota(bytes)`, `Databases::set_limit(bytes)` | `Databases::usage(origin)` | The request of the script fails with `QuotaExceededError` |
| The states of the compression streams (`CompressionStream`, `DecompressionStream`) | 64 MiB | No setter | `Page::stream_memory()` | The constructor throws a `RangeError` |
| The heap of the documents | 512 MiB | `Page::set_heap_limit(bytes)` | `Page::heap_memory()` | A `RangeError`, or the task ends and the host gets `PageEvent::OutOfMemory` ("The heap limit", below) |

The frames whose origin is not the origin of the page, and their workers, get at most one half of each number
together. A limit that the host makes smaller frees nothing: the page keeps what it holds, and it takes no more.
`Page::memory_peaks()` gives the largest values of the two numbers since the host made the page.
For a small device: the largest numbers of the 40 saved pages of the acceptance run are 0.4 MiB of messages and
1.0 MiB of Blob objects, so small numbers break few pages. A page that makes a file for a download, or that sends an image to a worker,
needs the size of that data two times (the object and its copy). Start with 8 MiB for the messages and 16 MiB for
the Blob objects on a device with 256 MiB of memory, read `memory_peaks` with the pages that the device must
show, and make the numbers larger if a page needs more.

**A long task of a worker.** The tasks of a worker run in slices (its classic script, a timer, the event of a
request, and a `message` event): one call of `pump` runs at most one slice for each worker, and the next call
continues the task. While a task is not at its end,
`Pump::next_timer` is the current time, so a host that sleeps until `next_timer` calls `pump` again at once and
needs no other code. A host that calls `pump` in a loop until the page has no work reads
`Page::has_suspended_task()`. `Page::set_worker_budget(slice, task)` sets the steps of one slice (the default is
1 000 000: about 5 ms on the machine of the measurements; a small device needs more time) and the steps of one
whole task (the default is 10 000 000 000: about 45 s of work on that machine). A task that uses more than its
budget stops, the `Worker` object gets an `error` event, and the worker continues with its next task.
The page stays responsive while such a task runs, but the processor works for the whole task budget. On a device
that runs on a battery, use a smaller task budget: `set_worker_budget(1_000_000, 1_000_000_000)` stops a task
that does not end after about 4.5 s of work on the machine of the measurements. 0 means
no limit for each number; with a slice of 0, a task does not suspend. Select the slice from the time that one
call of `pump` can have on the device. The other tasks of a worker (a module script, a message of a
`MessagePort` from another heap) and a part of a task that cannot suspend (a callback of a native function) have
the step budget of the page.

**Memory.** Each document has its own engine with its own heap. A navigation drops the engine of the old
document with all its objects, timers, and listeners. The engine collects garbage on its own while scripts run.
`Page::gc()` collects now and returns the number of items that it freed; a host does not need it. There is no limit
for the size of a response. A decoded image has at most 64 * 1024 * 1024 pixels (256 MB); the
decoder of a WebP picture needs at most 1.5 bytes for each pixel more while it works.

**The heap limit.** A script controls how much memory the heap holds, so the heap has a limit.
`Page::set_heap_limit(bytes)` is the limit of the heap of the documents (the document of the page and its
frames together). The default is `gloria::page::DEFAULT_HEAP_LIMIT` (512 MiB). `Page::set_worker_heap_limit(bytes)`
is the limit of each worker; the default is `DEFAULT_WORKER_HEAP_LIMIT` (256 MiB). 0 means no limit. The limits
stay for the documents of later navigations. `Page::heap_memory()` gives the bytes now, the largest value
since the navigation, and the limits; read it to select the numbers for a device.

The frames whose origin is not the origin of the page hold at most one half of the heap limit together
(`HeapMemory::foreign_limit`; `foreign_bytes` and `foreign_peak` are their bytes). A frame that fills its half
gets the RangeError, or its task ends and the host gets `PageEvent::OutOfMemory` with the URL of the frame;
the document of the page keeps its memory and runs its tasks. After such an end the frames can hold one eighth
of the limit more, and above that the page starts no task of such a frame: the frame runs again when the page
removes memory of the frames (it removes a frame or navigates it). The realm of each frame needs 5 MiB, so a
heap limit below 32 MiB leaves little for a frame of another origin.

- An ArrayBuffer, a typed array, or a string that does not fit throws a RangeError in the script.
- Each other allocation that does not fit ends the task. The script cannot catch this end. The host gets
  `PageEvent::OutOfMemory`, and the log gets an `Error` line. For a task of a worker, the `Worker` object of the
  owner gets an `error` event.
- The largest pages of the acceptance run need 333 MiB of heap, and a login page needs 5 MiB to 100 MiB. With a
  small limit, a large page of the web ends its tasks: select the limit for the pages that the device must show.

**The layout limit.** A script controls how many elements a document has, and each element needs more memory
for its style and its layout than it needs in the heap. So the styles, the fragment trees, and the display
lists of the documents of a page have a limit of their own. `Page::set_layout_limit(bytes)` sets it; the
default is `gloria::budget::DEFAULT_LAYOUT_BYTES` (256 MiB). `Page::layout_memory()` gives the bytes now and
the largest value. The frames whose origin is not the origin of the page get at most one half together.

- A document above the limit shows nothing: its display list is empty, and its nodes have no box. The host gets
  `PageEvent::OutOfMemory` with the URL of the document one time, and the log gets an `Error` line. The scripts
  of the document continue.
- The page tries again after the next change of the document, of a style sheet, or of the viewport. A document
  that became small shows again. The page tries again in the next `pump` too when the document has more room
  than at its refusal: after a call of `set_layout_limit` with a larger number, or after another document of the
  page gave memory back.
- A frame above its part shows nothing, and the documents around it keep their layout.
- The count is an estimate from the sizes of the types. The text that the `TextHost` shaped is the memory of
  the host: the page does not count it.
- The largest page of the acceptance run needs 107 MiB, the next needs 20 MiB, and a login page needs 0.1 MiB to
  6 MiB.

**The image limit.** `Page::set_image_limit(bytes)` sets the largest number of bytes that the images of a page hold; the default is
`gloria::budget::DEFAULT_IMAGE_BYTES` (256 MiB). `Page::image_memory()` gives the bytes now and the largest value. The frames
whose origin is not the origin of the page get at most one half together.

- The page keeps the files, and it decodes the pictures that show. Above one half of the limit it frees the pixels that
  do not show. So a long page with many pictures needs the memory of its files and of one view.
- A decoder needs the memory of the full picture while it works: 4 to 8 bytes for each pixel of the file. A photo with 12 Mi pixels needs
  about 100 MB. An image that needs more than the limit does not show.
- The largest pages of the acceptance run need 162 MiB and 98 MiB, and 41 of 48 pages need less than 20 MiB.
- The forms that the host keeps are the memory of the host.

Advice for a small device:

1. Set the heap limit and the worker heap limit to numbers that fit the memory of the device. The memory of
   all workers is the worker limit (`set_worker_limit`) times the worker heap limit.
2. Set the canvas limit (`set_canvas_limit`), the layout limit (`set_layout_limit`), and the image limit
   (`set_image_limit`): the bitmaps of the canvases, the layout of the documents, and the images are not in the heap.
3. Keep a limit of the operating system for the process (a memory cgroup, `RLIMIT_AS`, or the limit of the
   system for an application). The limits of the page do not cover all memory of a page: the
   bodies of responses, and the text that the host shaped are outside them, and the system allocator keeps
   free blocks. Measured on macOS with a heap limit of 256 MiB and a layout limit of 256 MiB: scripts that
   fill the heap with small objects ended at a resident size of 0.26 GiB to 0.70 GiB, and scripts that add
   elements to the document without end ended at 0.47 GiB to 0.75 GiB (`docs/browser-design.md`, section 9,
   "The heap limit" and "The layout limit").
4. Handle `OutOfMemory`: show an error view, or navigate away.

**The stack.** Input that nests deep does not overflow the stack of the thread. Each recursive function of the
engine and of the page compares the address of the stack with a limit (`gloria::guard`, which is
`gloria_js::guard`), and it stops before the end of the stack. The guard must know how much stack the thread has:

- `Page::set_stack_budget(bytes)` states that `bytes` of stack are free below the caller. Call it on the thread
  of the page, from a function near the start of the thread, before the first document. `Engine::set_stack_budget`
  and `gloria::guard::set_stack_budget` are the same statement: it belongs to the thread, not to one page.
- Without the call, the budget is `guard::DEFAULT_STACK_BUDGET` (512 KB) below the first check. That is correct
  only for a thread with a stack of 1 MB or more. **A host with a smaller stack must make the call.**
- The guard keeps `guard::STACK_RESERVE` (48 KB) of the budget free for the code between two checks.
- A function of the host that the page calls (text, network, clock) runs inside the reserve when a script is at
  the limit. Keep the stack of these functions below 16 KB, or state a budget that is smaller than the stack.

What the page does at the limit:

| Input | Result |
|---|---|
| Script source that nests too deep | `SyntaxError: nesting too deep` or `expression too long` |
| A script that calls too deep (also through getters, callbacks, `eval`, bound functions, proxies) | `RangeError: Maximum call stack size exceeded` |
| `JSON`, `structuredClone`, `flat`, `join` on a value that nests too deep | `RangeError` |
| HTML with more than 512 open elements | The parser makes a deeper element a child of the element at the limit |
| A tree that a script builds deeper than the stack permits | The DOM operations work; the subtree below the limit has no style and no box |
| A CSS value or a selector with more than 32 levels of brackets | The declaration or the rule is not valid |

The depth that the stack permits grows with the stack. Measured in a release build for AArch64:

| Stack of the thread | 128 KB | 256 KB | 1 MB | 8 MB |
|---|---|---|---|---|
| Nested parentheses in a script | 18 | 57 | 289 | 1994 |
| Nested function expressions in a script | 5 | 16 | 85 | 498 |
| Nested calls through a native function (`[1].map(f)`) | 59 | 91 | 91 | 91 |
| Nested block elements that get a box | 75 | 222 | 1099 | 9291 |
| Nested column flex containers that get a box | 33 | 96 | 475 | 4003 |
| Nested grid containers that get a box | 27 | 76 | 372 | 3136 |

A page of the web has 30 or more nested elements, and its scripts nest functions. Give the thread of the page a
stack of 1 MB or more. A debug build needs approximately eight times as much stack for the same depth; its
default budget is 1.5 MB (for a thread of 2 MB), and its reserve is 192 KB.

**Threads.** `Page` is not `Send` and not `Sync`: it holds `Rc` values and the boxes of the host interfaces.
Make the page on the thread that uses it, and call all its functions from that thread. A host with a network
thread or a render thread sends data over channels: `Network::poll` reads a channel with `try_recv`, and the
painter gets a clone of the `DisplayList` (it is plain data, and it is `Send`).
Two pages on two threads do not share state.

**Errors.** No function of `Page` returns an error, and the page does not panic for bad input of a document or
of the network. A problem arrives as data:

| Problem | Where it arrives |
|---|---|
| A document request fails | `PageEvent::LoadFailed`, and an error page |
| An HTTP error status without a body | An error page; `NavigationCommitted` has the status |
| A sub-resource fails | A `script` element gets an `error` event; an image shows its `alt` text; a style sheet is not applied |
| A script throws | `LogEntry` with `LogLevel::Error`, and the `error` event of the window |
| A script uses too many steps | `LogEntry` with `LogLevel::Error` |
| A script needs more memory than the heap limit | A RangeError in the script, or `PageEvent::OutOfMemory` and a `LogEntry` with `LogLevel::Error` ("The heap limit", above) |
| The styles and the layout of a document need more memory than the layout limit | The document shows nothing; `PageEvent::OutOfMemory` and a `LogEntry` with `LogLevel::Error` ("The layout limit", above) |
| Input that nests deeper than the stack permits | A JavaScript error, or a part of the page that is not rendered ("The stack", above) |
| A feature that is not implemented | The script gets a JavaScript error, or the declaration of CSS is ignored (browser-design.md, section 12) |

A debug build of a host needs one setting, so that the page does not panic. Cargo reads the profiles only from the
workspace of the host, so put it into that `Cargo.toml`. Without it, a check in the crate `selectors` can panic for a
page with very large style sheets:

```toml
[profile.dev.package.selectors]
debug-assertions = false
```

`Page::eval(source) -> Result<String, String>` runs a script of the host in the document, for tests and tools.

## 10. The example program

`crates/gloria-ref/examples/minimal_host.rs` has all blocks of this guide in one program. Its `main` after the
set-up: it navigates, touches the email field, types, moves the focus with Tab, types the access code, and
submits with Enter. Then it prints the URL, the requests that the network saw, and the display list.

The output ends with:

```text
url: http://portal.test/welcome
title: Connected
request: GET http://portal.test/login (0 bytes)
request: POST http://portal.test/login (35 bytes)
request: GET http://portal.test/welcome (0 bytes)
cookies to save: 2 line(s)
display list:
  background Color { r: 255, g: 255, b: 255, a: 255 }
  text (8, 28.8) 16px "You are connected."
```

## 11. Stable and expected to change

Nothing is stable before the first host uses it. "Expected to stay" means that a change needs a reason from a host.

| Part | State |
|---|---|
| `TextHost` (`font`, `metrics`, `measure`) | Expected to stay. |
| `TextHost::font_with`, `font_abilities`, `FontSettings`, `FontAbilities`, `FontSynthesis` | New. `FontSettings` can get fields. |
| `TextHost::shape`, `Glyph` | Expected to change: not used now. A glyph run item can replace it. |
| `TextHost::font_formats`, `add_font`, `remove_font`, `FontQuery::web_fonts` | New. `WebFontFace` can get fields when `@font-face` gets descriptors. |
| `TextHost::outline`, `OutlineCommand` | New. It can get the web fonts of the page. |
| `Network`, `Request`, `NetworkEvent` | Expected to stay. `ResourceKind` can get variants. A body that streams can come. |
| `Network::open_stream`, `write_stream`, `StreamTarget` | New. An event that says that a stream can take bytes can come. |
| `HttpCache`, `CacheRecord`, `Page::set_http_cache` | New. `CacheRecord` can get fields when the cache learns more rules. |
| Redirects and cookies in the page | Expected to stay. |
| `Clock` | Expected to stay. |
| `Entropy` | Expected to stay. |
| `Clipboard`, `Dialogs` | Expected to stay. `Dialogs` can get an asynchronous form. |
| `Clipboard::allow_script_read` | New. It can get an asynchronous form. |
| `set_engine_setup`, `gloria_js::LocaleData`, `TimeZoneData`, `Clock` | Expected to change: the data traits follow the engine. |
| `DisplayItem`, `DisplayList` | The variants stay. New variants will come (glyph runs). `#[non_exhaustive]`. |
| Coordinates of the display list in the viewport | Expected to change if scroll layers come (browser-design.md, section 13). |
| `Page::new`, `navigate`, `load_html`, `pump`, `Pump`, `handle_event`, `display_list`, `image` | Expected to stay. `Pump` can get fields. |
| `take_dirty` | Expected to change: it will give a smaller region. |
| `InputEvent`, `Key`, `Modifiers` | Expected to stay. New variants can come. |
| `InputEvent::Touch`, `TouchPhase`, `set_touch_points`, `touch_scrolls` | New. `Touch` can get the size and the pressure of the finger. |
| `drag_over`, `drag_leave`, `drop_content`, `DragContent`, `DropEffect` | New. An event for a drag that leaves the page can come. |
| `set_picked_files`, `cancel_picker`, `PickedFile`, `PickerKind::Files` | New. A form that gives the bytes of a file in parts can come. |
| `Download`, `FileData`, `set_download_limit` | New. `Download` can get fields. |
| `set_fullscreen_supported`, `set_fullscreen`, `is_fullscreen` | New. |
| `begin_print`, `end_print` | New. A form with the size of the paper can come. |
| `page_info`, `request_icon`, `take_icon`, `PageInfo`, `PageIcon`, `IconKind` | New. The structures can get fields. |
| `find`, `find_next`, `find_result`, `end_find`, `FindOptions`, `FindResult` | New. The two structures can get fields. |
| `shown_html`, `ShownHtml` | New. The result can get more elements and attributes. |
| `TextInputState`, `TextInputKind`, `EnterKeyHint` | Expected to stay. Fields can come. |
| `PageEvent` | The variants stay. New variants will come. `#[non_exhaustive]`. |
| `CookieJar::serialize` format | Expected to stay. A new version of the format will have a new header line. |
| `gloria::idb::Databases`, `LoadError`, `Page::databases`, `set_databases`, `has_database_events` | New. A later version reads the bytes of `snapshot` of this version. |
| `NavSettings` | Fields will come. |
| `take_log`, `LogEntry`, `set_step_budget`, `set_frame_limit`, `set_worker_limit`, `set_canvas_limit`, `set_message_limit`, `set_blob_limit`, `set_history_limit`, `history_memory`, `set_layout_limit`, `layout_memory`, `set_image_limit`, `image_memory`, `set_media_host`, `set_media_limit`, `media_memory`, `memory_peaks`, `eval`, `gc` | Expected to change. |
| `Page::dom()`, `DomTree`, `NodeId`, `hit_test`, `dump_layout` | For tools and tests. A host does not need them. Expected to change. `DomTree::descendants` does not go into a shadow tree (`composed_descendants` does), and `hit_test` can give a node of a shadow tree. |
| The default action functions (`activate`, `submit_form`, `follow_link`, `default_key_action`) | A host calls `handle_event`, not these functions. |
| The modules `css`, `style`, `layout`, `net`, `forms`, `js` | Internal. They are public for tests and tools. |

## 12. What the example found

The work on the example program changed the API:

- `InputEvent::PointerCancel` is new. Without it a touch host could not end a press without a click.
- `Page::set_viewport` now keeps the text control with the focus in view. Without it the on-screen keyboard
  covered the control that the user edits.
