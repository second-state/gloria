//! Patterns as paints, and the `image` element.

use super::raster::{add_polygon, Layer, Paint, Texture};
use super::render::{fit, Renderer, State, Viewport, MAX_HREF, MAX_REFERENCES};
use super::style::{parse_len, parse_transform, Len};
use super::{parse_view_box, Node, Picture, Tf};

/// The largest width and height of the tile of a pattern in pixels. A larger tile is drawn with fewer pixels.
const MAX_TILE_SIDE: f32 = 2048.0;
/// The largest number of documents of SVG files around a document.
const MAX_FILES: usize = 4;

impl<'a> Renderer<'a> {
    /// Opens a reference. `false`: the reference is open already, or too many references are open.
    pub(super) fn enter(&mut self, id: u32) -> bool {
        if crate::guard::stack_low() || self.open.contains(&id) || self.open.len() >= MAX_REFERENCES {
            return false;
        }
        self.open.push(id);
        true
    }

    /// The paint of a `pattern` element: its content goes to a buffer that has the size of one tile. An attribute
    /// that the element does not have comes from the element that its `href` names.
    pub(super) fn pattern(&mut self, server: u32, st: &State, bounds: [f32; 4], tf: &Tf, vp: Viewport) -> Option<Paint> {
        let doc = self.doc;
        let nodes = &doc.tree.nodes;
        let mut chain = vec![server];
        while chain.len() < MAX_HREF {
            let next = nodes[*chain.last()? as usize].href().and_then(|h| doc.ids.get(h));
            match next {
                Some(&next) if !chain.contains(&next) && &*nodes[next as usize].name == "pattern" => chain.push(next),
                _ => break,
            }
        }
        let attr = |name: &str| chain.iter().find_map(|&c| nodes[c as usize].attr(name));
        let &content = chain.iter().find(|&&c| !nodes[c as usize].children.is_empty())?;
        let boxed = attr("patternUnits").map(str::trim_ascii) != Some("userSpaceOnUse");
        let [bx, by, bw, bh] = bounds;
        let content_boxed = attr("patternContentUnits").map(str::trim_ascii) == Some("objectBoundingBox") && attr("viewBox").is_none();
        if (boxed || content_boxed) && !(bw > 0.0 && bh > 0.0) {
            return None;
        }
        let length = |name: &str, size: f32, viewport: f32| match attr(name).and_then(parse_len) {
            None => 0.0,
            Some(Len::Px(v)) if boxed => v * size,
            Some(l) => l.resolve(if boxed { size } else { viewport }, st.font_size),
        };
        let origin = if boxed { (bx, by) } else { (0.0, 0.0) };
        let (x, y) = (origin.0 + length("x", bw, vp.w), origin.1 + length("y", bh, vp.h));
        let (w, h) = (length("width", bw, vp.w), length("height", bh, vp.h));
        if !(w > 0.0 && h > 0.0) {
            return None;
        }
        let to_pixels = attr("patternTransform").map_or(*tf, |t| tf.then(&parse_transform(t)));
        let side = |length: f32, a: f32, b: f32| ((length * a.hypot(b) - 0.01).ceil()).clamp(1.0, MAX_TILE_SIDE);
        let (tw, th) = (side(w, to_pixels.a, to_pixels.b), side(h, to_pixels.c, to_pixels.d));
        // The origin of the content is the corner of the tile, as in the other browsers.
        let tile = Tf::scale(tw / w, th / h);
        let (inner, size) = match attr("viewBox").and_then(parse_view_box) {
            Some(v) => fit(Some(v), attr("preserveAspectRatio"), [0.0, 0.0, w, h]),
            None if content_boxed => (Tf::scale(bw, bh), vp),
            None => (Tf::IDENTITY, vp),
        };
        if !self.enter(server) {
            return None;
        }
        // The tile has its own layers. The layers of the drawing wait, and they count in the limit.
        let px = self.off_screen(tw as usize, th as usize, |r| {
            let st = r.inherited(content);
            for &child in &nodes[content as usize].children {
                r.node(child, tile.then(&inner), &st, size, None, false);
            }
        });
        self.open.pop();
        let to_pixels = to_pixels.then(&Tf::translate(x, y)).then(&Tf::scale(w / tw, h / th));
        Some(Paint::Texture(Box::new(Texture::new(px?.px, tw as usize, th as usize, to_pixels, true)?)))
    }

    /// Runs `draw` with a buffer of another size in the place of the layers. `None`: the layers need too much memory.
    pub(super) fn off_screen(&mut self, w: usize, h: usize, draw: impl FnOnce(&mut Self)) -> Option<Layer> {
        let first = self.new_layer(w, h)?;
        let layers = std::mem::replace(&mut self.layers, vec![first]);
        let size = std::mem::replace(&mut self.size, (w, h));
        draw(self);
        let out = std::mem::replace(&mut self.layers, layers).into_iter().next();
        self.size = size;
        self.held -= w * h;
        out
    }

    /// The rectangle of an `image` element: x, y, width, and height, with the natural size of the picture for
    /// a side that the element does not give. `None`: the document has no picture for the element.
    pub(super) fn image_box(&self, n: &Node, st: &State, vp: Viewport) -> Option<([f32; 4], &Picture)> {
        let picture = self.doc.pictures.get(n.source()?)?;
        let (nw, nh) = picture.size();
        let side = |name: &str, base: f32| self.len(n, name, base, st).filter(|v| *v >= 0.0);
        let (w, h) = match (side("width", vp.w), side("height", vp.h)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, if nw > 0.0 { w * nh / nw } else { 0.0 }),
            (None, Some(h)) => (if nh > 0.0 { h * nw / nh } else { 0.0 }, h),
            (None, None) => (nw, nh),
        };
        Some(([self.len(n, "x", vp.w, st).unwrap_or(0.0), self.len(n, "y", vp.h, st).unwrap_or(0.0), w, h], picture))
    }

    /// Draws an `image` element. The pictures of the document are decoded: nothing loads here.
    pub(super) fn image(&mut self, id: u32, tf: Tf, st: &State, vp: Viewport) {
        let doc = self.doc;
        let n = &doc.tree.nodes[id as usize];
        let Some((area, _)) = self.image_box(n, st, vp).filter(|_| st.visible) else { return };
        if let Some(picture) = n.source().and_then(|s| doc.pictures.get(s)) {
            self.picture(picture, tf, area, n.attr("preserveAspectRatio"));
        }
    }

    /// Draws a picture into a rectangle of the coordinates of `tf`.
    pub(super) fn picture(&mut self, picture: &'a Picture, tf: Tf, [x, y, w, h]: [f32; 4], aspect: Option<&str>) {
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        let (nw, nh) = picture.size();
        if let Picture::Drawing(file) = picture {
            // An SVG file without a size fills the rectangle: its own `viewBox` gives the place.
            let (place, size) = match file.intrinsic() {
                (Some(_), Some(_), _) => fit(Some([0.0, 0.0, nw, nh]), aspect, [x, y, w, h]),
                _ => (Tf::translate(x, y), Viewport { w, h }),
            };
            if self.files >= MAX_FILES || crate::guard::stack_low() {
                return;
            }
            // The other document has its own ids. The counters go on, so many files are not more work than one.
            let (around, base) = (std::mem::replace(&mut self.doc, file), self.base.clone());
            let open = std::mem::take(&mut self.open);
            let outer = std::mem::replace(&mut self.outer, size);
            self.base = State::initial(file);
            self.files += 1;
            let st = self.base.clone();
            self.clipped(tf, [x, y, w, h], |r| r.node(0, tf.then(&place), &st, size, None, true));
            self.files -= 1;
            (self.doc, self.base, self.open, self.outer) = (around, base, open, outer);
            return;
        }
        let Some((px, pw, ph)) = picture.pixels(self.images) else { return };
        // The buffer that the paint reads: the work of the copy counts.
        self.work = self.work.saturating_sub((pw * ph) as u64 / 2);
        if self.work == 0 {
            return;
        }
        let (place, _) = fit(Some([0.0, 0.0, pw as f32, ph as f32]), aspect, [x, y, w, h]);
        let Some(texture) = Texture::new(premultiplied(px), pw, ph, tf.then(&place), false) else { return };
        // The part of the picture that is in the rectangle of the element.
        let ((x0, y0), (x1, y1)) = (place.apply(0.0, 0.0), place.apply(pw as f32, ph as f32));
        let (x0, y0, x1, y1) = (x0.max(x), y0.max(y), x1.min(x + w), y1.min(y + h));
        let mut edges = Vec::new();
        add_polygon(&mut edges, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], &tf);
        if let Some(layer) = self.layers.last_mut() {
            layer.fill(&mut edges, false, &Paint::Texture(Box::new(texture)), 1.0, &mut self.work);
        }
    }

    /// True if the conditions of an element permit it to show (SVG 2, section 5.8). The engine has no extension.
    pub(super) fn permitted(&self, n: &Node) -> bool {
        if n.attrs.is_empty() {
            return true;
        }
        let same = |a: &str, b: &str| {
            let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
            long.get(..short.len()).is_some_and(|p| p.eq_ignore_ascii_case(short)) && matches!(long.as_bytes().get(short.len()), None | Some(b'-'))
        };
        let words = |list: &str| list.split(',').map(|w| w.split(';').next().unwrap_or("").trim_ascii().to_string()).collect::<Vec<_>>();
        n.attr("requiredExtensions").is_none()
            && n.attr("systemLanguage").is_none_or(|tags| {
                let mine = words(self.languages);
                words(tags).iter().any(|t| !t.is_empty() && mine.iter().any(|m| same(m, t)))
            })
    }
}

/// A copy of RGBA pixels with premultiplied alpha.
pub(super) fn premultiplied(px: &[u8]) -> Vec<u8> {
    let mut own = px.to_vec();
    for p in own.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 255) {
        let a = p[3] as u32;
        *p = [((p[0] as u32 * a + 127) / 255) as u8, ((p[1] as u32 * a + 127) / 255) as u8, ((p[2] as u32 * a + 127) / 255) as u8, p[3]];
    }
    own
}
