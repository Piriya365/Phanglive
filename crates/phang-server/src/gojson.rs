//! Go `encoding/json` behaviour the HTTP API depends on.
//!
//! - [`decode_body`]: `json.NewDecoder(io.LimitReader(r.Body, 1<<20)).Decode(v)` — only the first
//!   value is read, data after an object/array is ignored, a bare scalar must be followed by white
//!   space or the end, the value must fit in the first MiB.
//! - [`J`]: a JSON value that keeps object keys in document order (Go decodes keys in that
//!   order: later duplicates overwrite earlier ones, key matching is case-insensitive).
//! - [`Fields`] + the `set_*` helpers: Go's struct decoding (a wrong type is recorded and the
//!   field is left unchanged, the rest is still decoded; `null` leaves a plain field alone).
//! - [`encode`] / [`marshal`]: `json.Encoder.Encode` (trailing newline) and `json.Marshal`, with
//!   Go's HTML escaping, `\b`/`\f`, U+2028/2029 and float formatting.

use serde::Serialize;

/// Bytes `readBody` lets the decoder see (`io.LimitReader(r.Body, 1<<20)`).
pub const BODY_LIMIT: usize = 1 << 20;

/// A JSON value with object keys in document order. Numbers keep their literal text.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }

    pub fn int(n: i64) -> J {
        J::Num(n.to_string())
    }

    pub fn uint(n: usize) -> J {
        J::Num(n.to_string())
    }

    pub fn float(f: f64) -> J {
        J::Num(go_float(f))
    }

    pub fn opt_int(n: Option<i64>) -> J {
        n.map_or(J::Null, J::int)
    }

    pub fn strs<I, S>(it: I) -> J
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        J::Arr(it.into_iter().map(|s| J::Str(s.into())).collect())
    }

    /// An object built from a Go struct: keys in the order given.
    pub fn obj<const N: usize>(pairs: [(&str, J); N]) -> J {
        J::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// An object built from a Go map: keys sorted (Go sorts map keys by byte order).
    pub fn map<I, K>(pairs: I) -> J
    where
        I: IntoIterator<Item = (K, J)>,
        K: Into<String>,
    {
        let mut v: Vec<(String, J)> = pairs.into_iter().map(|(k, v)| (k.into(), v)).collect();
        v.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        // Go maps have unique keys; keep the last value for a repeated key.
        let mut out: Vec<(String, J)> = Vec::with_capacity(v.len());
        for (k, val) in v {
            match out.last_mut() {
                Some(last) if last.0 == k => last.1 = val,
                _ => out.push((k, val)),
            }
        }
        J::Obj(out)
    }

    /// Append a key to an object (no-op on other values).
    pub fn push(&mut self, k: &str, v: J) {
        if let J::Obj(o) = self {
            o.push((k.to_string(), v));
        }
    }

    /// Sort an object's keys like a Go map (used when a Go map was built from a struct value).
    pub fn sorted(self) -> J {
        match self {
            J::Obj(o) => J::map(o),
            other => other,
        }
    }

    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(o) => o.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// Convert any serde value (struct field order kept) into [`J`].
pub fn from_serde<T: Serialize + ?Sized>(v: &T) -> J {
    let s = serde_json::to_string(v).unwrap_or_else(|_| "null".to_string());
    parse_complete(s.as_bytes()).unwrap_or(J::Null)
}

// ---------------------------------------------------------------- decoding

/// Why a body could not be decoded (Go would return an error; every handler maps it to its own
/// fixed message, so the detail is not kept).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError;

/// `readBody`'s first step: the first JSON value of the body as Go's `Decoder` reads it.
pub fn decode_body(body: &[u8]) -> Result<J, DecodeError> {
    let data = &body[..body.len().min(BODY_LIMIT)];
    let mut p = Parser { b: data, i: 0 };
    p.ws();
    if p.i >= data.len() {
        return Err(DecodeError); // io.EOF
    }
    let first = data[p.i];
    let v = p.value(0)?;
    // A scalar at the top level ends only at white space or the end of the data.
    if !matches!(first, b'{' | b'[')
        && let Some(&c) = data.get(p.i)
        && !matches!(c, b' ' | b'\t' | b'\r' | b'\n')
    {
        return Err(DecodeError);
    }
    Ok(v)
}

/// Parse a complete document (nothing but white space after the value).
pub fn parse_complete(data: &[u8]) -> Result<J, DecodeError> {
    let mut p = Parser { b: data, i: 0 };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != data.len() {
        return Err(DecodeError);
    }
    Ok(v)
}

/// Go's scanner limit on nesting.
const MAX_DEPTH: usize = 10000;

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while let Some(&c) = self.b.get(self.i) {
            if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn lit(&mut self, word: &[u8], v: J) -> Result<J, DecodeError> {
        if self.b.len() >= self.i + word.len() && &self.b[self.i..self.i + word.len()] == word {
            self.i += word.len();
            Ok(v)
        } else {
            Err(DecodeError)
        }
    }

    fn value(&mut self, depth: usize) -> Result<J, DecodeError> {
        if depth > MAX_DEPTH {
            return Err(DecodeError);
        }
        match self.peek().ok_or(DecodeError)? {
            b'{' => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(J::Obj(out));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err(DecodeError);
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err(DecodeError);
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value(depth + 1)?;
                    out.push((k, v));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(out));
                        }
                        _ => return Err(DecodeError),
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(J::Arr(out));
                }
                loop {
                    self.ws();
                    out.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(out));
                        }
                        _ => return Err(DecodeError),
                    }
                }
            }
            b'"' => Ok(J::Str(self.string()?)),
            b't' => self.lit(b"true", J::Bool(true)),
            b'f' => self.lit(b"false", J::Bool(false)),
            b'n' => self.lit(b"null", J::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(DecodeError),
        }
    }

    fn number(&mut self) -> Result<J, DecodeError> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return Err(DecodeError),
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(DecodeError);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(DecodeError);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| DecodeError)?;
        Ok(J::Num(s.to_string()))
    }

    /// A string literal, unquoted the way Go does it: invalid UTF-8 bytes and lone surrogates
    /// become U+FFFD.
    fn string(&mut self) -> Result<String, DecodeError> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or(DecodeError)?;
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.i += 1;
                    let e = self.peek().ok_or(DecodeError)?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let r = self.hex4()?;
                            if (0xD800..0xDC00).contains(&r) {
                                // A high surrogate: combine with a following \uDC00-\uDFFF.
                                let save = self.i;
                                if self.b.get(self.i) == Some(&b'\\')
                                    && self.b.get(self.i + 1) == Some(&b'u')
                                {
                                    self.i += 2;
                                    let r2 = self.hex4()?;
                                    if (0xDC00..0xE000).contains(&r2) {
                                        let cp = 0x10000 + ((r - 0xD800) << 10) + (r2 - 0xDC00);
                                        out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                                        continue;
                                    }
                                    self.i = save;
                                }
                                out.push('\u{FFFD}');
                            } else {
                                out.push(char::from_u32(r).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => return Err(DecodeError),
                    }
                }
                0..=0x1f => return Err(DecodeError),
                0x20..=0x7f => {
                    out.push(c as char);
                    self.i += 1;
                }
                _ => {
                    // Multi-byte UTF-8, decoded rune by rune; a bad byte becomes U+FFFD.
                    let rest = &self.b[self.i..];
                    let take = rest.len().min(4);
                    match std::str::from_utf8(&rest[..take]) {
                        Ok(s) => {
                            let ch = s.chars().next().ok_or(DecodeError)?;
                            out.push(ch);
                            self.i += ch.len_utf8();
                        }
                        Err(e) if e.valid_up_to() > 0 => {
                            let s = std::str::from_utf8(&rest[..e.valid_up_to()])
                                .map_err(|_| DecodeError)?;
                            let ch = s.chars().next().ok_or(DecodeError)?;
                            out.push(ch);
                            self.i += ch.len_utf8();
                        }
                        Err(_) => {
                            out.push('\u{FFFD}');
                            self.i += 1;
                        }
                    }
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, DecodeError> {
        let s = self.b.get(self.i..self.i + 4).ok_or(DecodeError)?;
        let s = std::str::from_utf8(s).map_err(|_| DecodeError)?;
        if !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(DecodeError);
        }
        self.i += 4;
        u32::from_str_radix(s, 16).map_err(|_| DecodeError)
    }
}

// ---------------------------------------------------------------- struct decoding

/// Go's key matching for struct fields: exact name first, then a case-insensitive match
/// (`bytes.EqualFold` on the ASCII names used here, plus Go's special folds of `ſ` and `K`).
fn key_matches(key: &str, name: &str) -> bool {
    if key.len() > name.len() * 3 {
        return false;
    }
    let mut kc = key.chars();
    let mut nc = name.chars();
    loop {
        match (kc.next(), nc.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) => {
                let a = match a {
                    'ſ' => 's',
                    '\u{212A}' => 'k',
                    c => c.to_ascii_lowercase(),
                };
                if a != b.to_ascii_lowercase() {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// The fields of a JSON object that a Go struct with the given JSON names would decode, in
/// document order. `Err` when the value is not an object (or null): Go's UnmarshalTypeError.
pub struct Fields<'a> {
    pub items: Vec<(usize, &'a J)>,
}

impl<'a> Fields<'a> {
    pub fn of(v: &'a J, names: &[&str], err: &mut bool) -> Fields<'a> {
        let mut items = Vec::new();
        match v {
            J::Null => {}
            J::Obj(pairs) => {
                for (k, val) in pairs {
                    let idx = names
                        .iter()
                        .position(|n| n == k)
                        .or_else(|| names.iter().position(|n| key_matches(k, n)));
                    if let Some(i) = idx {
                        items.push((i, val));
                    }
                }
            }
            _ => *err = true,
        }
        Fields { items }
    }
}

/// `string` field.
pub fn set_str(v: &J, out: &mut String, err: &mut bool) {
    match v {
        J::Null => {}
        J::Str(s) => *out = s.clone(),
        _ => *err = true,
    }
}

/// `*string` field: null clears it; a wrong type leaves an allocated empty string (Go allocates
/// the pointer before it sees the type).
pub fn set_opt_str(v: &J, out: &mut Option<String>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        J::Str(s) => *out = Some(s.clone()),
        _ => {
            *err = true;
            if out.is_none() {
                *out = Some(String::new());
            }
        }
    }
}

pub fn set_bool(v: &J, out: &mut bool, err: &mut bool) {
    match v {
        J::Null => {}
        J::Bool(b) => *out = *b,
        _ => *err = true,
    }
}

pub fn set_opt_bool(v: &J, out: &mut Option<bool>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        J::Bool(b) => *out = Some(*b),
        _ => {
            *err = true;
            if out.is_none() {
                *out = Some(false);
            }
        }
    }
}

/// Go `strconv.ParseInt(lit, 10, 64)` on a JSON number literal.
fn parse_int(lit: &str) -> Option<i64> {
    lit.parse::<i64>().ok()
}

/// `int` / `int64` field.
pub fn set_int(v: &J, out: &mut i64, err: &mut bool) {
    match v {
        J::Null => {}
        J::Num(n) => match parse_int(n) {
            Some(x) => *out = x,
            None => *err = true,
        },
        _ => *err = true,
    }
}

/// `*int` / `*int64` field.
pub fn set_opt_int(v: &J, out: &mut Option<i64>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        J::Num(n) => match parse_int(n) {
            Some(x) => *out = Some(x),
            None => {
                *err = true;
                if out.is_none() {
                    *out = Some(0);
                }
            }
        },
        _ => {
            *err = true;
            if out.is_none() {
                *out = Some(0);
            }
        }
    }
}

/// `float64` field.
pub fn set_float(v: &J, out: &mut f64, err: &mut bool) {
    match v {
        J::Null => {}
        J::Num(n) => match n.parse::<f64>() {
            Ok(x) if x.is_finite() => *out = x,
            _ => *err = true,
        },
        _ => *err = true,
    }
}

/// `[]string` field (null = nil = empty here).
pub fn set_vec_str(v: &J, out: &mut Vec<String>, err: &mut bool) {
    match v {
        J::Null => out.clear(),
        J::Arr(items) => {
            out.clear();
            for it in items {
                let mut s = String::new();
                set_str(it, &mut s, err);
                out.push(s);
            }
        }
        _ => *err = true,
    }
}

/// `*[]string` field.
pub fn set_opt_vec_str(v: &J, out: &mut Option<Vec<String>>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        _ => {
            let mut vv = out.take().unwrap_or_default();
            set_vec_str(v, &mut vv, err);
            *out = Some(vv);
        }
    }
}

/// `map[string]string` field; `None` = nil map.
pub fn set_map_str(v: &J, out: &mut Option<Vec<(String, String)>>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        J::Obj(pairs) => {
            let mut m = out.take().unwrap_or_default();
            for (k, val) in pairs {
                let mut s = String::new();
                set_str(val, &mut s, err);
                if let Some(e) = m.iter_mut().find(|(kk, _)| kk == k) {
                    e.1 = s;
                } else {
                    m.push((k.clone(), s));
                }
            }
            *out = Some(m);
        }
        _ => *err = true,
    }
}

/// `map[string]bool` field; `None` = nil map.
pub fn set_map_bool(v: &J, out: &mut Option<Vec<(String, bool)>>, err: &mut bool) {
    match v {
        J::Null => *out = None,
        J::Obj(pairs) => {
            let mut m = out.take().unwrap_or_default();
            for (k, val) in pairs {
                let mut b = false;
                set_bool(val, &mut b, err);
                if let Some(e) = m.iter_mut().find(|(kk, _)| kk == k) {
                    e.1 = b;
                } else {
                    m.push((k.clone(), b));
                }
            }
            *out = Some(m);
        }
        _ => *err = true,
    }
}

// ---------------------------------------------------------------- encoding

/// `json.NewEncoder(w).Encode(v)`: Go's escaping and a trailing newline.
pub fn encode(v: &J) -> String {
    let mut s = marshal(v);
    s.push('\n');
    s
}

/// `json.Marshal(v)`.
pub fn marshal(v: &J) -> String {
    let mut out = String::new();
    write_value(v, &mut out);
    out
}

/// `json.MarshalIndent(v, "", "  ")`.
pub fn marshal_indent(v: &J) -> String {
    let mut out = String::new();
    write_indented(v, 0, &mut out);
    out
}

fn newline(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_indented(v: &J, depth: usize, out: &mut String) {
    match v {
        J::Arr(items) if !items.is_empty() => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(depth + 1, out);
                write_indented(it, depth + 1, out);
            }
            newline(depth, out);
            out.push(']');
        }
        J::Obj(pairs) if !pairs.is_empty() => {
            out.push('{');
            for (i, (k, val)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(depth + 1, out);
                write_string(k, out);
                out.push_str(": ");
                write_indented(val, depth + 1, out);
            }
            newline(depth, out);
            out.push('}');
        }
        other => write_value(other, out),
    }
}

fn write_value(v: &J, out: &mut String) {
    match v {
        J::Null => out.push_str("null"),
        J::Bool(true) => out.push_str("true"),
        J::Bool(false) => out.push_str("false"),
        J::Num(n) => out.push_str(&go_number(n)),
        J::Str(s) => write_string(s, out),
        J::Arr(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(it, out);
            }
            out.push(']');
        }
        J::Obj(pairs) => {
            out.push('{');
            for (i, (k, val)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(k, out);
                out.push(':');
                write_value(val, out);
            }
            out.push('}');
        }
    }
}

/// A number literal as Go prints it: integers as written, anything with a fraction or an
/// exponent through Go's float64 formatting.
fn go_number(lit: &str) -> String {
    if lit.bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        return lit.to_string();
    }
    match lit.parse::<f64>() {
        Ok(f) if f.is_finite() => go_float(f),
        _ => lit.to_string(),
    }
}

/// Go's `encoding/json` float64 format: shortest `'f'` form, `'e'` form below 1e-6 or from
/// 1e21, with `e-07` shortened to `e-7`.
pub fn go_float(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let abs = f.abs();
    if !(1e-6..1e21).contains(&abs) {
        // Rust "{:e}" gives the shortest mantissa: "1.5e-7", "1e21".
        let s = format!("{f:e}");
        let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let (sign, digits) = match exp.strip_prefix('-') {
            Some(d) => ("-", d),
            None => ("+", exp),
        };
        let digits = if sign == "+" && digits.len() < 2 {
            format!("0{digits}")
        } else {
            digits.to_string()
        };
        return format!("{mant}e{sign}{digits}");
    }
    let s = format!("{f}");
    s
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_reads_first_value_only() {
        assert!(decode_body(b"{\"a\":1} trailing").is_ok());
        assert!(decode_body(b"[1]x").is_ok());
        assert!(decode_body(b"1x").is_err());
        assert!(decode_body(b"\"a\"x").is_err());
        assert!(decode_body(b"true x").is_ok());
        assert!(decode_body(b"").is_err());
        assert!(decode_body(b"   ").is_err());
        assert!(decode_body(b"{").is_err());
        assert_eq!(decode_body(b"null").unwrap(), J::Null);
    }

    #[test]
    fn strings_unquote_like_go() {
        let v = decode_body(b"\"\\ud83d\\ude00 \\ud800 \xff\"").unwrap();
        assert_eq!(v, J::Str("😀 \u{FFFD} \u{FFFD}".into()));
    }

    #[test]
    fn fields_match_case_insensitively() {
        let v = decode_body(br#"{"NAME":"a","name":"b","Other":1}"#).unwrap();
        let mut err = false;
        let f = Fields::of(&v, &["name"], &mut err);
        let mut name = String::new();
        for (_, val) in f.items {
            set_str(val, &mut name, &mut err);
        }
        assert_eq!(name, "b");
        assert!(!err);
    }

    #[test]
    fn floats_print_like_go() {
        assert_eq!(go_float(99.0), "99");
        assert_eq!(go_float(0.5), "0.5");
        assert_eq!(go_float(1e21), "1e+21");
        assert_eq!(go_float(1.5e-7), "1.5e-7");
        assert_eq!(go_float(1e-10), "1e-10");
        assert_eq!(go_float(123456789.25), "123456789.25");
        assert_eq!(go_float(1e20), "100000000000000000000");
    }

    #[test]
    fn strings_escape_like_go() {
        assert_eq!(
            marshal(&J::str("<a&b>\u{8}\u{1}\u{2028}")),
            "\"\\u003ca\\u0026b\\u003e\\b\\u0001\\u2028\""
        );
    }

    #[test]
    fn map_sorts_keys() {
        let v = J::map([("b", J::int(1)), ("a", J::int(2)), ("B", J::int(3))]);
        assert_eq!(marshal(&v), r#"{"B":3,"a":2,"b":1}"#);
    }
}
