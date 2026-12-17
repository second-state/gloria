//! Network data handling.
//!
//! This module has pure functions and plain types. It does no I/O. The host does the I/O.
//! The DOM bindings (`location`, `URL`, `URLSearchParams`, `fetch`, `XMLHttpRequest`,
//! `document.cookie`, `<a href>`, `<form>`) use this module.
//!
//! - [`url`]: the WHATWG URL Standard.
//! - [`url_pattern`]: the URL Pattern Standard.
//! - [`cookie`]: RFC 6265bis (cookies).
//! - [`form`]: the form submission encodings of the HTML Standard.
//! - [`mime`]: the MIME types of the MIME Sniffing Standard.
//! - [`http`]: the header, status, and `data:` URL rules of the Fetch Standard.
//! - [`integrity`]: the check of Subresource Integrity.
//! - [`cache`]: the HTTP cache (RFC 9111).
//! - [`encoding`]: the text decoders that need no data table (Encoding Standard).
//! - [`event_stream`]: the parser of an event stream (`EventSource`).
//! - [`websocket`]: the WebSocket protocol (RFC 6455) without the I/O.

pub mod cache;
pub mod cookie;
pub mod encoding;
pub mod event_stream;
pub mod form;
pub mod http;
pub mod integrity;
pub mod mime;
pub mod url;
pub mod url_pattern;
pub mod websocket;
