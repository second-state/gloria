//! MIME types: the MIME Sniffing Standard (<https://mimesniff.spec.whatwg.org/>), section 4.
//!
//! What this file implements:
//!
//! - Section 4.1: the MIME type record and its essence ([`MimeType`]).
//! - Section 4.4: the parser ([`MimeType::parse`]), with quoted parameter values.
//! - Section 4.5: the serializer ([`MimeType::serialize`]).
//! - Section 4.6: the MIME type groups: image, audio or video, font, ZIP-based, archive, XML,
//!   HTML, scriptable, JavaScript, and JSON.
//!
//! Known gaps:
//!
//! - The sniffing algorithms (section 7 and section 8, "Determining the computed MIME type of
//!   a resource") are not implemented.
//! - The parser gets a string. For header bytes, the caller does the isomorphic decode
//!   (`http::isomorphic_decode`).

/// Tells whether a code point is HTTP whitespace: LF, CR, tab, or space.
pub fn is_http_whitespace(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\t' | ' ')
}

/// Tells whether a code point is an HTTP token code point (RFC 9110, `tchar`).
pub fn is_http_token_code_point(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '-' | '.' | '^' | '_' | '`' | '|' | '~')
}

/// Tells whether a string is not empty and has only HTTP token code points.
pub fn is_http_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_http_token_code_point)
}

/// Tells whether a code point is an HTTP quoted-string token code point.
pub fn is_http_quoted_string_token_code_point(c: char) -> bool {
    matches!(c, '\t' | ' '..='~' | '\u{80}'..='\u{FF}')
}

/// Collects an HTTP quoted string (Fetch Standard, section 2.2). `position` must be at a `"`.
/// With `extract_value`, the result is the value without the quotes and the escapes.
/// Without it, the result is the part of the input that the function read.
pub fn collect_http_quoted_string(input: &[char], position: &mut usize, extract_value: bool) -> String {
    let start = *position;
    let mut value = String::new();
    *position += 1;
    loop {
        while *position < input.len() && input[*position] != '"' && input[*position] != '\\' {
            value.push(input[*position]);
            *position += 1;
        }
        if *position >= input.len() {
            break;
        }
        let quote_or_backslash = input[*position];
        *position += 1;
        if quote_or_backslash == '\\' {
            if *position >= input.len() {
                value.push('\\');
                break;
            }
            value.push(input[*position]);
            *position += 1;
        } else {
            break;
        }
    }
    if extract_value {
        value
    } else {
        input[start..*position].iter().collect()
    }
}

/// A MIME type: a type, a subtype, and parameters in the order of the input.
/// The type, the subtype, and the parameter names are in lowercase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MimeType {
    type_: String,
    subtype: String,
    parameters: Vec<(String, String)>,
}

impl MimeType {
    /// Makes a MIME type without parameters. The caller gives valid tokens in lowercase.
    pub fn new(type_: &str, subtype: &str) -> MimeType {
        MimeType { type_: type_.to_string(), subtype: subtype.to_string(), parameters: Vec::new() }
    }

    /// The parser (section 4.4). The result is `None` on failure.
    pub fn parse(input: &str) -> Option<MimeType> {
        let input: Vec<char> = input.trim_matches(is_http_whitespace).chars().collect();
        let len = input.len();
        let mut position = 0;
        let collect_until = |position: &mut usize, stop: &dyn Fn(char) -> bool| -> String {
            let start = *position;
            while *position < len && !stop(input[*position]) {
                *position += 1;
            }
            input[start..*position].iter().collect()
        };
        let type_ = collect_until(&mut position, &|c| c == '/');
        if !is_http_token(&type_) || position >= len {
            return None;
        }
        position += 1;
        let subtype = collect_until(&mut position, &|c| c == ';');
        let subtype = subtype.trim_end_matches(is_http_whitespace);
        if !is_http_token(subtype) {
            return None;
        }
        let mut mime = MimeType::new(&type_.to_ascii_lowercase(), &subtype.to_ascii_lowercase());
        while position < len {
            position += 1;
            while position < len && is_http_whitespace(input[position]) {
                position += 1;
            }
            let name = collect_until(&mut position, &|c| c == ';' || c == '=').to_ascii_lowercase();
            if position < len {
                if input[position] == ';' {
                    continue;
                }
                position += 1;
            }
            if position >= len {
                break;
            }
            let value = if input[position] == '"' {
                let value = collect_http_quoted_string(&input, &mut position, true);
                collect_until(&mut position, &|c| c == ';');
                value
            } else {
                let value = collect_until(&mut position, &|c| c == ';');
                let value = value.trim_end_matches(is_http_whitespace);
                if value.is_empty() {
                    continue;
                }
                value.to_string()
            };
            if is_http_token(&name)
                && value.chars().all(is_http_quoted_string_token_code_point)
                && mime.parameter(&name).is_none()
            {
                mime.parameters.push((name, value));
            }
        }
        Some(mime)
    }

    /// The type, in lowercase.
    pub fn type_(&self) -> &str {
        &self.type_
    }

    /// The subtype, in lowercase.
    pub fn subtype(&self) -> &str {
        &self.subtype
    }

    /// The essence: the type, a slash, and the subtype.
    pub fn essence(&self) -> String {
        format!("{}/{}", self.type_, self.subtype)
    }

    /// The parameters, in the order of the input.
    pub fn parameters(&self) -> &[(String, String)] {
        &self.parameters
    }

    /// Gives the value of a parameter. `name` is in lowercase.
    pub fn parameter(&self, name: &str) -> Option<&str> {
        self.parameters.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Sets a parameter. If the parameter is present, the function replaces its value.
    pub fn set_parameter(&mut self, name: &str, value: &str) {
        match self.parameters.iter_mut().find(|(n, _)| n == name) {
            Some(parameter) => parameter.1 = value.to_string(),
            None => self.parameters.push((name.to_string(), value.to_string())),
        }
    }

    /// The value of the `charset` parameter. The value is a label, not the name of an encoding.
    pub fn charset(&self) -> Option<&str> {
        self.parameter("charset")
    }

    /// The serializer (section 4.5).
    pub fn serialize(&self) -> String {
        let mut out = self.essence();
        for (name, value) in &self.parameters {
            out.push(';');
            out.push_str(name);
            out.push('=');
            if is_http_token(value) {
                out.push_str(value);
            } else {
                out.push('"');
                for c in value.chars() {
                    if c == '"' || c == '\\' {
                        out.push('\\');
                    }
                    out.push(c);
                }
                out.push('"');
            }
        }
        out
    }

    fn is(&self, type_: &str, subtype: &str) -> bool {
        self.type_ == type_ && self.subtype == subtype
    }

    /// An image MIME type: the type is `image`.
    pub fn is_image(&self) -> bool {
        self.type_ == "image"
    }

    /// An audio or video MIME type: the type is `audio` or `video`, or the essence is `application/ogg`.
    pub fn is_audio_or_video(&self) -> bool {
        self.type_ == "audio" || self.type_ == "video" || self.is("application", "ogg")
    }

    /// A font MIME type.
    pub fn is_font(&self) -> bool {
        self.type_ == "font"
            || (self.type_ == "application"
                && matches!(
                    self.subtype.as_str(),
                    "font-cff"
                        | "font-off"
                        | "font-sfnt"
                        | "font-ttf"
                        | "font-woff"
                        | "vnd.ms-fontobject"
                        | "vnd.ms-opentype"
                ))
    }

    /// A ZIP-based MIME type: the subtype ends with `+zip`, or the essence is `application/zip`.
    pub fn is_zip_based(&self) -> bool {
        self.subtype.ends_with("+zip") || self.is("application", "zip")
    }

    /// An archive MIME type.
    pub fn is_archive(&self) -> bool {
        self.type_ == "application" && matches!(self.subtype.as_str(), "x-rar-compressed" | "zip" | "x-gzip")
    }

    /// An XML MIME type: the subtype ends with `+xml`, or the essence is `text/xml` or `application/xml`.
    pub fn is_xml(&self) -> bool {
        self.subtype.ends_with("+xml") || self.is("text", "xml") || self.is("application", "xml")
    }

    /// An HTML MIME type: the essence is `text/html`.
    pub fn is_html(&self) -> bool {
        self.is("text", "html")
    }

    /// A scriptable MIME type: XML, HTML, or `application/pdf`.
    pub fn is_scriptable(&self) -> bool {
        self.is_xml() || self.is_html() || self.is("application", "pdf")
    }

    /// A JavaScript MIME type.
    pub fn is_javascript(&self) -> bool {
        match self.type_.as_str() {
            "application" => {
                matches!(self.subtype.as_str(), "ecmascript" | "javascript" | "x-ecmascript" | "x-javascript")
            }
            "text" => matches!(
                self.subtype.as_str(),
                "ecmascript"
                    | "javascript"
                    | "javascript1.0"
                    | "javascript1.1"
                    | "javascript1.2"
                    | "javascript1.3"
                    | "javascript1.4"
                    | "javascript1.5"
                    | "jscript"
                    | "livescript"
                    | "x-ecmascript"
                    | "x-javascript"
            ),
            _ => false,
        }
    }

    /// A JSON MIME type: the subtype ends with `+json`, or the essence is `application/json` or `text/json`.
    pub fn is_json(&self) -> bool {
        self.subtype.ends_with("+json") || self.is("application", "json") || self.is("text", "json")
    }
}

impl std::fmt::Display for MimeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.serialize())
    }
}

/// Tells whether a string is a JavaScript MIME type essence match (section 4.6): the string is
/// an ASCII case-insensitive match for the essence of a JavaScript MIME type.
/// The `type` attribute of a `script` element uses this.
pub fn is_javascript_mime_type_essence_match(s: &str) -> bool {
    match s.split_once('/') {
        Some((type_, subtype)) => {
            MimeType::new(&type_.to_ascii_lowercase(), &subtype.to_ascii_lowercase()).is_javascript()
        }
        None => false,
    }
}
