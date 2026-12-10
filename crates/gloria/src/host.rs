//! The host interfaces. Gloria defines them. The host implements them.
//!
//! Paint is not a trait: the host reads the display list (`crate::paint::DisplayList`) and draws it.
//! Locale data is an interface of the engine (`gloria_js::LocaleData`).

/// One font selection: a list of families with a weight and a style. The host makes the id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct FontId(pub u32);

/// What the page asks for when it selects a font.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontQuery<'a> {
    /// The families in order of preference. The generic names are `serif`, `sans-serif`, `monospace`, `cursive`,
    /// `fantasy`, and `system-ui`.
    pub families: &'a [String],
    /// 100 to 900.
    pub weight: u16,
    pub italic: bool,
}

/// The metrics of a font at one size, in CSS pixels. All numbers are positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub x_height: f32,
}

/// One glyph of a shaped text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    /// The position relative to the left end of the baseline.
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    /// The byte offset in the text of the first character of this glyph.
    pub cluster: u32,
    /// The host's number for the font face that has this glyph. A fallback font has a different number.
    pub face: u32,
}

/// The Text interface: font selection, text measurement, glyphs.
pub trait TextHost {
    /// Selects a font. The same query must return the same id.
    /// The host does the fallback for characters that the first family does not have.
    fn font(&mut self, query: &FontQuery) -> FontId;
    /// The metrics of the first font of the selection at this size.
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics;
    /// The advance width of the text on one line. The text has no line breaks.
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32;
    /// The positions of the glyphs. The default returns an empty list: then the host shapes the string again at paint time.
    fn shape(&mut self, _font: FontId, _size: f32, _text: &str) -> Vec<Glyph> {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Document,
    StyleSheet,
    Image,
    Script,
    Font,
    Other,
}

#[derive(Clone, Debug)]
pub struct Request {
    /// An absolute URL.
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub kind: ResourceKind,
}

impl Request {
    pub fn get(url: &str, kind: ResourceKind) -> Request {
        Request {
            url: url.to_string(),
            method: "GET".to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            kind,
        }
    }
}

#[derive(Clone, Debug)]
pub enum NetworkEvent {
    /// The start of a response. `url` is the URL after redirects.
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        url: String,
    },
    /// A part of the body.
    Data(Vec<u8>),
    /// The end of the body.
    Done,
    /// The request failed. No other event follows.
    Error(String),
}

/// The Network interface: requests and responses. There is no async runtime: the page calls `poll`.
pub trait Network {
    /// Starts a request. The function returns immediately.
    fn start(&mut self, id: RequestId, request: Request);
    /// Stops a request. No event for this id follows.
    fn cancel(&mut self, id: RequestId);
    /// Returns the next event that is ready, or `None`. The function does not block.
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)>;
}

/// The Clock interface.
pub trait Clock {
    /// Monotonic time in milliseconds.
    fn now(&self) -> f64;
}

/// A network that fails each request. Use it for pages that have no sub-resources.
pub struct NoNetwork {
    failed: Vec<RequestId>,
}

impl NoNetwork {
    pub fn new() -> NoNetwork {
        NoNetwork { failed: Vec::new() }
    }
}

impl Default for NoNetwork {
    fn default() -> Self {
        Self::new()
    }
}

impl Network for NoNetwork {
    fn start(&mut self, id: RequestId, _request: Request) {
        self.failed.push(id);
    }
    fn cancel(&mut self, id: RequestId) {
        self.failed.retain(|r| *r != id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let id = self.failed.pop()?;
        Some((id, NetworkEvent::Error("there is no network".to_string())))
    }
}

/// A clock that uses `std::time::Instant`.
pub struct StdClock(std::time::Instant);

impl StdClock {
    pub fn new() -> StdClock {
        StdClock(std::time::Instant::now())
    }
}

impl Default for StdClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for StdClock {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// A Text implementation for tests. Each character has a fixed width, so the results do not depend on fonts.
///
/// A character is 0.5 em wide. A wide character (CJK) is 1 em wide. The ascent is 0.8 em and the descent is 0.2 em.
pub struct FixedText {
    queries: Vec<(Vec<String>, u16, bool)>,
}

impl FixedText {
    pub fn new() -> FixedText {
        FixedText {
            queries: Vec::new(),
        }
    }
    pub fn char_width(c: char, size: f32) -> f32 {
        if crate::layout::linebreak::is_wide(c) {
            size
        } else if (c as u32) < 0x20 || crate::layout::linebreak::is_zero_width(c) {
            0.0
        } else {
            size * 0.5
        }
    }
}

impl Default for FixedText {
    fn default() -> Self {
        Self::new()
    }
}

impl TextHost for FixedText {
    fn font(&mut self, query: &FontQuery) -> FontId {
        let key = (query.families.to_vec(), query.weight, query.italic);
        if let Some(i) = self.queries.iter().position(|q| *q == key) {
            return FontId(i as u32);
        }
        self.queries.push(key);
        FontId(self.queries.len() as u32 - 1)
    }
    fn metrics(&mut self, _font: FontId, size: f32) -> FontMetrics {
        FontMetrics {
            ascent: size * 0.8,
            descent: size * 0.2,
            line_gap: 0.0,
            x_height: size * 0.5,
        }
    }
    fn measure(&mut self, _font: FontId, size: f32, text: &str) -> f32 {
        text.chars().map(|c| FixedText::char_width(c, size)).sum()
    }
}
