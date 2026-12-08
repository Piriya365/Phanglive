//! Go `path/filepath` (Unix) on strings. Paths are stored in the database as Go wrote them
//! (`filepath.Join(".", "thumbs")` is `thumbs`, not `./thumbs`), so the same rules are needed.

/// `filepath.Clean`.
pub fn clean(p: &str) -> String {
    if p.is_empty() {
        return ".".to_string();
    }
    let rooted = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let body = parts.join("/");
    match (rooted, body.is_empty()) {
        (true, _) => format!("/{body}"),
        (false, true) => ".".to_string(),
        (false, false) => body,
    }
}

/// `filepath.Join`: empty elements are skipped, the result is cleaned, all empty gives "".
pub fn join(parts: &[&str]) -> String {
    let kept: Vec<&str> = parts.iter().copied().filter(|s| !s.is_empty()).collect();
    if kept.is_empty() {
        return String::new();
    }
    clean(&kept.join("/"))
}

/// `filepath.Ext`: from the last dot of the last element, "" when there is none.
pub fn ext(p: &str) -> &str {
    for (i, c) in p.char_indices().rev() {
        if c == '/' {
            break;
        }
        if c == '.' {
            return &p[i..];
        }
    }
    ""
}

/// `filepath.Base`.
pub fn base(p: &str) -> String {
    if p.is_empty() {
        return ".".to_string();
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".to_string();
    }
    match t.rfind('/') {
        Some(i) => t[i + 1..].to_string(),
        None => t.to_string(),
    }
}

/// `filepath.Dir`.
pub fn dir(p: &str) -> String {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    clean(&p[..i])
}

/// `filepath.Split`: everything up to and including the last slash, and the rest.
pub fn split(p: &str) -> (&str, &str) {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    (&p[..i], &p[i..])
}

/// Go `path.Clean` for URL paths that keeps a trailing slash (`net/http` `cleanPath`).
pub fn clean_url_path(p: &str) -> String {
    if p.is_empty() {
        return "/".to_string();
    }
    let p = if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/{p}")
    };
    let mut np = clean(&p);
    if p.ends_with('/') && np != "/" {
        np.push('/');
    }
    np
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_rules() {
        assert_eq!(join(&[".", "thumbs"]), "thumbs");
        assert_eq!(join(&["thumbs", "a.jpg"]), "thumbs/a.jpg");
        assert_eq!(join(&["/data/", "library", "x.mp4"]), "/data/library/x.mp4");
        assert_eq!(clean("a/../../b"), "../b");
        assert_eq!(clean("/../a"), "/a");
        assert_eq!(ext("a/b.c/d"), "");
        assert_eq!(ext("x.MP4"), ".MP4");
        assert_eq!(base("library/"), "library");
        assert_eq!(dir("library/a.mp4"), "library");
        assert_eq!(dir("a.mp4"), ".");
        assert_eq!(clean_url_path("/a//b/"), "/a/b/");
        assert_eq!(clean_url_path("/a/./b/.."), "/a");
    }
}
