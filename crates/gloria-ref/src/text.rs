//! The Text interface on cosmic-text, and the function that draws one run of text.

use std::collections::HashMap;

use cosmic_text::fontdb;
use cosmic_text::{
    Attrs, AttrsList, BufferLine, CacheKey, CacheKeyFlags, Command, Ellipsize, Family, FamilyOwned, FontSystem,
    FeatureTag, FontFeatures, Hinting, LayoutGlyph, LineEnding, Shaping, Stretch, Style, SwashCache, SwashContent, SwashImage, Weight, Wrap,
};
use gloria::geom::{Color, Point};
use gloria::host::{FontAbilities, FontError, FontFormats, FontId, FontMetrics, FontQuery, FontSettings, OutlineCommand, TextHost, WebFontFace, WebFontId};
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, Transform};

/// The families that are the user interface font of an operating system. The first one that the database has is used.
const SYSTEM_UI: [&str; 5] = [".AppleSystemUIFont", "System Font", ".SF NS", "Segoe UI", "Cantarell"];

/// The families for each generic name, in order of preference. The first one that the database has is used.
const SERIF: [&str; 6] = ["Times New Roman", "Times", "Georgia", "DejaVu Serif", "Noto Serif", "Liberation Serif"];
const SANS_SERIF: [&str; 6] = ["Helvetica", "Arial", "DejaVu Sans", "Noto Sans", "Liberation Sans", "Open Sans"];
/// The families for Han characters, kana, and Hangul, in order of preference. See `CosmicText::cjk_family`.
const CJK_SANS: [&str; 8] = [
    "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", "Source Han Sans SC", "Noto Sans SC", "Microsoft YaHei",
    "WenQuanYi Micro Hei", "Droid Sans Fallback",
];
const CJK_SERIF: [&str; 5] = ["Songti SC", "Noto Serif CJK SC", "Source Han Serif SC", "Noto Serif SC", "SimSun"];
const MONOSPACE: [&str; 6] = ["Menlo", "Monaco", "DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono", "Courier New"];
const CURSIVE: [&str; 3] = ["Apple Chancery", "Snell Roundhand", "Comic Sans MS"];
const FANTASY: [&str; 2] = ["Papyrus", "Impact"];

/// The generic family names that `CosmicText::resolve` knows.
const GENERIC: [&str; 10] = ["serif", "sans-serif", "ui-sans-serif", "monospace", "ui-monospace", "cursive", "fantasy", "system-ui", "-apple-system", "blinkmacsystemfont"];

/// The start of the name that the database has for a font of a page.
const WEB_PREFIX: &str = "\u{1}gloria-web-font-";

/// One font selection after the family is resolved.
struct Selection {
    family: FamilyOwned,
    weight: u16,
    italic: bool,
    /// The fonts of the page that the selection uses. The first one that has a character draws it.
    web: Vec<WebFontId>,
    settings: FontSettings,
    /// For the two features of the small capitals (`smcp`, `c2sc`): true if the text asks for it, the font does not have
    /// it, and the host makes the letters.
    small_caps: [bool; 2],
}

/// A font of a page (`TextHost::add_font`).
struct WebFont {
    face: fontdb::ID,
    /// The family name of the `@font-face` rule.
    family: String,
    /// The name that the database has for the face. No style of a page can name it.
    private: String,
    weight: Weight,
    style: Style,
    stretch: Stretch,
    ranges: Vec<(u32, u32)>,
}

impl WebFont {
    fn in_range(&self, c: char) -> bool {
        self.ranges.iter().any(|(first, last)| (*first..=*last).contains(&(c as u32)))
    }
}

impl Selection {
    fn attrs(&self) -> Attrs<'_> {
        let mut features = FontFeatures::new();
        for (tag, value) in &self.settings.features {
            features.set(FeatureTag::new(tag), *value);
        }
        Attrs::new()
            .family(self.family.as_family())
            .weight(Weight(self.weight))
            .stretch(width_class(self.settings.width).1)
            .font_features(features)
            .style(if self.italic { Style::Italic } else { Style::Normal })
            // Hinting moves the outlines to the pixel grid. Then the glyphs do not agree with the advances of layout.
            .cache_key_flags(CacheKeyFlags::DISABLE_HINTING)
    }
}

/// The width class that is nearest to a width in percent, and its width.
fn width_class(width: f32) -> (f32, Stretch) {
    const WIDTHS: [(f32, Stretch); 9] = [
        (50.0, Stretch::UltraCondensed),
        (62.5, Stretch::ExtraCondensed),
        (75.0, Stretch::Condensed),
        (87.5, Stretch::SemiCondensed),
        (100.0, Stretch::Normal),
        (112.5, Stretch::SemiExpanded),
        (125.0, Stretch::Expanded),
        (150.0, Stretch::ExtraExpanded),
        (200.0, Stretch::UltraExpanded),
    ];
    WIDTHS.iter().min_by(|a, b| (a.0 - width).abs().total_cmp(&(b.0 - width).abs())).map_or((100.0, Stretch::Normal), |w| *w)
}

/// The size of a small capital that the host makes, as a part of the font size.
const SMALL_CAP: f32 = 0.7;

/// One run of text to draw. All lengths are CSS pixels.
#[derive(Clone, Copy, Debug)]
pub struct TextRun<'a> {
    /// The left end of the baseline.
    pub origin: Point,
    pub text: &'a str,
    pub font: FontId,
    pub size: f32,
    pub color: Color,
    /// The extra advance after each cluster.
    pub letter_spacing: f32,
    /// The extra advance after each space.
    pub word_spacing: f32,
    /// The text goes from right to left (`DisplayItem::Text`).
    pub rtl: bool,
}

/// A query: the families, the weight, `italic`, the web fonts, and the index of the settings.
type FontKey = (Vec<String>, u16, bool, Vec<WebFontId>, usize);

/// A `TextHost` that uses the fonts of the system. cosmic-text does the fallback for each character.
pub struct CosmicText {
    fonts: FontSystem,
    swash: SwashCache,
    selections: Vec<Selection>,
    ids: HashMap<FontKey, FontId>,
    /// The settings of the queries. Their index is the last part of a `FontKey`.
    settings: Vec<FontSettings>,
    /// The fonts of the pages. The key is the number of the `WebFontId`.
    web: HashMap<u32, WebFont>,
    next_web: u32,
    /// The key is the font and the bits of the size. The inner key is the text.
    widths: HashMap<(u32, u32), HashMap<String, f32>>,
    /// For each family name: true if the family has Han characters.
    han: HashMap<String, bool>,
    /// The family for East Asian characters, if `from_files` found one.
    cjk: Option<String>,
}

impl CosmicText {
    /// Loads the fonts of the system. This reads each font file one time, thus make one `CosmicText` and keep it.
    pub fn new() -> CosmicText {
        let mut text = CosmicText {
            fonts: FontSystem::new(),
            swash: SwashCache::new(),
            selections: Vec::new(),
            ids: HashMap::new(),
            settings: Vec::new(),
            web: HashMap::new(),
            next_web: 0,
            widths: HashMap::new(),
            han: HashMap::new(),
            cjk: None,
        };
        // The generic families of cosmic-text are fonts that many systems do not have.
        let first = |text: &CosmicText, names: &[&str]| names.iter().find_map(|n| text.database_name(n));
        if let Some(name) = first(&text, &SERIF) {
            text.fonts.db_mut().set_serif_family(name);
        }
        if let Some(name) = first(&text, &SANS_SERIF) {
            text.fonts.db_mut().set_sans_serif_family(name);
        }
        if let Some(name) = first(&text, &MONOSPACE) {
            text.fonts.db_mut().set_monospace_family(name);
        }
        if let Some(name) = first(&text, &CURSIVE) {
            text.fonts.db_mut().set_cursive_family(name);
        }
        if let Some(name) = first(&text, &FANTASY) {
            text.fonts.db_mut().set_fantasy_family(name);
        }
        text
    }

    /// Loads only the given font files. The function does not read the fonts or the font configuration of the system.
    ///
    /// The generic families point to families of these files: `monospace` to the first monospaced family, `serif` to the
    /// first family with "Serif", "Song", or "Ming" in its name, and the others to the first family of the first file.
    /// East Asian characters use the first family that has Han characters. A file that is not a font is ignored.
    pub fn from_files<P: AsRef<std::path::Path>>(files: &[P]) -> CosmicText {
        let mut db = cosmic_text::fontdb::Database::new();
        for file in files {
            let _ = db.load_font_file(file);
        }
        let families: Vec<(String, bool)> = db
            .faces()
            .filter_map(|face| face.families.first().map(|(name, _)| (name.clone(), face.monospaced)))
            .fold(Vec::new(), |mut list, item| {
                if !list.iter().any(|(name, _)| *name == item.0) {
                    list.push(item);
                }
                list
            });
        let default = families.first().map(|(name, _)| name.clone());
        let serif = families
            .iter()
            .find(|(name, _)| ["Serif", "Song", "Ming"].iter().any(|part| name.contains(part)))
            .map(|(name, _)| name.clone())
            .or_else(|| default.clone());
        let monospace = families.iter().find(|(_, mono)| *mono).map(|(name, _)| name.clone()).or_else(|| default.clone());
        if let Some(name) = &default {
            db.set_sans_serif_family(name.clone());
            db.set_cursive_family(name.clone());
            db.set_fantasy_family(name.clone());
        }
        if let Some(name) = serif {
            db.set_serif_family(name);
        }
        if let Some(name) = monospace {
            db.set_monospace_family(name);
        }
        let mut text = CosmicText {
            fonts: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
            swash: SwashCache::new(),
            selections: Vec::new(),
            ids: HashMap::new(),
            settings: Vec::new(),
            web: HashMap::new(),
            next_web: 0,
            widths: HashMap::new(),
            han: HashMap::new(),
            cjk: None,
        };
        for (name, _) in &families {
            let attrs = Attrs::new().family(Family::Name(name));
            if text.family_has_han(name, &attrs) {
                text.cjk = Some(name.clone());
                break;
            }
        }
        text
    }

    /// The cosmic-text font system, for a host that adds fonts.
    pub fn font_system(&mut self) -> &mut FontSystem {
        &mut self.fonts
    }

    /// The name that the database has for a family. The comparison ignores the case of ASCII letters.
    fn database_name(&self, name: &str) -> Option<String> {
        // The private name of a font of a page: no style can select it.
        if name.starts_with(WEB_PREFIX) {
            return None;
        }
        self.fonts.db().faces().find_map(|face| {
            face.families.iter().find(|(family, _)| family.eq_ignore_ascii_case(name)).map(|(family, _)| family.clone())
        })
    }

    /// True if a face of the family draws a common Han character without fallback.
    fn family_has_han(&mut self, name: &str, attrs: &Attrs) -> bool {
        if let Some(&known) = self.han.get(name) {
            return known;
        }
        let mut line = BufferLine::new("\u{4E2D}", LineEnding::None, AttrsList::new(attrs), Shaping::Advanced);
        let lines = line.layout(&mut self.fonts, 16.0, None, Wrap::None, Ellipsize::None, None, 8, Hinting::Disabled);
        let face = lines.first().and_then(|l| l.glyphs.first()).map(|g| g.font_id);
        let has = face.and_then(|id| self.fonts.db().face(id)).is_some_and(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)));
        self.han.insert(name.to_string(), has);
        has
    }

    /// The weight of the face of the family that is nearest to the given weight.
    /// cosmic-text goes to a different family if the selected family has no face near the weight. With this weight,
    /// the text stays in the family: a device with one regular font then draws bold text in that font.
    fn nearest_weight(&self, family: Family, weight: u16) -> u16 {
        let db = self.fonts.db();
        let name = db.family_name(&family);
        db.faces()
            .filter(|face| face.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
            .map(|face| face.weight.0)
            .min_by_key(|w| w.abs_diff(weight))
            .unwrap_or(weight)
    }

    /// The family that draws East Asian characters when the selected family does not have them.
    /// The reference backend prefers the fonts for Simplified Chinese; it does not read the language of the element.
    fn cjk_family(&self, serif: bool) -> Option<String> {
        if self.cjk.is_some() {
            return self.cjk.clone();
        }
        let names: &[&str] = if serif { &CJK_SERIF } else { &CJK_SANS };
        names.iter().chain(CJK_SANS.iter()).find_map(|n| self.database_name(n))
    }

    /// The fonts of the page that a query uses: the fonts of each family of the list before the first family
    /// that the system has. The order of `fonts` stays.
    fn web_fonts_of(&self, families: &[String], fonts: &[WebFontId]) -> Vec<WebFontId> {
        let mut out = Vec::new();
        for name in families {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
            let of_family = |id: &&WebFontId| self.web.get(&id.0).is_some_and(|f| f.family.eq_ignore_ascii_case(name));
            let before = out.len();
            out.extend(fonts.iter().filter(of_family).copied());
            // A family of the page comes before a font of the system with the same name. A family of the
            // system, or a generic family, comes before the families after it.
            if out.len() == before && (GENERIC.contains(&name.to_ascii_lowercase().as_str()) || self.database_name(name).is_some()) {
                break;
            }
        }
        out
    }

    /// True if the file of a font of a page has a glyph for the character.
    fn web_font_has(&mut self, id: WebFontId, c: char) -> bool {
        let Some(font) = self.web.get(&id.0) else { return false };
        if !font.in_range(c) {
            return false;
        }
        let (face, weight) = (font.face, font.weight);
        self.fonts.get_font(face, weight).is_some_and(|f| f.as_swash().charmap().map(c) != 0)
    }

    /// Selects the first family of the list that the database has. The result is sans-serif if there is none.
    fn resolve(&self, families: &[String]) -> FamilyOwned {
        for name in families {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'');
            match name.to_ascii_lowercase().as_str() {
                "serif" => return FamilyOwned::Serif,
                "sans-serif" | "ui-sans-serif" => return FamilyOwned::SansSerif,
                "monospace" | "ui-monospace" => return FamilyOwned::Monospace,
                "cursive" => return FamilyOwned::Cursive,
                "fantasy" => return FamilyOwned::Fantasy,
                "system-ui" | "-apple-system" | "blinkmacsystemfont" => {
                    return match SYSTEM_UI.iter().find_map(|n| self.database_name(n)) {
                        Some(real) => FamilyOwned::new(Family::Name(&real)),
                        None => FamilyOwned::SansSerif,
                    };
                }
                _ => {
                    if let Some(real) = self.database_name(name) {
                        return FamilyOwned::new(Family::Name(&real));
                    }
                }
            }
        }
        FamilyOwned::SansSerif
    }

    /// Shapes a run of text with one direction. Returns the glyphs in visual order and the width of the run.
    ///
    /// cosmic-text runs the Unicode Bidirectional Algorithm on the text again. Each character of a run from right
    /// to left must go from right to left, also a Latin letter in `bdo dir=rtl`, so the function puts the control
    /// U+202E (RIGHT-TO-LEFT OVERRIDE) before the run. The glyph of the control is not in the result. In a run
    /// from right to left, the shaper uses the mirrored glyphs of the brackets.
    fn layout(&mut self, font: FontId, size: f32, text: &str, rtl: bool) -> (Vec<LayoutGlyph>, f32) {
        const MARK: &str = "\u{202E}";
        if !rtl || text.is_empty() {
            let small = self.selections.get(font.0 as usize).map_or([false; 2], |s| s.small_caps);
            return if small == [false; 2] { self.layout_line(font, size, text) } else { self.layout_small_caps(font, size, text, small) };
        }
        let (glyphs, width) = self.layout_line(font, size, &format!("{MARK}{text}"));
        let mut mark_width = 0.0;
        let glyphs = glyphs
            .into_iter()
            .filter_map(|mut g| {
                if g.start < MARK.len() {
                    mark_width += g.w;
                    return None;
                }
                g.start -= MARK.len();
                g.end -= MARK.len();
                Some(g)
            })
            .collect();
        (glyphs, width - mark_width)
    }

    /// Shapes a text with small capitals that the font does not have: a letter in lower case is a smaller capital
    /// (`small[0]`), and each other character is smaller too (`small[1]`), as in Chrome.
    fn layout_small_caps(&mut self, font: FontId, size: f32, text: &str, small: [bool; 2]) -> (Vec<LayoutGlyph>, f32) {
        let mut runs: Vec<(usize, bool, String)> = Vec::new();
        for (at, c) in text.char_indices() {
            // The places of the glyphs are places in `text`, so a capital must have the length of its letter.
            let mut upper = gloria_js::unicode::uppercase(c);
            let capital = upper.next().filter(|u| *u != c && u.len_utf8() == c.len_utf8() && upper.next().is_none());
            let is_small = small[usize::from(capital.is_none())];
            let shown = capital.filter(|_| small[0]).unwrap_or(c);
            match runs.last_mut() {
                Some((_, last, run)) if *last == is_small => run.push(shown),
                _ => runs.push((at, is_small, shown.to_string())),
            }
        }
        let (mut glyphs, mut width) = (Vec::new(), 0.0);
        for (at, is_small, run) in runs {
            let (part, advance) = self.layout_line(font, if is_small { size * SMALL_CAP } else { size }, &run);
            glyphs.extend(part.into_iter().map(|mut g| {
                g.start += at;
                g.end += at;
                g.x += width;
                g
            }));
            width += advance;
        }
        (glyphs, width)
    }

    /// The face that gives the metrics of a selection, and its weight: the first font of the page that has the
    /// space, or the first font of the system.
    fn first_face(&self, selection: &Selection) -> Option<(fontdb::ID, Weight)> {
        let web = selection.web.iter().filter_map(|id| self.web.get(&id.0)).find(|f| f.in_range(' '));
        if let Some(font) = web {
            return Some((font.face, font.weight));
        }
        let weight = Weight(selection.weight);
        let query = fontdb::Query {
            families: &[selection.family.as_family()],
            weight,
            stretch: width_class(selection.settings.width).1,
            style: if selection.italic { Style::Italic } else { Style::Normal },
        };
        self.fonts.db().query(&query).map(|id| (id, weight))
    }

    /// `TextHost::font`: the selection for a query with settings.
    fn select(&mut self, query: &FontQuery, settings: &FontSettings) -> FontId {
        // Settings that are different only in a part that this host does not read are the same settings.
        let settings = &FontSettings { width: width_class(settings.width).0, variations: Vec::new(), optical_size: true, ..settings.clone() };
        let index = self.settings.iter().position(|s| s == settings).unwrap_or_else(|| {
            self.settings.push(settings.clone());
            self.settings.len() - 1
        });
        let key = (query.families.to_vec(), query.weight, query.italic, query.web_fonts.to_vec(), index);
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = FontId(self.selections.len() as u32);
        let family = self.resolve(query.families);
        let web = self.web_fonts_of(query.families, query.web_fonts);
        // cosmic-text slants the glyphs of a family without an italic face. A query for the normal style prevents it.
        let slanted = |f: &fontdb::FaceInfo| f.style != Style::Normal;
        let name = self.fonts.db().family_name(&family.as_family()).to_string();
        let has_italic = || self.fonts.db().faces().any(|f| slanted(f) && f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)));
        let italic = query.italic && (settings.synthesis.style || has_italic());
        let mut selection = Selection { family, weight: query.weight.clamp(1, 1000), italic, web, settings: settings.clone(), small_caps: [false; 2] };
        if settings.synthesis.small_caps {
            let on = |tag: &[u8; 4]| settings.features.iter().rev().find(|f| f.0 == *tag).is_some_and(|f| f.1 != 0);
            let wanted = [on(b"smcp"), on(b"c2sc")];
            if wanted != [false; 2] {
                let face = self.first_face(&selection).and_then(|(id, weight)| self.fonts.get_font(id, weight));
                let has = |tag: &[u8; 4]| face.as_ref().is_some_and(|f| f.as_swash().features().any(|x| x.tag() == u32::from_be_bytes(*tag)));
                selection.small_caps = [wanted[0] && !has(b"smcp"), wanted[1] && !has(b"c2sc")];
            }
        }
        self.selections.push(selection);
        self.ids.insert(key, id);
        id
    }

    /// Shapes the text on one line without wrapping. Returns the glyphs in visual order and the width of the line.
    fn layout_line(&mut self, font: FontId, size: f32, text: &str) -> (Vec<LayoutGlyph>, f32) {
        let Some(selection) = self.selections.get(font.0 as usize) else {
            return (Vec::new(), 0.0);
        };
        if text.is_empty() || size.is_nan() || size <= 0.0 {
            return (Vec::new(), 0.0);
        }
        let weight = self.nearest_weight(selection.family.as_family(), selection.weight);
        let selection = Selection { family: selection.family.clone(), weight, web: selection.web.clone(), settings: selection.settings.clone(), ..*selection };
        let attrs = selection.attrs();
        let mut list = AttrsList::new(&attrs);
        // The fallback of cosmic-text selects a font for each character and prefers an exact weight. Thus bold Chinese
        // text can come from two fonts of different designs. One named family for all East Asian characters prevents this:
        // the database then selects the nearest weight in that family.
        let cjk = match &selection.family {
            // A family that the author named, and that has Han characters, draws them itself.
            FamilyOwned::Name(name) if self.family_has_han(name, &attrs) => None,
            family => self.cjk_family(matches!(family, FamilyOwned::Serif)),
        };
        if let Some(cjk) = &cjk {
            let cjk_weight = self.nearest_weight(Family::Name(cjk), selection.weight);
            let cjk_attrs = attrs.clone().family(Family::Name(cjk)).weight(Weight(cjk_weight));
            let mut start = None;
            for (i, c) in text.char_indices() {
                match (is_east_asian(c), start) {
                    (true, None) => start = Some(i),
                    (false, Some(from)) => {
                        list.add_span(from..i, &cjk_attrs);
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(from) = start {
                list.add_span(from..text.len(), &cjk_attrs);
            }
        }
        // A font of the page draws the characters of its range that its file has.
        if !selection.web.is_empty() {
            let mut run: Option<(usize, WebFontId)> = None;
            let ends = text.char_indices().map(|(i, c)| (i, Some(c))).chain([(text.len(), None)]);
            for (i, c) in ends {
                let font = c.and_then(|c| selection.web.iter().copied().find(|id| self.web_font_has(*id, c)));
                if run.map(|(_, id)| id) == font {
                    continue;
                }
                if let Some((from, id)) = run {
                    if let Some(face) = self.web.get(&id.0) {
                        list.add_span(from..i, &attrs.clone().family(Family::Name(&face.private)).weight(face.weight).style(face.style).stretch(face.stretch));
                    }
                }
                run = font.map(|id| (i, id));
            }
        }
        let mut line = BufferLine::new(text, LineEnding::None, list, Shaping::Advanced);
        let lines = line.layout(&mut self.fonts, size, None, Wrap::None, Ellipsize::None, None, 8, Hinting::Disabled);
        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        for layout_line in lines {
            // The sum of the advances includes the spaces at the end of the line.
            width += layout_line.glyphs.iter().map(|g| g.w).sum::<f32>();
            glyphs.extend(layout_line.glyphs.iter().cloned());
        }
        (glyphs, width)
    }

    /// Draws one run of text. `transform` maps CSS pixels to device pixels: it contains the device pixel ratio.
    ///
    /// If the transform is a translation with a uniform scale, swash makes the glyph images at the device size.
    /// For other transforms the function fills the outlines of the glyphs: then a color glyph is not drawn.
    pub fn draw_text(&mut self, pixmap: &mut Pixmap, clip: Option<&Mask>, transform: Transform, run: &TextRun) {
        if run.color.a == 0 {
            return;
        }
        let (glyphs, _) = self.layout(run.font, run.size, run.text, run.rtl);
        let scale = transform.sx;
        let images = transform.kx == 0.0 && transform.ky == 0.0 && scale > 0.0 && (scale - transform.sy).abs() < 1e-4;
        // The device row of the baseline is an integer, thus horizontal stems of all glyphs are on the same rows.
        let baseline = (run.origin.y * transform.sy + transform.ty).round();
        let mut outlines = PathBuilder::new();
        let mut extra = 0.0f32;
        for (i, glyph) in glyphs.iter().enumerate() {
            if images {
                let offset = ((run.origin.x + extra) * scale + transform.tx, baseline);
                let physical = glyph.physical(offset, scale);
                if let Some(image) = self.swash.get_image(&mut self.fonts, physical.cache_key) {
                    blend_glyph(pixmap, clip, image, physical.x, physical.y, run.color);
                }
            } else {
                let (key, _, _) = CacheKey::new(
                    glyph.font_id,
                    glyph.glyph_id,
                    glyph.font_size,
                    (0.0, 0.0),
                    glyph.font_weight,
                    glyph.cache_key_flags,
                );
                let x = run.origin.x + extra + glyph.x + glyph.font_size * glyph.x_offset;
                let y = run.origin.y + glyph.y - glyph.font_size * glyph.y_offset;
                if let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) {
                    push_outline(&mut outlines, commands, x, y);
                }
            }
            let cluster_ends = glyphs.get(i + 1).is_none_or(|next| next.start != glyph.start);
            if cluster_ends {
                extra += run.letter_spacing;
                if matches!(run.text.get(glyph.start..glyph.end), Some(" " | "\u{a0}")) {
                    extra += run.word_spacing;
                }
            }
        }
        if let Some(path) = outlines.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(run.color.r, run.color.g, run.color.b, run.color.a);
            pixmap.fill_path(&path, &paint, FillRule::Winding, transform, clip);
        }
    }
}

impl Default for CosmicText {
    fn default() -> Self {
        Self::new()
    }
}

impl TextHost for CosmicText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.select(query, &FontSettings::default())
    }

    fn font_with(&mut self, query: &FontQuery, settings: &FontSettings) -> FontId {
        self.select(query, settings)
    }

    /// cosmic-text has no interface for the axes of a variable font, except the weight.
    fn font_abilities(&self) -> FontAbilities {
        FontAbilities::WIDTH.with(FontAbilities::FEATURES).with(FontAbilities::SYNTHESIS)
    }

    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        let fallback = FontMetrics { ascent: size * 0.8, descent: size * 0.2, line_gap: 0.0, x_height: size * 0.5 };
        let Some(selection) = self.selections.get(font.0 as usize) else {
            return fallback;
        };
        let Some((id, weight)) = self.first_face(selection) else {
            return fallback;
        };
        let Some(face) = self.fonts.get_font(id, weight) else {
            return fallback;
        };
        let m = face.metrics();
        if m.units_per_em == 0 || m.ascent.abs() + m.descent.abs() <= 0.0 {
            return fallback;
        }
        let k = size / f32::from(m.units_per_em);
        FontMetrics {
            ascent: m.ascent.abs() * k,
            descent: m.descent.abs() * k,
            line_gap: m.leading.max(0.0) * k,
            x_height: m.x_height.filter(|x| *x > 0.0).map_or(size * 0.5, |x| x * k),
        }
    }

    fn cap_height(&mut self, font: FontId, size: f32) -> f32 {
        let face = self.selections.get(font.0 as usize).and_then(|s| self.first_face(s)).and_then(|(id, weight)| self.fonts.get_font(id, weight));
        let height = face.and_then(|face| {
            let m = face.metrics();
            m.cap_height.filter(|h| *h > 0.0 && m.units_per_em != 0).map(|h| h * size / f32::from(m.units_per_em))
        });
        height.unwrap_or_else(|| self.metrics(font, size).ascent)
    }

    fn average_width(&mut self, font: FontId, size: f32) -> f32 {
        let face = self.selections.get(font.0 as usize).and_then(|s| self.first_face(s)).and_then(|(id, weight)| self.fonts.get_font(id, weight));
        if face.is_some_and(|face| face.as_swash().charmap().map('x') == 0) {
            return self.metrics(font, size).ascent / 2.0;
        }
        self.measure(font, size, "x")
    }

    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        let key = (font.0, size.to_bits());
        if let Some(width) = self.widths.get(&key).and_then(|texts| texts.get(text)) {
            return *width;
        }
        // The width of a run does not depend on its direction.
        let (_, width) = self.layout(font, size, text, false);
        self.widths.entry(key).or_default().insert(text.to_string(), width);
        width
    }

    fn font_formats(&self) -> FontFormats {
        FontFormats::SFNT.with(FontFormats::WOFF)
    }

    /// Reads a TrueType or OpenType file, or a WOFF 1 file. The database gets the face under a private name:
    /// only a query with the id selects it, so a page cannot replace a font of the system or of another page.
    fn add_font(&mut self, face: &WebFontFace, bytes: &[u8]) -> Result<WebFontId, FontError> {
        if bytes.starts_with(b"wOF2") {
            return Err(FontError::NotSupported);
        }
        let data = if crate::woff::is_woff(bytes) { crate::woff::woff_to_sfnt(bytes).ok_or(FontError::Invalid)? } else { bytes.to_vec() };
        let db = self.fonts.db_mut();
        let ids = db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(data)));
        // A collection has more than one face. The page gets the first one.
        let mut info = ids.first().and_then(|id| db.face(*id)).cloned();
        for id in ids {
            db.remove_face(id);
        }
        let Some(mut info) = info.take() else { return Err(FontError::Invalid) };
        self.next_web += 1;
        let private = format!("{WEB_PREFIX}{}", self.next_web);
        info.families = vec![(private.clone(), fontdb::Language::English_UnitedStates)];
        let (weight, style, stretch) = (info.weight, info.style, info.stretch);
        let id = self.fonts.db_mut().push_face_info(info);
        // The face must have glyphs that the shaper can read.
        if self.fonts.get_font(id, weight).is_none() {
            self.fonts.db_mut().remove_face(id);
            return Err(FontError::Invalid);
        }
        self.web.insert(self.next_web, WebFont { face: id, family: face.family.to_string(), private, weight, style, stretch, ranges: face.unicode_ranges.to_vec() });
        Ok(WebFontId(self.next_web))
    }

    fn outline(&mut self, font: FontId, size: f32, text: &str, letter_spacing: f32, word_spacing: f32) -> Option<Vec<OutlineCommand>> {
        // The same glyphs and the same places as `draw_text` uses for a transform that is not a translation.
        let (glyphs, _) = self.layout(font, size, text, false);
        let mut out = Vec::new();
        let mut extra = 0.0f32;
        for (i, glyph) in glyphs.iter().enumerate() {
            let (key, _, _) = CacheKey::new(glyph.font_id, glyph.glyph_id, glyph.font_size, (0.0, 0.0), glyph.font_weight, glyph.cache_key_flags);
            let x = extra + glyph.x + glyph.font_size * glyph.x_offset;
            let y = glyph.y - glyph.font_size * glyph.y_offset;
            if let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) {
                out.extend(commands.iter().map(|command| match command {
                    Command::MoveTo(p) => OutlineCommand::MoveTo(x + p.x, y - p.y),
                    Command::LineTo(p) => OutlineCommand::LineTo(x + p.x, y - p.y),
                    Command::QuadTo(c, p) => OutlineCommand::QuadTo(x + c.x, y - c.y, x + p.x, y - p.y),
                    Command::CurveTo(c1, c2, p) => OutlineCommand::CurveTo(x + c1.x, y - c1.y, x + c2.x, y - c2.y, x + p.x, y - p.y),
                    Command::Close => OutlineCommand::Close,
                }));
            }
            if glyphs.get(i + 1).is_none_or(|next| next.start != glyph.start) {
                extra += letter_spacing;
                if matches!(text.get(glyph.start..glyph.end), Some(" " | "\u{a0}")) {
                    extra += word_spacing;
                }
            }
        }
        Some(out)
    }
    /// Removes the face from the database, and forgets the selections and the widths that used it.
    /// cosmic-text keeps the bytes of a face that it shaped: the reference backend does not free them.
    fn remove_font(&mut self, font: WebFontId) {
        let Some(web) = self.web.remove(&font.0) else { return };
        self.fonts.db_mut().remove_face(web.face);
        let widths = &mut self.widths;
        self.ids.retain(|key, id| {
            let uses = key.3.contains(&font);
            if uses {
                widths.retain(|(selection, _), _| *selection != id.0);
            }
            !uses
        });
        for selection in &mut self.selections {
            selection.web.retain(|id| *id != font);
        }
    }
}

/// Adds the outline of one glyph to the path. The outline has the y axis up. `x` and `y` are the pen position.
fn push_outline(path: &mut PathBuilder, commands: &[Command], x: f32, y: f32) {
    for command in commands {
        match command {
            Command::MoveTo(p) => path.move_to(x + p.x, y - p.y),
            Command::LineTo(p) => path.line_to(x + p.x, y - p.y),
            Command::QuadTo(c, p) => path.quad_to(x + c.x, y - c.y, x + p.x, y - p.y),
            Command::CurveTo(c1, c2, p) => path.cubic_to(x + c1.x, y - c1.y, x + c2.x, y - c2.y, x + p.x, y - p.y),
            Command::Close => path.close(),
        }
    }
}

/// `a * b / 255`, rounded.
fn mul255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

/// Blends one glyph image into the pixmap. `x` and `y` are the device position of the pen on the baseline.
fn blend_glyph(pixmap: &mut Pixmap, clip: Option<&Mask>, image: &SwashImage, x: i32, y: i32, color: Color) {
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let left = x + image.placement.left;
    let top = y - image.placement.top;
    let (image_width, image_height) = (image.placement.width as i32, image.placement.height as i32);
    let bytes = match image.content {
        SwashContent::Mask => 1,
        SwashContent::Color => 4,
        SwashContent::SubpixelMask => return,
    };
    if image.data.len() < (image_width * image_height) as usize * bytes {
        return;
    }
    let clip = clip.filter(|m| m.width() as i32 == width && m.height() as i32 == height).map(|m| m.data());
    let data = pixmap.data_mut();
    for row in 0..image_height {
        let py = top + row;
        if py < 0 || py >= height {
            continue;
        }
        for column in 0..image_width {
            let px = left + column;
            if px < 0 || px >= width {
                continue;
            }
            let pixel = (py * width + px) as usize;
            let source = (row * image_width + column) as usize * bytes;
            // The source color is not premultiplied.
            let (r, g, b, mut alpha) = match image.content {
                SwashContent::Mask => {
                    (u32::from(color.r), u32::from(color.g), u32::from(color.b), u32::from(image.data[source]))
                }
                _ => (
                    u32::from(image.data[source]),
                    u32::from(image.data[source + 1]),
                    u32::from(image.data[source + 2]),
                    u32::from(image.data[source + 3]),
                ),
            };
            alpha = mul255(alpha, u32::from(color.a));
            if let Some(clip) = clip {
                alpha = mul255(alpha, u32::from(clip[pixel]));
            }
            if alpha == 0 {
                continue;
            }
            let target = &mut data[pixel * 4..pixel * 4 + 4];
            let keep = 255 - alpha;
            target[0] = (mul255(r, alpha) + mul255(u32::from(target[0]), keep)) as u8;
            target[1] = (mul255(g, alpha) + mul255(u32::from(target[1]), keep)) as u8;
            target[2] = (mul255(b, alpha) + mul255(u32::from(target[2]), keep)) as u8;
            target[3] = (alpha + mul255(u32::from(target[3]), keep)) as u8;
        }
    }
}

/// True for the characters that `CosmicText::cjk_family` draws: Han, kana, Hangul, and their punctuation and full-width forms.
fn is_east_asian(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x303F | 0x3040..=0x30FF | 0x3100..=0x312F | 0x3130..=0x318F | 0x31A0..=0x31FF | 0x3200..=0x4DBF
        | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x323AF)
}
