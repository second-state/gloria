//! Network data handling.
//!
//! This module has pure functions and plain types. It does no I/O. The host does the I/O.
//! The DOM bindings (`location`, `URL`, `URLSearchParams`, `fetch`, `XMLHttpRequest`,
//! `document.cookie`, `<a href>`, `<form>`) use this module.
//!
//! - [`url`]: the WHATWG URL Standard.
//! - [`cookie`]: RFC 6265bis (cookies).
//! - [`form`]: the form submission encodings of the HTML Standard.
//! - [`mime`]: the MIME types of the MIME Sniffing Standard.
//! - [`http`]: the header, status, and `data:` URL rules of the Fetch Standard.

pub mod cookie;
pub mod form;
pub mod http;
pub mod mime;
pub mod url;
