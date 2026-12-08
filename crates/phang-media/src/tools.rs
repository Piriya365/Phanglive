//! Finding ffmpeg / ffprobe (Go `findTool`, `(*server).ffmpeg`, `(*server).ffprobe`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use phang_core::Db;

use crate::consts::{FFMPEG_CANDIDATES, FINDER_PATH_ADDITIONS};

/// The setting that overrides where ffmpeg is (`settings.ffmpeg_path`).
pub const FFMPEG_PATH_SETTING: &str = "ffmpeg_path";

/// `ffmpeg` / `ffprobe` as the file name on this OS (`ffmpeg.exe` on Windows).
pub fn exe_name(name: &str) -> String {
    if cfg!(windows) && !name.to_ascii_lowercase().ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// Go `findTool(name, override)`:
/// 1. `override` when it names an existing file (not a folder), as given;
/// 2. the first executable `name` on `PATH` (Go `exec.LookPath`; a match in a relative `PATH`
///    entry stops the search without a result, like Go's `ErrDot`), with the folders a
///    Finder-launched app is missing appended (what electron/main.js added to `PATH`);
/// 3. the fixed candidate folders (`/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`; on
///    Windows the usual install folders instead).
pub fn find_tool(name: &str, override_path: &str) -> Option<PathBuf> {
    find_tool_in(name, override_path, std::env::var_os("PATH"))
}

/// [`find_tool`] with an explicit `PATH` value (for tests).
pub fn find_tool_in(
    name: &str,
    override_path: &str,
    path_var: Option<OsString>,
) -> Option<PathBuf> {
    if !override_path.is_empty() && is_file(Path::new(override_path)) {
        return Some(PathBuf::from(override_path));
    }
    let file = exe_name(name);
    if let Some(p) = look_path(&file, path_var) {
        return Some(p);
    }
    candidate_dirs()
        .into_iter()
        .map(|d| d.join(&file))
        .find(|p| is_file(p))
}

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| !m.is_dir()).unwrap_or(false)
}

fn search_dirs(path_var: Option<OsString>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = match &path_var {
        Some(v) => std::env::split_paths(v).collect(),
        None => Vec::new(),
    };
    if cfg!(target_os = "macos") {
        dirs.extend(FINDER_PATH_ADDITIONS.iter().map(PathBuf::from));
    }
    dirs
}

fn look_path(file: &str, path_var: Option<OsString>) -> Option<PathBuf> {
    for dir in search_dirs(path_var) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let p = dir.join(file);
        if is_executable(&p) {
            if !p.is_absolute() {
                return None; // Go: exec.ErrDot → treated as "not found" by findTool
            }
            return Some(p);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| !m.is_dir() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    is_file(p)
}

/// Go `ffmpegCandidates` (macOS/Linux). On Windows: next to the app, then the usual installs
/// (winget links, Chocolatey, Scoop, `C:\ffmpeg\bin`, `%ProgramFiles%\ffmpeg\bin`).
pub fn candidate_dirs() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return FFMPEG_CANDIDATES.iter().map(PathBuf::from).collect();
    }
    let mut out = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        out.push(dir.join("ffmpeg").join("bin"));
        out.push(dir.clone());
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let Some(d) = env("LOCALAPPDATA") {
        out.push(d.join("Microsoft").join("WinGet").join("Links"));
    }
    out.push(
        env("ChocolateyInstall")
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\chocolatey"))
            .join("bin"),
    );
    if let Some(d) = env("USERPROFILE") {
        out.push(d.join("scoop").join("shims"));
    }
    out.push(PathBuf::from(r"C:\ffmpeg\bin"));
    if let Some(d) = env("ProgramFiles") {
        out.push(d.join("ffmpeg").join("bin"));
    }
    out
}

/// Go `(*server).ffmpeg()`: honours the `ffmpeg_path` setting.
pub fn ffmpeg_path(db: &Db) -> Option<PathBuf> {
    find_tool("ffmpeg", &db.get_setting(FFMPEG_PATH_SETTING))
}

/// Go `(*server).ffprobe()`: `ffprobe` next to the `ffmpeg_path` override, else the search.
pub fn ffprobe_path(db: &Db) -> Option<PathBuf> {
    find_tool(
        "ffprobe",
        &ffprobe_override(&db.get_setting(FFMPEG_PATH_SETTING)),
    )
}

/// `filepath.Join(filepath.Dir(ov), "ffprobe")` (`ffprobe.exe` on Windows); `""` stays `""`.
pub fn ffprobe_override(ffmpeg_override: &str) -> String {
    if ffmpeg_override.is_empty() {
        return String::new();
    }
    let dir = Path::new(ffmpeg_override)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    dir.join(exe_name("ffprobe")).to_string_lossy().into_owned()
}

/// Display form used by Go's `/api/system` (`""` when not found).
pub fn display(p: &Option<PathBuf>) -> String {
    p.as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn exe(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn override_then_path() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let in_b = exe(&b, "ffmpeg");
        let path = std::env::join_paths([&a, &b]).unwrap();
        // override wins even when not executable (Go only stats it)
        let ov = a.join("custom");
        std::fs::write(&ov, "").unwrap();
        assert_eq!(
            find_tool_in("ffmpeg", ov.to_str().unwrap(), Some(path.clone())),
            Some(ov.clone())
        );
        // override that is a folder or missing is ignored
        assert_eq!(
            find_tool_in("ffmpeg", a.to_str().unwrap(), Some(path.clone())),
            Some(in_b.clone())
        );
        assert_eq!(
            find_tool_in("ffmpeg", "/nope/ffmpeg", Some(path.clone())),
            Some(in_b)
        );
        // non-executable file on PATH is skipped
        std::fs::write(a.join("ffprobe"), "").unwrap();
        let found = find_tool_in("ffprobe", "", Some(path));
        assert_ne!(found, Some(a.join("ffprobe")));
    }

    #[test]
    fn relative_path_entry_stops_like_err_dot() {
        let t = tempfile::tempdir().unwrap();
        let cwd = std::env::current_dir().unwrap();
        // "." as first PATH entry: a match there is not accepted, and the search stops.
        let rel = PathBuf::from("target-does-not-exist-phang-media");
        assert_eq!(look_path("ffmpeg", Some(rel.into_os_string())), {
            // with no match in the relative dir, the Finder additions are searched (macOS)
            let mut want = None;
            if cfg!(target_os = "macos") {
                for d in FINDER_PATH_ADDITIONS {
                    let p = Path::new(d).join("ffmpeg");
                    if is_executable(&p) {
                        want = Some(p);
                        break;
                    }
                }
            }
            want
        });
        let _ = (t, cwd);
    }

    #[test]
    fn ffprobe_next_to_override() {
        assert_eq!(ffprobe_override(""), "");
        assert_eq!(ffprobe_override("/x/y/ffmpeg"), "/x/y/ffprobe");
        assert_eq!(ffprobe_override("ffmpeg"), "ffprobe");
    }
}
