//! Bounded HTTP/1.x request parsing for the local browser viewer.
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 128 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct ConnectionSlot(pub Arc<AtomicUsize>);
impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
}
#[derive(Debug)]
pub(super) enum Rejection {
    Io(io::Error),
    Status(&'static str),
}
impl From<io::Error> for Rejection {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
const BAD: Rejection = Rejection::Status("400 Bad Request");

fn read_chunk(
    stream: &mut TcpStream,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<usize, Rejection> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|t| !t.is_zero())
        .ok_or(Rejection::Status("408 Request Timeout"))?;
    stream.set_read_timeout(Some(remaining))?;
    match stream.read(buf) {
        Ok(n) => Ok(n),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            Err(Rejection::Status("408 Request Timeout"))
        }
        Err(e) => Err(e.into()),
    }
}

fn host_allowed(host: &str, local: SocketAddr) -> bool {
    if host.eq_ignore_ascii_case(&local.to_string()) {
        return true;
    }
    if local.port() == 80
        && local
            .to_string()
            .strip_suffix(":80")
            .is_some_and(|ip| host.eq_ignore_ascii_case(ip))
    {
        return true;
    }
    local.ip().is_loopback()
        && (host.eq_ignore_ascii_case(&format!("localhost:{}", local.port()))
            || local.port() == 80 && host.eq_ignore_ascii_case("localhost"))
}

fn parse_headers(
    header: &str,
    local: SocketAddr,
    auth: Option<&str>,
) -> Result<(String, String, usize), Rejection> {
    let mut lines = header.split("\r\n");
    let mut request = lines.next().ok_or(BAD)?.split(' ');
    let method = request.next().ok_or(BAD)?;
    let path = request.next().ok_or(BAD)?;
    let version = request.next().ok_or(BAD)?;
    if request.next().is_some()
        || !matches!(version, "HTTP/1.1" | "HTTP/1.0")
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.bytes().any(|b| b.is_ascii_control())
    {
        return Err(BAD);
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(BAD)?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(BAD);
        }
        let value = value.trim();
        if value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            || headers.insert(name.to_ascii_lowercase(), value).is_some()
        {
            return Err(BAD);
        }
    }
    let host = headers.get("host").ok_or(BAD)?;
    if !host_allowed(host, local) {
        return Err(Rejection::Status("403 Forbidden"));
    }
    if headers
        .get("origin")
        .is_some_and(|origin| !origin.eq_ignore_ascii_case(&format!("http://{host}")))
    {
        return Err(Rejection::Status("403 Forbidden"));
    }
    if headers
        .get("sec-fetch-site")
        .is_some_and(|site| matches!(*site, "cross-site" | "same-site"))
    {
        return Err(Rejection::Status("403 Forbidden"));
    }
    if auth.is_some_and(|expected| headers.get("authorization").copied() != Some(expected)) {
        return Err(Rejection::Status("401 Unauthorized"));
    }
    if headers.contains_key("transfer-encoding") {
        return Err(BAD);
    }
    let length = headers.get("content-length").map_or(Ok(0usize), |value| {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD);
        }
        value.parse().map_err(|_| BAD)
    })?;
    if length > MAX_BODY {
        return Err(Rejection::Status("413 Payload Too Large"));
    }
    if method == "POST"
        && !headers.get("content-type").is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return Err(Rejection::Status("415 Unsupported Media Type"));
    }
    Ok((method.into(), path.into(), length))
}

pub(super) fn write_all(stream: &mut TcpStream, parts: &[&[u8]]) -> io::Result<()> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    for part in parts {
        let mut bytes = *part;
        while !bytes.is_empty() {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|t| !t.is_zero())
                .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "response deadline"))?;
            stream.set_write_timeout(Some(remaining))?;
            match stream.write(bytes) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => bytes = &bytes[n..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

pub(super) fn read_request(
    stream: &mut TcpStream,
    auth: Option<&str>,
) -> Result<Request, Rejection> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let end = loop {
        let n = read_chunk(stream, &mut chunk, deadline)?;
        if n == 0 {
            return Err(BAD);
        }
        let start = bytes.len().saturating_sub(3);
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(i) = bytes[start..].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = start + i;
            if end + 4 > MAX_HEADER {
                return Err(Rejection::Status("431 Request Header Fields Too Large"));
            }
            break end;
        }
        if bytes.len() >= MAX_HEADER {
            return Err(Rejection::Status("431 Request Header Fields Too Large"));
        }
    };
    let header = std::str::from_utf8(&bytes[..end]).map_err(|_| BAD)?;
    let (method, path, length) = parse_headers(header, stream.local_addr()?, auth)?;
    let mut body = bytes.split_off(end + 4);
    if body.len() > length {
        return Err(BAD);
    }
    while body.len() < length {
        let remaining = (length - body.len()).min(chunk.len());
        let n = read_chunk(stream, &mut chunk[..remaining], deadline)?;
        if n == 0 {
            return Err(BAD);
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8(body).map_err(|_| BAD)?;
    Ok(Request { method, path, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_foreign_hosts_origins_types_and_duplicate_lengths() {
        let local = "127.0.0.1:8080".parse().unwrap();
        let valid = "POST /api/config HTTP/1.1\r\nHost: localhost:8080\r\nOrigin: http://localhost:8080\r\nContent-Type: application/json\r\nContent-Length: 2";
        assert!(parse_headers(valid, local, None).is_ok());
        for invalid in [
            valid.replace("Host: localhost:8080", "Host: evil.example"),
            valid.replace(
                "Origin: http://localhost:8080",
                "Origin: http://evil.example",
            ),
            valid.replace("application/json", "text/plain"),
            format!("{valid}\r\nContent-Length: 5"),
            format!("{valid}\r\nTransfer-Encoding: chunked"),
        ] {
            assert!(parse_headers(&invalid, local, None).is_err());
        }
        assert!(parse_headers(valid, local, Some("Basic expected")).is_err());
        assert!(
            parse_headers(
                &format!("{valid}\r\nAuthorization: Basic expected"),
                local,
                Some("Basic expected")
            )
            .is_ok()
        );
    }
}
