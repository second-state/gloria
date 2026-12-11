//! The font that the WOFF2 decoder of `gloria` makes is a font for cosmic-text: it loads, it gives its metrics,
//! and it draws a glyph. The file is `crates/gloria/tests/fonts/test.woff2` (see `crates/gloria/tests/woff2.rs`).

use cosmic_text::{fontdb, Attrs, AttrsList, BufferLine, Ellipsize, Family, FontSystem, Hinting, LineEnding, Shaping, SwashCache, Wrap};

fn load(sfnt: Vec<u8>) -> FontSystem {
    let mut db = fontdb::Database::new();
    db.load_font_data(sfnt);
    FontSystem::new_with_locale_and_db("en-US".to_string(), db)
}

#[test]
fn cosmic_text_uses_a_decoded_font() {
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../gloria/tests/fonts/test.woff2")).unwrap();
    let sfnt = gloria::woff2::decode(&file, 1 << 20).unwrap();
    let mut fonts = load(sfnt);
    let names: Vec<String> = fonts.db().faces().map(|face| face.families[0].0.clone()).collect();
    assert_eq!(names, ["Gloria Test"]);

    // `A` is glyph 1: a triangle with the corners (100, 0), (500, 0), and (300, 700), and the advance 510, in a
    // font with 1000 units for each em. `J` is glyph 10; it has no advance of its own, so it has the last
    // advance of the hmtx table, 590. The hmtx table and the glyf table of the file have a transform.
    let attrs = Attrs::new().family(Family::Name("Gloria Test"));
    let mut line = BufferLine::new("AJ", LineEnding::None, AttrsList::new(&attrs), Shaping::Advanced);
    let lines = line.layout(&mut fonts, 100.0, None, Wrap::None, Ellipsize::None, None, 8, Hinting::Disabled);
    let glyphs = &lines[0].glyphs;
    assert_eq!(glyphs.iter().map(|glyph| glyph.glyph_id).collect::<Vec<_>>(), [1, 10]);
    assert!((glyphs[0].w - 51.0).abs() < 0.01 && (glyphs[1].w - 59.0).abs() < 0.01, "{} {}", glyphs[0].w, glyphs[1].w);

    let mut swash = SwashCache::new();
    let physical = glyphs[0].physical((0.0, 0.0), 1.0);
    let image = swash.get_image(&mut fonts, physical.cache_key).clone().expect("the glyph has an image");
    assert_eq!((image.placement.left, image.placement.top), (10, 70));
    assert_eq!((image.placement.width, image.placement.height), (40, 70));
    // The triangle covers half of its box.
    let covered = image.data.iter().filter(|&&alpha| alpha > 127).count();
    assert!((1300..1500).contains(&covered), "{covered} pixels of 2800");
}

/// Loads each WOFF2 file of the directory that `GLORIA_WOFF2_SAMPLES` names, and draws some of its glyphs.
#[test]
fn samples() {
    let Ok(dir) = std::env::var("GLORIA_WOFF2_SAMPLES") else { return };
    let (mut files, mut images) = (0, 0);
    for item in std::fs::read_dir(&dir).unwrap() {
        let path = item.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "woff2") {
            continue;
        }
        let sfnt = gloria::woff2::decode(&std::fs::read(&path).unwrap(), 64 << 20).unwrap_or_else(|error| panic!("{path:?}: {error}"));
        let mut fonts = load(sfnt);
        let Some(face) = fonts.db().faces().next() else { panic!("{path:?}: cosmic-text does not load the font") };
        let family = face.families[0].0.clone();
        files += 1;
        let attrs = Attrs::new().family(Family::Name(&family)).weight(face.weight).style(face.style).stretch(face.stretch);
        let mut line = BufferLine::new("Agx0+", LineEnding::None, AttrsList::new(&attrs), Shaping::Advanced);
        let lines = line.layout(&mut fonts, 64.0, None, Wrap::None, Ellipsize::None, None, 8, Hinting::Disabled);
        let mut swash = SwashCache::new();
        for glyph in lines.iter().flat_map(|line| &line.glyphs) {
            if glyph.glyph_id != 0 && swash.get_image(&mut fonts, glyph.physical((0.0, 0.0), 1.0).cache_key).is_some() {
                images += 1;
            }
        }
    }
    println!("{files} fonts loaded, {images} glyphs drawn");
    assert!(files > 0 && images > 0);
}
