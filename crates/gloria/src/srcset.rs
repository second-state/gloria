//! The selection of the image source of an `img` element: `srcset`, `sizes`, and `picture` with `source`
//! (HTML standard, section 4.8.4.3, "Images").

use crate::css::sheet::{Device, MediaList};
use crate::css::values::{parse_len_nonneg, Ctx};
use crate::dom::{Dom, DomTree, NodeId};
use cssparser::{Parser, ParserInput};

/// One image candidate of a `srcset` attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub url: String,
    /// The `x` descriptor.
    pub density: Option<f32>,
    /// The `w` descriptor.
    pub width: Option<f32>,
}

/// The image source that an `img` element shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// The URL as the attribute has it.
    pub url: String,
    /// The number of image pixels for each CSS pixel. The natural size of the image is its size in pixels divided
    /// by this number.
    pub density: f32,
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

/// Parses a `srcset` attribute. A candidate with a descriptor that is not valid is dropped.
pub fn parse_srcset(text: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c| is_space(c) || c == ',');
        if rest.is_empty() {
            return out;
        }
        let end = rest.find(is_space).unwrap_or(rest.len());
        let (mut url, mut after) = rest.split_at(end);
        let mut descriptors = "";
        if url.ends_with(',') {
            // A comma at the end of the URL ends the candidate.
            url = url.trim_end_matches(',');
        } else {
            // The descriptors go up to the next comma that is not in parentheses.
            let mut depth = 0;
            let stop = after
                .char_indices()
                .find(|(_, c)| {
                    match c {
                        '(' => depth += 1,
                        ')' if depth > 0 => depth -= 1,
                        _ => {}
                    }
                    *c == ',' && depth == 0
                })
                .map_or(after.len(), |(i, _)| i);
            descriptors = &after[..stop];
            after = &after[stop..];
        }
        rest = after;
        let (mut density, mut width, mut height, mut valid) = (None, None, None, true);
        for d in descriptors.split(is_space).filter(|d| !d.is_empty()) {
            let unit = d.chars().last().unwrap_or(' ');
            let number = &d[..d.len() - unit.len_utf8()];
            match unit {
                'w' | 'h' => {
                    let slot = if unit == 'w' { &mut width } else { &mut height };
                    // A valid non-negative integer that is not zero.
                    let parsed = crate::microsyntax::parse_non_negative_integer(number).filter(|_| crate::microsyntax::is_valid_non_negative_integer(number));
                    match parsed.filter(|v| *v > 0).map(|v| v as f32) {
                        Some(v) if slot.is_none() && density.is_none() => *slot = Some(v),
                        _ => valid = false,
                    }
                }
                // A valid floating-point number, read with the rules for parsing floating-point number values.
                'x' => match crate::microsyntax::valid_float(number).map(|v| v as f32).filter(|v| v.is_finite() && *v >= 0.0) {
                    Some(v) if density.is_none() && width.is_none() && height.is_none() => density = Some(v),
                    _ => valid = false,
                },
                _ => valid = false,
            }
        }
        // The `h` descriptor is for a later version of the standard. It needs a `w` descriptor.
        if height.is_some() && width.is_none() {
            valid = false;
        }
        if valid && !url.is_empty() {
            out.push(Candidate { url: url.to_string(), density, width });
        }
    }
}

/// Splits a list at the commas that are not in parentheses.
fn split_commas(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ',' if depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out
}

/// The source size of a `sizes` attribute in CSS pixels: the length of the first entry whose media condition
/// matches. Without such an entry it is the width of the viewport (`100vw`).
pub fn source_size(sizes: &str, device: &Device) -> f32 {
    let ctx = Ctx { em: 16.0, rem: 16.0, vw: device.width, vh: device.height, dppx: device.device_pixel_ratio };
    for entry in split_commas(sizes) {
        let entry = entry.trim_matches(is_space);
        // The length is the last component value: a function with its arguments, or the last word.
        let start = if entry.ends_with(')') {
            let mut depth = 0;
            let open = entry.char_indices().rev().find(|(_, c)| {
                match c {
                    ')' => depth += 1,
                    '(' => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            let Some((open, _)) = open else { continue };
            // The name of the function is before the parenthesis.
            entry[..open].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '-').len()
        } else {
            entry.rfind(is_space).map_or(0, |i| i + 1)
        };
        let (condition, length) = (entry[..start].trim_matches(is_space), &entry[start..]);
        let mut input = ParserInput::new(length);
        let mut parser = Parser::new(&mut input);
        let Ok(length) = parse_len_nonneg(&mut parser, false) else { continue };
        if !parser.is_exhausted() {
            continue;
        }
        if condition.is_empty() || MediaList::parse_str(condition).matches(device) {
            return length.to_px(&ctx, 0.0).max(0.0);
        }
    }
    device.width
}

/// Chooses one candidate for the device. The result has the pixel density of the candidate.
fn choose(candidates: Vec<Candidate>, sizes: Option<&str>, device: &Device) -> Option<Choice> {
    let size = if candidates.iter().any(|c| c.width.is_some()) { source_size(sizes.unwrap_or(""), device) } else { 0.0 };
    let mut list: Vec<Choice> = Vec::new();
    for c in candidates {
        let density = match (c.width, c.density) {
            (Some(w), _) if size > 0.0 => w / size,
            (Some(_), _) => f32::INFINITY,
            (None, Some(d)) => d,
            (None, None) => 1.0,
        };
        // Of two candidates with the same density, the first one stays.
        if !list.iter().any(|o| o.density == density) {
            list.push(Choice { url: c.url, density });
        }
    }
    // The candidate with the smallest density that is not less than the device pixel ratio. If there is none,
    // the candidate with the largest density.
    let wanted = device.device_pixel_ratio;
    let enough = list.iter().filter(|c| c.density >= wanted).min_by(|a, b| a.density.total_cmp(&b.density));
    let best = enough.or_else(|| list.iter().max_by(|a, b| a.density.total_cmp(&b.density)))?.clone();
    // A density that is not a usable number does not change the size of the image.
    let density = if best.density.is_finite() && best.density > 0.0 { best.density } else { 1.0 };
    Some(Choice { url: best.url, density })
}

/// Selects the image source of an `img` element for the device. The `source` elements before the `img` in a
/// `picture` come first: the first one that matches gives the source. Returns `None` if the element names no image.
pub fn select(dom: &Dom, img: NodeId, device: &Device) -> Option<Choice> {
    if let Some((_, choice)) = select_source(dom, img, device) {
        return Some(choice);
    }
    let attr = |n: NodeId, name: &str| dom.attr(n, name).map(|v| v.trim_matches(is_space)).filter(|v| !v.is_empty());
    let mut candidates = attr(img, "srcset").map(parse_srcset).unwrap_or_default();
    if let Some(src) = attr(img, "src") {
        // The `src` is a candidate with the density 1, if no candidate has that density or a width.
        if !candidates.iter().any(|c| c.width.is_some() || c.density.unwrap_or(1.0) == 1.0) {
            candidates.push(Candidate { url: src.to_string(), density: Some(1.0), width: None });
        }
    }
    choose(candidates, dom.attr(img, "sizes"), device)
}

/// The `source` element of a `picture` that gives the image source of the `img` element, with its choice.
fn select_source(dom: &Dom, img: NodeId, device: &Device) -> Option<(NodeId, Choice)> {
    let attr = |n: NodeId, name: &str| dom.attr(n, name).map(|v| v.trim_matches(is_space)).filter(|v| !v.is_empty());
    let picture = dom.parent(img).filter(|p| dom.is_html(*p, "picture"))?;
    for source in dom.children(picture).take_while(|c| *c != img).filter(|c| dom.is_html(*c, "source")) {
        let Some(srcset) = attr(source, "srcset") else { continue };
        if attr(source, "media").is_some_and(|m| !MediaList::parse_str(m).matches(device)) {
            continue;
        }
        // A source with a format that the engine does not decode is skipped: the page gives another format
        // in a later source or in the `img`.
        if attr(source, "type").is_some_and(|t| !crate::image::decodes_type(t)) {
            continue;
        }
        if let Some(choice) = choose(parse_srcset(srcset), dom.attr(source, "sizes"), device) {
            return Some((source, choice));
        }
    }
    None
}

/// The element whose `width` and `height` attributes give the size of an `img` element: the `source` element
/// that gives the image source, if it has one of the two attributes, or the `img` element (HTML standard,
/// section 4.8.4.3.9, "dimension attribute source").
pub fn dimension_source(dom: &Dom, img: NodeId, device: &Device) -> NodeId {
    match select_source(dom, img, device) {
        Some((source, _)) if dom.attr(source, "width").is_some() || dom.attr(source, "height").is_some() => source,
        _ => img,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(width: f32, ratio: f32) -> Device {
        Device { width, height: 600.0, device_pixel_ratio: ratio, reduced_motion: false, touch: false }
    }

    fn parsed(text: &str) -> Vec<(String, Option<f32>, Option<f32>)> {
        parse_srcset(text).into_iter().map(|c| (c.url, c.density, c.width)).collect()
    }

    #[test]
    fn srcset_candidates() {
        assert_eq!(parsed("a.png"), [("a.png".to_string(), None, None)]);
        assert_eq!(parsed("a.png 1x, b.png 2x"), [("a.png".to_string(), Some(1.0), None), ("b.png".to_string(), Some(2.0), None)]);
        assert_eq!(parsed(" a.png 400w ,\n b.png 800w,"), [("a.png".to_string(), None, Some(400.0)), ("b.png".to_string(), None, Some(800.0))]);
        // A comma is part of a URL, unless it is at the end.
        assert_eq!(parsed("a,b.png 1.5x,c.png, d.png"), [("a,b.png".to_string(), Some(1.5), None), ("c.png".to_string(), None, None), ("d.png".to_string(), None, None)]);
        assert_eq!(parsed("data:image/png;base64,AAAA 2x"), [("data:image/png;base64,AAAA".to_string(), Some(2.0), None)]);
        // Descriptors that are not valid drop the candidate.
        assert_eq!(parsed("a.png 1x 2x, b.png 100w 2x, c.png -1x, d.png 1.5w, e.png 0w, f.png 10h, g.png 5q, ok.png 100w 50h"), [("ok.png".to_string(), None, Some(100.0))]);
        assert_eq!(parsed(""), []);
        assert_eq!(parsed(" , ,"), []);
    }

    #[test]
    fn sizes_give_the_source_size() {
        let d = device(800.0, 1.0);
        assert_eq!(source_size("", &d), 800.0);
        assert_eq!(source_size("300px", &d), 300.0);
        assert_eq!(source_size("50vw", &d), 400.0);
        assert_eq!(source_size("(max-width: 600px) 100vw, 250px", &d), 250.0);
        assert_eq!(source_size("(max-width: 600px) 100vw, 250px", &device(500.0, 1.0)), 500.0);
        assert_eq!(source_size("(min-width: 700px) and (max-width: 900px) calc(50vw - 20px), 10px", &d), 380.0);
        assert_eq!(source_size("(min-width: 700px) min(50vw, 300px)", &d), 300.0);
        assert_eq!(source_size("10em", &d), 160.0);
        // An entry that is not valid is skipped.
        assert_eq!(source_size("(min-width: 1px) wide, -5px, 20%, 120px", &d), 120.0);
        assert_eq!(source_size("auto", &d), 800.0);
    }

    fn pick(srcset: &str, sizes: Option<&str>, d: &Device) -> (String, f32) {
        let c = choose(parse_srcset(srcset), sizes, d).expect("a candidate");
        (c.url, c.density)
    }

    #[test]
    fn the_device_chooses_the_candidate() {
        let set = "a.png, b.png 2x, c.png 3x";
        assert_eq!(pick(set, None, &device(800.0, 1.0)), ("a.png".to_string(), 1.0));
        assert_eq!(pick(set, None, &device(800.0, 2.0)), ("b.png".to_string(), 2.0));
        assert_eq!(pick(set, None, &device(800.0, 1.5)), ("b.png".to_string(), 2.0));
        assert_eq!(pick(set, None, &device(800.0, 4.0)), ("c.png".to_string(), 3.0));
        // Widths: the source size and the device pixel ratio give the width that is necessary.
        let set = "s.png 400w, m.png 800w, l.png 1600w";
        assert_eq!(pick(set, Some("400px"), &device(800.0, 1.0)), ("s.png".to_string(), 1.0));
        assert_eq!(pick(set, Some("400px"), &device(800.0, 2.0)), ("m.png".to_string(), 2.0));
        assert_eq!(pick(set, None, &device(800.0, 1.0)), ("m.png".to_string(), 1.0));
        assert_eq!(pick(set, None, &device(800.0, 2.0)), ("l.png".to_string(), 2.0));
        assert_eq!(pick(set, Some("(max-width: 500px) 100vw, 50vw"), &device(480.0, 1.0)), ("m.png".to_string(), 800.0 / 480.0));
        assert_eq!(pick(set, Some("(max-width: 500px) 100vw, 50vw"), &device(1000.0, 1.0)), ("m.png".to_string(), 1.6));
        assert!(choose(Vec::new(), None, &device(800.0, 1.0)).is_none());
    }
}
