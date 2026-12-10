//! Small HTTPS downloads (YouTube titles and thumbnails) in process: GIO's
//! TLS sockets carry one HTTP/1.1 GET with a short timeout and a size cap.
//! Blocking calls run on a worker thread, so nothing waits on the UI, and
//! offline simply returns `None`.
use gtk::gio::{self, prelude::*};
use std::path::PathBuf;

/// The body of `url`, at most `limit` bytes, or `None` on any failure.
/// Awaited on the main thread; the request runs on a worker.
pub(super) async fn fetch(url: &str, limit: usize) -> Option<Vec<u8>> {
    let url = url.to_owned();
    gio::spawn_blocking(move || get(&url, limit)).await.ok().flatten()
}

/// The body of `url` (HTTPS only, following up to three redirects), at
/// most `limit` bytes. Blocks: call it off the main thread.
pub(super) fn get(url: &str, limit: usize) -> Option<Vec<u8>> {
    let mut url = url.to_owned();
    for _ in 0..4 {
        let (host, path) = split_url(&url)?;
        let response = request(host, path, limit)?;
        match parse_response(&response, limit)? {
            Reply::Body(body) => return (!body.is_empty()).then_some(body),
            Reply::Redirect(location) => url = redirect(&url, &location)?,
        }
    }
    None
}

fn request(host: &str, path: &str, limit: usize) -> Option<Vec<u8>> {
    let client = gio::SocketClient::new();
    client.set_tls(true);
    client.set_timeout(10);
    let connection = client.connect_to_host(host, 443, gio::Cancellable::NONE).ok()?;
    // Some servers end TLS without a close_notify; the body's length is
    // checked below instead.
    if let Some(tls) = connection.downcast_ref::<gio::TcpWrapperConnection>().map(|wrapper| wrapper.base_io_stream()).and_then(|stream| stream.downcast::<gio::TlsConnection>().ok()) {
        tls.set_require_close_notify(false);
    } else if let Some(tls) = connection.dynamic_cast_ref::<gio::TlsConnection>() {
        tls.set_require_close_notify(false);
    }
    let message = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Reze\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    connection.output_stream().write_all(message.as_bytes(), gio::Cancellable::NONE).ok()?;
    let input = connection.input_stream();
    let mut data = Vec::new();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        match input.read(&mut buffer, gio::Cancellable::NONE) {
            Ok(0) => break,
            Ok(read) => data.extend_from_slice(&buffer[..read]),
            // A connection cut after a complete body still counts.
            Err(_) if !data.is_empty() => break,
            Err(_) => return None,
        }
        if data.len() > limit + 64 * 1024 {
            return None;
        }
    }
    let _ = connection.close(gio::Cancellable::NONE);
    Some(data)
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

#[derive(Debug, PartialEq)]
enum Reply {
    Body(Vec<u8>),
    Redirect(String),
}

/// An HTTP/1.1 response: a 200's whole body (by Content-Length, chunks or
/// the connection's end), a redirect's target, or `None`.
fn parse_response(response: &[u8], limit: usize) -> Option<Reply> {
    let split = response.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&response[..split]).ok()?;
    let body = &response[split + 4..];
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(String, &str)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim()))
        .collect();
    let header = |name: &str| headers.iter().find(|(key, _)| key == name).map(|(_, value)| *value);
    match status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => return header("location").map(|location| Reply::Redirect(location.to_owned())),
        _ => return None,
    }
    let body = if header("transfer-encoding").is_some_and(|value| value.eq_ignore_ascii_case("chunked")) {
        dechunk(body, limit)?
    } else if let Some(length) = header("content-length") {
        let length: usize = length.parse().ok()?;
        (length <= limit && body.len() >= length).then(|| body[..length].to_vec())?
    } else {
        body.to_vec()
    };
    (body.len() <= limit).then_some(Reply::Body(body))
}

/// A chunked body joined, or `None` if it is cut short or too long.
fn dechunk(mut data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = data.windows(2).position(|window| window == b"\r\n")?;
        let size_text = std::str::from_utf8(&data[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Some(body);
        }
        if data.len() < size + 2 || body.len() + size > limit {
            return None;
        }
        body.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

/// `~/.cache/super-md/<folder>`, created on demand.
pub(super) fn cache_dir(folder: &str) -> PathBuf {
    crate::app_dirs::cache().join(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_body_by_length_chunks_or_close() {
        let by_length = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: image/jpeg\r\n\r\nhello";
        assert_eq!(parse_response(by_length, 100), Some(Reply::Body(b"hello".to_vec())));
        let chunked = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\n{\"tit\r\n9;ext\r\nle\":\"Hi\"}\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked, 100), Some(Reply::Body(b"{\"title\":\"Hi\"}".to_vec())));
        let closed = b"HTTP/1.0 200 OK\r\n\r\nrest";
        assert_eq!(parse_response(closed, 100), Some(Reply::Body(b"rest".to_vec())));
    }

    #[test]
    fn refuses_short_long_and_failed_replies() {
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort", 100), None);
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello", 4), None);
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel", 100), None);
        assert_eq!(parse_response(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n", 100), None);
        assert_eq!(parse_response(b"garbage", 100), None);
    }

    #[test]
    fn follows_https_redirects_only() {
        let moved = b"HTTP/1.1 301 Moved\r\nLocation: /vi/x/0.jpg\r\n\r\n";
        assert_eq!(parse_response(moved, 10), Some(Reply::Redirect("/vi/x/0.jpg".into())));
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
    fn fetches_a_thumbnail_and_a_title() {
        let jpeg = get(&smd_document::editing::youtube_thumbnail("dQw4w9WgXcQ"), 2_000_000).expect("thumbnail");
        assert!(jpeg.starts_with(&[0xff, 0xd8]));
        let json = get("https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3DdQw4w9WgXcQ", 64 * 1024).expect("oEmbed");
        let title = serde_json::from_slice::<serde_json::Value>(&json).unwrap()["title"].as_str().unwrap().to_owned();
        assert!(!title.is_empty());
    }
}
