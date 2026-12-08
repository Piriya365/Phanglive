//! ffprobe output parsing (Go `probeVideo`).

use serde::{Deserialize, Serialize};

/// Go `probe`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub vcodec: String,
    pub acodec: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Doc {
    format: Format,
    streams: Option<Vec<Stream>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Format {
    duration: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Stream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
}

/// Go `probeVideo` after `Output()`: the format duration (`ParseFloat`, 0 when unparsable), the
/// first video stream's codec and size, the first audio stream's codec.
pub fn parse_probe(json: &[u8]) -> Result<Probe, serde_json::Error> {
    let doc: Doc = serde_json::from_slice(json)?;
    let mut p = Probe {
        duration: doc
            .format
            .duration
            .as_deref()
            .and_then(go_parse_float)
            .unwrap_or(0.0),
        ..Probe::default()
    };
    for st in doc.streams.unwrap_or_default() {
        match st.codec_type.as_deref().unwrap_or("") {
            "video" if p.vcodec.is_empty() => {
                p.vcodec = st.codec_name.unwrap_or_default();
                p.width = st.width.unwrap_or(0);
                p.height = st.height.unwrap_or(0);
            }
            "audio" if p.acodec.is_empty() => {
                p.acodec = st.codec_name.unwrap_or_default();
            }
            _ => {}
        }
    }
    Ok(p)
}

/// `strconv.ParseFloat(s, 64)` for what ffprobe prints (decimal; `N/A` fails → 0).
fn go_parse_float(s: &str) -> Option<f64> {
    if s.is_empty() || s.contains(char::is_whitespace) {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_table() {
        let j = br#"{"streams":[{"codec_type":"audio","codec_name":"aac"},{"codec_type":"video","codec_name":"h264","width":1080,"height":1920},{"codec_type":"video","codec_name":"mjpeg","width":1,"height":1},{"codec_type":"audio","codec_name":"mp3"}],"format":{"duration":"12.480000","size":"1"}}"#;
        assert_eq!(
            parse_probe(j).unwrap(),
            Probe {
                duration: 12.48,
                width: 1080,
                height: 1920,
                vcodec: "h264".into(),
                acodec: "aac".into()
            }
        );
        let p = parse_probe(br#"{"format":{"duration":"N/A"}}"#).unwrap();
        assert_eq!(p, Probe::default());
        assert!(parse_probe(b"").is_err());
        assert!(parse_probe(b"not json").is_err());
        assert_eq!(parse_probe(b"{}").unwrap(), Probe::default());
    }
}
