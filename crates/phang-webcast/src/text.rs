//! JavaScript string behaviour that keeper.js relies on.

/// `String.prototype.trim` whitespace: WhiteSpace (TAB, VT, FF, ZWNBSP U+FEFF, every Zs space)
/// plus LineTerminator (LF, CR, U+2028, U+2029). Unlike Rust's `char::is_whitespace` it includes
/// U+FEFF and excludes U+0085 (NEL).
fn is_js_space(c: char) -> bool {
    matches!(c, '\u{2000}'..='\u{200A}')
        || matches!(
            c,
            '\u{0009}'
                | '\u{000A}'
                | '\u{000B}'
                | '\u{000C}'
                | '\u{000D}'
                | '\u{0020}'
                | '\u{00A0}'
                | '\u{1680}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
        )
}

/// `s.trim()` in JavaScript.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.slice(0, max)` in JavaScript, which counts UTF-16 code units. When the cut falls inside a
/// surrogate pair JavaScript keeps a lone high surrogate; JSON.stringify writes it as `\udXXX` and
/// the Go engine's JSON decoder turns it into U+FFFD, so U+FFFD is written in its place here.
pub(crate) fn js_slice_units(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max * 4));
    let mut units = 0;
    for c in s.chars() {
        let w = c.len_utf16();
        if units + w > max {
            if units < max {
                out.push('\u{FFFD}');
            }
            break;
        }
        units += w;
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_matches_javascript() {
        assert_eq!(js_trim("\u{3000}\u{FEFF} ก \u{2003}\r\n"), "ก");
        assert_eq!(js_trim("\u{0085}x\u{0085}"), "\u{0085}x\u{0085}");
        assert_eq!(js_trim(" \t\n\u{00A0}\u{2028} "), "");
    }

    #[test]
    fn slice_counts_utf16_units() {
        assert_eq!(js_slice_units("abc", 2), "ab");
        assert_eq!(js_slice_units("ก😀", 3), "ก😀");
        assert_eq!(js_slice_units("ก😀", 2), "ก\u{FFFD}");
        assert_eq!(js_slice_units("😀😀", 2), "😀");
        assert_eq!(js_slice_units("", 40), "");
    }
}
