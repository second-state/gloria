//! The reference backend of Gloria.
//!
//! It implements the host interfaces of `gloria` with cosmic-text and tiny-skia:
//! `CosmicText` is the Text interface, `render` draws a display list, and `FileNetwork` is the Network interface
//! for local files.

mod net;
mod raster;
mod text;

use std::path::Path;

pub use net::FileNetwork;
pub use raster::render;
pub use text::{CosmicText, TextRun};

/// Writes a picture to a PNG file.
pub fn save_png(pixmap: &tiny_skia::Pixmap, path: &Path) -> std::io::Result<()> {
    let bytes = pixmap.encode_png().map_err(|error| std::io::Error::other(error.to_string()))?;
    std::fs::write(path, bytes)
}
