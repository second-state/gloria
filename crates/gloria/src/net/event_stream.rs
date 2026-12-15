//! The parser of an event stream (HTML Standard, sections 9.2.5 and 9.2.6, "Parsing an event stream" and
//! "Interpreting an event stream"). The bytes come in parts. A part can end at each byte.
//!
//! The parser has no limit of its own for a line and for an event: `EventStream::held` gives the bytes that it
//! holds, and the caller counts them in a budget of the page (`crate::js::sockets`).
//!
//! The events of a stream share the text of the last event ID: an event has as few as six bytes, and an ID has no
//! limit. A copy for each event would let a server fill the memory with a few bytes.

use std::rc::Rc;

/// An event that the stream dispatches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamEvent {
    /// The type: `message`, or the value of the field `event`.
    pub kind: String,
    pub data: String,
    /// The last event ID at the time of the dispatch.
    pub last_id: Rc<str>,
}

/// The state of the parser between two parts of a stream.
pub struct EventStream {
    /// The bytes of a line whose end did not come.
    line: Vec<u8>,
    /// The last byte was a CR: an LF that comes next is a part of the same line end.
    after_cr: bool,
    /// No line came: the byte order mark is at the start of the first line.
    first: bool,
    data: String,
    kind: String,
    /// The last event ID buffer.
    id: Rc<str>,
    last_id: Rc<str>,
    /// The value of the last field `retry` that the caller did not take.
    retry: Option<u32>,
}

impl EventStream {
    /// A parser for a new stream. `last_id` is the last event ID of the `EventSource`: an event without a field
    /// `id` after a new connection keeps it, as the browsers do.
    pub fn new(last_id: &str) -> EventStream {
        let id: Rc<str> = Rc::from(last_id);
        EventStream {
            line: Vec::new(),
            after_cr: false,
            first: true,
            data: String::new(),
            kind: String::new(),
            id: id.clone(),
            last_id: id,
            retry: None,
        }
    }

    /// The number of bytes that the parser holds for the line and the event that are not complete.
    pub fn held(&self) -> usize {
        self.line.len() + self.data.len() + self.kind.len() + self.id.len() + self.last_id.len()
    }

    /// The last event ID string: the value of the `Last-Event-ID` header of the next connection.
    pub fn last_id(&self) -> &Rc<str> {
        &self.last_id
    }

    /// The reconnection time in milliseconds that the stream set since the last call.
    pub fn take_retry(&mut self) -> Option<u32> {
        self.retry.take()
    }

    /// Reads the next bytes of the stream and returns the events that they complete.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            if std::mem::take(&mut self.after_cr) && rest[0] == b'\n' {
                rest = &rest[1..];
                continue;
            }
            let Some(end) = rest.iter().position(|b| matches!(b, b'\n' | b'\r')) else {
                self.line.extend_from_slice(rest);
                break;
            };
            self.after_cr = rest[end] == b'\r';
            if self.line.is_empty() {
                self.end_line(&rest[..end], &mut out);
            } else {
                let mut line = std::mem::take(&mut self.line);
                line.extend_from_slice(&rest[..end]);
                self.end_line(&line, &mut out);
            }
            rest = &rest[end + 1..];
        }
        out
    }

    fn end_line(&mut self, mut line: &[u8], out: &mut Vec<StreamEvent>) {
        if std::mem::take(&mut self.first) {
            line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
        }
        if line.is_empty() {
            return self.dispatch(out);
        }
        // A line end is an ASCII byte, so it does not cut a character: each line decodes alone.
        let line = String::from_utf8_lossy(line);
        let (field, value) = match line.split_once(':') {
            Some(("", _)) => return,
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (&*line, ""),
        };
        match field {
            "event" => self.kind = value.to_string(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" if !value.contains('\0') => self.id = Rc::from(value),
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                // A number that does not fit is the largest time of a timer.
                self.retry = Some(value.parse::<u32>().unwrap_or(u32::MAX).min(i32::MAX as u32));
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, out: &mut Vec<StreamEvent>) {
        self.last_id = self.id.clone();
        let mut data = std::mem::take(&mut self.data);
        let kind = std::mem::take(&mut self.kind);
        if data.is_empty() {
            return;
        }
        data.pop();
        out.push(StreamEvent { kind: if kind.is_empty() { "message".to_string() } else { kind }, data, last_id: self.last_id.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(text: &[u8]) -> Vec<(String, String, String)> {
        EventStream::new("").push(text).into_iter().map(|e| (e.kind, e.data, e.last_id.to_string())).collect()
    }

    fn e(kind: &str, data: &str, id: &str) -> (String, String, String) {
        (kind.to_string(), data.to_string(), id.to_string())
    }

    /// The examples of the standard.
    #[test]
    fn the_examples_of_the_standard() {
        assert_eq!(events(b"data: YHOO\ndata: +2\ndata: 10\n\n"), [e("message", "YHOO\n+2\n10", "")]);
        assert_eq!(events(b": test stream\n\ndata: first event\nid: 1\n\ndata:second event\nid\n\ndata:  third event\n\n"), [e("message", "first event", "1"), e("message", "second event", ""), e("message", " third event", "")]);
        // The last block has no empty line after it: it gives no event.
        assert_eq!(events(b"data\n\ndata\ndata\n\ndata:"), [e("message", "", ""), e("message", "\n", "")]);
        assert_eq!(events(b"data:test\n\ndata: test\n\n"), [e("message", "test", ""), e("message", "test", "")]);
    }

    #[test]
    fn each_line_end_and_each_cut_give_the_same_events() {
        let text = "\u{FEFF}event: a\r\ndata: \u{4F60}\r\rid: 7\ndata: x\r\n\r\ndata: y\n\n".as_bytes();
        let whole = events(text);
        assert_eq!(whole, [e("a", "\u{4F60}", ""), e("message", "x", "7"), e("message", "y", "7")]);
        for cut in 0..=text.len() {
            let mut p = EventStream::new("");
            let mut out = p.push(&text[..cut]);
            out.extend(p.push(&text[cut..]));
            let out: Vec<_> = out.into_iter().map(|e| (e.kind, e.data, e.last_id.to_string())).collect();
            assert_eq!(out, whole, "cut at {cut}");
        }
    }

    #[test]
    fn the_fields_have_the_rules_of_the_standard() {
        // A field name has case. An unknown field gives nothing. An `id` with a NULL has no effect.
        assert_eq!(events(b"Data: no\ndata : no\nx: y\nid: 3\nid: a\0b\ndata: yes\n\n"), [e("message", "yes", "3")]);
        // An event without data gives no event, and its type goes away. Its ID stays.
        assert_eq!(events(b"event: a\nid: 4\n\ndata: x\n\n"), [e("message", "x", "4")]);
        // Bytes that are not UTF-8.
        assert_eq!(events(b"data: a\xFFb\n\n"), [e("message", "a\u{FFFD}b", "")]);
        // The byte order mark is removed one time only.
        assert_eq!(events(b"\xEF\xBB\xBF\xEF\xBB\xBFdata: a\n\n\xEF\xBB\xBFdata: b\n\ndata: c\n\n"), [e("message", "c", "")]);
    }

    #[test]
    fn the_reconnection_time_has_only_digits() {
        let retry = |text: &str| {
            let mut p = EventStream::new("");
            p.push(text.as_bytes());
            p.take_retry()
        };
        assert_eq!(retry("retry: 500\n"), Some(500));
        assert_eq!(retry("retry: 0\n"), Some(0));
        assert_eq!(retry("retry: 99999999999999999999\n"), Some(i32::MAX as u32));
        for text in ["retry: -1\n", "retry: 1.5\n", "retry: 5s\n", "retry:\n", "retry: +5\n", "retry: 5 \n", "retry: 5"] {
            assert_eq!(retry(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_last_id_goes_to_the_next_connection() {
        let mut p = EventStream::new("5");
        assert_eq!(p.push(b"data: x\n\n")[0].last_id.as_ref(), "5");
        p.push(b"id: 6\n");
        assert_eq!(p.last_id().as_ref(), "5", "an event that is not complete does not change the ID");
        p.push(b"\n");
        assert_eq!(p.last_id().as_ref(), "6");
    }

    #[test]
    fn the_parser_tells_the_bytes_that_it_holds() {
        let mut p = EventStream::new("");
        p.push(&[b'x'; 1000]);
        assert_eq!(p.held(), 1000);
        p.push(b"\n");
        assert_eq!(p.held(), 0);
        p.push(b"data: 123\n");
        assert_eq!(p.held(), 4);
    }
}
