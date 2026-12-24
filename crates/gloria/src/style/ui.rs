//! The properties of the user interface that few pages set: the scroll bars and the resize handle.

use crate::count::{Kept};
use super::{keywords, FromSv};
use crate::css::color::CssColor;
use crate::css::properties::Sv;
use crate::css::values::Ctx;
use crate::writing::Mode;

/// `scrollbar-color`: the color of the thumb and the color of the track. `auto` is `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollbarColor(pub Option<Kept<[CssColor; 2]>>);

impl FromSv for ScrollbarColor {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<ScrollbarColor> {
        match sv {
            Sv::Kw(_) => Some(ScrollbarColor(None)),
            Sv::List(list) => {
                let [thumb, track] = list.as_slice() else { return None };
                Some(ScrollbarColor(Some(Kept::new([CssColor::from_sv(thumb, ctx)?, CssColor::from_sv(track, ctx)?]))))
            }
            _ => None,
        }
    }
}

// The scroll bars take no space, so the gutter has no effect on the layout.
keywords!(ScrollbarGutter { Auto = "auto", Stable = "stable", StableBothEdges = "stable both-edges" });

keywords!(FieldSizing { Fixed = "fixed", Content = "content" });

keywords!(Resize {
    None = "none", Both = "both" | "auto", Horizontal = "horizontal", Vertical = "vertical", Block = "block", Inline = "inline",
});

impl Resize {
    /// The sizes that the user can change: the width and the height.
    pub fn axes(self, mode: Mode) -> (bool, bool) {
        match self {
            Resize::None => (false, false),
            Resize::Both => (true, true),
            Resize::Horizontal => (true, false),
            Resize::Vertical => (false, true),
            Resize::Block => (mode.is_vertical(), !mode.is_vertical()),
            Resize::Inline => (!mode.is_vertical(), mode.is_vertical()),
        }
    }
}
