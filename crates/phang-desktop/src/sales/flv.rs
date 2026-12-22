//! The sound of a live, out of its FLV stream (TikTok's audio-only "ao" quality is FLV with AAC
//! audio and no video), as ADTS AAC files the system can read, one per [`CHUNK_MS`].
//!
//! FLV: a 9-byte header (`FLV`, version, flags, header size), then tags, each with an 11-byte
//! head (type, 24-bit size, timestamp, stream id), the data, and 4 bytes of the tag's size. Audio
//! tags (type 8) with sound format 10 are AAC: the first holds the AudioSpecificConfig, the rest
//! raw frames, which get a 7-byte ADTS header each.

/// One file this long (ms of sound) is handed to the recognizer at a time. Apple's recognizer
/// gives nothing back for a minute of a real live (tried 2026-12-21), and 15 s pieces read well.
pub const CHUNK_MS: u32 = 15_000;
/// A tag bigger than this means the stream is broken.
const MAX_TAG: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Flv {
    buf: Vec<u8>,
    header_done: bool,
    /// AAC object type, sampling frequency index, channel configuration.
    config: Option<(u8, u8, u8)>,
}

impl Flv {
    /// Feeds bytes; returns the AAC frames they complete, as `(timestamp ms, ADTS frame)`.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut p = 0usize;
        if !self.header_done {
            if self.buf.len() < 9 {
                return Ok(out);
            }
            if &self.buf[..3] != b"FLV" {
                return Err("not an FLV stream".into());
            }
            let size =
                u32::from_be_bytes([self.buf[5], self.buf[6], self.buf[7], self.buf[8]]) as usize;
            // 9 in every FLV; a size far off is not a stream to wait on.
            if !(9..=1024).contains(&size) {
                return Err("not an FLV stream (header size)".into());
            }
            if self.buf.len() < size + 4 {
                return Ok(out);
            }
            p = size + 4;
            self.header_done = true;
        }
        loop {
            let rest = &self.buf[p..];
            if rest.len() < 11 {
                break;
            }
            let kind = rest[0] & 0x1f;
            let size =
                (usize::from(rest[1]) << 16) | (usize::from(rest[2]) << 8) | usize::from(rest[3]);
            if size > MAX_TAG {
                return Err("FLV tag too big".into());
            }
            if rest.len() < 11 + size + 4 {
                break;
            }
            let ts = (u32::from(rest[7]) << 24)
                | (u32::from(rest[4]) << 16)
                | (u32::from(rest[5]) << 8)
                | u32::from(rest[6]);
            let body = &rest[11..11 + size];
            if kind == 8 && body.len() >= 2 && body[0] >> 4 == 10 {
                let aac = &body[2..];
                if body[1] == 0 {
                    if aac.len() >= 2 {
                        let object = aac[0] >> 3;
                        let freq = ((aac[0] & 7) << 1) | (aac[1] >> 7);
                        let channels = (aac[1] >> 3) & 0x0f;
                        self.config = Some((object.max(1), freq, channels));
                    }
                } else if let Some(cfg) = self.config
                    && !aac.is_empty()
                {
                    out.push((ts, adts(cfg, aac)));
                }
            }
            p += 11 + size + 4;
        }
        self.buf.drain(..p);
        Ok(out)
    }
}

/// An ADTS header (no CRC) in front of one raw AAC frame.
pub fn adts((object, freq, channels): (u8, u8, u8), frame: &[u8]) -> Vec<u8> {
    let len = frame.len() + 7;
    let mut v = Vec::with_capacity(len);
    v.push(0xff);
    v.push(0xf1);
    v.push((((object - 1) & 3) << 6) | ((freq & 0x0f) << 2) | ((channels >> 2) & 1));
    v.push(((channels & 3) << 6) | ((len >> 11) & 3) as u8);
    v.push(((len >> 3) & 0xff) as u8);
    v.push((((len & 7) as u8) << 5) | 0x1f);
    v.push(0xfc);
    v.extend_from_slice(frame);
    v
}

/// Frames grouped into files of [`CHUNK_MS`] (by the stream's own clock).
#[derive(Default)]
pub struct Chunker {
    first: Option<u32>,
    last: u32,
    bytes: Vec<u8>,
}

impl Chunker {
    /// Adds a frame; when that makes a whole chunk, returns it with its length in ms.
    pub fn add(&mut self, ts: u32, frame: &[u8]) -> Option<(Vec<u8>, u32)> {
        let first = *self.first.get_or_insert(ts);
        // A stream that starts its clock again begins a new chunk.
        let done = if ts < self.last || ts.saturating_sub(first) >= CHUNK_MS {
            self.take()
        } else {
            None
        };
        if self.first.is_none() {
            self.first = Some(ts);
        }
        self.last = ts;
        self.bytes.extend_from_slice(frame);
        done
    }

    /// What is gathered so far (the stream ended), with its length in ms.
    pub fn take(&mut self) -> Option<(Vec<u8>, u32)> {
        let first = self.first.take()?;
        let ms = self.last.saturating_sub(first);
        let bytes = std::mem::take(&mut self.bytes);
        (!bytes.is_empty()).then_some((bytes, ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(kind: u8, ts: u32, body: &[u8]) -> Vec<u8> {
        let mut v = vec![kind];
        let n = body.len();
        v.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
        v.extend_from_slice(&[
            (ts >> 16) as u8,
            (ts >> 8) as u8,
            ts as u8,
            (ts >> 24) as u8,
        ]);
        v.extend_from_slice(&[0, 0, 0]);
        v.extend_from_slice(body);
        v.extend_from_slice(&((11 + n) as u32).to_be_bytes());
        v
    }

    fn stream() -> Vec<u8> {
        let mut v = b"FLV\x01\x04\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
        v.extend(tag(18, 0, b"meta"));
        // AAC LC, 44.1 kHz (index 4), stereo: 0x12 0x10.
        v.extend(tag(8, 0, &[0xaf, 0x00, 0x12, 0x10]));
        v.extend(tag(8, 23, &[0xaf, 0x01, 1, 2, 3]));
        v.extend(tag(9, 30, &[0x17, 0x01, 9, 9]));
        v.extend(tag(8, 46, &[0xaf, 0x01, 4, 5]));
        v
    }

    #[test]
    fn frames_come_out_whole_however_the_bytes_arrive() {
        let all = stream();
        let mut whole = Flv::default();
        let a = whole.push(&all).unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].0, 23);
        assert_eq!(a[1].0, 46);
        assert_eq!(
            a[0].1,
            vec![0xff, 0xf1, 0x50, 0x80, 0x01, 0x5f, 0xfc, 1, 2, 3]
        );
        let mut bits = Flv::default();
        let mut b = Vec::new();
        for byte in &all {
            b.extend(bits.push(&[*byte]).unwrap());
        }
        assert_eq!(a, b);
    }

    #[test]
    fn not_flv_is_refused() {
        assert!(Flv::default().push(b"<html>hello</html>").is_err());
    }

    #[test]
    fn chunks_by_the_stream_clock() {
        let mut c = Chunker::default();
        let half = CHUNK_MS / 2;
        assert!(c.add(0, b"a").is_none());
        assert!(c.add(half, b"b").is_none());
        let (bytes, ms) = c.add(CHUNK_MS, b"c").unwrap();
        assert_eq!((bytes, ms), (b"ab".to_vec(), half));
        let (bytes, ms) = c.take().unwrap();
        assert_eq!((bytes, ms), (b"c".to_vec(), 0));
        assert!(c.take().is_none());
        // The clock starting again closes the chunk too.
        c.add(5, b"x");
        assert_eq!(c.add(1, b"y").unwrap().0, b"x".to_vec());
    }
}
