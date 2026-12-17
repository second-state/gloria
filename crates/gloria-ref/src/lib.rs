//! The reference backend of Gloria.
//!
//! It implements the host interfaces of `gloria` with cosmic-text and tiny-skia:
//! `CosmicText` is the Text interface, `render` draws a display list, `FileNetwork` is the Network interface
//! for local files, and `ReplayNetwork` is the Network interface for a saved page. `media::RawMedia` is a Media interface
//! for tests.

mod entropy;
pub mod media;
mod net;
mod projection;
mod raster;
mod replay;
mod script;
mod text;
pub mod woff;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gloria::host::{FontId, FontMetrics, FontQuery, Glyph, TextHost};
use gloria::page::Page;

/// The network and the clock for tests are in `gloria`, so that the tests of `gloria` can use them.
pub use gloria::host::{ManualClock, ScriptedNetwork, ScriptedResponse};
pub use entropy::OsEntropy;
pub use gloria::host::TestEntropy;
pub use net::FileNetwork;
pub use replay::{ReplayClock, ReplayLog, ReplayNetwork};
pub use script::{run_script, settle};
pub use raster::render;
pub use text::{CosmicText, TextRun};

/// Writes a picture to a PNG file.
/// The host data of the engine of a page: the locale data of CLDR, the time zone files of the system, and a wall
/// clock with the time zone of the system. Give the result to `Page::set_engine_setup`.
pub fn engine_setup() -> gloria::page::EngineSetup {
    Box::new(|engine| {
        engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
        let zones = gloria_tzif::ZoneInfo::system();
        engine.set_clock(Box::new(gloria_tzif::LocalClock::new(zones.as_ref())));
        if let Some(zones) = zones {
            engine.set_time_zone_data(Box::new(zones));
        }
    })
}

/// The lines of the console log of a page, with the level before a line that is not a plain log line.
pub fn log_lines(page: &mut Page) -> Vec<String> {
    page.take_log().into_iter().map(|e| if e.level == gloria::page::LogLevel::Log { e.text } else { format!("[{:?}] {}", e.level, e.text) }).collect()
}

pub fn save_png(pixmap: &tiny_skia::Pixmap, path: &Path) -> std::io::Result<()> {
    let bytes = pixmap.encode_png().map_err(|error| std::io::Error::other(error.to_string()))?;
    std::fs::write(path, bytes)
}

/// Writes an image of the page to a PNG file.
pub fn save_image(image: &gloria::paint::Image, path: &Path) -> std::io::Result<()> {
    let mut pixmap = tiny_skia::Pixmap::new(image.width, image.height).ok_or_else(|| std::io::Error::other("the image is empty"))?;
    for (to, p) in pixmap.pixels_mut().iter_mut().zip(image.rgba.as_chunks::<4>().0) {
        *to = tiny_skia::ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
    }
    save_png(&pixmap, path)
}

/// A `CosmicText` that the page and the rasterizer share. The font ids of the display list come from this instance.
#[derive(Clone)]
pub struct SharedText(Rc<RefCell<CosmicText>>);

impl SharedText {
    pub fn new(text: CosmicText) -> SharedText {
        SharedText(Rc::new(RefCell::new(text)))
    }
}

impl TextHost for SharedText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        self.0.borrow_mut().font(query)
    }
    fn font_with(&mut self, query: &FontQuery, settings: &gloria::host::FontSettings) -> FontId {
        self.0.borrow_mut().font_with(query, settings)
    }
    fn font_abilities(&self) -> gloria::host::FontAbilities {
        self.0.borrow().font_abilities()
    }
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics {
        self.0.borrow_mut().metrics(font, size)
    }
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.0.borrow_mut().measure(font, size, text)
    }
    fn shape(&mut self, font: FontId, size: f32, text: &str) -> Vec<Glyph> {
        self.0.borrow_mut().shape(font, size, text)
    }
    fn font_formats(&self) -> gloria::host::FontFormats {
        self.0.borrow().font_formats()
    }
    fn add_font(&mut self, face: &gloria::host::WebFontFace, bytes: &[u8]) -> Result<gloria::host::WebFontId, gloria::host::FontError> {
        self.0.borrow_mut().add_font(face, bytes)
    }
    fn cap_height(&mut self, font: FontId, size: f32) -> f32 {
        self.0.borrow_mut().cap_height(font, size)
    }
    fn average_width(&mut self, font: FontId, size: f32) -> f32 {
        self.0.borrow_mut().average_width(font, size)
    }
    fn remove_font(&mut self, font: gloria::host::WebFontId) {
        self.0.borrow_mut().remove_font(font)
    }    fn outline(&mut self, font: FontId, size: f32, text: &str, letter_spacing: f32, word_spacing: f32) -> Option<Vec<gloria::host::OutlineCommand>> {
        self.0.borrow_mut().outline(font, size, text, letter_spacing, word_spacing)
    }
}

/// Loads a document into a page and pumps the page until no request is open.
pub fn load_page(page: &mut Page, html: &str, base_url: &str) {
    page.load_html(html, base_url);
    // A sheet can import a sheet, and a style can name an image: each pump can start new requests.
    for _ in 0..64 {
        let pump = page.pump();
        if !pump.loading && !pump.needs_paint {
            break;
        }
    }
}

/// Draws the viewport of a page. `text` is the Text interface that the page uses.
pub fn render_page(page: &Page, text: &SharedText) -> tiny_skia::Pixmap {
    let viewport = page.viewport();
    let images = |id| page.image(id);
    render(page.display_list(), &images, &mut text.0.borrow_mut(), viewport.width, viewport.height, viewport.device_pixel_ratio)
}
