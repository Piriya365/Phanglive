//! ffmpeg / ffprobe command lines, exactly as Go builds them, plus the concat list text and
//! stream-key masking. Everything here is pure.

use serde::{Deserialize, Serialize};

use crate::consts::*;

/// Go `overlayOpt` (account option `overlay`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlay {
    pub path: String,
    /// `tl`, `tr`, `bl`, `br`, `center`.
    pub pos: String,
    /// % of video width.
    pub scale: i64,
    /// 10–100.
    pub opacity: i64,
}

impl Default for Overlay {
    /// Go `defaultOptions().Overlay`.
    fn default() -> Self {
        Overlay {
            path: String::new(),
            pos: "tr".into(),
            scale: 20,
            opacity: 100,
        }
    }
}

fn s(v: &str) -> String {
    v.to_owned()
}

/// Go `buildPushArgs(listPath, target, encodeMode, toFile, ov)`.
pub fn build_push_args(
    list_path: &str,
    target: &str,
    encode_mode: &str,
    to_file: bool,
    overlay: Option<&Overlay>,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "warning",
        "-progress",
        "pipe:1",
        "-re",
        "-stream_loop",
        "-1",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ]
    .into_iter()
    .map(s)
    .collect();
    args.push(s(list_path));
    if encode_mode == "encode" {
        match overlay {
            Some(ov) => args.extend([
                s("-loop"),
                s("1"),
                s("-i"),
                ov.path.clone(),
                s("-filter_complex"),
                overlay_filter(ov),
                s("-map"),
                s("[v]"),
                s("-map"),
                s("0:a:0?"),
            ]),
            None => args.extend([s("-map"), s("0:v:0"), s("-map"), s("0:a:0?")]),
        }
        args.extend(encoder_args());
    } else {
        args.extend([s("-c"), s("copy")]);
    }
    if to_file {
        args.push(s("-y"));
    }
    args.extend([s("-f"), s("flv"), s(target)]);
    args
}

/// The libx264 + aac tail shared by the push and the prepare command.
fn encoder_args() -> Vec<String> {
    vec![
        s("-c:v"),
        s("libx264"),
        s("-preset"),
        s(ENCODE_PRESET),
        s("-b:v"),
        format!("{ENCODE_VIDEO_KBPS}k"),
        s("-maxrate"),
        format!("{ENCODE_MAXRATE_KBPS}k"),
        s("-bufsize"),
        format!("{ENCODE_BUFSIZE_KBPS}k"),
        s("-pix_fmt"),
        s("yuv420p"),
        s("-g"),
        GOP_FRAMES.to_string(),
        s("-c:a"),
        s("aac"),
        s("-b:a"),
        s(AUDIO_BITRATE),
    ]
}

/// Go `overlayFilter(o)`: the `-filter_complex` that lays the image over the video.
pub fn overlay_filter(o: &Overlay) -> String {
    let scale = if (5..=100).contains(&o.scale) {
        o.scale
    } else {
        20
    };
    let op = if (10..=100).contains(&o.opacity) {
        o.opacity
    } else {
        100
    };
    let pos = match o.pos.as_str() {
        "tl" => "x=24:y=24",
        "tr" => "x=main_w-overlay_w-24:y=24",
        "bl" => "x=24:y=main_h-overlay_h-24",
        "br" => "x=main_w-overlay_w-24:y=main_h-overlay_h-24",
        "center" => "x=(main_w-overlay_w)/2:y=(main_h-overlay_h)/2",
        _ => "x=main_w-overlay_w-24:y=24",
    };
    format!(
        "[1:v][0:v]scale2ref=w=main_w*{scale}/100:h=ow/mdar[ovs][base];[ovs]format=rgba,colorchannelmixer=aa={:.2}[ov];[base][ov]overlay={pos}:shortest=1[v]",
        op as f64 / 100.0
    )
}

/// Go `startSilenceWatch` command line (media.silenceArgs).
pub fn silence_args(list_path: &str, silence_seconds: i64) -> Vec<String> {
    vec![
        s("-hide_banner"),
        s("-loglevel"),
        s("info"),
        s("-nostats"),
        s("-stream_loop"),
        s("-1"),
        s("-re"),
        s("-f"),
        s("concat"),
        s("-safe"),
        s("0"),
        s("-i"),
        s(list_path),
        s("-vn"),
        s("-af"),
        format!("silencedetect=noise={SILENCE_NOISE_DB}dB:d={silence_seconds}"),
        s("-f"),
        s("null"),
        s("-"),
    ]
}

/// Go `hPrepareVideo` command line (media.PrepareArgs).
pub fn prepare_args(src: &str, dst: &str) -> Vec<String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostats", "-loglevel", "error", "-y", "-i"]
        .into_iter()
        .map(s)
        .collect();
    args.push(s(src));
    args.extend([s("-map"), s("0:v:0"), s("-map"), s("0:a:0?")]);
    args.extend(encoder_args());
    args.extend([
        s("-ar"),
        s("44100"),
        s("-ac"),
        s("2"),
        s("-movflags"),
        s("+faststart"),
        s(dst),
    ]);
    args
}

/// Go `probeVideo` command line.
pub fn probe_args(path: &str) -> Vec<String> {
    vec![
        s("-v"),
        s("error"),
        s("-print_format"),
        s("json"),
        s("-show_format"),
        s("-show_streams"),
        s(path),
    ]
}

/// Go `makeThumb` seek point: 0.5 s, or 0 for clips shorter than a second.
pub fn thumb_seek(duration: f64) -> f64 {
    if duration > 0.0 && duration < 1.0 {
        0.0
    } else {
        0.5
    }
}

/// Go `makeThumb` command line (`strconv.FormatFloat(at, 'f', 1, 64)`).
pub fn thumb_args(src: &str, dst: &str, duration: f64) -> Vec<String> {
    vec![
        s("-v"),
        s("error"),
        s("-y"),
        s("-ss"),
        format!("{:.1}", thumb_seek(duration)),
        s("-i"),
        s(src),
        s("-frames:v"),
        s("1"),
        s("-vf"),
        format!("scale={THUMB_WIDTH}:-2"),
        s("-q:v"),
        THUMB_QUALITY.to_string(),
        s(dst),
    ]
}

/// One concat-list line, Go style: `file '<path with ' as '\''>'`.
pub fn concat_file_line(path: &str) -> String {
    format!("file '{}'\n", path.replace('\'', r"'\''"))
}

/// Go's playlist file text (`tmp/<sid>.txt`).
pub fn concat_list<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    paths.into_iter().map(concat_file_line).collect()
}

/// Go `target` for RTMP: `TrimRight(TrimSpace(url), "/") + "/" + TrimLeft(key, "/")`.
pub fn rtmp_target(rtmp_url: &str, key: &str) -> String {
    format!(
        "{}/{}",
        rtmp_url.trim().trim_end_matches('/'),
        key.trim_start_matches('/')
    )
}

/// The app's stream-key mask (electron/main.js `maskKey`): 6 characters or fewer → `••••`,
/// otherwise the first 3 + `•••` + the last 3.
pub fn mask_key(k: &str) -> String {
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 6 {
        return "••••".into();
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 3..].iter().collect();
    format!("{head}•••{tail}")
}

/// Replace every occurrence of `key` (and its `/`-trimmed form used in the URL) in `text` with
/// [`mask_key`]. An empty key leaves the text as is.
pub fn redact(text: &str, key: &str) -> String {
    let mut out = text.to_owned();
    for k in [key, key.trim_start_matches('/'), key.trim()] {
        if !k.is_empty() && out.contains(k) {
            out = out.replace(k, &mask_key(k));
        }
    }
    out
}

/// Arguments with the key masked, for anything shown to people (never log raw args).
pub fn redact_args(args: &[String], key: &str) -> Vec<String> {
    args.iter().map(|a| redact(a, key)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    const HEAD: [&str; 15] = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "warning",
        "-progress",
        "pipe:1",
        "-re",
        "-stream_loop",
        "-1",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        "/d/tmp/S.txt",
    ];
    const ENC: [&str; 18] = [
        "-c:v", "libx264", "-preset", "veryfast", "-b:v", "4500k", "-maxrate", "6000k", "-bufsize",
        "9000k", "-pix_fmt", "yuv420p", "-g", "60", "-c:a", "aac", "-b:a", "128k",
    ];

    #[test]
    fn push_args_every_mode() {
        let ov = Overlay {
            path: "/d/overlays/a.png".into(),
            pos: "bl".into(),
            scale: 30,
            opacity: 45,
        };
        let rtmp = "rtmp://live.example/app/KEY123456";
        let file = "/d/test-output/20261208-101500-shop.flv";
        let cat = |parts: &[&[&str]]| -> Vec<String> {
            parts
                .iter()
                .flat_map(|p| p.iter())
                .map(|x| x.to_string())
                .collect()
        };
        let ovf = overlay_filter(&ov);
        type Case<'a> = (&'a str, &'a str, bool, Option<&'a Overlay>, Vec<String>);
        let cases: Vec<Case> = vec![
            (
                "copy",
                rtmp,
                false,
                None,
                cat(&[&HEAD, &["-c", "copy", "-f", "flv", rtmp]]),
            ),
            (
                "copy",
                file,
                true,
                None,
                cat(&[&HEAD, &["-c", "copy", "-y", "-f", "flv", file]]),
            ),
            (
                "encode",
                rtmp,
                false,
                None,
                cat(&[
                    &HEAD,
                    &["-map", "0:v:0", "-map", "0:a:0?"],
                    &ENC,
                    &["-f", "flv", rtmp],
                ]),
            ),
            (
                "encode",
                file,
                true,
                None,
                cat(&[
                    &HEAD,
                    &["-map", "0:v:0", "-map", "0:a:0?"],
                    &ENC,
                    &["-y", "-f", "flv", file],
                ]),
            ),
            (
                "encode",
                rtmp,
                false,
                Some(&ov),
                cat(&[
                    &HEAD,
                    &[
                        "-loop",
                        "1",
                        "-i",
                        "/d/overlays/a.png",
                        "-filter_complex",
                        &ovf,
                        "-map",
                        "[v]",
                        "-map",
                        "0:a:0?",
                    ],
                    &ENC,
                    &["-f", "flv", rtmp],
                ]),
            ),
            // overlay is ignored in copy mode (Go switches the mode to encode before building)
            (
                "copy",
                rtmp,
                false,
                Some(&ov),
                cat(&[&HEAD, &["-c", "copy", "-f", "flv", rtmp]]),
            ),
            // any other mode string is pass-through, like Go's `== "encode"` test
            (
                "",
                rtmp,
                false,
                None,
                cat(&[&HEAD, &["-c", "copy", "-f", "flv", rtmp]]),
            ),
        ];
        for (mode, target, to_file, ov, want) in cases {
            assert_eq!(
                build_push_args("/d/tmp/S.txt", target, mode, to_file, ov),
                want,
                "{mode} {to_file} {}",
                ov.is_some()
            );
        }
    }

    #[test]
    fn overlay_filter_table() {
        let mk = |pos: &str, scale, opacity| Overlay {
            path: String::new(),
            pos: pos.into(),
            scale,
            opacity,
        };
        let cases = [
            (mk("tl", 20, 100), "20", "1.00", "x=24:y=24"),
            (mk("tr", 5, 10), "5", "0.10", "x=main_w-overlay_w-24:y=24"),
            (
                mk("bl", 100, 55),
                "100",
                "0.55",
                "x=24:y=main_h-overlay_h-24",
            ),
            (
                mk("br", 4, 9),
                "20",
                "1.00",
                "x=main_w-overlay_w-24:y=main_h-overlay_h-24",
            ),
            (
                mk("center", 101, 101),
                "20",
                "1.00",
                "x=(main_w-overlay_w)/2:y=(main_h-overlay_h)/2",
            ),
            (mk("zz", 33, 67), "33", "0.67", "x=main_w-overlay_w-24:y=24"),
        ];
        for (o, sc, aa, pos) in cases {
            assert_eq!(
                overlay_filter(&o),
                format!(
                    "[1:v][0:v]scale2ref=w=main_w*{sc}/100:h=ow/mdar[ovs][base];[ovs]format=rgba,colorchannelmixer=aa={aa}[ov];[base][ov]overlay={pos}:shortest=1[v]"
                )
            );
        }
    }

    #[test]
    fn silence_prepare_probe_thumb_args() {
        assert_eq!(
            silence_args("/d/tmp/S.txt", 180),
            v(&[
                "-hide_banner",
                "-loglevel",
                "info",
                "-nostats",
                "-stream_loop",
                "-1",
                "-re",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
                "/d/tmp/S.txt",
                "-vn",
                "-af",
                "silencedetect=noise=-50dB:d=180",
                "-f",
                "null",
                "-"
            ])
        );
        let mut want = v(&[
            "-hide_banner",
            "-nostats",
            "-loglevel",
            "error",
            "-y",
            "-i",
            "/in.mp4",
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
        ]);
        want.extend(v(&ENC));
        want.extend(v(&[
            "-ar",
            "44100",
            "-ac",
            "2",
            "-movflags",
            "+faststart",
            "/out.mp4",
        ]));
        assert_eq!(prepare_args("/in.mp4", "/out.mp4"), want);
        assert_eq!(
            probe_args("/a b.mp4"),
            v(&[
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                "/a b.mp4"
            ])
        );
        for (dur, ss) in [
            (0.0, "0.5"),
            (0.4, "0.0"),
            (0.999, "0.0"),
            (1.0, "0.5"),
            (-1.0, "0.5"),
        ] {
            assert_eq!(
                thumb_args("/a.mp4", "/t.jpg", dur),
                v(&[
                    "-v",
                    "error",
                    "-y",
                    "-ss",
                    ss,
                    "-i",
                    "/a.mp4",
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=540:-2",
                    "-q:v",
                    "3",
                    "/t.jpg"
                ]),
                "{dur}"
            );
        }
    }

    #[test]
    fn concat_list_quotes() {
        assert_eq!(
            concat_list(["/a/b.mp4", "/it's/c.mp4"]),
            "file '/a/b.mp4'\nfile '/it'\\''s/c.mp4'\n"
        );
    }

    #[test]
    fn rtmp_target_and_masking() {
        assert_eq!(
            rtmp_target("  rtmp://x/app//  ", "//live_abc"),
            "rtmp://x/app/live_abc"
        );
        let cases = [
            ("", "••••"),
            ("abc", "••••"),
            ("abcdef", "••••"),
            ("abcdefg", "abc•••efg"),
            ("live_1234567890_secret", "liv•••ret"),
        ];
        for (k, want) in cases {
            assert_eq!(mask_key(k), want, "{k}");
        }
        let key = "live_1234567890_secret";
        let target = rtmp_target("rtmp://push.example/live", key);
        let err = format!("[flv @ 0x1] {target}: Input/output error");
        let red = redact(&err, key);
        assert!(!red.contains(key), "{red}");
        assert!(red.contains("rtmp://push.example/live/liv•••ret"), "{red}");
        assert_eq!(redact("nothing here", key), "nothing here");
        assert_eq!(redact("x", ""), "x");
        let args = build_push_args("/l.txt", &target, "copy", false, None);
        assert!(redact_args(&args, key).iter().all(|a| !a.contains(key)));
        // a key typed with a leading slash is matched without it, as it appears in the URL
        assert!(!redact(&err, "/live_1234567890_secret").contains(key));
    }

    #[test]
    fn restart_delay_sequence() {
        let want_ms = [
            1000, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000, 30000,
        ];
        for (crash, ms) in want_ms.iter().enumerate() {
            assert_eq!(
                restart_delay(crash as u32).as_millis() as u64,
                *ms,
                "crash {crash}"
            );
        }
        let t = Tunables {
            restart_delay_ms: 100,
            backoff_max_ms: 300,
            ..Tunables::default()
        };
        let got: Vec<u128> = (1..=5).map(|c| t.restart_delay(c).as_millis()).collect();
        assert_eq!(got, vec![100, 200, 300, 300, 300]);
        assert_eq!(Tunables::default().restart_delay(6), restart_delay(6));
    }
}
