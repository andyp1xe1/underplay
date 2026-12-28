//! RTSP client framing (RFC 2326 §6–§7, §12.17 CSeq, §12.37 Session) on
//! top of [`http::Conn`](super::http::Conn).
//!
//! AirPlay speaks RTSP/1.0 on its control connection, including
//! HTTP-style requests such as `GET /info` and `POST /pair-setup`. The
//! client numbers requests with `CSeq`, adds default headers (e.g.
//! `User-Agent`, `DACP-ID`, `Active-Remote`), remembers the `Session` id
//! from `SETUP`, and checks that each response echoes its `CSeq`.

use std::io::{Read, Write};

use super::http::{Conn, Headers, Request, Response, Version};
use crate::tvpipe::error::{Error, Result};

pub struct RtspClient<S> {
    conn: Conn<S>,
    cseq: u32,
    /// Added to every request unless it sets the same header itself.
    pub default_headers: Headers,
    /// The `Session` id, once a response carried one.
    pub session: Option<String>,
}

impl<S: Read + Write> RtspClient<S> {
    pub fn new(stream: S) -> RtspClient<S> {
        RtspClient::from_conn(Conn::new(stream))
    }

    pub fn from_conn(conn: Conn<S>) -> RtspClient<S> {
        RtspClient {
            conn,
            cseq: 0,
            default_headers: Headers::default(),
            session: None,
        }
    }

    pub fn conn(&mut self) -> &mut Conn<S> {
        &mut self.conn
    }

    pub fn into_conn(self) -> Conn<S> {
        self.conn
    }

    /// Replaces the underlying connection (e.g. the same socket wrapped in
    /// the encrypted channel after pair-verify), keeping CSeq and session.
    pub fn replace_conn<T: Read + Write>(self, conn: Conn<T>) -> RtspClient<T> {
        RtspClient {
            conn,
            cseq: self.cseq,
            default_headers: self.default_headers,
            session: self.session,
        }
    }

    /// The CSeq the next request will use.
    pub fn next_cseq(&self) -> u32 {
        self.cseq + 1
    }

    /// Builds a request with this client's CSeq, defaults and session.
    pub fn prepare(&mut self, method: &str, uri: &str) -> Request {
        self.cseq = self.cseq.wrapping_add(1);
        let mut req = Request::new(method, uri, Version::Rtsp10);
        req.headers.set("CSeq", self.cseq.to_string());
        for (k, v) in self.default_headers.iter() {
            req.headers.set(k, v);
        }
        if let Some(s) = &self.session {
            req.headers.set("Session", s.clone());
        }
        req
    }

    /// Sends a request built with [`prepare`](Self::prepare) and reads
    /// its response. Fails if the response's CSeq does not match; a
    /// missing CSeq is tolerated (some receivers omit it on HTTP-style
    /// endpoints). Non-2xx statuses are returned, not turned into errors.
    pub fn send(&mut self, req: &Request) -> Result<Response> {
        let cseq = req.headers.get("cseq").map(str::to_owned);
        trace!("> {} {} (CSeq {:?})", req.method, req.target, cseq);
        let resp = self.conn.request(req)?;
        trace!("< {} {}", resp.status, resp.reason);
        match (resp.headers.get("cseq").map(str::trim), cseq.as_deref()) {
            (Some(got), Some(want)) if got != want => {
                return Err(Error::protocol(format!(
                    "rtsp: response CSeq {got} does not match request CSeq {want}"
                )))
            }
            (None, Some(_)) => debug!("rtsp: response without CSeq"),
            _ => {}
        }
        if let Some(s) = resp.headers.get("session") {
            // `Session: id;timeout=60` (RFC 2326 §12.37).
            let id = s.split(';').next().unwrap_or("").trim();
            if !id.is_empty() {
                self.session = Some(id.to_owned());
            }
        }
        Ok(resp)
    }

    /// `prepare` + optional body + `send`.
    pub fn request(
        &mut self,
        method: &str,
        uri: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, Vec<u8>)>,
    ) -> Result<Response> {
        let mut req = self.prepare(method, uri);
        for (k, v) in headers {
            req.headers.set(k, *v);
        }
        if let Some((ct, body)) = body {
            req = req.body(ct, body);
        }
        self.send(&req)
    }
}
