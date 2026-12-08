//! Responses written the way Go's handlers write them (`writeJSON`, `apiErr`, `http.Error`,
//! `http.NotFound`, `w.WriteHeader(204)`).

use axum::body::Body;
use axum::response::Response;
use http::{HeaderValue, StatusCode, header};

use crate::gojson::{self, J};

pub type Resp = Response<Body>;

const JSON_TYPE: &str = "application/json; charset=utf-8";
const TEXT_TYPE: &str = "text/plain; charset=utf-8";

fn status(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// Go `writeJSON(w, code, v)`.
pub fn json(code: u16, v: &J) -> Resp {
    let mut r = Response::new(Body::from(gojson::encode(v)));
    *r.status_mut() = status(code);
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(JSON_TYPE));
    r
}

/// Go `apiErr(w, code, errCode, msg)`: `{"error":{"code":…,"message":…}}`.
pub fn api_err(code: u16, err_code: &str, msg: &str) -> Resp {
    json(
        code,
        &J::map([(
            "error",
            J::map([("code", J::str(err_code)), ("message", J::str(msg))]),
        )]),
    )
}

/// The `INVALID_REQUEST` answer most handlers give for a body that does not decode.
pub fn invalid_request() -> Resp {
    api_err(400, "INVALID_REQUEST", "ข้อมูลไม่ถูกต้อง")
}

/// Go `http.Error(w, text, code)`: the text plus a newline, plain text, `nosniff`.
pub fn http_error(code: u16, text: &str) -> Resp {
    let mut r = Response::new(Body::from(format!("{text}\n")));
    *r.status_mut() = status(code);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(TEXT_TYPE));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    r
}

/// Go `http.NotFound`.
pub fn not_found() -> Resp {
    http_error(404, "404 page not found")
}

/// `w.WriteHeader(code)` with no body (Go sends no Content-Type then).
pub fn empty(code: u16) -> Resp {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status(code);
    r
}

/// The plain `400 Bad Request` Go's server answers before any handler runs (bad request target).
pub fn bad_request_close() -> Resp {
    let mut r = Response::new(Body::from("400 Bad Request"));
    *r.status_mut() = StatusCode::BAD_REQUEST;
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(TEXT_TYPE));
    h.insert(header::CONNECTION, HeaderValue::from_static("close"));
    r
}

/// Go `http.Redirect(w, r, url, 301)` (the body only for GET, the type for GET/HEAD).
pub fn redirect(method: &http::Method, location: &str) -> Resp {
    let get = method == http::Method::GET;
    let head = method == http::Method::HEAD;
    let body = if get {
        format!(
            "<a href=\"{}\">Moved Permanently</a>.\n\n",
            html_escape(location)
        )
    } else {
        String::new()
    };
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = StatusCode::MOVED_PERMANENTLY;
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&hex_escape_non_ascii(location)) {
        h.insert(header::LOCATION, v);
    }
    if get || head {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
    }
    r
}

/// Go `htmlEscape` (`html.EscapeString` set used by `http.Redirect`).
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn hex_escape_non_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b >= 0x80 {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}
