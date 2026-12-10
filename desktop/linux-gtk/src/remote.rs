//! HTTPS downloads (YouTube titles and thumbnails, update checks and
//! updates) in process: GIO's TLS sockets carry one HTTP/1.1 GET at a time
//! with a timeout per read and a size cap, the body read as it arrives.
//! Blocking calls run on a worker thread, so nothing waits on the UI, and
//! offline simply fails.
use gtk::gio::{self, prelude::*};
use std::path::{Path, PathBuf};

/// The body of `url`, at most `limit` bytes, or `None` on any failure.
/// Awaited on the main thread; the request runs on a worker.
pub(super) async fn fetch(url: &str, limit: usize) -> Option<Vec<u8>> {
    fetch_with(url, limit, &[]).await
}

/// `fetch` with extra request headers (as `("Accept", "…")`).
pub(super) async fn fetch_with(url: &str, limit: usize, headers: &[(&'static str, &'static str)]) -> Option<Vec<u8>> {
    let (url, headers) = (url.to_owned(), headers.to_vec());
    gio::spawn_blocking(move || get_with(&url, limit, &headers)).await.ok().flatten()
}

/// The body of `url` (HTTPS only, following up to three redirects), at
/// most `limit` bytes. Blocks: call it off the main thread.
pub(super) fn get(url: &str, limit: usize) -> Option<Vec<u8>> {
    get_with(url, limit, &[])
}

fn get_with(url: &str, limit: usize, headers: &[(&str, &str)]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    transfer(url, limit, headers, 10, &mut |piece| {
        body.extend_from_slice(piece);
        true
    })?;
    (!body.is_empty()).then_some(body)
}

/// Save `url` to `path` (at most `limit` bytes), streaming. Blocks.
pub(super) fn download(url: &str, path: &Path, limit: usize) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut failed = None;
    let done = transfer(url, limit, &[], 60, &mut |piece| match file.write_all(piece) {
        Ok(()) => true,
        Err(error) => {
            failed = Some(error.to_string());
            false
        }
    });
    if let Some(error) = failed {
        return Err(error);
    }
    done.ok_or_else(|| String::from("download failed"))?;
    file.flush().map_err(|error| error.to_string())
}

/// One GET, following redirects; the 200's body goes to `sink` piece by
/// piece (it returns `false` to stop). `timeout` is seconds per read.
fn transfer(url: &str, limit: usize, headers: &[(&str, &str)], timeout: u32, sink: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
    let mut url = url.to_owned();
    for _ in 0..4 {
        let (host, path) = split_url(&url)?;
        let client = gio::SocketClient::new();
        client.set_tls(true);
        client.set_timeout(timeout);
        let connection = client.connect_to_host(host, 443, gio::Cancellable::NONE).ok()?;
        // Some servers end TLS without a close_notify; the body's own
        // length is checked instead.
        if let Some(tls) = connection
            .downcast_ref::<gio::TcpWrapperConnection>()
            .map(|wrapper| wrapper.base_io_stream())
            .and_then(|stream| stream.downcast::<gio::TlsConnection>().ok())
        {
            tls.set_require_close_notify(false);
        } else if let Some(tls) = connection.dynamic_cast_ref::<gio::TlsConnection>() {
            tls.set_require_close_notify(false);
        }
        let mut message = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Reze\r\nAccept-Encoding: identity\r\nConnection: close\r\n");
        if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("accept")) {
            message.push_str("Accept: */*\r\n");
        }
        for (name, value) in headers {
            if !(name.contains(['\r', '\n']) || value.contains(['\r', '\n'])) {
                message.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        message.push_str("\r\n");
        connection.output_stream().write_all(message.as_bytes(), gio::Cancellable::NONE).ok()?;
        let input = connection.input_stream();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut read = |buffer: &mut [u8]| input.read(buffer, gio::Cancellable::NONE).ok();
        // The head: up to the blank line.
        let mut head = Vec::new();
        let split = loop {
            if let Some(at) = head.windows(4).position(|window| window == b"\r\n\r\n") {
                break at;
            }
            if head.len() > 64 * 1024 {
                return None;
            }
            let count = read(&mut buffer)?;
            if count == 0 {
                return None;
            }
            head.extend_from_slice(&buffer[..count]);
        };
        let rest = head.split_off(split + 4);
        let reply = parse_head(&head[..split])?;
        match reply {
            Head::Redirect(location) => {
                let _ = connection.close(gio::Cancellable::NONE);
                url = redirect(&url, &location)?;
            }
            Head::Body(framing) => {
                let mut body = Body::new(framing, limit);
                let mut feed = |piece: &[u8], body: &mut Body| body.feed(piece, sink);
                let mut done = feed(&rest, &mut body)?;
                while !done {
                    let count = match read(&mut buffer) {
                        Some(count) => count,
                        // A cut after a whole body still counts.
                        None => 0,
                    };
                    if count == 0 {
                        done = body.finish()?;
                        break;
                    }
                    done = feed(&buffer[..count], &mut body)?;
                }
                let _ = connection.close(gio::Cancellable::NONE);
                return done.then_some(());
            }
        }
    }
    None
}

/// (host, path) of an `https://` URL.
fn split_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let path = path.split('#').next().unwrap_or_default();
    let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid.then_some((host, if path.is_empty() { "/" } else { path }))
}

/// Where a redirect goes: an `https://` URL, or a path on the same host.
fn redirect(from: &str, location: &str) -> Option<String> {
    if location.starts_with("https://") {
        Some(location.to_owned())
    } else if location.starts_with('/') && !location.starts_with("//") {
        let (host, _) = split_url(from)?;
        Some(format!("https://{host}{location}"))
    } else {
        None
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Framing {
    Length(usize),
    Chunked,
    Close,
}

#[derive(Debug, PartialEq)]
enum Head {
    Body(Framing),
    Redirect(String),
}

/// A response head (status line and headers): how a 200's body is
/// framed, a redirect's target, or `None` for anything else.
fn parse_head(head: &[u8]) -> Option<Head> {
    let head = std::str::from_utf8(head).ok()?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(String, &str)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim()))
        .collect();
    let header = |name: &str| headers.iter().find(|(key, _)| key == name).map(|(_, value)| *value);
    match status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => return header("location").map(|location| Head::Redirect(location.to_owned())),
        _ => return None,
    }
    Some(Head::Body(if header("transfer-encoding").is_some_and(|value| value.eq_ignore_ascii_case("chunked")) {
        Framing::Chunked
    } else if let Some(length) = header("content-length") {
        Framing::Length(length.parse().ok()?)
    } else {
        Framing::Close
    }))
}

/// A body read as it arrives, framed by length, chunks or the end.
struct Body {
    framing: Framing,
    limit: usize,
    taken: usize,
    /// Chunked: unparsed bytes, and the bytes left in the current chunk
    /// (`None` while a size line is due).
    pending: Vec<u8>,
    chunk: Option<usize>,
}

impl Body {
    fn new(framing: Framing, limit: usize) -> Self {
        Self { framing, limit, taken: 0, pending: Vec::new(), chunk: None }
    }

    /// Take `piece`; `Some(true)` once the body is whole, `None` on an
    /// error (too long, malformed, or the sink stopped).
    fn feed(&mut self, piece: &[u8], sink: &mut dyn FnMut(&[u8]) -> bool) -> Option<bool> {
        match self.framing {
            Framing::Length(length) => {
                if length > self.limit {
                    return None;
                }
                let take = piece.len().min(length - self.taken);
                self.give(&piece[..take], sink)?;
                Some(self.taken == length)
            }
            Framing::Close => {
                self.give(piece, sink)?;
                Some(false)
            }
            Framing::Chunked => {
                self.pending.extend_from_slice(piece);
                let mut at = 0;
                let result = loop {
                    match self.chunk {
                        None => {
                            let Some(end) = self.pending[at..].windows(2).position(|window| window == b"\r\n") else {
                                break Some(false);
                            };
                            let line = std::str::from_utf8(&self.pending[at..at + end]).ok()?;
                            let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
                            at += end + 2;
                            if size == 0 {
                                break Some(true);
                            }
                            self.chunk = Some(size);
                        }
                        Some(0) => {
                            if self.pending.len() < at + 2 {
                                break Some(false);
                            }
                            if &self.pending[at..at + 2] != b"\r\n" {
                                return None;
                            }
                            at += 2;
                            self.chunk = None;
                        }
                        Some(left) => {
                            let take = left.min(self.pending.len() - at);
                            if take == 0 {
                                break Some(false);
                            }
                            let piece = self.pending[at..at + take].to_vec();
                            self.give(&piece, sink)?;
                            at += take;
                            self.chunk = Some(left - take);
                        }
                    }
                };
                self.pending.drain(..at);
                result
            }
        }
    }

    /// The connection ended: whole only for a body framed by its end.
    fn finish(&self) -> Option<bool> {
        (self.framing == Framing::Close).then_some(true)
    }

    fn give(&mut self, piece: &[u8], sink: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
        self.taken += piece.len();
        (self.taken <= self.limit && (piece.is_empty() || sink(piece))).then_some(())
    }
}

/// `~/.cache/super-md/<folder>`, created on demand.
pub(super) fn cache_dir(folder: &str) -> PathBuf {
    crate::app_dirs::cache().join(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body of a whole response fed `step` bytes at a time.
    fn body(response: &[u8], limit: usize, step: usize) -> Option<Vec<u8>> {
        let split = response.windows(4).position(|window| window == b"\r\n\r\n")?;
        let Head::Body(framing) = parse_head(&response[..split])? else { return None };
        let mut body = Body::new(framing, limit);
        let mut out = Vec::new();
        let mut sink = |piece: &[u8]| {
            out.extend_from_slice(piece);
            true
        };
        let mut done = false;
        for piece in response[split + 4..].chunks(step.max(1)) {
            done = body.feed(piece, &mut sink)?;
            if done {
                break;
            }
        }
        if !done {
            done = body.finish()?;
        }
        done.then_some(out)
    }

    #[test]
    fn reads_a_body_by_length_chunks_or_close() {
        let by_length = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: image/jpeg\r\n\r\nhello";
        let chunked = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\n{\"tit\r\n9;ext\r\nle\":\"Hi\"}\r\n0\r\n\r\n";
        let closed = b"HTTP/1.0 200 OK\r\n\r\nrest";
        for step in [1, 2, 3, 7, 1000] {
            assert_eq!(body(by_length, 100, step).as_deref(), Some(&b"hello"[..]));
            assert_eq!(body(chunked, 100, step).as_deref(), Some(&b"{\"title\":\"Hi\"}"[..]), "step {step}");
            assert_eq!(body(closed, 100, step).as_deref(), Some(&b"rest"[..]));
        }
    }

    #[test]
    fn refuses_short_long_and_failed_replies() {
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort", 100, 4), None);
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello", 4, 4), None);
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel", 100, 2), None);
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhelloXX0\r\n\r\n", 100, 2), None);
        assert_eq!(body(b"HTTP/1.0 200 OK\r\n\r\ntoo long", 3, 2), None);
        assert_eq!(parse_head(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0"), None);
        assert_eq!(parse_head(b"garbage"), None);
    }

    #[test]
    fn follows_https_redirects_only() {
        assert_eq!(parse_head(b"HTTP/1.1 301 Moved\r\nLocation: /vi/x/0.jpg"), Some(Head::Redirect("/vi/x/0.jpg".into())));
        assert_eq!(redirect("https://img.youtube.com/a", "/vi/x/0.jpg").as_deref(), Some("https://img.youtube.com/vi/x/0.jpg"));
        assert_eq!(redirect("https://a.com/", "https://b.com/c").as_deref(), Some("https://b.com/c"));
        assert_eq!(redirect("https://a.com/", "http://b.com/c"), None);
        assert_eq!(redirect("https://a.com/", "//b.com/c"), None);
    }

    #[test]
    fn splits_only_plain_https_urls() {
        assert_eq!(split_url("https://img.youtube.com/vi/abc/hqdefault.jpg"), Some(("img.youtube.com", "/vi/abc/hqdefault.jpg")));
        assert_eq!(split_url("https://www.youtube.com/oembed?format=json"), Some(("www.youtube.com", "/oembed?format=json")));
        assert_eq!(split_url("https://example.com"), Some(("example.com", "/")));
        assert_eq!(split_url("http://example.com/"), None);
        assert_eq!(split_url("https://user@example.com/"), None);
        assert_eq!(split_url("https://example.com:8443/"), None);
        assert_eq!(split_url("https://example.com/a b"), None);
    }

    /// Needs the network: `cargo test -- --ignored remote`.
    #[test]
    #[ignore]
    fn fetches_a_thumbnail_a_title_and_a_release() {
        let jpeg = get(&smd_document::editing::youtube_thumbnail("dQw4w9WgXcQ"), 2_000_000).expect("thumbnail");
        assert!(jpeg.starts_with(&[0xff, 0xd8]));
        let json = get("https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3DdQw4w9WgXcQ", 64 * 1024).expect("oEmbed");
        let title = serde_json::from_slice::<serde_json::Value>(&json).unwrap()["title"].as_str().unwrap().to_owned();
        assert!(!title.is_empty());
        let release = get_with(crate::app_pages::LATEST_API, 1_000_000, &[("Accept", "application/vnd.github+json")]).expect("release");
        let release: serde_json::Value = serde_json::from_slice(&release).unwrap();
        assert!(release["tag_name"].as_str().is_some());
        // A release asset: GitHub redirects it to its storage host.
        let tag = release["tag_name"].as_str().unwrap();
        let asset = release["assets"].as_array().unwrap().iter().min_by_key(|asset| asset["size"].as_u64().unwrap()).unwrap();
        let url = format!("https://github.com/YashMahawa/reze/releases/download/{tag}/{}", asset["name"].as_str().unwrap());
        let file = std::env::temp_dir().join("reze-remote-test.download");
        download(&url, &file, 500_000_000).expect("asset");
        assert_eq!(std::fs::metadata(&file).unwrap().len(), asset["size"].as_u64().unwrap());
        let _ = std::fs::remove_file(file);
    }
}
