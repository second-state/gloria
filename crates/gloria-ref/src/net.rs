//! The Network interface for local files.

use std::collections::VecDeque;

use gloria::host::{Network, NetworkEvent, Request, RequestId};

/// A `Network` that reads `file://` URLs and plain paths. All events of a request are ready after `start`.
pub struct FileNetwork {
    events: VecDeque<(RequestId, NetworkEvent)>,
}

impl FileNetwork {
    pub fn new() -> FileNetwork {
        FileNetwork { events: VecDeque::new() }
    }
}

impl Default for FileNetwork {
    fn default() -> Self {
        Self::new()
    }
}

impl Network for FileNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        let result = file_path(&request.url).and_then(|path| match std::fs::read(&path) {
            Ok(bytes) => Ok((path, bytes)),
            Err(error) => Err(format!("cannot read {path}: {error}")),
        });
        match result {
            Ok((path, bytes)) => {
                let mut headers = Vec::new();
                if let Some(content_type) = content_type(&path) {
                    headers.push(("content-type".to_string(), content_type.to_string()));
                }
                self.events.push_back((id, NetworkEvent::Response { status: 200, headers, url: request.url }));
                self.events.push_back((id, NetworkEvent::Data(bytes)));
                self.events.push_back((id, NetworkEvent::Done));
            }
            Err(message) => self.events.push_back((id, NetworkEvent::Error(message))),
        }
    }

    fn cancel(&mut self, id: RequestId) {
        self.events.retain(|(event_id, _)| *event_id != id);
    }

    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.events.pop_front()
    }
}

/// Returns the path of the file that a URL names. A string without a scheme is a path and is not decoded.
fn file_path(url: &str) -> Result<String, String> {
    let Some(scheme_end) = scheme_length(url) else {
        return Ok(url.to_string());
    };
    if !url[..scheme_end].eq_ignore_ascii_case("file") {
        return Err(format!("the scheme of {url} is not file"));
    }
    let mut rest = &url[scheme_end + 1..];
    if let Some(end) = rest.find(['?', '#']) {
        rest = &rest[..end];
    }
    if let Some(after) = rest.strip_prefix("//") {
        // `file://host/path`: only the local host is permitted.
        let slash = after.find('/').unwrap_or(after.len());
        let host = &after[..slash];
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return Err(format!("the host of {url} is not the local host"));
        }
        rest = &after[slash..];
    }
    Ok(percent_decode(rest))
}

/// The length of the scheme of a URL. One letter is not a scheme: it can be a drive letter.
fn scheme_length(url: &str) -> Option<usize> {
    let end = url.find(':')?;
    let scheme = &url[..end];
    let valid = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(end)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn content_type(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "txt" => "text/plain",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_of_urls() {
        assert_eq!(file_path("/a/b.html").unwrap(), "/a/b.html");
        assert_eq!(file_path("a%20b.html").unwrap(), "a%20b.html");
        assert_eq!(file_path("file:///a/b%20c.html?x=1#top").unwrap(), "/a/b c.html");
        assert_eq!(file_path("file://localhost/a/%E4%BD%A0.css").unwrap(), "/a/你.css");
        assert_eq!(file_path("file:/a/100%.txt").unwrap(), "/a/100%.txt");
        assert_eq!(file_path("file:///a/%41%4").unwrap(), "/a/A%4");
        assert!(file_path("file://example.com/a").is_err());
        assert!(file_path("https://example.com/a").is_err());
    }
}
