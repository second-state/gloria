//! The Network interface for local files, and the network streams of `WebSocket` without TLS.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

use gloria::host::{Network, NetworkEvent, Request, RequestId, StreamTarget};

/// A `Network` that reads `file://` URLs and plain paths. All events of a request are ready after `start`.
/// A `WebSocket` with the scheme `ws` gets a TCP connection.
pub struct FileNetwork {
    events: VecDeque<(RequestId, NetworkEvent)>,
    streams: TcpStreams,
}

impl FileNetwork {
    pub fn new() -> FileNetwork {
        FileNetwork { events: VecDeque::new(), streams: TcpStreams::default() }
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
        self.streams.close(id);
    }

    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.events.pop_front().or_else(|| self.streams.poll())
    }

    fn open_stream(&mut self, id: RequestId, target: &StreamTarget) -> bool {
        self.streams.open(id, target)
    }

    fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize {
        self.streams.write(id, bytes)
    }
}

/// The TCP connections of the network streams. A thread looks up the name of the server and connects, because these two
/// steps block. After that, no function blocks.
#[derive(Default)]
struct TcpStreams {
    list: Vec<(RequestId, Tcp)>,
}

enum Tcp {
    Connecting(Receiver<std::io::Result<TcpStream>>),
    Open(TcpStream),
}

impl TcpStreams {
    /// Returns false for TLS: the reference backend has no TLS.
    fn open(&mut self, id: RequestId, target: &StreamTarget) -> bool {
        if target.tls {
            return false;
        }
        let (sender, receiver) = channel();
        let address = (target.host.clone(), target.port);
        std::thread::spawn(move || {
            // If the page closed the stream, no one receives the result.
            let _ = sender.send(connect(&address));
        });
        self.list.push((id, Tcp::Connecting(receiver)));
        true
    }

    fn write(&mut self, id: RequestId, bytes: &[u8]) -> usize {
        match self.list.iter_mut().find(|(i, _)| *i == id) {
            // `poll` reports the error of a connection that broke.
            Some((_, Tcp::Open(stream))) => stream.write(bytes).unwrap_or(0),
            _ => 0,
        }
    }

    fn close(&mut self, id: RequestId) {
        self.list.retain(|(i, _)| *i != id);
    }

    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        for at in 0..self.list.len() {
            let (id, tcp) = &mut self.list[at];
            let id = *id;
            let event = match tcp {
                Tcp::Connecting(receiver) => match receiver.try_recv() {
                    Ok(Ok(stream)) => {
                        *tcp = Tcp::Open(stream);
                        continue;
                    }
                    Ok(Err(error)) => NetworkEvent::Error(error.to_string()),
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => NetworkEvent::Error("the connection failed".to_string()),
                },
                Tcp::Open(stream) => {
                    let mut buffer = vec![0; 64 * 1024];
                    match stream.read(&mut buffer) {
                        Ok(0) => NetworkEvent::Done,
                        Ok(size) => {
                            buffer.truncate(size);
                            return Some((id, NetworkEvent::Data(buffer)));
                        }
                        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => continue,
                        Err(error) => NetworkEvent::Error(error.to_string()),
                    }
                }
            };
            self.list.remove(at);
            return Some((id, event));
        }
        None
    }
}

fn connect(address: &(String, u16)) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(ErrorKind::NotFound, "the name of the server has no address");
    for address in (address.0.as_str(), address.1).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, Duration::from_secs(30)) {
            Ok(stream) => {
                stream.set_nonblocking(true)?;
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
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
