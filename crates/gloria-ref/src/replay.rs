//! The Network interface for a page that `scripts/save-page.py` saved.
//!
//! A saved page is a directory with the file `manifest.tsv` and the bodies of the responses. The manifest has one
//! line for each URL. The fields of a line have a tab between them:
//!
//! - `page`, then the URL of the document.
//! - `time`, then the time of the save in seconds since 1970-01-01T00:00Z.
//! - `url`, then the URL of a request, the path of the body in the directory, the status, the content type, and
//!   the URL after redirects. A status of 0 means that the saver did not get a response.
//!
//! A line that starts with `#` is a comment. `ReplayNetwork` does not use the network: a request for a URL that is
//! not in the manifest is an error, and `ReplayLog` records it.
//!
//! A script can put the time or a random number into a URL. Thus a replay must give the same time and the same
//! random numbers as the load that found the URLs: `ReplayClock` starts at the time of the save, and the replay
//! uses `TestEntropy`. A change of the engine can change the number of clock reads before a request. Thus a URL
//! that is not in the manifest also matches the one URL of the manifest that is equal to it when each run of 10
//! or more digits is ignored.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gloria::host::{Clock, ManualClock, Network, NetworkEvent, Request, RequestId};

/// The clock of the engine in a replay: the time of the save plus the time of the clock of the page.
/// Each read moves the clock of the page by 1 microsecond, so that a script that waits in a loop for the time to
/// change ends. The page makes the times of a script from the clock of the page (`script_time.rs`); thus the
/// clock of the page must move, not only the value that this clock gives.
pub struct ReplayClock {
    start_seconds: i64,
    page_clock: ManualClock,
}

impl ReplayClock {
    pub fn new(start_seconds: i64, page_clock: ManualClock) -> ReplayClock {
        ReplayClock { start_seconds, page_clock }
    }
}

impl gloria_js::clock::Clock for ReplayClock {
    fn now(&self) -> i128 {
        self.page_clock.advance(0.001);
        i128::from(self.start_seconds) * 1_000_000_000 + (self.page_clock.now() * 1e6) as i128
    }
    fn time_zone(&self) -> String {
        "UTC".into()
    }
}

struct Entry {
    file: String,
    status: u16,
    content_type: String,
    final_url: String,
}

/// The requests that a `ReplayNetwork` could not answer from the manifest. Each item is the method and the URL.
#[derive(Clone, Default)]
pub struct ReplayLog(Rc<RefCell<Vec<(String, String)>>>);

impl ReplayLog {
    /// Takes the requests that were not in the manifest.
    pub fn take_missing(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

/// A `Network` that answers each request from a saved page. The events of a request are ready after `poll` gave
/// `None` one time. Thus a page that starts a request in the handler of each response does not keep one
/// `Page::pump` busy without an end.
pub struct ReplayNetwork {
    dir: PathBuf,
    page_url: String,
    time: i64,
    entries: HashMap<String, Entry>,
    /// The URLs of the manifest without their long numbers. The value is `None` if two URLs give the same key.
    loose: HashMap<String, Option<String>>,
    events: VecDeque<(RequestId, NetworkEvent)>,
    /// The events of the requests that started after the last `None` of `poll`.
    started: VecDeque<(RequestId, NetworkEvent)>,
    log: ReplayLog,
}

impl ReplayNetwork {
    /// Reads the manifest of the saved page in `dir`.
    pub fn open(dir: &Path) -> Result<ReplayNetwork, String> {
        let path = dir.join("manifest.tsv");
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut page_url = None;
        let mut time = 0;
        let mut entries = HashMap::new();
        for line in text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["page", url] => page_url = Some(url.to_string()),
                ["time", seconds] => time = seconds.parse().map_err(|_| format!("{}: `{seconds}` is not a time", path.display()))?,
                ["url", url, file, status, content_type, final_url] => {
                    let status = status.parse().map_err(|_| format!("{}: `{status}` is not a status", path.display()))?;
                    // A body is a file of the directory of the page. The manifest is data that is not trusted.
                    if file.contains("..") || file.starts_with('/') || file.contains('\\') {
                        return Err(format!("{}: `{file}` is not a path in the directory of the page", path.display()));
                    }
                    let entry = Entry { file: file.to_string(), status, content_type: content_type.to_string(), final_url: final_url.to_string() };
                    entries.insert(without_fragment(url).to_string(), entry);
                }
                _ => return Err(format!("{}: `{line}` is not a line of a manifest", path.display())),
            }
        }
        let mut loose: HashMap<String, Option<String>> = HashMap::new();
        for url in entries.keys() {
            let key = without_long_numbers(url);
            if key != *url {
                loose.entry(key).and_modify(|other| *other = None).or_insert_with(|| Some(url.clone()));
            }
        }
        let page_url = page_url.ok_or_else(|| format!("{}: the manifest has no `page` line", path.display()))?;
        Ok(ReplayNetwork { dir: dir.to_path_buf(), page_url, time, entries, loose, events: VecDeque::new(), started: VecDeque::new(), log: ReplayLog::default() })
    }

    /// The URL of the document of the saved page.
    pub fn page_url(&self) -> &str {
        &self.page_url
    }

    /// The time of the save in seconds since 1970-01-01T00:00Z, or 0 if the manifest does not have it.
    pub fn time(&self) -> i64 {
        self.time
    }

    /// The record of the requests that are not in the manifest. Take it before the page gets the network.
    pub fn log(&self) -> ReplayLog {
        self.log.clone()
    }
}

fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(before, _)| before)
}

/// Replaces each run of 10 or more digits with `0`: a time in a URL is such a run.
fn without_long_numbers(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let mut rest = url;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let length = rest[start..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - start);
        out.push_str(&rest[..start]);
        out.push_str(if length >= 10 { "0" } else { &rest[start..start + length] });
        rest = &rest[start + length..];
    }
    out + rest
}

impl Network for ReplayNetwork {
    fn start(&mut self, id: RequestId, request: Request) {
        let url = without_fragment(&request.url);
        let loose = || self.loose.get(&without_long_numbers(url)).and_then(|other| self.entries.get(other.as_ref()?));
        // The saver sends only GET requests. A request with another method (a POST of a script) gets the saved
        // answer of its URL if the manifest has one: the replay does not look at the body.
        let entry = self.entries.get(url).or_else(loose);
        let Some(entry) = entry else {
            self.log.0.borrow_mut().push((request.method.clone(), url.to_string()));
            self.started.push_back((id, NetworkEvent::Error(format!("{url} is not in the saved page"))));
            return;
        };
        if entry.status == 0 {
            self.started.push_back((id, NetworkEvent::Error(format!("the saver got no response for {url}"))));
            return;
        }
        match std::fs::read(self.dir.join(&entry.file)) {
            Ok(bytes) => {
                let mut headers = Vec::new();
                if !entry.content_type.is_empty() {
                    headers.push(("content-type".to_string(), entry.content_type.clone()));
                }
                // A saved page has no CORS headers. The replay permits each origin, because the saver made
                // each request without credentials.
                headers.push(("access-control-allow-origin".to_string(), "*".to_string()));
                self.started.push_back((id, NetworkEvent::Response { status: entry.status, headers, url: entry.final_url.clone() }));
                self.started.push_back((id, NetworkEvent::Data(bytes)));
                self.started.push_back((id, NetworkEvent::Done));
            }
            Err(error) => self.started.push_back((id, NetworkEvent::Error(format!("cannot read {}: {error}", entry.file)))),
        }
    }

    fn cancel(&mut self, id: RequestId) {
        self.events.retain(|(event_id, _)| *event_id != id);
        self.started.retain(|(event_id, _)| *event_id != id);
    }

    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        let event = self.events.pop_front();
        if event.is_none() {
            self.events.append(&mut self.started);
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gloria::host::ResourceKind;

    fn events(network: &mut ReplayNetwork) -> Vec<NetworkEvent> {
        // The events of a new request are not ready in the pass of `poll` that is active.
        assert!(network.poll().is_none());
        std::iter::from_fn(|| network.poll()).map(|(_, event)| event).collect()
    }

    #[test]
    fn answers_from_the_manifest_only() {
        let dir = std::env::temp_dir().join(format!("gloria-replay-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::write(dir.join("files/0000.html"), "<p>one</p>").unwrap();
        let manifest = "# comment\npage\thttps://example.test/a\ntime\t1700000000\n\
            url\thttps://example.test/a\tfiles/0000.html\t200\ttext/html; charset=utf-8\thttps://example.test/a\n\
            url\thttps://example.test/t?now=1700000000123&n=5\tfiles/0000.html\t200\t\thttps://example.test/t\n\
            url\thttps://example.test/gone\t-\t0\t\thttps://example.test/gone\n";
        std::fs::write(dir.join("manifest.tsv"), manifest).unwrap();
        let mut network = ReplayNetwork::open(&dir).unwrap();
        let log = network.log();
        assert_eq!(network.page_url(), "https://example.test/a");
        assert_eq!(network.time(), 1_700_000_000);

        network.start(RequestId(1), Request::get("https://example.test/a#top", ResourceKind::Document));
        let got = events(&mut network);
        assert!(matches!(&got[0], NetworkEvent::Response { status: 200, url, .. } if url == "https://example.test/a"));
        assert!(matches!(&got[1], NetworkEvent::Data(bytes) if bytes == b"<p>one</p>"));
        assert!(matches!(got[2], NetworkEvent::Done));

        // The saver got no response: the request fails, and it is not a request that the manifest does not have.
        network.start(RequestId(2), Request::get("https://example.test/gone", ResourceKind::Image));
        assert!(matches!(events(&mut network)[..], [NetworkEvent::Error(_)]));
        assert!(log.take_missing().is_empty());

        // A URL with another time matches. A URL with another short number does not.
        network.start(RequestId(5), Request::get("https://example.test/t?now=1700000000999&n=5", ResourceKind::Script));
        assert_eq!(events(&mut network).len(), 3);
        assert_eq!(without_long_numbers("a1234567890b123c"), "a0b123c");

        network.start(RequestId(3), Request::get("https://example.test/b", ResourceKind::Script));
        let mut post = Request::get("https://example.test/c", ResourceKind::Other);
        post.method = "POST".to_string();
        network.start(RequestId(4), post);
        assert!(matches!(events(&mut network)[..], [NetworkEvent::Error(_), NetworkEvent::Error(_)]));
        let missing = log.take_missing();
        assert_eq!(missing, [("GET".to_string(), "https://example.test/b".to_string()), ("POST".to_string(), "https://example.test/c".to_string())]);

        // A POST gets the saved answer of its URL.
        let mut post = Request::get("https://example.test/a", ResourceKind::Other);
        post.method = "POST".to_string();
        network.start(RequestId(6), post);
        assert_eq!(events(&mut network).len(), 3);
        assert!(log.take_missing().is_empty());

        std::fs::write(dir.join("manifest.tsv"), "page\thttps://example.test/a\nurl\thttps://example.test/a\t../x\t200\t\thttps://example.test/a\n").unwrap();
        assert!(ReplayNetwork::open(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
