//! Network data handling.
//!
//! This module has pure functions and plain types. It does no I/O. The host does the I/O.
//! The DOM bindings (`location`, `URL`, `URLSearchParams`, `fetch`, `XMLHttpRequest`,
//! `document.cookie`, `<a href>`, `<form>`) use this module.
//!
//! - [`url`]: the WHATWG URL Standard.
//! - [`cookie`]: RFC 6265bis (cookies).
//! - [`form`]: the form submission encodings of the HTML Standard.

pub mod cookie;
pub mod form;
pub mod url;
