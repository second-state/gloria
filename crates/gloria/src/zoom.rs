//! The property `zoom` (CSS Viewport 1, section 5). The cascade computes a style without the zoom, and then it
//! multiplies each length of the style by the zoom of the element and of the elements around it. Thus the layout and
//! the paint read lengths that have the zoom. `getComputedStyle` divides the lengths again.

use crate::css::grid::{Breadth, TrackEntry, TrackSize};
use crate::css::properties::Sv;
use crate::css::values::{Ctx, LP};
use crate::geom::Edges;
use crate::layout::boxes::ElementBox;
use crate::style::*;
use std::rc::Rc;

/// The limits of the zoom that an element uses: the product of many factors stays a finite number.
const LIMITS: (f32, f32) = (1e-4, 1e4);

/// The value of `zoom`. Zero is 1, as in Chrome.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom(pub f32);

impl FromSv for Zoom {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Zoom> {
        let factor = match sv {
            Sv::Num(n) => *n,
            Sv::Len(l) => l.to_lp(ctx).percent,
            Sv::Kw(_) => 1.0,
            _ => return None,
        };
        Some(Zoom(if factor == 0.0 { 1.0 } else { factor }))
    }
}

impl Zoom {
    /// The zoom that an element uses, from the one of its parent.
    pub(crate) fn used(self, parent: f32) -> f32 {
        if self.0 == 1.0 { parent } else { (self.0 * parent).clamp(LIMITS.0, LIMITS.1) }
    }
}

/// A value with lengths that a factor changes. A percentage stays.
pub(crate) trait Scale {
    fn scale(&mut self, f: f32);
    /// The bytes that the lengths of the value own (`LP::bytes`). A value with `LP` must have this function.
    fn bytes(&self) -> usize {
        0
    }
}

fn sum<'a, T: Scale + 'a>(values: impl IntoIterator<Item = &'a T>) -> usize {
    values.into_iter().map(Scale::bytes).sum()
}

impl Scale for f32 {
    fn scale(&mut self, f: f32) {
        *self *= f;
    }
}

impl Scale for LP {
    fn scale(&mut self, f: f32) {
        *self = self.scaled(f);
    }
    fn bytes(&self) -> usize {
        LP::bytes(self)
    }
}

impl<T: Scale> Scale for Option<T> {
    fn scale(&mut self, f: f32) {
        self.iter_mut().for_each(|v| v.scale(f));
    }
    fn bytes(&self) -> usize {
        sum(self)
    }
}

impl<T: Scale, const N: usize> Scale for [T; N] {
    fn scale(&mut self, f: f32) {
        self.iter_mut().for_each(|v| v.scale(f));
    }
    fn bytes(&self) -> usize {
        sum(self)
    }
}

/// A list that is empty stays shared.
impl<T: Scale + Clone> Scale for Rc<[T]> {
    fn scale(&mut self, f: f32) {
        if !self.is_empty() {
            Rc::make_mut(self).iter_mut().for_each(|v| v.scale(f));
        }
    }
    fn bytes(&self) -> usize {
        part(self, sum(self.iter()))
    }
}

impl<T: Scale + Clone> Scale for Layers<T> {
    fn scale(&mut self, f: f32) {
        self.0.scale(f);
    }
    fn bytes(&self) -> usize {
        self.0.bytes()
    }
}

impl Scale for Size {
    fn scale(&mut self, f: f32) {
        match self {
            Size::Lp(l) | Size::FitContentFn(l) => l.scale(f),
            Size::Calc(c) => c.add.scale(f),
            Size::Auto | Size::MinContent | Size::MaxContent | Size::FitContent | Size::Stretch => {}
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Size::Lp(l) | Size::FitContentFn(l) => l.bytes(),
            Size::Calc(c) => c.add.bytes(),
            Size::Auto | Size::MinContent | Size::MaxContent | Size::FitContent | Size::Stretch => 0,
        }
    }
}

impl Scale for LineHeight {
    fn scale(&mut self, f: f32) {
        if let LineHeight::Px(v) = self {
            v.scale(f);
        }
    }
}

impl Scale for TabSize {
    fn scale(&mut self, f: f32) {
        if let TabSize::Px(v) = self {
            v.scale(f);
        }
    }
}

impl Scale for TextIndent {
    fn scale(&mut self, f: f32) {
        self.length.scale(f);
    }
    fn bytes(&self) -> usize {
        self.length.bytes()
    }
}

impl Scale for DecorInset {
    fn scale(&mut self, f: f32) {
        if let DecorInset::Sides(a, b) = self {
            a.scale(f);
            b.scale(f);
        }
    }

    fn bytes(&self) -> usize {
        if let DecorInset::Sides(a, b) = self { a.bytes() + b.bytes() } else { 0 }
    }
}

impl Scale for DecorThickness {
    fn scale(&mut self, f: f32) {
        if let DecorThickness::Lp(v) = self {
            v.scale(f);
        }
    }
    fn bytes(&self) -> usize {
        if let DecorThickness::Lp(v) = self { v.bytes() } else { 0 }
    }
}

impl Scale for VerticalAlign {
    fn scale(&mut self, f: f32) {
        if let VerticalAlign::Length(v) = self {
            v.scale(f);
        }
    }
    fn bytes(&self) -> usize {
        if let VerticalAlign::Length(v) = self { v.bytes() } else { 0 }
    }
}

impl Scale for BgSize {
    fn scale(&mut self, f: f32) {
        if let BgSize::Explicit(w, h) = self {
            w.scale(f);
            h.scale(f);
        }
    }
    fn bytes(&self) -> usize {
        if let BgSize::Explicit(w, h) = self { w.bytes() + h.bytes() } else { 0 }
    }
}

impl Scale for BorderImageEdge {
    fn scale(&mut self, f: f32) {
        if let BorderImageEdge::Lp(v) = self {
            v.scale(f);
        }
    }
    fn bytes(&self) -> usize {
        if let BorderImageEdge::Lp(v) = self { v.bytes() } else { 0 }
    }
}

impl Scale for Shadow {
    fn scale(&mut self, f: f32) {
        for v in [&mut self.x, &mut self.y, &mut self.blur, &mut self.spread] {
            v.scale(f);
        }
    }
}

impl Scale for FilterFn<f32> {
    fn scale(&mut self, f: f32) {
        match self {
            FilterFn::Blur(r) => r.scale(f),
            FilterFn::DropShadow(x, y, blur, _) => [x, y, blur].into_iter().for_each(|v| v.scale(f)),
            _ => {}
        }
    }
}

impl Scale for TransformOp<LP> {
    fn scale(&mut self, f: f32) {
        match self {
            TransformOp::Translate(x, y) => [x, y].into_iter().for_each(|v| v.scale(f)),
            TransformOp::Translate3(x, y, z) => [x, y, z].into_iter().for_each(|v| v.scale(f)),
            TransformOp::Matrix(m) => m[4..].iter_mut().for_each(|v| v.scale(f)),
            TransformOp::Matrix3(m) => {
                m[12..15].iter_mut().for_each(|v| v.scale(f));
                // The perspective: one divided by a length.
                [3, 7, 11].into_iter().for_each(|i| m[i] /= f);
            }
            TransformOp::Perspective(d) => d.scale(f),
            TransformOp::Scale(..) | TransformOp::Rotate(_) | TransformOp::Skew(..) | TransformOp::Scale3(_) | TransformOp::Rotate3(..) => {}
        }
    }
    fn bytes(&self) -> usize {
        match self {
            TransformOp::Translate(x, y) => x.bytes() + y.bytes(),
            TransformOp::Translate3(x, y, z) => x.bytes() + y.bytes() + z.bytes(),
            TransformOp::Perspective(d) => d.bytes(),
            _ => 0,
        }
    }
}

impl Scale for Breadth<LP> {
    fn scale(&mut self, f: f32) {
        if let Breadth::Len(v) | Breadth::FitContent(v) = self {
            v.scale(f);
        }
    }
    fn bytes(&self) -> usize {
        if let Breadth::Len(v) | Breadth::FitContent(v) = self { v.bytes() } else { 0 }
    }
}

impl Scale for TrackSize<LP> {
    fn scale(&mut self, f: f32) {
        self.min.scale(f);
        self.max.scale(f);
    }
    fn bytes(&self) -> usize {
        self.min.bytes() + self.max.bytes()
    }
}

impl Scale for TrackEntry<LP> {
    fn scale(&mut self, f: f32) {
        match self {
            TrackEntry::Track(t) => t.scale(f),
            // The entries of a repetition are names and tracks: they have no repetition in them.
            TrackEntry::Repeat { entries, .. } => entries.iter_mut().for_each(|e| if let TrackEntry::Track(t) = e { t.scale(f) }),
            TrackEntry::Names(_) | TrackEntry::Subgrid | TrackEntry::NameRepeat(_) => {}
        }
    }
    fn bytes(&self) -> usize {
        match self {
            TrackEntry::Track(t) => t.bytes(),
            TrackEntry::Repeat { entries, .. } => entries.iter().map(|e| if let TrackEntry::Track(t) = e { t.bytes() } else { 0 }).sum(),
            TrackEntry::Names(_) | TrackEntry::Subgrid | TrackEntry::NameRepeat(_) => 0,
        }
    }
}

impl Scale for Rc<Vec<TrackEntry<LP>>> {
    fn scale(&mut self, f: f32) {
        if !self.is_empty() {
            Rc::make_mut(self).iter_mut().for_each(|e| e.scale(f));
        }
    }
    fn bytes(&self) -> usize {
        part(self, sum(self.iter()))
    }
}

impl Scale for Rc<crate::shape::Shape<LP>> {
    fn scale(&mut self, f: f32) {
        let form = self.form.map(&mut |l: &LP| {
            let mut l = l.clone();
            l.scale(f);
            Some(l)
        });
        if let Some(form) = form {
            *self = Rc::new(crate::shape::Shape { form, area: self.area });
        }
    }
    fn bytes(&self) -> usize {
        let mut bytes = 0;
        self.form.map(&mut |l: &LP| {
            bytes += l.bytes();
            Some(())
        });
        part(self, bytes)
    }
}

impl Scale for IntrinsicSize {
    fn scale(&mut self, f: f32) {
        self.length.scale(f);
    }
}

impl Scale for ClipMargin {
    fn scale(&mut self, f: f32) {
        self.distance.scale(f);
    }
}

impl Scale for Edges {
    fn scale(&mut self, f: f32) {
        [&mut self.top, &mut self.right, &mut self.bottom, &mut self.left].into_iter().for_each(|v| v.scale(f));
    }
}

impl Scale for ElementBox {
    fn scale(&mut self, f: f32) {
        let r = &mut self.rect;
        [&mut r.x, &mut r.y, &mut r.width, &mut r.height].into_iter().for_each(|v| v.scale(f));
        [&mut self.border, &mut self.padding, &mut self.margin, &mut self.inset].into_iter().for_each(|e| e.scale(f));
    }
}

macro_rules! scale {
    ($style:expr, $f:expr; $($field:ident)*) => { $($style.$field.scale($f);)* };
}

macro_rules! bytes {
    ($style:expr, $sum:expr; $($field:ident)*) => { $($sum += $style.$field.bytes();)* };
}

// The properties with lengths: the fields of `ComputedStyle`, of `RareStyle`, and of `RarerStyle`. `$then` is one of the
// two macros above.
macro_rules! lengths {
    ($then:ident, $style:expr, $with:expr) => {
        $then!($style, $with;
            top right bottom left width height min_width min_height max_width max_height
            margin_top margin_right margin_bottom margin_left padding_top padding_right padding_bottom padding_left
            border_top_width border_right_width border_bottom_width border_left_width
            vertical_align text_shadow font_size line_height letter_spacing word_spacing border_spacing
        );
    };
}

macro_rules! rare_lengths {
    ($then:ident, $style:expr, $with:expr) => {
        $then!($style, $with;
            border_top_left_radius border_top_right_radius border_bottom_right_radius border_bottom_left_radius
            background_position_x background_position_y background_size flex_basis row_gap column_gap outline_width outline_offset box_shadow
            filter backdrop_filter transform transform_origin translate rotate scale
        );
    };
}

macro_rules! rarer_lengths {
    ($then:ident, $style:expr, $with:expr) => {
        $then!($style, $with;
            object_position border_image_width border_image_outset mask_position_x mask_position_y mask_size column_width column_height
            grid_template_columns grid_template_rows grid_auto_columns grid_auto_rows clip_path shape_outside object_view_box shape_margin clip
            perspective perspective_origin scroll_padding_top scroll_padding_right scroll_padding_bottom scroll_padding_left
            scroll_margin_top scroll_margin_right scroll_margin_bottom scroll_margin_left
            contain_intrinsic_width contain_intrinsic_height overflow_clip_margin text_decoration_thickness text_decoration_inset
        );
    };
}

impl RareStyle {
    /// The bytes that the lengths of the group own, without the group `rarer`.
    pub(crate) fn length_bytes(&self) -> usize {
        let mut sum = 0;
        rare_lengths!(bytes, self, sum);
        sum
    }
}

impl RarerStyle {
    /// The bytes that the lengths of the group own.
    pub(crate) fn length_bytes(&self) -> usize {
        // A percentage is no length for `scale_lengths`, but it can have a formula.
        let mut sum = self.border_image_slice.edges.bytes();
        rarer_lengths!(bytes, self, sum);
        sum += self.edge.border.bytes();
        sum += self.mask_box.slice.edges.bytes() + self.mask_box.width.bytes() + self.mask_box.outset.bytes();
        sum += self.box_reflect.as_ref().map_or(0, |r| r.mask.slice.edges.bytes() + r.mask.width.bytes() + r.mask.outset.bytes());
        sum += self.motion.distance.bytes() + self.motion.anchor.iter().flatten().map(LP::bytes).sum::<usize>();
        if let OffsetPosition::At(at) = &self.motion.position {
            sum += at.iter().map(LP::bytes).sum::<usize>();
        }
        sum
    }
}

impl ComputedStyle {
    /// The factor of the lengths of this style: the product of the `zoom` of the element and of the elements around it.
    pub fn used_zoom(&self) -> f32 {
        self.inherited.used_zoom
    }

    /// The bytes that the lengths outside of the shared groups own.
    pub(crate) fn length_bytes(&self) -> usize {
        let mut sum = 0;
        lengths!(bytes, self, sum);
        sum
    }

    /// The font size without the zoom. For the root element, it is the length `rem`.
    pub(crate) fn rem(&self) -> f32 {
        self.font_size / self.used_zoom()
    }

    /// This style with each length as the style sheet gives it, without the zoom.
    pub(crate) fn without_zoom(&self) -> ComputedStyle {
        let mut s = self.clone();
        if self.used_zoom() != 1.0 {
            s.scale_lengths(1.0 / self.used_zoom());
            s.inherited.used_zoom = 1.0;
        }
        s
    }

    /// Gives the zoom `zoom` to a style without one.
    pub(crate) fn apply_zoom(&mut self, zoom: f32) {
        if zoom != 1.0 {
            self.scale_lengths(zoom);
            self.inherited.used_zoom = zoom;
        }
    }

    /// Multiplies each length of the style by `f`. The `decorations` keep the lengths of the boxes that made them. A new
    /// property with a length must be in one of the lists (`lengths`, `rare_lengths`, `rarer_lengths`). A group with the
    /// initial values stays shared: its lengths have no effect.
    fn scale_lengths(&mut self, f: f32) {
        lengths!(scale, self, f);
        let text = &self.inherited.text;
        if matches!(text.tab_size, TabSize::Px(_)) || matches!(text.underline_offset, Size::Lp(_)) || text.indent.length != LP::ZERO {
            scale!(self.inherited.text, f; tab_size underline_offset indent);
        }
        if self.inherited.text.stroke_width != 0.0 {
            self.inherited.text.stroke_width *= f;
        }
        if self.has_initial_rare() {
            return;
        }
        let initial_rarer = self.has_initial_rarer();
        let rare = &mut *self.rare;
        rare_lengths!(scale, rare, f);
        if initial_rarer {
            return;
        }
        let rarer = &mut *rare.rarer;
        rarer_lengths!(scale, rarer, f);
        if rarer.edge.border[0].is_some() {
            rarer.edge.border.scale(f);
        }
        // The initial group stays shared for all styles.
        if *rarer.rules != GapRules::default() {
            rarer.rules.scale(f);
        }
        if rarer.mask_box.source != BgImage::None {
            rarer.mask_box.width.scale(f);
            rarer.mask_box.outset.scale(f);
        }
        if let Some(reflect) = &mut rarer.box_reflect {
            let reflect = Rc::make_mut(reflect);
            reflect.offset.scale(f);
            reflect.mask.width.scale(f);
            reflect.mask.outset.scale(f);
        }
        if rarer.motion.path.0.is_some() {
            let motion = &mut *rarer.motion;
            motion.distance.scale(f);
            motion.anchor.iter_mut().flatten().for_each(|l| l.scale(f));
            if let OffsetPosition::At(at) = &mut motion.position {
                at.iter_mut().for_each(|l| l.scale(f));
            }
            if let Some(path) = motion.path.0.as_mut().filter(|p| !matches!(p.route, Route::Path(_))) {
                *path = path.scaled(f).unwrap_or_else(|| path.clone());
            }
        }
    }
}
