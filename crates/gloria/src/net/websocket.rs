//! The WebSocket protocol for a client (RFC 6455, and the WebSockets Standard, section 2): the opening handshake,
//! the frames that the client sends, and the parser of the frames of the server.
//!
//! The module does no I/O. The client offers no extension, so a server must not select one.

use super::http::{base64_encode, is_header_name, isomorphic_decode};
use super::mime::is_http_token;
use super::url::Url;
use crate::ascii::trim_http_tab_space;
use crate::js::digest::{digest, Algorithm};

/// The largest number of bytes of the response of the opening handshake.
pub const MAX_HEAD: usize = 64 * 1024;

pub const TEXT: u8 = 1;
pub const BINARY: u8 = 2;
pub const CLOSE: u8 = 8;
pub const PONG: u8 = 10;

/// The opening handshake of one connection, until its response came.
pub struct Handshake {
    accept: String,
    protocols: Vec<String>,
}

/// The start of the response of the opening handshake.
#[derive(Debug)]
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The number of bytes of the response. The frames of the server start after them.
    pub size: usize,
}

impl Handshake {
    /// Makes the request of the opening handshake. `target` is the URL with the scheme `http` or `https`, and
    /// `headers` has the headers that the page made (`Origin`, `Cookie`, and the others). `nonce` is random.
    pub fn new(target: &Url, headers: &[(String, String)], protocols: Vec<String>, nonce: [u8; 16]) -> (Handshake, Vec<u8>) {
        let key = base64_encode(&nonce);
        let mut text = format!("GET {}{} HTTP/1.1\r\n", target.pathname(), target.search());
        let mut add = |name: &str, value: &str| {
            // No header of the page has a line break. If one has it, the request must not get a second header.
            if !value.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
                text.push_str(&format!("{name}: {value}\r\n"));
            }
        };
        add("Host", &target.host());
        add("Connection", "Upgrade");
        add("Upgrade", "websocket");
        for (name, value) in headers {
            add(name, value);
        }
        add("Sec-WebSocket-Version", "13");
        add("Sec-WebSocket-Key", &key);
        if !protocols.is_empty() {
            add("Sec-WebSocket-Protocol", &protocols.join(", "));
        }
        text.push_str("\r\n");
        (Handshake { accept: accept_of(&key), protocols }, text.into_bytes())
    }

    /// Checks the response of the server (RFC 6455, section 4.1, and the WebSockets Standard, "establish a
    /// WebSocket connection"). The result is the subprotocol that the server selected, or an empty string. The
    /// error is the reason for which the connection fails.
    pub fn check(&self, head: &Head) -> Result<String, String> {
        if head.status != 101 {
            return Err(format!("the status of the response is {}, not 101", head.status));
        }
        let values = |name: &str| head.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
        let has_token = |name: &str, token: &str| values(name).iter().flat_map(|v| v.split(',')).any(|v| trim_http_tab_space(v).eq_ignore_ascii_case(token));
        if !matches!(values("upgrade")[..], [v] if v.eq_ignore_ascii_case("websocket")) {
            return Err("the response does not have the header `Upgrade: websocket`".to_string());
        }
        if !has_token("connection", "upgrade") {
            return Err("the response does not have the header `Connection: Upgrade`".to_string());
        }
        if values("sec-websocket-accept") != [self.accept.as_str()] {
            return Err("the header `Sec-WebSocket-Accept` of the response is not correct".to_string());
        }
        if values("sec-websocket-extensions").iter().any(|v| !v.is_empty()) {
            return Err("the server selected an extension that the page did not offer".to_string());
        }
        match values("sec-websocket-protocol")[..] {
            [] if self.protocols.is_empty() => Ok(String::new()),
            [] => Err("the server did not select one of the subprotocols".to_string()),
            [one] if self.protocols.iter().any(|p| p == one) => Ok(one.to_string()),
            _ => Err("the server selected a subprotocol that the page did not offer".to_string()),
        }
    }
}

/// The value of `Sec-WebSocket-Accept` for the value of `Sec-WebSocket-Key`.
pub fn accept_of(key: &str) -> String {
    base64_encode(&digest(Algorithm::Sha1, format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()))
}

/// Reads the start of the response of the opening handshake. `Ok(None)`: more bytes must come.
pub fn parse_head(bytes: &[u8]) -> Result<Option<Head>, &'static str> {
    let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
        // A server of another protocol gives an error at once.
        let start = &bytes[..bytes.len().min(7)];
        return match bytes.len() > MAX_HEAD || !b"HTTP/1.".starts_with(start) {
            true => Err("the response is not an HTTP/1.1 response"),
            false => Ok(None),
        };
    };
    let mut lines = bytes[..end].split(|b| *b == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let first = lines.next().unwrap_or_default();
    let status = match (first.strip_prefix(b"HTTP/1.1 "), first.get(9..12)) {
        (Some(rest), Some(code)) if code.iter().all(u8::is_ascii_digit) && matches!(rest.get(3), None | Some(b' ')) => code.iter().fold(0, |n, b| n * 10 + u16::from(b - b'0')),
        _ => return Err("the response is not an HTTP/1.1 response"),
    };
    let mut headers = Vec::new();
    for line in lines {
        let line = isomorphic_decode(line);
        match line.split_once(':') {
            Some((name, value)) if is_header_name(name) && !value.contains(['\r', '\0']) => headers.push((name.to_string(), trim_http_tab_space(value).to_string())),
            _ => return Err("a header of the response is not valid"),
        }
    }
    Ok(Some(Head { status, headers, size: end + 4 }))
}

/// True if a text can be the name of a subprotocol (RFC 6455, section 4.1).
pub fn is_protocol(name: &str) -> bool {
    is_http_token(name)
}

/// One frame of the client with the complete message. The payload is masked with `mask`.
pub fn frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n <= 0xFFFF => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

/// The payload of a Close frame. The reason is cut to the 123 bytes that a control frame has for it.
pub fn close_payload(code: Option<u16>, reason: &str) -> Vec<u8> {
    let Some(code) = code else { return Vec::new() };
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = code.to_be_bytes().to_vec();
    out.extend_from_slice(&reason.as_bytes()[..end]);
    out
}

/// What the server sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    /// The code (`None`: the frame has no code) and the reason.
    Close(Option<u16>, String),
}

/// The server did not follow the protocol: the connection fails. `code` is the code of the Close frame for the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    pub code: u16,
    pub reason: &'static str,
}

fn violation<T>(code: u16, reason: &'static str) -> Result<T, Violation> {
    Err(Violation { code, reason })
}

/// The parser of the frames of the server. The bytes come in parts.
pub struct Reader {
    /// The bytes of the header of a frame that is not complete.
    head: Vec<u8>,
    /// The frame whose payload comes now: its opcode, its FIN bit, and the number of bytes that did not come.
    frame: Option<(u8, bool, usize)>,
    /// The opcode of the message whose fragments come now.
    message: Option<u8>,
    data: Vec<u8>,
    control: Vec<u8>,
    /// The largest number of bytes of a message.
    limit: usize,
}

impl Reader {
    pub fn new(limit: usize) -> Reader {
        Reader { head: Vec::new(), frame: None, message: None, data: Vec::new(), control: Vec::new(), limit }
    }

    /// The number of bytes of the message that is not complete.
    pub fn held(&self) -> usize {
        self.data.len()
    }

    /// Reads the bytes of `input` up to the end of the next item. `Ok(None)`: `input` is empty, and the item is not
    /// complete. The caller does not call the function again after an error or after a `Close`.
    pub fn next(&mut self, input: &mut &[u8]) -> Result<Option<Item>, Violation> {
        loop {
            if self.frame.is_none() && !self.read_head(input)? {
                return Ok(None);
            }
            let Some((opcode, fin, left)) = self.frame else { return Ok(None) };
            let (part, rest) = input.split_at(left.min(input.len()));
            *input = rest;
            if opcode >= 8 { &mut self.control } else { &mut self.data }.extend_from_slice(part);
            if part.len() < left {
                self.frame = Some((opcode, fin, left - part.len()));
                return Ok(None);
            }
            self.frame = None;
            if let Some(item) = self.end_frame(opcode, fin)? {
                return Ok(Some(item));
            }
        }
    }

    /// Reads the header of a frame. Returns false if it is not complete.
    fn read_head(&mut self, input: &mut &[u8]) -> Result<bool, Violation> {
        loop {
            let size = match self.head.get(1) {
                None => 2,
                Some(b) => 2 + match b & 0x7F { 126 => 2, 127 => 8, _ => 0 },
            };
            let take = (size - self.head.len()).min(input.len());
            self.head.extend_from_slice(&input[..take]);
            *input = &input[take..];
            if self.head.len() < size {
                return Ok(false);
            }
            if size > 2 || !matches!(self.head[1] & 0x7F, 126 | 127) {
                break;
            }
        }
        let head = std::mem::take(&mut self.head);
        let (first, second) = (head[0], head[1]);
        let (opcode, fin) = (first & 0x0F, first & 0x80 != 0);
        if first & 0x70 != 0 {
            return violation(1002, "a frame has a reserved bit");
        }
        if second & 0x80 != 0 {
            return violation(1002, "the server sent a masked frame");
        }
        let length = head[2..].iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        let length = match second {
            126 if length < 126 => return violation(1002, "the length of a frame does not have its shortest form"),
            127 if length <= 0xFFFF || length >> 63 != 0 => return violation(1002, "the length of a frame is not valid"),
            126 | 127 => length,
            n => u64::from(n),
        };
        match opcode {
            0 if self.message.is_none() => return violation(1002, "a continuation frame has no message"),
            TEXT | BINARY if self.message.is_some() => return violation(1002, "a message starts in another message"),
            TEXT | BINARY => self.message = Some(opcode),
            0 => {}
            8..=10 if !fin || length > 125 => return violation(1002, "a control frame is too long, or it has fragments"),
            8..=10 => {}
            _ => return violation(1002, "a frame has an unknown opcode"),
        }
        if opcode < 8 && length.saturating_add(self.data.len() as u64) > self.limit as u64 {
            return violation(1009, "a message is too large");
        }
        self.frame = Some((opcode, fin, length as usize));
        Ok(true)
    }

    fn end_frame(&mut self, opcode: u8, fin: bool) -> Result<Option<Item>, Violation> {
        match opcode {
            CLOSE => {
                let data = std::mem::take(&mut self.control);
                let Some(code) = data.get(..2) else {
                    return if data.is_empty() { Ok(Some(Item::Close(None, String::new()))) } else { violation(1002, "a Close frame has one byte") };
                };
                let code = u16::from_be_bytes([code[0], code[1]]);
                if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
                    return violation(1002, "a Close frame has a code that is not valid");
                }
                match String::from_utf8(data[2..].to_vec()) {
                    Ok(reason) => Ok(Some(Item::Close(Some(code), reason))),
                    Err(_) => violation(1007, "the reason of a Close frame is not UTF-8"),
                }
            }
            9 => Ok(Some(Item::Ping(std::mem::take(&mut self.control)))),
            PONG => {
                self.control.clear();
                Ok(None)
            }
            _ if !fin => Ok(None),
            _ => {
                let data = std::mem::take(&mut self.data);
                if self.message.take() == Some(BINARY) {
                    return Ok(Some(Item::Binary(data)));
                }
                match String::from_utf8(data) {
                    Ok(text) => Ok(Some(Item::Text(text))),
                    Err(_) => violation(1007, "a text message is not UTF-8"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handshake(protocols: &[&str]) -> (Handshake, String) {
        let url = Url::parse("http://h.test:81/a?b=c", None).unwrap();
        let headers = [("Origin".to_string(), "http://p.test".to_string()), ("X".to_string(), "a\r\nEvil: 1".to_string())];
        let (h, bytes) = Handshake::new(&url, &headers, protocols.iter().map(|p| p.to_string()).collect(), *b"the sample nonce");
        (h, String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn the_accept_value_of_the_rfc() {
        assert_eq!(accept_of("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn the_request_has_its_headers_and_no_line_break_of_a_value() {
        assert_eq!(
            handshake(&["a", "b"]).1,
            "GET /a?b=c HTTP/1.1\r\nHost: h.test:81\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: http://p.test\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: a, b\r\n\r\n"
        );
    }

    const GOOD: &str = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n";

    fn check(protocols: &[&str], head: &str) -> Result<String, String> {
        let head = parse_head(format!("{head}\r\n").as_bytes()).map_err(str::to_string)?.ok_or("not complete")?;
        handshake(protocols).0.check(&head)
    }

    #[test]
    fn the_response_must_accept_the_handshake() {
        assert_eq!(check(&[], GOOD), Ok(String::new()));
        assert_eq!(check(&["a", "b"], &format!("{GOOD}Sec-WebSocket-Protocol: b\r\n")), Ok("b".to_string()));
        // Each wrong response.
        for bad in [
            GOOD.replace("101", "200"),
            GOOD.replace("Upgrade: WebSocket", "Upgrade: h2c"),
            GOOD.replace("Connection: keep-alive, Upgrade", "Connection: close"),
            GOOD.replace("s3pP", "S3PP"),
            GOOD.replace("Sec-WebSocket-Accept", "X"),
            format!("{GOOD}Sec-WebSocket-Accept: x\r\n"),
            format!("{GOOD}Sec-WebSocket-Extensions: permessage-deflate\r\n"),
            format!("{GOOD}Sec-WebSocket-Protocol: a\r\n"),
            GOOD.replace("HTTP/1.1", "HTTP/1.0"),
            GOOD.replace("101 ", "1011"),
            format!("{GOOD} folded: x\r\n"),
            format!("{GOOD}no colon\r\n"),
            "ICY 101 OK\r\n".to_string(),
        ] {
            assert!(check(&[], &bad).is_err(), "{bad}");
        }
        for protocol in ["", "Sec-WebSocket-Protocol: c\r\n", "Sec-WebSocket-Protocol: A\r\n", "Sec-WebSocket-Protocol: a, b\r\n", "Sec-WebSocket-Protocol: a\r\nSec-WebSocket-Protocol: a\r\n"] {
            assert!(check(&["a", "b"], &format!("{GOOD}{protocol}")).is_err(), "{protocol}");
        }
    }

    #[test]
    fn the_head_comes_in_parts_and_has_a_limit() {
        assert!(parse_head(b"").unwrap().is_none());
        assert!(parse_head(b"HTT").unwrap().is_none());
        assert!(parse_head(GOOD.as_bytes()).unwrap().is_none());
        assert!(parse_head(b"220 mail").is_err());
        let mut long = b"HTTP/1.1 101 x\r\na: ".to_vec();
        long.resize(MAX_HEAD + 1, b'x');
        assert!(parse_head(&long).is_err());
        assert_eq!(parse_head(format!("{GOOD}\r\nrest").as_bytes()).unwrap().unwrap().size, GOOD.len() + 2);
    }

    /// The items of a stream that comes byte by byte, and the items of the same stream in one part.
    fn read(bytes: &[u8]) -> Result<Vec<Item>, u16> {
        let run = |parts: Vec<&[u8]>| {
            let mut r = Reader::new(1000);
            let mut out = Vec::new();
            for mut part in parts {
                while let Some(item) = r.next(&mut part).map_err(|v| v.code)? {
                    out.push(item);
                }
                assert!(part.is_empty());
            }
            Ok(out)
        };
        let whole = run(vec![bytes]);
        assert_eq!(run(bytes.chunks(1).collect()), whole);
        whole
    }

    #[test]
    fn the_frames_of_the_rfc() {
        let text = |t: &str| Item::Text(t.to_string());
        assert_eq!(read(b"\x81\x05Hello"), Ok(vec![text("Hello")]));
        assert_eq!(read(b"\x01\x03Hel\x80\x02lo"), Ok(vec![text("Hello")]));
        assert_eq!(read(b"\x01\x03Hel\x89\x01p\x8A\x01q\x00\x00\x80\x02lo\x82\x00"), Ok(vec![Item::Ping(b"p".to_vec()), text("Hello"), Item::Binary(Vec::new())]));
        let mut long = b"\x82\x7E\x01\x00".to_vec();
        long.extend([7; 256]);
        assert_eq!(read(&long), Ok(vec![Item::Binary(vec![7; 256])]));
        // A character in two fragments.
        assert_eq!(read(b"\x01\x01\xC3\x80\x01\xA9"), Ok(vec![text("\u{E9}")]));
        assert_eq!(read(b"\x88\x00"), Ok(vec![Item::Close(None, String::new())]));
        assert_eq!(read(b"\x88\x05\x03\xE8bye"), Ok(vec![Item::Close(Some(1000), "bye".to_string())]));
    }

    #[test]
    fn a_frame_that_is_not_valid_is_a_violation() {
        for (bytes, code) in [
            (&b"\xC1\x00"[..], 1002),
            (b"\x81\x80\0\0\0\0", 1002),
            (b"\x80\x00", 1002),
            (b"\x01\x00\x81\x00", 1002),
            (b"\x83\x00", 1002),
            (b"\x8B\x00", 1002),
            (b"\x09\x00", 1002),
            (b"\x89\x7E\x00\x7E", 1002),
            (b"\x82\x7E\x00\x05", 1002),
            (b"\x82\x7F\x00\x00\x00\x00\x00\x00\xFF\xFF", 1002),
            (b"\x82\x7F\x80\x00\x00\x00\x00\x00\x00\x00", 1002),
            (b"\x82\x7F\x7F\xFF\xFF\xFF\xFF\xFF\xFF\xFF", 1009),
            (b"\x82\x7E\x03\xE9", 1009),
            (b"\x81\x01\xFF", 1007),
            (b"\x88\x01\x03", 1002),
            (b"\x88\x02\x03\xED", 1002),
            (b"\x88\x02\x03\xEE", 1002),
            (b"\x88\x02\x07\xD0", 1002),
            (b"\x88\x03\x03\xE8\xFF", 1007),
        ] {
            assert_eq!(read(bytes), Err(code), "{bytes:x?}");
        }
    }

    #[test]
    fn the_frames_of_the_client_are_masked() {
        assert_eq!(frame(TEXT, b"Hello", [0x37, 0xFA, 0x21, 0x3D]), b"\x81\x85\x37\xfa\x21\x3d\x7f\x9f\x4d\x51\x58");
        assert_eq!(frame(BINARY, &[0; 126], [1, 2, 3, 4])[..9], *b"\x82\xFE\x00\x7E\x01\x02\x03\x04\x01");
        assert_eq!(frame(BINARY, &[0; 65536], [0; 4])[..10], *b"\x82\xFF\0\0\0\0\0\x01\0\0");
        assert_eq!(close_payload(None, "x"), b"");
        assert_eq!(close_payload(Some(1000), "x"), b"\x03\xE8x");
        // The reason is cut at a character.
        assert_eq!(close_payload(Some(1000), &format!("{}\u{E9}", "x".repeat(122))).len(), 124);
    }
}
