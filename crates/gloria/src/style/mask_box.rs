//! The images that `-webkit-mask-box-image` and `-webkit-box-reflect` put around a box. CSS Masking 1 has the first one
//! with the name `mask-border`.

use crate::count::{Kept};
use super::{BgImage, BorderImageEdge, BorderRepeat, BorderSlice, FromSv};
use crate::css::properties::Sv;
use crate::css::values::{Ctx, LP};

/// An image with the parts of a border image.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxImage {
    pub source: BgImage,
    pub slice: BorderSlice,
    pub width: [BorderImageEdge; 4],
    pub outset: [BorderImageEdge; 4],
    pub repeat: (BorderRepeat, BorderRepeat),
}

impl Default for BoxImage {
    fn default() -> BoxImage {
        BoxImage {
            source: BgImage::None,
            slice: BorderSlice { edges: [const { BorderImageEdge::Number(0.0) }; 4], fill: true },
            width: [const { BorderImageEdge::Auto }; 4],
            outset: [const { BorderImageEdge::Number(0.0) }; 4],
            repeat: (BorderRepeat::Stretch, BorderRepeat::Stretch),
        }
    }
}

super::keywords!(ReflectSide {
    Above = "above", Below = "below", Left = "left", Right = "right",
});

/// `-webkit-box-reflect`: a mirror image of the box at one of its sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Reflect {
    pub side: ReflectSide,
    pub offset: LP,
    pub mask: BoxImage,
}

impl FromSv for Option<Kept<Reflect>> {
    fn from_sv(sv: &Sv, ctx: &Ctx) -> Option<Option<Kept<Reflect>>> {
        Some(match sv {
            Sv::Reflect(side, offset, mask) => {
                let [source, slice, width, outset, repeat] = &**mask;
                let mask = BoxImage {
                    source: FromSv::from_sv(source, ctx)?,
                    slice: FromSv::from_sv(slice, ctx)?,
                    width: FromSv::from_sv(width, ctx)?,
                    outset: FromSv::from_sv(outset, ctx)?,
                    repeat: FromSv::from_sv(repeat, ctx)?,
                };
                Some(Kept::new(Reflect { side: ReflectSide::from_kw(side)?, offset: offset.to_lp(ctx), mask }))
            }
            Sv::Kw(_) => None,
            _ => return None,
        })
    }
}
