//! Go `http.ServeFile` / `http.FileServer` (net/http fs.go): Last-Modified, conditional
//! requests, byte ranges (one range = 206 with Content-Range, several = multipart/byteranges),
//! MIME type by extension (Go's table plus the system mime.types files) or by sniffing, and the
//! directory listing. Plus the UI handler of main.go.

use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};

use crate::app::{App, Req};
use crate::gopath;
use crate::resp::{self, Resp};

const SNIFF_LEN: usize = 512;

/// Go `http.ServeFile(w, r, name)`; `pre` = headers the handler set before (hThumb's
/// Cache-Control).
pub fn serve_file(r: &Req, name: &str, pre: Option<(HeaderName, &'static str)>) -> Resp {
    if contains_dot_dot(&r.path) {
        return resp::http_error(400, "invalid URL path");
    }
    let (dir, file) = gopath::split(name);
    serve(r, dir, file, false, pre)
}

/// Go `http.FileServer(http.Dir(root)).ServeHTTP`.
pub fn file_server(r: &Req, root: &str) -> Resp {
    let mut upath = r.path.clone();
    if !upath.starts_with('/') {
        upath.insert(0, '/');
    }
    let name = gopath::clean(&upath);
    let mut r2 = r.clone();
    r2.path = upath;
    serve(&r2, root, &name, true, None)
}

fn contains_dot_dot(v: &str) -> bool {
    if !v.contains("..") {
        return false;
    }
    v.split(['/', '\\']).any(|e| e == "..")
}

/// `http.Dir(dir).Open(name)`: the opened file and its full name.
fn dir_open(dir: &str, name: &str) -> Result<(File, String), std::io::Error> {
    let dir = if dir.is_empty() { "." } else { dir };
    let clean = gopath::clean(&format!("/{name}"));
    let full = gopath::join(&[dir, &clean]);
    File::open(&full).map(|f| (f, full.clone())).map_err(|e| {
        // mapOpenError: a path through a regular file is "not found".
        if matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
        ) {
            return e;
        }
        let parts: Vec<&str> = full.split('/').collect();
        for i in 0..parts.len() {
            if parts[i].is_empty() {
                continue;
            }
            match std::fs::metadata(parts[..=i].join("/")) {
                Err(_) => return e,
                Ok(m) if !m.is_dir() => {
                    return std::io::Error::from(std::io::ErrorKind::NotFound);
                }
                Ok(_) => {}
            }
        }
        e
    })
}

/// Go `toHTTPError` + `serveError`.
fn open_error(e: &std::io::Error) -> Resp {
    match e.kind() {
        std::io::ErrorKind::NotFound => resp::not_found(),
        std::io::ErrorKind::PermissionDenied => resp::http_error(403, "403 Forbidden"),
        _ => resp::http_error(500, "500 Internal Server Error"),
    }
}

fn local_redirect(r: &Req, new_path: &str) -> Resp {
    let mut p = new_path.to_string();
    if !r.raw_query.is_empty() {
        p.push('?');
        p.push_str(&r.raw_query);
    }
    let mut out = resp::empty(301);
    if let Ok(v) = HeaderValue::from_str(&p) {
        out.headers_mut().insert(header::LOCATION, v);
    }
    out
}

/// `path.Base` for URL paths.
fn url_base(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".into();
    }
    t.rsplit('/').next().unwrap_or(t).to_string()
}

/// Go `serveFile(w, r, fs, name, redirect)`.
fn serve(
    r: &Req,
    dir: &str,
    name: &str,
    redirect: bool,
    pre: Option<(HeaderName, &'static str)>,
) -> Resp {
    if r.path.ends_with("/index.html") {
        return local_redirect(r, "./");
    }
    let (mut f, mut full) = match dir_open(dir, name) {
        Ok(x) => x,
        Err(e) => return open_error(&e),
    };
    let mut d = match f.metadata() {
        Ok(m) => m,
        Err(e) => return open_error(&e),
    };
    let url = r.path.as_str();
    if redirect {
        if d.is_dir() {
            if !url.ends_with('/') {
                return local_redirect(r, &format!("{}/", url_base(url)));
            }
        } else if url.ends_with('/') {
            let mut base = url_base(url);
            if base == "/" || base == "." {
                base.clear();
            }
            return local_redirect(r, &format!("../{base}"));
        }
    }
    if d.is_dir() {
        if url.is_empty() || !url.ends_with('/') {
            return local_redirect(r, &format!("{}/", url_base(url)));
        }
        let index = format!("{}/index.html", name.trim_end_matches('/'));
        if let Ok((ff, ffull)) = dir_open(dir, &index)
            && let Ok(dd) = ff.metadata()
        {
            d = dd;
            f = ff;
            full = ffull;
        }
    }
    let mut headers = HeaderMap::new();
    if let Some((k, v)) = pre {
        headers.insert(k, HeaderValue::from_static(v));
    }
    let modtime = d.modified().ok();
    if d.is_dir() {
        if check_if_modified_since(r, modtime) == Cond::False {
            return not_modified(headers);
        }
        set_last_modified(&mut headers, modtime);
        return dir_list(r, &full, headers);
    }
    serve_content(r, &gopath::base(&full), modtime, &d, f, headers)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Cond {
    None,
    True,
    False,
}

fn hdr(r: &Req, name: &str) -> String {
    r.header(name)
}

fn is_zero_time(t: Option<SystemTime>) -> bool {
    t.is_none_or(|t| t == UNIX_EPOCH)
}

fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs_f64().ceil() as i64),
    }
}

fn parse_time(s: &str) -> Option<i64> {
    httpdate::parse_http_date(s).ok().map(unix_secs)
}

fn trim_ows(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

/// Go `scanETag`.
fn scan_etag(s: &str) -> Option<(&str, &str)> {
    let s = trim_ows(s);
    let b = s.as_bytes();
    let start = if s.starts_with("W/") { 2 } else { 0 };
    if b.len() < start + 2 || b[start] != b'"' {
        return None;
    }
    for i in start + 1..b.len() {
        let c = b[i];
        match c {
            0x21 | 0x23..=0x7e | 0x80..=0xff => {}
            b'"' => return Some((&s[..=i], &s[i + 1..])),
            _ => return None,
        }
    }
    None
}

/// The If-Match / If-None-Match list scan: `Some(true)` = "*" seen; the response never has an
/// ETag, so no tag ever matches.
fn etag_list_has_star(mut buf: &str) -> bool {
    loop {
        buf = trim_ows(buf);
        if buf.is_empty() {
            return false;
        }
        if let Some(rest) = buf.strip_prefix(',') {
            buf = rest;
            continue;
        }
        if buf.starts_with('*') {
            return true;
        }
        match scan_etag(buf) {
            Some((_, rest)) => buf = rest,
            None => return false,
        }
    }
}

fn check_if_match(r: &Req) -> Cond {
    let im = hdr(r, "if-match");
    if im.is_empty() {
        return Cond::None;
    }
    if etag_list_has_star(&im) {
        Cond::True
    } else {
        Cond::False
    }
}

fn check_if_unmodified_since(r: &Req, modtime: Option<SystemTime>) -> Cond {
    let ius = hdr(r, "if-unmodified-since");
    if ius.is_empty() || is_zero_time(modtime) {
        return Cond::None;
    }
    let Some(t) = parse_time(&ius) else {
        return Cond::None;
    };
    let m = modtime.map_or(0, unix_secs);
    if m <= t { Cond::True } else { Cond::False }
}

fn check_if_none_match(r: &Req) -> Cond {
    let inm = hdr(r, "if-none-match");
    if inm.is_empty() {
        return Cond::None;
    }
    if etag_list_has_star(&inm) {
        Cond::False
    } else {
        Cond::True
    }
}

fn is_get_head(m: &Method) -> bool {
    m == Method::GET || m == Method::HEAD
}

fn check_if_modified_since(r: &Req, modtime: Option<SystemTime>) -> Cond {
    if !is_get_head(&r.method) {
        return Cond::None;
    }
    let ims = hdr(r, "if-modified-since");
    if ims.is_empty() || is_zero_time(modtime) {
        return Cond::None;
    }
    let Some(t) = parse_time(&ims) else {
        return Cond::None;
    };
    let m = modtime.map_or(0, unix_secs);
    if m <= t { Cond::False } else { Cond::True }
}

fn check_if_range(r: &Req, modtime: Option<SystemTime>) -> Cond {
    if !is_get_head(&r.method) {
        return Cond::None;
    }
    let ir = hdr(r, "if-range");
    if ir.is_empty() {
        return Cond::None;
    }
    if scan_etag(&ir).is_some() {
        return Cond::False; // the response has no ETag to match
    }
    if modtime.is_none() {
        return Cond::False;
    }
    match parse_time(&ir) {
        Some(t) if Some(t) == modtime.map(unix_secs) => Cond::True,
        _ => Cond::False,
    }
}

fn set_last_modified(h: &mut HeaderMap, modtime: Option<SystemTime>) {
    if is_zero_time(modtime) {
        return;
    }
    if let Some(t) = modtime
        && let Ok(v) = HeaderValue::from_str(&httpdate::fmt_http_date(t))
    {
        h.insert(header::LAST_MODIFIED, v);
    }
}

fn with_headers(mut r: Resp, h: HeaderMap) -> Resp {
    for (k, v) in &h {
        r.headers_mut().insert(k.clone(), v.clone());
    }
    r
}

fn not_modified(mut h: HeaderMap) -> Resp {
    h.remove(header::CONTENT_TYPE);
    h.remove(header::CONTENT_LENGTH);
    h.remove(header::CONTENT_ENCODING);
    with_headers(resp::empty(304), h)
}

/// Go `checkPreconditions`: `Err` = the answer is already decided; `Ok(range header)`.
fn check_preconditions(
    r: &Req,
    modtime: Option<SystemTime>,
    h: &HeaderMap,
) -> Result<String, Resp> {
    let mut ch = check_if_match(r);
    if ch == Cond::None {
        ch = check_if_unmodified_since(r, modtime);
    }
    if ch == Cond::False {
        return Err(with_headers(resp::empty(412), h.clone()));
    }
    match check_if_none_match(r) {
        Cond::False => {
            if is_get_head(&r.method) {
                return Err(not_modified(h.clone()));
            }
            return Err(with_headers(resp::empty(412), h.clone()));
        }
        Cond::None => {
            if check_if_modified_since(r, modtime) == Cond::False {
                return Err(not_modified(h.clone()));
            }
        }
        Cond::True => {}
    }
    let mut range = hdr(r, "range");
    if !range.is_empty() && check_if_range(r, modtime) == Cond::False {
        range.clear();
    }
    Ok(range)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HttpRange {
    start: u64,
    length: u64,
}

impl HttpRange {
    fn content_range(&self, size: u64) -> String {
        format!(
            "bytes {}-{}/{size}",
            self.start,
            self.start + self.length - 1
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RangeErr {
    Invalid,
    NoOverlap,
}

/// Go `strconv.ParseInt(s, 10, 64)`.
fn parse_i64(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    s.parse::<i64>().ok()
}

/// Go `parseRange`.
fn parse_range(s: &str, size: u64) -> Result<Vec<HttpRange>, RangeErr> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let Some(spec) = s.strip_prefix("bytes=") else {
        return Err(RangeErr::Invalid);
    };
    let size_i = size as i64;
    let mut ranges = Vec::new();
    let mut no_overlap = false;
    for ra in spec.split(',') {
        let ra = trim_ows(ra);
        if ra.is_empty() {
            continue;
        }
        let Some((start, end)) = ra.split_once('-') else {
            return Err(RangeErr::Invalid);
        };
        let (start, end) = (trim_ows(start), trim_ows(end));
        let r = if start.is_empty() {
            if end.is_empty() || end.starts_with('-') {
                return Err(RangeErr::Invalid);
            }
            let mut i = match parse_i64(end) {
                Some(i) if i >= 0 => i,
                _ => return Err(RangeErr::Invalid),
            };
            if i > size_i {
                i = size_i;
            }
            let st = size_i - i;
            HttpRange {
                start: st as u64,
                length: (size_i - st) as u64,
            }
        } else {
            let i = match parse_i64(start) {
                Some(i) if i >= 0 => i,
                _ => return Err(RangeErr::Invalid),
            };
            if i >= size_i {
                no_overlap = true;
                continue;
            }
            let length = if end.is_empty() {
                size_i - i
            } else {
                let mut e = match parse_i64(end) {
                    Some(e) if i <= e => e,
                    _ => return Err(RangeErr::Invalid),
                };
                if e >= size_i {
                    e = size_i - 1;
                }
                e - i + 1
            };
            HttpRange {
                start: i as u64,
                length: length as u64,
            }
        };
        ranges.push(r);
    }
    if no_overlap && ranges.is_empty() {
        return Err(RangeErr::NoOverlap);
    }
    Ok(ranges)
}

/// Go `serveError`: the error text, without the caching headers set before.
fn serve_error(code: u16, text: &str, mut h: HeaderMap) -> Resp {
    for k in [
        header::CACHE_CONTROL,
        header::CONTENT_ENCODING,
        header::ETAG,
        header::LAST_MODIFIED,
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
    ] {
        h.remove(k);
    }
    with_headers(resp::http_error(code, text), h)
}

fn random_boundary() -> String {
    let mut s = String::with_capacity(60);
    for _ in 0..30 {
        s.push_str(&format!("{:02x}", fastrand::u8(..)));
    }
    s
}

/// The `multipart.Writer` part header for one range.
fn part_header(boundary: &str, first: bool, ctype: &str, cr: &str) -> String {
    let lead = if first { "" } else { "\r\n" };
    format!("{lead}--{boundary}\r\nContent-Range: {cr}\r\nContent-Type: {ctype}\r\n\r\n")
}

/// Go `serveContent`.
fn serve_content(
    r: &Req,
    name: &str,
    modtime: Option<SystemTime>,
    d: &Metadata,
    mut f: File,
    mut h: HeaderMap,
) -> Resp {
    set_last_modified(&mut h, modtime);
    let range_req = match check_preconditions(r, modtime, &h) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    let mut ctype = mime_by_ext(gopath::ext(name));
    if ctype.is_empty() {
        let mut buf = [0u8; SNIFF_LEN];
        let mut n = 0;
        while n < SNIFF_LEN {
            match f.read(&mut buf[n..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        ctype = detect_content_type(&buf[..n]);
        if f.seek(SeekFrom::Start(0)).is_err() {
            return serve_error(500, "seeker can't seek", h);
        }
    }
    if let Ok(v) = HeaderValue::from_str(&ctype) {
        h.insert(header::CONTENT_TYPE, v);
    }
    let size = d.len();
    let mut ranges = match parse_range(&range_req, size) {
        Ok(r) => r,
        Err(RangeErr::NoOverlap) if size == 0 => Vec::new(),
        Err(RangeErr::NoOverlap) => {
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{size}")) {
                h.insert(header::CONTENT_RANGE, v);
            }
            return serve_error(416, "invalid range: failed to overlap", h);
        }
        Err(RangeErr::Invalid) => return serve_error(416, "invalid range", h),
    };
    if ranges.iter().map(|r| r.length).sum::<u64>() > size {
        ranges.clear();
    }
    let mut code = 200;
    let body: Body;
    let send_size: u64;
    let head = r.method == Method::HEAD;
    match ranges.len() {
        0 => {
            send_size = size;
            body = if head {
                Body::empty()
            } else {
                file_body(f, size)
            };
        }
        1 => {
            let ra = ranges[0];
            if f.seek(SeekFrom::Start(ra.start)).is_err() {
                return serve_error(416, "invalid range", h);
            }
            send_size = ra.length;
            code = 206;
            if let Ok(v) = HeaderValue::from_str(&ra.content_range(size)) {
                h.insert(header::CONTENT_RANGE, v);
            }
            body = if head {
                Body::empty()
            } else {
                file_body(f, ra.length)
            };
        }
        _ => {
            code = 206;
            let boundary = random_boundary();
            let mut out: Vec<u8> = Vec::new();
            for (i, ra) in ranges.iter().enumerate() {
                out.extend_from_slice(
                    part_header(&boundary, i == 0, &ctype, &ra.content_range(size)).as_bytes(),
                );
                if !head {
                    let mut chunk = vec![0u8; ra.length as usize];
                    if f.seek(SeekFrom::Start(ra.start)).is_ok() {
                        let _ = f.read_exact(&mut chunk);
                    }
                    out.extend_from_slice(&chunk);
                } else {
                    out.extend(std::iter::repeat_n(0u8, ra.length as usize));
                }
            }
            out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            send_size = out.len() as u64;
            if let Ok(v) =
                HeaderValue::from_str(&format!("multipart/byteranges; boundary={boundary}"))
            {
                h.insert(header::CONTENT_TYPE, v);
            }
            body = if head { Body::empty() } else { Body::from(out) };
        }
    }
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(send_size));
    let mut out = Resp::new(body);
    *out.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::OK);
    with_headers(out, h)
}

/// Stream `n` bytes of the file from its current position.
fn file_body(f: File, n: u64) -> Body {
    use tokio::io::AsyncReadExt;
    let tf = tokio::fs::File::from_std(f).take(n);
    Body::from_stream(tokio_util::io::ReaderStream::new(tf))
}

/// Go `dirList`.
fn dir_list(r: &Req, full: &str, h: HeaderMap) -> Resp {
    let rd = match std::fs::read_dir(full) {
        Ok(rd) => rd,
        Err(_) => return serve_error(500, "Error reading directory", h),
    };
    let mut entries: Vec<(String, bool)> = Vec::new();
    for e in rd {
        let Ok(e) = e else {
            return serve_error(500, "Error reading directory", h);
        };
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        entries.push((e.file_name().to_string_lossy().into_owned(), is_dir));
    }
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut s = String::from(
        "<!doctype html>\n<meta name=\"viewport\" content=\"width=device-width\">\n<pre>\n",
    );
    for (name, is_dir) in entries {
        let name = if is_dir { format!("{name}/") } else { name };
        let mut url = crate::router::escape_path(&name);
        // url.URL{Path: name}.String(): a colon in the first segment needs "./" in front.
        if let Some(i) = name.find(':')
            && !name[..i].contains('/')
        {
            url = format!("./{url}");
        }
        s.push_str(&format!("<a href=\"{url}\">{}</a>\n", html_replace(&name)));
    }
    s.push_str("</pre>\n");
    let _ = r;
    let mut out = Resp::new(Body::from(s));
    let mut h = h;
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    out = with_headers(out, h);
    out
}

fn html_replace(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
}

// ---------------------------------------------------------------- MIME

/// Go `mime` builtin table, then the system `mime.types` files (later entries override).
static MIME: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut m: HashMap<String, String> = [
        (".avif", "image/avif"),
        (".css", "text/css; charset=utf-8"),
        (".gif", "image/gif"),
        (".htm", "text/html; charset=utf-8"),
        (".html", "text/html; charset=utf-8"),
        (".jpeg", "image/jpeg"),
        (".jpg", "image/jpeg"),
        (".js", "text/javascript; charset=utf-8"),
        (".json", "application/json"),
        (".mjs", "text/javascript; charset=utf-8"),
        (".pdf", "application/pdf"),
        (".png", "image/png"),
        (".svg", "image/svg+xml"),
        (".wasm", "application/wasm"),
        (".webp", "image/webp"),
        (".xml", "text/xml; charset=utf-8"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    for file in [
        "/etc/mime.types",
        "/etc/apache2/mime.types",
        "/etc/apache/mime.types",
        "/etc/httpd/conf/mime.types",
    ] {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() <= 1 || fields[0].starts_with('#') {
                continue;
            }
            let mut ty = fields[0].to_string();
            if ty.starts_with("text/") && !ty.contains("charset=") {
                ty.push_str("; charset=utf-8");
            }
            for ext in &fields[1..] {
                if ext.starts_with('#') {
                    break;
                }
                m.insert(format!(".{}", ext.to_ascii_lowercase()), ty.clone());
            }
        }
    }
    m
});

/// Go `mime.TypeByExtension`.
pub fn mime_by_ext(ext: &str) -> String {
    if ext.is_empty() {
        return String::new();
    }
    if let Some(t) = MIME.get(ext) {
        return t.clone();
    }
    MIME.get(&crate::text::go_lower(ext))
        .cloned()
        .unwrap_or_default()
}

/// A subset of Go `http.DetectContentType` (the common signatures, then text vs binary).
pub fn detect_content_type(data: &[u8]) -> String {
    let ws = |b: u8| matches!(b, b'\t' | b'\n' | 0x0c | b'\r' | b' ');
    let first_non_ws = data.iter().position(|b| !ws(*b)).unwrap_or(data.len());
    let rest = &data[first_non_ws..];
    for tag in [
        "<!DOCTYPE HTML",
        "<HTML",
        "<HEAD",
        "<SCRIPT",
        "<IFRAME",
        "<H1",
        "<DIV",
        "<FONT",
        "<TABLE",
        "<A",
        "<STYLE",
        "<TITLE",
        "<B",
        "<BODY",
        "<BR",
        "<P",
        "<!--",
    ] {
        let t = tag.as_bytes();
        if rest.len() > t.len()
            && rest[..t.len()].eq_ignore_ascii_case(t)
            && matches!(rest[t.len()], b' ' | b'>')
        {
            return "text/html; charset=utf-8".into();
        }
    }
    if rest.starts_with(b"<?xml") {
        return "text/xml; charset=utf-8".into();
    }
    let sigs: [(&[u8], &str); 12] = [
        (b"%PDF-", "application/pdf"),
        (b"%!PS-Adobe-", "application/postscript"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"\x89PNG\x0D\x0A\x1A\x0A", "image/png"),
        (b"\xFF\xD8\xFF", "image/jpeg"),
        (b"BM", "image/bmp"),
        (b"\x00\x00\x01\x00", "image/x-icon"),
        (b"PK\x03\x04", "application/zip"),
        (b"\x1F\x8B\x08", "application/x-gzip"),
        (b"\x00asm", "application/wasm"),
        (b"\x1A\x45\xDF\xA3", "video/webm"),
    ];
    for (sig, ty) in sigs {
        if data.starts_with(sig) {
            return ty.into();
        }
    }
    if data.len() >= 14 && &data[..4] == b"RIFF" && &data[8..14] == b"WEBPVP" {
        return "image/webp".into();
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let box_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        if box_size.is_multiple_of(4) && data.len() >= box_size {
            let mut i = 8;
            while i + 3 <= box_size {
                if i != 12 && &data[i..i + 3] == b"mp4" {
                    return "video/mp4".into();
                }
                i += 4;
            }
        }
    }
    if data.starts_with(b"\xFE\xFF") || data.starts_with(b"\xFF\xFE") {
        return "text/plain; charset=utf-16".into();
    }
    if data.starts_with(b"\xEF\xBB\xBF") {
        return "text/plain; charset=utf-8".into();
    }
    let binary = data.iter().any(|&b| {
        b <= 0x08 || b == 0x0B || (0x0E..=0x1A).contains(&b) || (0x1C..=0x1F).contains(&b)
    });
    if binary {
        "application/octet-stream".into()
    } else {
        "text/plain; charset=utf-8".into()
    }
}

// ---------------------------------------------------------------- UI (main.go)

impl App {
    /// main.go's "/" handler: a file of the UI, else index.html (except under /assets/).
    pub fn h_web(&self, r: &Req) -> Resp {
        let p = gopath::join(&[&self.web_dir, &gopath::clean(&r.path)]);
        let st = std::fs::metadata(&p);
        if (st.is_err() || st.as_ref().is_ok_and(|m| m.is_dir())) && !r.path.starts_with("/assets/")
        {
            return serve_file(r, &gopath::join(&[&self.web_dir, "index.html"]), None);
        }
        file_server(r, &self.web_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(
            parse_range("bytes=0-63", 14362),
            Ok(vec![HttpRange {
                start: 0,
                length: 64
            }])
        );
        assert_eq!(
            parse_range("bytes=-10", 100),
            Ok(vec![HttpRange {
                start: 90,
                length: 10
            }])
        );
        assert_eq!(parse_range("bytes=200-", 100), Err(RangeErr::NoOverlap));
        assert_eq!(parse_range("bytes=5-1", 100), Err(RangeErr::Invalid));
        assert_eq!(parse_range("items=1-2", 100), Err(RangeErr::Invalid));
        assert_eq!(
            HttpRange {
                start: 0,
                length: 64
            }
            .content_range(14362),
            "bytes 0-63/14362"
        );
    }

    #[test]
    fn sniff() {
        assert_eq!(detect_content_type(b"hello"), "text/plain; charset=utf-8");
        assert_eq!(
            detect_content_type(b"<html><body>"),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            detect_content_type(b"\x89PNG\x0D\x0A\x1A\x0A...."),
            "image/png"
        );
        assert_eq!(detect_content_type(&[0, 1, 2]), "application/octet-stream");
    }

    #[test]
    fn etags() {
        assert_eq!(scan_etag("\"abc\", x"), Some(("\"abc\"", ", x")));
        assert!(etag_list_has_star(" , *"));
        assert!(!etag_list_has_star("\"a\""));
    }
}
