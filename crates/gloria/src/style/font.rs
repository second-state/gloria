//! The font properties that few pages set (CSS Fonts 4): `FontProps`, and the settings that they give to the host.

use super::{keywords, FromSv};
use crate::css::properties::Sv;
use crate::css::values::Ctx;
use crate::host::{FontSettings, FontSynthesis};
use std::rc::Rc;

/// The inherited font properties that are not in `ComputedStyle`. `InheritedStyle` shares the group.
#[derive(Clone, Debug, PartialEq)]
pub struct FontProps {
    pub stretch: FontStretch,
    pub ligatures: Variant,
    pub caps: Variant,
    pub alternates: Alternates,
    pub numeric: Variant,
    pub east_asian: Variant,
    pub position: Variant,
    pub kerning: FontKerning,
    pub features: FontTags,
    pub variations: FontTags,
    pub optical_sizing: FontSwitch,
    pub size_adjust: FontSizeAdjust,
    pub synthesis_weight: FontSwitch,
    pub synthesis_style: FontSwitch,
    pub synthesis_small_caps: FontSwitch,
}

impl FontProps {
    pub(super) fn new_initial() -> FontProps {
        FontProps {
            stretch: FontStretch(100.0),
            ligatures: Variant(0),
            caps: Variant(0),
            alternates: Alternates::default(),
            numeric: Variant(0),
            east_asian: Variant(0),
            position: Variant(0),
            kerning: FontKerning::Auto,
            features: FontTags(None),
            variations: FontTags(None),
            optical_sizing: FontSwitch::Auto,
            size_adjust: FontSizeAdjust::None,
            synthesis_weight: FontSwitch::Auto,
            synthesis_style: FontSwitch::Auto,
            synthesis_small_caps: FontSwitch::Auto,
        }
    }

    pub(super) fn list_bytes(&self) -> usize {
        let names = |l: &Rc<AlternateNames>| super::part(l, l.iter().map(|(_, names)| size_of::<(Alternate, Vec<Rc<str>>)>() + names.iter().map(|n| size_of::<Rc<str>>() + n.len()).sum::<usize>()).sum());
        let features = self.alternates.features.as_ref().map_or(0, |l| super::part(l, size_of_val::<[_]>(l)));
        self.alternates.names.as_ref().map_or(0, names) + features + [&self.features, &self.variations].into_iter().flat_map(|l| &l.0).map(|l| super::part(l, std::mem::size_of_val::<[_]>(l))).sum::<usize>()
    }

    /// What the host gets for these properties. `None`: each property has its initial value, or it is a property
    /// that the page applies itself.
    pub(crate) fn settings(&self) -> Option<FontSettings> {
        let mut features = Vec::new();
        match self.kerning {
            FontKerning::Auto => {}
            FontKerning::Normal => features.push((*b"kern", 1)),
            FontKerning::None => features.push((*b"kern", 0)),
        }
        for variant in [self.ligatures, self.caps, self.numeric, self.east_asian, self.position] {
            for (_, list) in variant.words() {
                features.extend(list.iter().map(|(tag, value)| (**tag, *value)));
            }
        }
        if self.alternates.names.as_ref().is_some_and(|l| l.iter().any(|(kind, _)| *kind == Alternate::HistoricalForms)) {
            features.push((*b"hist", 1));
        }
        features.extend(self.alternates.features.iter().flat_map(|l| l.iter()));
        // `font-feature-settings` is last: it overrides the other properties (section 7.2).
        features.extend(self.features.list().iter().map(|(tag, value)| (*tag, *value as u32)));
        let settings = FontSettings {
            width: self.stretch.0.max(0.0),
            features,
            variations: self.variations.list().to_vec(),
            optical_size: self.optical_sizing == FontSwitch::Auto,
            synthesis: FontSynthesis {
                weight: self.synthesis_weight == FontSwitch::Auto,
                style: self.synthesis_style == FontSwitch::Auto,
                small_caps: self.synthesis_small_caps == FontSwitch::Auto,
            },
        };
        (settings != FontSettings::default()).then_some(settings)
    }
}

/// `font-stretch` in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontStretch(pub f32);

impl FromSv for FontStretch {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<FontStretch> {
        match sv {
            Sv::Num(v) => Some(FontStretch(*v)),
            // Only `normal` is a keyword here: the parser gives the width of the others.
            Sv::Kw(_) => Some(FontStretch(100.0)),
            _ => None,
        }
    }
}

keywords!(FontKerning { Auto = "auto", Normal = "normal", None = "none" });
// `font-optical-sizing`, and the longhands of `font-synthesis`.
keywords!(FontSwitch { Auto = "auto", None = "none" });

/// The keywords of one `font-variant-*` property: a bit for each entry of `WORDS`. Zero is `normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variant(pub u64);

/// The features of a keyword.
type Features = &'static [(&'static [u8; 4], u32)];

/// The keywords of the `font-variant-*` properties with their OpenType features.
const WORDS: [(&str, Features); 34] = [
    ("none", &[(b"liga", 0), (b"clig", 0), (b"dlig", 0), (b"hlig", 0), (b"calt", 0)]),
    ("common-ligatures", &[(b"liga", 1), (b"clig", 1)]),
    ("no-common-ligatures", &[(b"liga", 0), (b"clig", 0)]),
    ("discretionary-ligatures", &[(b"dlig", 1)]),
    ("no-discretionary-ligatures", &[(b"dlig", 0)]),
    ("historical-ligatures", &[(b"hlig", 1)]),
    ("no-historical-ligatures", &[(b"hlig", 0)]),
    ("contextual", &[(b"calt", 1)]),
    ("no-contextual", &[(b"calt", 0)]),
    ("small-caps", &[(b"smcp", 1)]),
    ("all-small-caps", &[(b"c2sc", 1), (b"smcp", 1)]),
    ("petite-caps", &[(b"pcap", 1)]),
    ("all-petite-caps", &[(b"c2pc", 1), (b"pcap", 1)]),
    ("unicase", &[(b"unic", 1)]),
    ("titling-caps", &[(b"titl", 1)]),
    ("lining-nums", &[(b"lnum", 1)]),
    ("oldstyle-nums", &[(b"onum", 1)]),
    ("proportional-nums", &[(b"pnum", 1)]),
    ("tabular-nums", &[(b"tnum", 1)]),
    ("diagonal-fractions", &[(b"frac", 1)]),
    ("stacked-fractions", &[(b"afrc", 1)]),
    ("ordinal", &[(b"ordn", 1)]),
    ("slashed-zero", &[(b"zero", 1)]),
    ("jis78", &[(b"jp78", 1)]),
    ("jis83", &[(b"jp83", 1)]),
    ("jis90", &[(b"jp90", 1)]),
    ("jis04", &[(b"jp04", 1)]),
    ("simplified", &[(b"smpl", 1)]),
    ("traditional", &[(b"trad", 1)]),
    ("full-width", &[(b"fwid", 1)]),
    ("proportional-width", &[(b"pwid", 1)]),
    ("ruby", &[(b"ruby", 1)]),
    ("sub", &[(b"subs", 1)]),
    ("super", &[(b"sups", 1)]),
];

impl Variant {
    fn words(self) -> impl Iterator<Item = (&'static str, Features)> {
        WORDS.iter().enumerate().filter(move |(i, _)| self.0 & (1 << i) != 0).map(|(_, w)| *w)
    }

    pub fn text(self) -> String {
        if self.0 == 0 { "normal".to_string() } else { self.words().map(|w| w.0).collect::<Vec<_>>().join(" ") }
    }
}

impl FromSv for Variant {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Variant> {
        let Sv::Kw(text) = sv else { return None };
        if text == "normal" {
            return Some(Variant(0));
        }
        text.split(' ').map(|word| WORDS.iter().position(|w| w.0 == word).map(|i| 1 << i)).try_fold(0, |bits, bit| Some(bits | bit?)).map(Variant)
    }
}

/// The parts of `font-variant-alternates` in the order of their text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Alternate {
    Stylistic,
    HistoricalForms,
    Styleset,
    CharacterVariant,
    Swash,
    Ornaments,
    Annotation,
}

impl Alternate {
    fn name(self) -> &'static str {
        match self {
            Alternate::Stylistic => "stylistic",
            Alternate::HistoricalForms => "historical-forms",
            Alternate::Styleset => "styleset",
            Alternate::CharacterVariant => "character-variant",
            Alternate::Swash => "swash",
            Alternate::Ornaments => "ornaments",
            Alternate::Annotation => "annotation",
        }
    }
}

/// The functions of `font-variant-alternates` with their names. `historical-forms` has no names.
pub type AlternateNames = [(Alternate, Vec<Rc<str>>)];

/// The tag and the value of each feature of a font.
pub type FeatureValues = [([u8; 4], u32)];

/// `font-variant-alternates`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alternates {
    /// `None` is `normal`.
    pub names: Option<Rc<AlternateNames>>,
    /// The features that the `@font-feature-values` rules give to the names. The cascade finds them.
    pub features: Option<Rc<FeatureValues>>,
}

impl Alternates {
    /// The text of a list of parts.
    pub(crate) fn text_of(list: &AlternateNames) -> String {
        let one = |(kind, names): &(Alternate, Vec<Rc<str>>)| {
            let mut out = kind.name().to_string();
            for (i, name) in names.iter().enumerate() {
                out.push_str(if i == 0 { "(" } else { ", " });
                let _ = cssparser::serialize_identifier(name, &mut out);
            }
            if names.is_empty() { out } else { out + ")" }
        };
        list.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    /// The computed value. Chrome has `styleset()` and `character-variant()` at the end here.
    pub fn text(&self) -> String {
        let Some(list) = &self.names else { return "normal".to_string() };
        let (last, first): (Vec<_>, Vec<_>) = list.iter().cloned().partition(|(kind, _)| matches!(kind, Alternate::Styleset | Alternate::CharacterVariant));
        Alternates::text_of(&[first, last].concat())
    }

    /// True if a function names values of a rule.
    pub(crate) fn has_functions(&self) -> bool {
        self.names.as_ref().is_some_and(|l| l.iter().any(|(_, names)| !names.is_empty()))
    }
}

impl FromSv for Alternates {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<Alternates> {
        match sv {
            Sv::Kw(_) => Some(Alternates::default()),
            Sv::Alternates(list) => Some(Alternates { names: Some(list.clone()), features: None }),
            _ => None,
        }
    }
}

/// `font-feature-settings` and `font-variation-settings`: the tags in their order, each one time with its last
/// value. `None` is `normal`.
#[derive(Clone, Debug, PartialEq)]
pub struct FontTags(pub Option<Rc<[FontTag]>>);

/// A tag and its value.
pub type FontTag = ([u8; 4], f32);

impl FontTags {
    pub fn list(&self) -> &[([u8; 4], f32)] {
        self.0.as_deref().unwrap_or(&[])
    }
}

impl FromSv for FontTags {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<FontTags> {
        match sv {
            Sv::Kw(_) => Some(FontTags(None)),
            Sv::Tags(list) => {
                // The sort is stable: the last entry of a tag is the last one after it too.
                let mut sorted = list.clone();
                sorted.sort_by_key(|(tag, _)| *tag);
                let last = sorted.iter().enumerate().filter(|(i, (tag, _))| sorted.get(i + 1).is_none_or(|next| next.0 != *tag));
                Some(FontTags(Some(last.map(|(_, entry)| *entry).collect())))
            }
            _ => None,
        }
    }
}

/// `font-size-adjust`: the x-height as a part of the font size. The page applies it (`crate::font::PageText`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontSizeAdjust {
    None,
    /// The value of the first font: the text of that font keeps its size.
    FromFont,
    ExHeight(f32),
}

impl FromSv for FontSizeAdjust {
    fn from_sv(sv: &Sv, _ctx: &Ctx) -> Option<FontSizeAdjust> {
        match sv {
            Sv::Num(v) => Some(FontSizeAdjust::ExHeight(*v)),
            Sv::Kw(k) if k == "from-font" => Some(FontSizeAdjust::FromFont),
            Sv::Kw(_) => Some(FontSizeAdjust::None),
            _ => None,
        }
    }
}
