// AirPlay pairing requests use HTTP/1.1, everything else RTSP/1.0.

use super::{Malformed, Result};

const MAX_HEAD: usize = 64 << 10;
const MAX_BODY: usize = 16 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version {
    Http11,
    Rtsp10,
}

impl Version {
    fn as_str(self) -> &'static str {
        match self {
            Version::Http11 => "HTTP/1.1",
            Version::Rtsp10 => "RTSP/1.0",
        }
    }

    fn parse(s: &str) -> Result<Version> {
        [Version::Http11, Version::Rtsp10]
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or(Malformed("rtsp: unsupported version"))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Headers(Vec<(String, String)>);

impl Headers {
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }

    pub(crate) fn set(&mut self, name: &str, value: impl Into<String>) {
        self.remove(name);
        self.0.push((name.to_owned(), value.into()));
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.0.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (&n[..], &v[..]))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) version: Version,
    pub(crate) headers: Headers,
    pub(crate) body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    pub(crate) version: Version,
    pub(crate) status: u16,
    pub(crate) reason: String,
    pub(crate) headers: Headers,
    pub(crate) body: Vec<u8>,
}

impl Request {
    pub(crate) fn new(method: &str, target: &str, version: Version) -> Request {
        Request {
            method: method.into(),
            target: target.into(),
            version,
            headers: Headers::default(),
            body: Vec::new(),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn header(mut self, name: &str, value: impl Into<String>) -> Request {
        self.headers.set(name, value);
        self
    }

    pub(crate) fn body(mut self, content_type: &str, body: Vec<u8>) -> Request {
        self.headers.set("Content-Type", content_type);
        self.body = body;
        self
    }

    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>> {
        let line = [&self.method, &self.target, self.version.as_str()].join(" ");
        to_bytes(&line, &self.headers, &self.body)
    }

    pub(crate) fn parse(data: &[u8]) -> Result<Option<(Request, usize)>> {
        let Some((line, headers, body, len)) = parse(data)? else {
            return Ok(None);
        };
        let mut words = line.split(' ');
        let (Some(method), Some(target), Some(version), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(Malformed("rtsp: invalid request line"));
        };
        let version = Version::parse(version)?;
        let request = Request {
            headers,
            body,
            ..Request::new(method, target, version)
        };
        Ok(Some((request, len)))
    }
}

impl Response {
    pub(crate) fn new(version: Version, status: u16, reason: &str) -> Response {
        Response {
            version,
            status,
            reason: reason.into(),
            headers: Headers::default(),
            body: Vec::new(),
        }
    }

    pub(crate) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>> {
        let line = format!("{} {} {}", self.version.as_str(), self.status, self.reason);
        let mut headers = self.headers.clone();
        headers.set("Content-Length", "");
        to_bytes(&line, &headers, &self.body)
    }

    pub(crate) fn parse(data: &[u8]) -> Result<Option<(Response, usize)>> {
        let Some((line, headers, body, len)) = parse(data)? else {
            return Ok(None);
        };
        let mut words = line.splitn(3, ' ');
        let version = Version::parse(words.next().unwrap_or_default())?;
        let status = words
            .next()
            .filter(|s| s.len() == 3)
            .and_then(|s| s.parse().ok())
            .ok_or(Malformed("rtsp: invalid status line"))?;
        let response = Response {
            headers,
            body,
            ..Response::new(version, status, words.next().unwrap_or_default())
        };
        Ok(Some((response, len)))
    }
}

fn to_bytes(line: &str, headers: &Headers, body: &[u8]) -> Result<Vec<u8>> {
    let mut head = format!("{line}\r\n");
    for (n, v) in headers.iter().filter(|(n, _)| !is_length(n)) {
        head += &format!("{n}: {v}\r\n");
    }
    if !body.is_empty() || headers.get("Content-Length").is_some() {
        head += &format!("Content-Length: {}\r\n", body.len());
    }
    let lines = 1 + headers.iter().filter(|(n, _)| !is_length(n)).count();
    let lines = lines + head.contains("\r\nContent-Length: ") as usize;
    if head.matches(['\r', '\n']).count() != 2 * lines {
        return Err(Malformed("rtsp: line break in header"));
    }
    Ok([head.as_bytes(), b"\r\n", body].concat())
}

fn is_length(name: &str) -> bool {
    name.eq_ignore_ascii_case("Content-Length")
}

type Parts<'a> = (&'a str, Headers, Vec<u8>, usize);

fn parse(data: &[u8]) -> Result<Option<Parts<'_>>> {
    let Some(end) = data
        .windows(4)
        .take(MAX_HEAD)
        .position(|w| w == b"\r\n\r\n")
    else {
        return if data.len() < MAX_HEAD {
            Ok(None)
        } else {
            Err(Malformed("rtsp: header section too large"))
        };
    };
    let head =
        std::str::from_utf8(&data[..end]).map_err(|_| Malformed("rtsp: header is not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut headers = Headers::default();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .filter(|(n, _)| !n.is_empty() && !n.contains([' ', '\t']))
            .ok_or(Malformed("rtsp: invalid header"))?;
        headers.0.push((name.to_owned(), value.trim().to_owned()));
    }
    let length = match headers.get("Content-Length") {
        None => 0,
        Some(l) => l
            .parse()
            .ok()
            .filter(|&l: &usize| l <= MAX_BODY)
            .ok_or(Malformed("rtsp: invalid Content-Length"))?,
    };
    let start = end + 4;
    Ok(data
        .get(start..start + length)
        .map(|body| (first, headers, body.to_vec(), start + length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(crate::tvpipe::util::vectors::path(&format!(
            "tests/fixtures/net/{name}"
        )))
        .unwrap()
    }

    #[test]
    fn captured_responses() {
        let file = fixture("appletv-info.rtsp");
        let (r, len) = Response::parse(&file).unwrap().unwrap();
        assert_eq!((r.status, len), (200, file.len()));
        assert!(r.is_success());
        assert!(r.headers.get("content-LENGTH").is_some());
        assert!(super::super::plist::Plist::from_bytes(&r.body).is_ok());
        for cut in (0..file.len()).step_by(7) {
            assert_eq!(Response::parse(&file[..cut]).unwrap(), None);
        }
        let (r, _) = Response::parse(&fixture("appletv-options-403.rtsp"))
            .unwrap()
            .unwrap();
        assert_eq!((r.status, r.is_success()), (403, false));
    }

    #[test]
    fn round_trip() {
        let r = Request::new("SETUP", "rtsp://192.168.1.2/1", Version::Rtsp10)
            .header("CSeq", "7")
            .body("application/x-apple-binary-plist", b"abc\r\n\r\n".to_vec());
        let mut bytes = r.to_bytes().unwrap();
        let len = bytes.len();
        bytes.extend(b"POST /next");
        let (again, used) = Request::parse(&bytes).unwrap().unwrap();
        assert_eq!(
            (again.headers.get("content-length"), used),
            (Some("7"), len)
        );
        assert_eq!(
            (again.method, again.target, again.body),
            (r.method, r.target, r.body)
        );

        let r = Response::new(Version::Http11, 200, "OK");
        assert_eq!(
            r.to_bytes().unwrap(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
        );
        let empty = Request::new("GET", "/info", Version::Rtsp10);
        assert_eq!(empty.to_bytes().unwrap(), b"GET /info RTSP/1.0\r\n\r\n");
    }

    #[test]
    fn header_injection() {
        for bad in ["a\r\nX: y", "a\nb", "a\rb"] {
            let r = Request::new("GET", "/", Version::Rtsp10).header("Name", bad);
            assert!(r.to_bytes().is_err());
        }
        assert!(Request::new("GET", "/\r\nX: y", Version::Rtsp10)
            .to_bytes()
            .is_err());
    }

    #[test]
    fn malformed_messages() {
        for bad in [
            "RTSP/1.0 abc OK\r\n\r\n",
            "RTSP/3.0 200 OK\r\n\r\n",
            "nonsense\r\n\r\n",
            "RTSP/1.0 200 OK\r\nno colon\r\n\r\n",
            "RTSP/1.0 200 OK\r\nContent-Length: -1\r\n\r\n",
            "RTSP/1.0 200 OK\r\nContent-Length: 99999999999\r\n\r\n",
        ] {
            assert!(Response::parse(bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(Request::parse(b"GET /info\r\n\r\n").is_err());
        assert!(Response::parse(&vec![b'a'; MAX_HEAD + 1]).is_err());
    }
}
