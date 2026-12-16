//! What a page says about its look in the frame of a browser: the icons, the theme color, and the web app manifest.
//!
//! The document of the top frame gives them with `link` and `meta` elements. `Core::collect` reads the elements, and
//! `Page::page_info` gives the result for the device of now. The page loads an icon only if the host asks for it.
//! `docs/browser-design.md`, section 12, "The icons and the theme color", has the rules.

use crate::budget::Charge;
use crate::css::sheet::{Device, MediaList};
use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::Color;
use crate::navigate::{resolve, PageEvent, ReferrerPolicy};
use crate::net::url::Url;
use crate::page::{data_url, Core, LoadOptions, Page, Pending};
use crate::paint::Image;

/// The kind of an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    /// `<link rel=icon>`, or `/favicon.ico`.
    Icon,
    /// `<link rel=apple-touch-icon>`: a larger icon without transparent parts, for a home screen.
    AppleTouch,
}

/// One icon of a page. The page did not load it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageIcon {
    pub kind: IconKind,
    pub url: String,
    /// The widths and the heights of the `sizes` attribute.
    pub sizes: Vec<(u32, u32)>,
    /// `sizes` has the keyword `any`: the icon scales to each size.
    pub any_size: bool,
    /// The `type` attribute, or empty.
    pub mime_type: String,
}

/// What a page says about its look in the frame of a browser (`Page::page_info`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageInfo {
    /// The icons in the order of the document, for the device of now. A page without `<link rel=icon>` has the URL
    /// `/favicon.ico` of its server.
    pub icons: Vec<PageIcon>,
    /// The color of `<meta name=theme-color>`.
    pub theme_color: Option<Color>,
    /// The URL of `<link rel=manifest>`. The page does not read the file.
    pub manifest: Option<String>,
}

/// The largest number of icons, and of theme colors, that the page reads.
const MAX_ITEMS: usize = 64;
/// The largest number of bytes of the attributes that the page keeps. An icon with a `data:` URL is long.
const MAX_BYTES: usize = 1 << 20;
/// The largest number of icons that load or that the host did not take.
const MAX_ICONS: usize = 16;
/// The largest size of the file of an icon.
pub(crate) const MAX_FILE_BYTES: usize = 4 << 20;
/// The largest size of an icon for the host, and the size of a drawing without a wanted size.
const MAX_SIDE: u32 = 1024;
const DEFAULT_SIDE: u32 = 32;

/// One element that `Core::collect` found.
struct Item {
    what: What,
    media: Option<MediaList>,
}

enum What {
    Icon(IconKind, Link),
    Manifest(String),
    Theme(Color),
}

#[derive(Clone)]
struct Link {
    href: String,
    sizes: String,
    mime_type: String,
    cors: Option<bool>,
    policy: Option<ReferrerPolicy>,
}

/// The elements of the document with an icon, a theme color, or a manifest.
#[derive(Default)]
pub(crate) struct Items {
    list: Vec<Item>,
    bytes: usize,
}

impl Items {
    pub(crate) fn clear(&mut self) {
        *self = Items::default();
    }

    /// Reads a `link` or a `meta` element of the document.
    pub(crate) fn read(&mut self, dom: &Dom, n: NodeId) {
        let attr = |name: &str| dom.attr(n, name).unwrap_or("");
        let what = if dom.is_html(n, "link") {
            let rel = attr("rel");
            let has = |name: &str| rel.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case(name));
            let kind = match () {
                _ if has("icon") => Some(IconKind::Icon),
                _ if has("apple-touch-icon") || has("apple-touch-icon-precomposed") => Some(IconKind::AppleTouch),
                _ if has("manifest") => None,
                _ => return,
            };
            let href = attr("href").trim_ascii();
            if href.is_empty() {
                return;
            }
            match kind {
                Some(kind) => {
                    let mime_type = attr("type").trim_ascii();
                    if !mime_type.is_empty() && !crate::image::decodes_type(mime_type) {
                        return;
                    }
                    What::Icon(kind, Link {
                        href: href.to_string(),
                        sizes: attr("sizes").chars().take(1024).collect(),
                        mime_type: mime_type.chars().take(256).collect(),
                        cors: dom.attr(n, "crossorigin").map(|v| v.eq_ignore_ascii_case("use-credentials")),
                        policy: crate::page::element_policy(dom, n),
                    })
                }
                None => What::Manifest(href.to_string()),
            }
        } else if attr("name").eq_ignore_ascii_case("theme-color") {
            let mut input = cssparser::ParserInput::new(attr("content"));
            let mut parser = cssparser::Parser::new(&mut input);
            let Some(color) = crate::css::color::parse_color(&mut parser).ok().filter(|_| parser.is_exhausted()) else { return };
            What::Theme(color.resolve(Color::BLACK))
        } else {
            return;
        };
        let media = attr("media").trim_ascii();
        self.bytes += media.len() + if let What::Icon(_, Link { href, .. }) | What::Manifest(href) = &what { href.len() } else { 0 };
        if self.list.len() < MAX_ITEMS && self.bytes <= MAX_BYTES {
            self.list.push(Item { what, media: (!media.is_empty()).then(|| MediaList::parse_str(media)) });
        }
    }

    fn for_device<'a>(&'a self, device: &'a Device) -> impl Iterator<Item = &'a What> {
        self.list.iter().filter(move |i| i.media.as_ref().is_none_or(|m| m.matches(device))).map(|i| &i.what)
    }

    fn info(&self, device: &Device, base: &str, document: &str) -> PageInfo {
        let mut out = PageInfo::default();
        // The host loads the manifest, and it can show or keep the URL of an icon: a page of the network gives no
        // local file and no script.
        let own = Url::parse(document, None).ok();
        let usable = |u: &Url| matches!(u.scheme(), "http" | "https" | "data") || own.as_ref().is_some_and(|o| o.scheme() == u.scheme());
        for what in self.for_device(device) {
            match what {
                What::Icon(kind, l) => {
                    let Some(url) = Url::parse(&resolve(base, &l.href), None).ok().filter(usable) else { continue };
                    let any_size = l.sizes.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("any"));
                    out.icons.push(PageIcon { kind: *kind, url: url.serialize(true), sizes: l.sizes.split_ascii_whitespace().filter_map(size).collect(), any_size, mime_type: l.mime_type.clone() });
                }
                What::Manifest(href) => out.manifest = out.manifest.or_else(|| Some(Url::parse(&resolve(base, href), None).ok().filter(usable)?.serialize(true))),
                What::Theme(color) => out.theme_color = out.theme_color.or(Some(*color)),
            }
        }
        if !out.icons.iter().any(|i| i.kind == IconKind::Icon) {
            if let Some(url) = Url::parse(document, None).ok().filter(|u| matches!(u.scheme(), "http" | "https")).and_then(|u| Url::parse("/favicon.ico", Some(&u)).ok()) {
                out.icons.push(PageIcon { kind: IconKind::Icon, url: url.serialize(true), sizes: Vec::new(), any_size: false, mime_type: String::new() });
            }
        }
        out
    }
}

/// One size of the `sizes` attribute: two numbers without a leading zero, with an `x` between them.
fn size(token: &str) -> Option<(u32, u32)> {
    let (w, h) = token.split_once(['x', 'X'])?;
    let side = |t: &str| if t.starts_with('0') || !t.bytes().all(|b| b.is_ascii_digit()) { None } else { t.parse().ok() };
    Some((side(w)?, side(h)?))
}

/// The icons that load, and the icons that the host did not take.
#[derive(Default)]
pub(crate) struct Icons {
    /// The document, the walk of `Core::collect`, and the device of `info`.
    seen: Option<(u64, u64, Device)>,
    info: PageInfo,
    /// `None`: the icon loads.
    images: Vec<(String, Option<(Image, Charge)>)>,
}

impl Icons {
    /// A new document comes: the loads of the old one ended.
    pub(crate) fn forget(&mut self) {
        self.images.clear();
        self.seen = None;
    }
}

impl Page {
    /// The icons, the theme color, and the manifest of the document of the page. `PageEvent::PageInfoChanged` says that
    /// they changed.
    pub fn page_info(&self) -> PageInfo {
        self.icons.info.clone()
    }

    /// Asks the page for an icon of `page_info`. The request is the request of an `img` element of the document: the
    /// policies, the cookies, and the headers are the same. `size` is the width in pixels that the host wants: an
    /// ICO file gives the image that is best for it, and an SVG file gives a drawing with this size. The image of
    /// another format keeps its size.
    ///
    /// `PageEvent::IconLoaded` gives the end of the load, and then `take_icon` gives the image. A new document ends
    /// the request without an event. False: the page has no icon with this URL, or 16 icons wait.
    pub fn request_icon(&mut self, url: &str, size: u32) -> bool {
        if !self.icons.info.icons.iter().any(|i| i.url == url) {
            return false;
        }
        if self.icons.images.iter().any(|(u, image)| u == url && image.is_none()) {
            return true;
        }
        self.icons.images.retain(|(u, _)| u != url);
        if self.icons.images.len() >= MAX_ICONS {
            return false;
        }
        let device = self.c.device();
        let link = self.c.icon_items.for_device(&device).find_map(|w| match w {
            What::Icon(_, l) if Url::parse(&resolve(&self.c.base_url, &l.href), None).is_ok_and(|u| u.serialize(true) == url) => Some(l.clone()),
            _ => None,
        });
        let options = LoadOptions { cors: link.as_ref().and_then(|l| l.cors), policy: link.and_then(|l| l.policy), hidden: true, ..Default::default() };
        self.icons.images.push((url.to_string(), None));
        let size = if size == 0 { DEFAULT_SIDE } else { size.min(MAX_SIDE) };
        match data_url(url) {
            Some(bytes) => {
                let ok = self.c.admit_data(crate::csp::Kind::Image, url, &options);
                self.icon_done(url, size, ok.then_some(&bytes[..]));
            }
            None => {
                self.c.request_with(url, Pending::Icon(size), options);
                self.flush_requests();
            }
        }
        true
    }

    /// Gives the image of an icon after `PageEvent::IconLoaded`, one time.
    pub fn take_icon(&mut self, url: &str) -> Option<Image> {
        let i = self.icons.images.iter().position(|(u, image)| u == url && image.is_some())?;
        self.icons.images.remove(i).1.map(|(image, _)| image)
    }

    /// The load of an icon ended. `None`: it failed.
    pub(crate) fn icon_done(&mut self, url: &str, size: u32, bytes: Option<&[u8]>) {
        let image = bytes.and_then(|b| self.c.decode_icon(b, size));
        // The image waits for `take_icon`.
        let image = image.and_then(|i| self.c.pictures.reserve(i.rgba.len(), false).map(|charge| (i, charge)));
        let ok = image.is_some();
        let Some(i) = self.icons.images.iter().position(|(u, _)| u == url) else { return };
        match image {
            Some(image) => self.icons.images[i].1 = Some(image),
            None => {
                self.icons.images.remove(i);
            }
        }
        self.events.push(PageEvent::IconLoaded { url: url.to_string(), ok });
    }

    /// Finds the changes of the icons, of the theme color, and of the manifest.
    pub(crate) fn update_page_info(&mut self) {
        let seen = (self.c.doc_id, self.c.icon_version, self.c.device());
        if self.icons.seen.as_ref() == Some(&seen) {
            return;
        }
        let info = self.c.icon_items.info(&seen.2, &self.c.base_url, self.c.origin_url());
        self.icons.seen = Some(seen);
        if info != self.icons.info {
            self.icons.info = info;
            self.events.push(PageEvent::PageInfoChanged);
        }
    }
}

impl Core {
    fn decode_icon(&mut self, bytes: &[u8], size: u32) -> Option<Image> {
        let format = crate::image::sniff(bytes);
        let ico = format == Some(crate::image::Format::Ico);
        let header = if ico { crate::ico::header(bytes, Some(size)) } else { crate::image::header(bytes) };
        // The memory of the decoder, or of the drawing.
        let need = match header {
            Some(h) if h.width > MAX_SIDE || h.height > MAX_SIDE => return None,
            Some(h) => h.work(0),
            None => size as usize * size as usize * 4,
        };
        let _working = self.pictures.reserve(need, false)?;
        match format {
            Some(_) if ico => crate::ico::decode(bytes, Some(size)).filter(|i| i.width <= MAX_SIDE && i.height <= MAX_SIDE),
            Some(_) => crate::image::decode(bytes),
            None => {
                let document = crate::svg::Document::parse(bytes)?;
                let env = crate::svg::Env { fonts: crate::svg::Fonts::Page(self.hosts.text.get_mut()), images: &|_| None, languages: &self.settings.accept_language };
                let side = size as f32;
                Some(document.draw(env, side, side, size, size).0)
            }
        }
    }
}
