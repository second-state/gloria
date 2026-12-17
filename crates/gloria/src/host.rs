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
    /// The fonts of the page that the selection can use: the ids that `TextHost::add_font` gave for families
    /// of `families`. A family of the page comes before a font of the system with the same name. The first
    /// font of the list that has a character draws it. The page gives only the faces whose
    /// weight and style are the best match for the query. The list is empty for a page without web fonts.
    pub web_fonts: &'a [WebFontId],
}

/// The font properties of CSS that are not in `FontQuery` (`TextHost::font_with`). `default` has the initial values.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSettings {
    /// The width of the glyphs in percent (`font-stretch`): 50 is ultra-condensed, and 100 is normal.
    pub width: f32,
    /// The OpenType features in order: the tag and the value. A later entry of a tag replaces an earlier one. The
    /// list has the features of `font-kerning`, of `font-variant`, and of `font-feature-settings`.
    pub features: Vec<([u8; 4], u32)>,
    /// The axes of a variable font (`font-variation-settings`).
    pub variations: Vec<([u8; 4], f32)>,
    /// A variable font selects its optical size from the size of the text (`font-optical-sizing`).
    pub optical_size: bool,
    pub synthesis: FontSynthesis,
}

impl Default for FontSettings {
    fn default() -> FontSettings {
        let synthesis = FontSynthesis { weight: true, style: true, small_caps: true };
        FontSettings { width: 100.0, features: Vec::new(), variations: Vec::new(), optical_size: true, synthesis }
    }
}

/// What the host can make if a font does not have it (`font-synthesis`): bold glyphs, oblique glyphs, and small
/// capitals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSynthesis {
    pub weight: bool,
    pub style: bool,
    pub small_caps: bool,
}

/// The parts of `FontSettings` that a host reads (`TextHost::font_abilities`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FontAbilities(pub u8);

impl FontAbilities {
    pub const NONE: FontAbilities = FontAbilities(0);
    pub const WIDTH: FontAbilities = FontAbilities(1);
    pub const FEATURES: FontAbilities = FontAbilities(2);
    pub const VARIATIONS: FontAbilities = FontAbilities(4);
    pub const OPTICAL_SIZE: FontAbilities = FontAbilities(8);
    pub const SYNTHESIS: FontAbilities = FontAbilities(16);

    pub fn contains(self, other: FontAbilities) -> bool {
        other.0 != 0 && self.0 & other.0 == other.0
    }

    pub fn with(self, other: FontAbilities) -> FontAbilities {
        FontAbilities(self.0 | other.0)
    }
}

/// One font file of a page that the host has (`TextHost::add_font`). The host makes the id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WebFontId(pub u32);

/// A set of formats of font files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FontFormats(pub u8);

impl FontFormats {
    pub const NONE: FontFormats = FontFormats(0);
    /// A TrueType or OpenType file (`format("truetype")`, `format("opentype")`).
    pub const SFNT: FontFormats = FontFormats(1);
    /// WOFF 1 (`format("woff")`): the tables have the compression of zlib.
    pub const WOFF: FontFormats = FontFormats(2);
    /// WOFF 2 (`format("woff2")`): the tables have the compression of Brotli.
    pub const WOFF2: FontFormats = FontFormats(4);

    pub fn contains(self, other: FontFormats) -> bool {
        other.0 != 0 && self.0 & other.0 == other.0
    }

    pub fn with(self, other: FontFormats) -> FontFormats {
        FontFormats(self.0 | other.0)
    }
}

/// The descriptors of the `@font-face` rule of a font file that the page gives to the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebFontFace<'a> {
    /// The family name of the rule. A `FontQuery` names the family with the same text; the comparison ignores
    /// the case. The name in the file does not count.
    pub family: &'a str,
    /// The range of weights of the rule, 1 to 1000. The two numbers are equal for a rule with one weight.
    pub weight: (u16, u16),
    pub italic: bool,
    /// The characters that the font draws: each range has its first and its last code point. The font does not
    /// draw a character outside of the ranges, also if the file has a glyph for it.
    pub unicode_ranges: &'a [(u32, u32)],
}

/// Why the host did not add a font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    /// The host does not add fonts, or it does not read this format.
    NotSupported,
    /// The bytes are not a font file that the host can use.
    Invalid,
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

/// One command of the outline of a text (`TextHost::outline`). The coordinates are CSS pixels. The origin is the
/// left end of the baseline, and y grows down. A point is absolute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineCommand {
    /// Starts a contour at a point.
    MoveTo(f32, f32),
    LineTo(f32, f32),
    /// A quadratic curve: the control point and the end point.
    QuadTo(f32, f32, f32, f32),
    /// A cubic curve: the two control points and the end point.
    CurveTo(f32, f32, f32, f32, f32, f32),
    /// Ends the contour with a line to its first point.
    Close,
}

/// The Text interface: font selection, text measurement, glyphs.
pub trait TextHost {
    /// Selects a font. The same query must return the same id.
    /// The host does the fallback for characters that the first family does not have.
    fn font(&mut self, query: &FontQuery) -> FontId;
    /// Selects a font with font properties that do not have their initial values. The same query with the same
    /// settings must return the same id. The page calls it only if `font_abilities` is not empty. The default
    /// ignores the settings.
    fn font_with(&mut self, query: &FontQuery, _settings: &FontSettings) -> FontId {
        self.font(query)
    }
    /// The parts of the settings that `font_with` reads. `CSS.supports` is false for a font property whose part is
    /// not in the set. The default is the empty set.
    fn font_abilities(&self) -> FontAbilities {
        FontAbilities::NONE
    }
    /// The page implements this for `font-size-adjust`. A host does not.
    #[doc(hidden)]
    fn adjusted(&mut self, font: FontId, _ex_height: f32) -> FontId {
        font
    }
    /// The metrics of the first font of the selection at this size.
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics;
    /// The height of the capital letters of that font (`text-box-edge: cap`). The default is the ascent.
    fn cap_height(&mut self, font: FontId, size: f32) -> f32 {
        self.metrics(font, size).ascent
    }
    /// The width of one character of a text field (`size`, `cols`): the advance of the letter x in the first font of
    /// the selection, as in Chrome. If that font has no x, it is one half of the ascent. The default measures an x, which
    /// can come from a fallback font.
    fn average_width(&mut self, font: FontId, size: f32) -> f32 {
        self.measure(font, size, "x")
    }
    /// The advance width of the text on one line. The text has no line breaks.
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32;
    /// The positions of the glyphs. The default returns an empty list: then the host shapes the string again at paint time.
    fn shape(&mut self, _font: FontId, _size: f32, _text: &str) -> Vec<Glyph> {
        Vec::new()
    }
    /// The formats of font files that `add_font` reads. The page asks for a file of an `@font-face` rule only if
    /// its format is in the set. The default is the empty set: the page loads no web font, and text has the
    /// fonts of the host.
    fn font_formats(&self) -> FontFormats {
        FontFormats::NONE
    }
    /// Adds a font file of a page. The bytes come from the network and are not trusted. After `Ok`, a
    /// `FontQuery` with the id in `web_fonts` selects the font; the page lays out its text again. The host
    /// keeps the font until `remove_font`.
    fn add_font(&mut self, _face: &WebFontFace, _bytes: &[u8]) -> Result<WebFontId, FontError> {
        Err(FontError::NotSupported)
    }
    /// Removes a font: its document went away, or its rule did. No later query has the id.
    fn remove_font(&mut self, _font: WebFontId) {}
    /// The outlines of the glyphs of a text on one line, as the host draws the text at this size. The 2D
    /// context of a canvas fills or strokes them (`fillText`, `strokeText`): the engine draws a canvas itself,
    /// so it needs the shapes of the glyphs. The page also clips a background to them (`background-clip: text`),
    /// and an underline has gaps where they cross it (`text-decoration-skip-ink`).
    /// The text can start with U+202E: then its characters go from right to left. The fill rule is `nonzero`. `letter_spacing` is the space after
    /// each character and `word_spacing` is the more space after each space character, as for
    /// `DisplayItem::Text`. A glyph without an outline (a color glyph, for example) gives no command.
    /// The default returns `None`: the host gives no outlines, the text of a canvas does not show, and a text
    /// with a clipped background has one color.
    fn outline(&mut self, _font: FontId, _size: f32, _text: &str, _letter_spacing: f32, _word_spacing: f32) -> Option<Vec<OutlineCommand>> {
        None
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
    /// The file of an `audio` element or of a `video` element (`MediaHost`).
    Audio,
    Video,
    /// The file of a `track` element.
    Track,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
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

/// The server of a network stream (`Network::open_stream`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamTarget {
    /// The name of the server in ASCII, an IPv4 address, or an IPv6 address without brackets.
    pub host: String,
    pub port: u16,
    /// True: the stream is a TLS connection to `host`, and the host checks the certificate. The host offers no
    /// protocol with ALPN, or only `http/1.1`.
    pub tls: bool,
}

/// The Network interface: requests and responses. There is no async runtime: the page calls `poll`.
pub trait Network {
    /// Starts a request. The function returns immediately.
    fn start(&mut self, id: RequestId, request: Request);
    /// Stops a request. No event for this id follows.
    fn cancel(&mut self, id: RequestId);
    /// Returns the next event that is ready, or `None`. The function does not block.
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)>;
    /// Opens a network stream to a server for a `WebSocket`: a TCP connection, with TLS if `target.tls` is true.
    /// The function returns immediately. The page does the WebSocket protocol.
    ///
    /// False: the host does not support network streams or refuses this one. The `WebSocket` then fails as it does
    /// for a server that does not answer. The default is false.
    ///
    /// The bytes of the server come from `poll` as `NetworkEvent::Data`. `Done` says that the server closed the
    /// stream, and `Error` says that the connection failed. `cancel` closes the stream after the bytes that
    /// `write_stream` took.
    fn open_stream(&mut self, _id: RequestId, _target: &StreamTarget) -> bool {
        false
    }
    /// Sends bytes to the server of a network stream. The function does not block. The result is the number of
    /// bytes that the host took: 0 while the host connects or while the stream is full. The page keeps the other
    /// bytes and gives them again in a later `Page::pump`.
    fn write_stream(&mut self, _id: RequestId, _bytes: &[u8]) -> usize {
        0
    }
}

/// A player: one media file that the host plays for one `audio` or `video` element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerId(pub u64);

/// The answer of `MediaHost::can_play` (`HTMLMediaElement.canPlayType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanPlay {
    #[default]
    No,
    Maybe,
    Probably,
}

/// The file that a player plays.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaSource {
    /// The URL of the file. The host must not make a request for it: `MediaFile` has the bytes.
    pub url: String,
    /// The MIME type of the response, or the `type` attribute of the `source` element, or the empty text. A server
    /// can give a wrong type.
    pub mime_type: String,
    /// True for a `video` element. An `audio` element shows no frame.
    pub video: bool,
}

/// A command of the page for a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    /// The position moves from now, as soon as the host has the data for it.
    Play,
    Pause,
    /// Go to a position in seconds. The host answers with `MediaEvent::Seeked`. It does not change if the player
    /// plays. A loop is a seek to 0.
    Seek(f64),
    /// The speed: 1 is the usual speed, and 0 holds the position. `preserves_pitch`: the host corrects the pitch.
    Rate { rate: f64, preserves_pitch: bool },
    /// The volume of the sound from 0 to 1. A muted element has the volume 0.
    Volume(f64),
}

/// How much data a player has at its position (`HTMLMediaElement.readyState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MediaReady {
    /// The data for the position, and not for the time after it. A player that plays waits.
    Current,
    /// The data for the position and for a time after it.
    Future,
    /// The host thinks that it can play to the end without a stop.
    Enough,
}

/// An event of a player (`MediaHost::poll`).
#[derive(Clone, Debug, PartialEq)]
pub enum MediaEvent {
    /// The first event of a player: the duration in seconds (infinite for a stream without an end), and the size of
    /// the video in CSS pixels, or 0 and 0 for a file without a video. A later event changes the values.
    Metadata { duration: f64, width: u32, height: u32 },
    Ready(MediaReady),
    /// The player is at the position of the last `MediaCommand::Seek`, and `frame` gives the frame of it.
    Seeked,
    /// A player that plays came to the end of the file. The position is the duration.
    Ended,
    /// The host cannot play the file. The text goes to `video.error.message`. No other event follows.
    Error(String),
}

/// A frame of a video: the pixels in sRGB with 8 bits for each part, not premultiplied.
#[derive(Clone, PartialEq)]
pub struct MediaFrame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
    /// The position in seconds at which the frame starts.
    pub time: f64,
    /// The position in seconds of the next frame. Infinite: there is none. The page asks for the next frame at it.
    pub until: f64,
}

pub use crate::media::file::{MediaFile, MediaRead};

/// The Media interface: the decoders of audio and video, the clock of a player, and the output of the sound.
/// `gloria` decodes no media. A host that plays media gives this interface with `Page::set_media_host`. Without it, a
/// page works as in a browser that supports no format.
///
/// The page makes the requests for the file, so the policies of the document apply to them, and the host reads the
/// bytes from `MediaFile` in `poll`. No function blocks, and no function calls the page. If a thread of the host has
/// something new (a decoded part, the end of the sound), the host calls `Page::pump`.
///
/// Do not trust the bytes of a file: they come from the network.
pub trait MediaHost {
    /// Can the host play a file with this MIME type? The text is the argument of `canPlayType`, or the `type`
    /// attribute of a `source` element: it can have the parameter `codecs`.
    fn can_play(&self, mime_type: &str) -> CanPlay;
    /// Makes a player. False: the host does not play this file.
    fn open(&mut self, player: PlayerId, source: &MediaSource) -> bool;
    /// The next event of a player, or `None`. The page calls it in `Page::pump` after new bytes came and while the
    /// player plays, seeks, or waits. Read the bytes of the file here.
    fn poll(&mut self, player: PlayerId, file: &mut MediaFile) -> Option<MediaEvent>;
    fn command(&mut self, player: PlayerId, command: MediaCommand);
    /// The position of the player in seconds: the clock of the sound, if the file has sound.
    fn position(&mut self, player: PlayerId) -> f64;
    /// The frame of the position, or `None` if there is no frame or no new frame since the last call.
    fn frame(&mut self, _player: PlayerId) -> Option<MediaFrame> {
        None
    }
    /// The end of a player. No call for it follows.
    fn close(&mut self, player: PlayerId);
}

/// The Clock interface.
pub trait Clock {
    /// Monotonic time in milliseconds.
    fn now(&self) -> f64;
    /// The time of day in seconds since 1970-01-01T00:00:00Z. The page uses it for the expiry of cookies.
    /// The default reads the clock of the system.
    fn unix_time(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

/// The Entropy interface: the source of the bytes that a script cannot predict.
///
/// `crypto.getRandomValues`, `crypto.randomUUID`, the seed of `Math.random`, the boundary of a multipart body,
/// the names of `blob:` URLs, and the secret of the clock of the scripts (`script_time`) use it. Pages make
/// session tokens and nonces from these bytes. Thus the host must give bytes from the random number generator of
/// the operating system or of the hardware. A counter, the time, or a generator with a seed of the program is not
/// sufficient.
pub trait Entropy {
    /// Fills `bytes` with random bytes. The function does not fail: a host that cannot give entropy must not
    /// start a page.
    fn fill(&mut self, bytes: &mut [u8]);
}

/// A source of bytes for tests. The bytes are the same in each run, so a test gives the same result each time.
/// It is not random: do not use it in a product.
#[derive(Clone)]
pub struct TestEntropy(u64);

impl TestEntropy {
    pub fn new() -> TestEntropy {
        TestEntropy(0x9E37_79B9_7F4A_7C15)
    }
}

impl Default for TestEntropy {
    fn default() -> Self {
        Self::new()
    }
}

impl Entropy for TestEntropy {
    fn fill(&mut self, bytes: &mut [u8]) {
        for b in bytes {
            // xorshift64.
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *b = (self.0 >> 32) as u8;
        }
    }
}

/// The clipboard of the host. The page calls it for cut, copy, and paste in a text control, in an editing host,
/// and for a copy of the selection of the document.
/// A page without a clipboard keeps the text in itself.
pub trait Clipboard {
    /// The text of the clipboard, or `None` if the clipboard has no text.
    fn read_text(&mut self) -> Option<String>;
    fn write_text(&mut self, text: &str);
    /// The HTML of the clipboard, or `None` if the clipboard has no HTML. The page gives it to the `paste`
    /// event, and an editing host takes it. The default has no HTML.
    fn read_html(&mut self) -> Option<String> {
        None
    }
    /// The HTML of a copy of the selection of the document. It comes after `write_text` for the same copy.
    /// The default does nothing.
    fn write_html(&mut self, _html: &str) {}
    /// A script of the document with this URL asks for the content of the clipboard (`navigator.clipboard`), and
    /// the user acted in the document less than five seconds ago. False refuses the read. A host can ask the
    /// user here; it must not call the page. The default refuses the read: the clipboard of a system can have a
    /// secret of another program.
    fn allow_script_read(&mut self, _url: &str) -> bool {
        false
    }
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
/// The outline of a character is the rectangle from the baseline to the ascent with the width of the character.
/// A space has no outline.
///
/// `FixedText::with_web_fonts` makes a host that adds the fonts of a page. A font is valid if its bytes start with
/// the tag of a TrueType or OpenType file, or with `wOFF`. A character that a font of the query draws is 1 em
/// wide, so a test sees which text has a web font. All clones share the fonts: a test keeps a clone and reads
/// `web_fonts`.
#[derive(Clone)]
pub struct FixedText {
    queries: Vec<(Vec<String>, u16, bool, Vec<WebFontId>)>,
    formats: FontFormats,
    fonts: std::rc::Rc<std::cell::RefCell<FixedFonts>>,
}

#[derive(Default)]
struct FixedFonts {
    next: u32,
    /// The id, the family, the weight range, the style, the ranges, and the number of bytes of each font.
    faces: Vec<FixedFont>,
}

/// A font that a `FixedText` has.
#[derive(Clone, Debug, PartialEq)]
pub struct FixedFont {
    pub id: WebFontId,
    pub family: String,
    pub weight: (u16, u16),
    pub italic: bool,
    pub unicode_ranges: Vec<(u32, u32)>,
    pub bytes: usize,
}

impl FixedText {
    pub fn new() -> FixedText {
        FixedText { queries: Vec::new(), formats: FontFormats::NONE, fonts: Default::default() }
    }
    /// A host that adds the fonts of a page in the TrueType, OpenType, and WOFF formats.
    pub fn with_web_fonts() -> FixedText {
        FixedText { formats: FontFormats::SFNT.with(FontFormats::WOFF), ..FixedText::new() }
    }
    /// The fonts that the host has now.
    pub fn web_fonts(&self) -> Vec<FixedFont> {
        self.fonts.borrow().faces.clone()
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
        let key = (query.families.to_vec(), query.weight, query.italic, query.web_fonts.to_vec());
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
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        let web = self.queries.get(font.0 as usize).map(|q| q.3.as_slice()).unwrap_or(&[]);
        if web.is_empty() {
            return text.chars().map(|c| FixedText::char_width(c, size)).sum();
        }
        let fonts = self.fonts.borrow();
        let drawn = |c: char| {
            let has = |f: &&FixedFont| web.contains(&f.id) && f.unicode_ranges.iter().any(|(first, last)| (*first..=*last).contains(&(c as u32)));
            fonts.faces.iter().any(|f| has(&f))
        };
        text.chars().map(|c| if drawn(c) && FixedText::char_width(c, size) > 0.0 { size } else { FixedText::char_width(c, size) }).sum()
    }
    fn font_formats(&self) -> FontFormats {
        self.formats
    }
    fn add_font(&mut self, face: &WebFontFace, bytes: &[u8]) -> Result<WebFontId, FontError> {
        let format = match bytes.get(..4) {
            Some([0, 1, 0, 0] | b"OTTO" | b"true") => FontFormats::SFNT,
            Some(b"wOFF") => FontFormats::WOFF,
            Some(b"wOF2") => FontFormats::WOFF2,
            _ => return Err(FontError::Invalid),
        };
        if !self.formats.contains(format) {
            return Err(FontError::NotSupported);
        }
        let mut fonts = self.fonts.borrow_mut();
        fonts.next += 1;
        let id = WebFontId(fonts.next);
        fonts.faces.push(FixedFont { id, family: face.family.to_string(), weight: face.weight, italic: face.italic, unicode_ranges: face.unicode_ranges.to_vec(), bytes: bytes.len() });
        Ok(id)
    }
    fn remove_font(&mut self, font: WebFontId) {
        self.fonts.borrow_mut().faces.retain(|f| f.id != font);
    }
    fn outline(&mut self, font: FontId, size: f32, text: &str, letter_spacing: f32, word_spacing: f32) -> Option<Vec<OutlineCommand>> {
        let mut out = Vec::new();
        let mut x = 0.0;
        let mut buffer = [0u8; 4];
        // U+202E at the start has no glyph.
        for c in text.strip_prefix('\u{202e}').unwrap_or(text).chars() {
            let width = self.measure(font, size, c.encode_utf8(&mut buffer));
            if width > 0.0 && !gloria_js::unicode::is_white_space(c) {
                let top = -size * 0.8;
                out.extend([OutlineCommand::MoveTo(x, top), OutlineCommand::LineTo(x + width, top), OutlineCommand::LineTo(x + width, 0.0), OutlineCommand::LineTo(x, 0.0), OutlineCommand::Close]);
            }
            x += width + letter_spacing + if matches!(c, ' ' | '\u{a0}') { word_spacing } else { 0.0 };
        }
        Some(out)
    }
}

/// A clock for tests. The test moves the time. All clones show the same time.
#[derive(Clone, Default)]
pub struct ManualClock(std::rc::Rc<std::cell::Cell<f64>>);

impl ManualClock {
    pub fn new() -> ManualClock {
        ManualClock::default()
    }
    /// Moves the time forward by a number of milliseconds.
    pub fn advance(&self, milliseconds: f64) {
        self.0.set(self.0.get() + milliseconds);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> f64 {
        self.0.get()
    }
    /// 2026-01-01T00:00:00Z plus the time of the clock.
    fn unix_time(&self) -> i64 {
        1_767_225_600 + (self.0.get() / 1000.0) as i64
    }
}

/// A response of a `ScriptedNetwork`.
#[derive(Clone, Debug)]
pub struct ScriptedResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The request fails with this message. The other fields are not used.
    pub error: Option<String>,
    /// The URL that the response reports, as a host does that follows redirects itself. `None`: the URL of the request.
    pub url: Option<String>,
}

impl ScriptedResponse {
    pub fn new(status: u16, content_type: &str, body: &[u8]) -> ScriptedResponse {
        let headers = if content_type.is_empty() { Vec::new() } else { vec![("Content-Type".to_string(), content_type.to_string())] };
        ScriptedResponse { status, headers, body: body.to_vec(), error: None, url: None }
    }
    /// A response with status 200 and an HTML document in UTF-8.
    pub fn html(body: &str) -> ScriptedResponse {
        ScriptedResponse::new(200, "text/html; charset=utf-8", body.as_bytes())
    }
    /// A redirect response with a `Location` header.
    pub fn redirect(status: u16, location: &str) -> ScriptedResponse {
        ScriptedResponse::new(status, "", b"").header("Location", location)
    }
    /// A request that fails.
    pub fn error(message: &str) -> ScriptedResponse {
        ScriptedResponse { status: 0, headers: Vec::new(), body: Vec::new(), error: Some(message.to_string()), url: None }
    }
    /// Makes the response report another URL than the URL of the request.
    pub fn at(mut self, url: &str) -> ScriptedResponse {
        self.url = Some(url.to_string());
        self
    }
    /// Adds a header.
    pub fn header(mut self, name: &str, value: &str) -> ScriptedResponse {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

#[derive(Default)]
struct Scripted {
    responses: Vec<(String, String, ScriptedResponse)>,
    requests: Vec<Request>,
    held: Vec<(String, String)>,
    /// The requests that are open because of `hold`.
    waiting: Vec<(RequestId, Request)>,
    events: std::collections::VecDeque<(RequestId, NetworkEvent)>,
}

/// A network in memory, for tests: a table from a method and a URL to a response. It records each request.
/// It does not follow redirects: the page does. All clones share one table, so a test keeps a clone and gives
/// the other one to the page.
#[derive(Clone, Default)]
pub struct ScriptedNetwork(std::rc::Rc<std::cell::RefCell<Scripted>>);

impl ScriptedNetwork {
    pub fn new() -> ScriptedNetwork {
        ScriptedNetwork::default()
    }

    /// Sets the response for a method and a URL. The URL is compared without its fragment.
    pub fn respond(&self, method: &str, url: &str, response: ScriptedResponse) {
        let mut inner = self.0.borrow_mut();
        inner.responses.retain(|(m, u, _)| !(m.eq_ignore_ascii_case(method) && u == url));
        inner.responses.push((method.to_ascii_uppercase(), url.to_string(), response));
    }

    /// Makes the network give no event for a method and a URL: the request stays open. A test of a time limit uses it.
    pub fn hold(&self, method: &str, url: &str) {
        self.0.borrow_mut().held.push((method.to_ascii_uppercase(), url.to_string()));
    }

    /// Ends `hold` for a method and a URL: the requests that are open get the response of the table now.
    pub fn release(&self, method: &str, url: &str) {
        let waiting = {
            let mut inner = self.0.borrow_mut();
            inner.held.retain(|(m, u)| !(m.eq_ignore_ascii_case(method) && u == url));
            std::mem::take(&mut inner.waiting)
        };
        for (id, request) in waiting {
            self.answer(id, request);
        }
    }

    /// Gives the events of the response for a request, or keeps the request open.
    fn answer(&self, id: RequestId, request: Request) {
        let mut inner = self.0.borrow_mut();
        let url = request.url.split('#').next().unwrap_or("").to_string();
        let found = inner.responses.iter().find(|(m, u, _)| *m == request.method && *u == url).map(|(_, _, r)| r.clone());
        let held = inner.held.iter().any(|(m, u)| *m == request.method && *u == url);
        match found {
            _ if held => inner.waiting.push((id, request)),
            Some(ScriptedResponse { error: Some(message), .. }) => inner.events.push_back((id, NetworkEvent::Error(message))),
            Some(response) => {
                inner.events.push_back((id, NetworkEvent::Response { status: response.status, headers: response.headers, url: response.url.unwrap_or_else(|| request.url.clone()) }));
                if !response.body.is_empty() {
                    inner.events.push_back((id, NetworkEvent::Data(response.body)));
                }
                inner.events.push_back((id, NetworkEvent::Done));
            }
            None => inner.events.push_back((id, NetworkEvent::Error(format!("no response for {} {}", request.method, request.url)))),
        }
    }

    /// The requests that the page started, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.0.borrow().requests.clone()
    }

    /// Returns the recorded requests and removes them from the record.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.0.borrow_mut().requests)
    }
}

impl Network for ScriptedNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        self.0.borrow_mut().requests.push(request.clone());
        self.answer(id, request);
    }
    fn cancel(&mut self, id: RequestId) {
        self.0.borrow_mut().waiting.retain(|(waiting_id, _)| *waiting_id != id);
        self.0.borrow_mut().events.retain(|(event_id, _)| *event_id != id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.0.borrow_mut().events.pop_front()
    }
}
