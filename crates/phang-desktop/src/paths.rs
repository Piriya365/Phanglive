//! Where the app keeps its data and finds its UI.

use std::ffi::OsString;
use std::path::PathBuf;

/// The Electron app's name (`productName` in package.json): its data lives in
/// `<user data>/ผังไลฟ์/data`, and this app uses the same folder so it can replace it.
/// (The Tauri identifier must be ASCII, so the folder is not derived from it.)
pub const APP_DIR_NAME: &str = "ผังไลฟ์";

/// `electron/main.js`: `process.env.PHANGLIVE_DATA || path.join(app.getPath('userData'), 'data')`.
/// `base` is the OS user-data folder (macOS `~/Library/Application Support`, Windows `%APPDATA%`).
pub fn data_dir(env: Option<OsString>, base: Option<PathBuf>) -> Option<PathBuf> {
    match env {
        Some(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => base.map(|b| b.join(APP_DIR_NAME).join("data")),
    }
}

/// The React build to serve: `PHANGLIVE_WEB`, else `web` in the bundle's resources, else the
/// repo's `web/dist` (development build).
pub fn web_dir(env: Option<OsString>, resource_dir: Option<PathBuf>) -> PathBuf {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    if let Some(r) = resource_dir
        .map(|r| r.join("web"))
        .filter(|p| p.join("index.html").is_file())
    {
        return r;
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist"))
}

/// The face models: `models` in the bundle's resources, else this crate's (development build,
/// fetched by `scripts/fetch-models.mjs`).
pub fn models_dir(resource_dir: Option<PathBuf>) -> PathBuf {
    resource_dir
        .map(|r| r.join("models"))
        .filter(|p| p.join(phang_faces::DETECTOR).is_file())
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/models")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_rules() {
        let base = Some(PathBuf::from("/Users/x/Library/Application Support"));
        assert_eq!(
            data_dir(None, base.clone()),
            Some(PathBuf::from(
                "/Users/x/Library/Application Support/ผังไลฟ์/data"
            ))
        );
        assert_eq!(
            data_dir(Some("".into()), base.clone()),
            Some(PathBuf::from(
                "/Users/x/Library/Application Support/ผังไลฟ์/data"
            ))
        );
        assert_eq!(
            data_dir(Some("/tmp/t".into()), base),
            Some(PathBuf::from("/tmp/t"))
        );
        assert_eq!(data_dir(None, None), None);
    }

    #[test]
    fn web_dir_env_wins() {
        assert_eq!(web_dir(Some("/w".into()), None), PathBuf::from("/w"));
        assert!(web_dir(None, None).ends_with("web/dist"));
    }
}
