//! A small HTTP/1.1 server side: one request at a time per connection, read by hand.

use std::io::{Read, Write};
use std::net::TcpStream;

pub const MAX_HEADER: usize = 16 * 1024;
pub const MAX_BODY: usize = 1024 * 1024;

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    /// The path, percent-decoded, without the query.
    pub path: String,
    /// Query parameters, percent-decoded, in order.
    pub query: Vec<(String, String)>,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub keep_alive: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn param(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Why a request could not be read.
pub enum ReadError {
    /// The peer closed the connection, or went quiet; nothing to answer.
    Closed,
    /// Answer with this status and message, then close.
    Bad(u16, &'static str),
}

/// `%41` and `+` decoding. `None` if an escape is broken or the result is not UTF-8.
pub fn percent_decode(s: &str, plus_is_space: bool) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' if plus_is_space => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Read one request. `carry` holds bytes read past the previous request on this connection.
pub fn read_request(stream: &mut TcpStream, carry: &mut Vec<u8>) -> Result<Request, ReadError> {
    let mut buf = std::mem::take(carry);
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEADER {
            return Err(ReadError::Bad(431, "the request header is too large"));
        }
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| ReadError::Bad(400, "the request header is not text"))?.to_string();
    let mut rest = buf.split_off(head_end + 4);
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, target, version) = (first.next().unwrap_or(""), first.next().unwrap_or(""), first.next().unwrap_or(""));
    if method.is_empty() || !target.starts_with('/') || !version.starts_with("HTTP/1.") || first.next().is_some() {
        return Err(ReadError::Bad(400, "the request line is not HTTP/1.1 with a path"));
    }
    let mut req = Request { method: method.to_string(), keep_alive: version == "HTTP/1.1", ..Request::default() };
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { return Err(ReadError::Bad(400, "a header line has no colon")) };
        req.headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    req.path = percent_decode(path, false).ok_or(ReadError::Bad(400, "the path has a broken % escape"))?;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match (percent_decode(k, true), percent_decode(v, true)) {
            (Some(k), Some(v)) => req.query.push((k, v)),
            _ => return Err(ReadError::Bad(400, "the query has a broken % escape")),
        }
    }
    match req.header("connection").map(|c| c.to_ascii_lowercase()) {
        Some(c) if c.contains("close") => req.keep_alive = false,
        Some(c) if c.contains("keep-alive") => req.keep_alive = true,
        _ => {}
    }
    if req.header("transfer-encoding").is_some() {
        return Err(ReadError::Bad(411, "send the body with Content-Length"));
    }
    // two different lengths is how request smuggling starts
    let lengths: Vec<&str> = req.headers.iter().filter(|(k, _)| k == "content-length").map(|(_, v)| v.as_str()).collect();
    if lengths.windows(2).any(|w| w[0] != w[1]) {
        return Err(ReadError::Bad(400, "the request has two Content-Length headers"));
    }
    let len = match lengths.first() {
        None => 0,
        Some(l) => l.parse::<usize>().map_err(|_| ReadError::Bad(400, "Content-Length is not a number"))?,
    };
    if len > MAX_BODY {
        return Err(ReadError::Bad(413, "the request body is larger than 1 MB"));
    }
    while rest.len() < len {
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => rest.extend_from_slice(&chunk[..n]),
        }
    }
    *carry = rest.split_off(len);
    req.body = rest;
    Ok(req)
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Response {
        Response { status, content_type, headers: Vec::new(), body }
    }
    pub fn json(status: u16, body: &crate::json::Json) -> Response {
        Response::new(status, "application/json; charset=utf-8", body.to_string().into_bytes())
    }
    /// `{"error": {"code": ..., "message": ...}}`
    pub fn error(status: u16, code: &str, message: &str) -> Response {
        use crate::json::Json;
        Response::json(status, &Json::obj().with("error", Json::obj().with("code", Json::str(code)).with("message", Json::str(message))))
    }
    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.push((name, value.into()));
        self
    }

    /// The header block every response starts with.
    pub fn head(&self, keep_alive: bool, with_length: bool) -> String {
        let mut h = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\n", self.status, reason(self.status), self.content_type);
        if with_length {
            h.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        // nothing here may be read by another site, cached by a proxy, framed or sniffed
        h.push_str("X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nX-Frame-Options: DENY\r\n");
        if !self.headers.iter().any(|(k, _)| *k == "Cache-Control") {
            h.push_str("Cache-Control: no-store\r\n");
        }
        for (k, v) in &self.headers {
            // a header value never carries a line break
            h.push_str(&format!("{k}: {}\r\n", v.replace(['\r', '\n'], " ")));
        }
        h.push_str(if keep_alive { "Connection: keep-alive\r\n\r\n" } else { "Connection: close\r\n\r\n" });
        h
    }

    pub fn write(&self, stream: &mut TcpStream, keep_alive: bool, head_only: bool) -> std::io::Result<()> {
        let mut out = self.head(keep_alive, true).into_bytes();
        if !head_only && self.status != 304 && self.status != 204 {
            out.extend_from_slice(&self.body);
        }
        stream.write_all(&out)?;
        stream.flush()
    }
}

pub fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("a%20b+c", true).as_deref(), Some("a b c"));
        assert_eq!(percent_decode("a+b", false).as_deref(), Some("a+b"));
        assert_eq!(percent_decode("%2e%2e%2f", false).as_deref(), Some("../"));
        assert_eq!(percent_decode("%zz", false), None);
        assert_eq!(percent_decode("%ff", false), None);
    }
}
