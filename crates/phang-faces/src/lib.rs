//! Faces in a live snapshot, all on this computer.
//!
//! - [`Engine::detect`] uses YuNet (MIT, `face_detection_yunet_2023mar.onnx`)
//! - [`Engine::vector`] uses SFace (Apache 2.0, `face_recognition_sface_2021dec.onnx`)
//! - [`match_hosts`]: which enrolled hosts those faces are
//! - [`presence`]: from "who was seen in which snapshot" to minutes on camera
//!
//! Both models come from <https://github.com/opencv/opencv_zoo>; pre- and post-processing follow
//! OpenCV's `FaceDetectorYN` and `FaceRecognizerSF`.

use std::path::Path;

use tract_onnx::prelude::*;

pub mod presence;

pub const DETECTOR: &str = "face_detection_yunet_2023mar.onnx";
pub const RECOGNIZER: &str = "face_recognition_sface_2021dec.onnx";
/// The detector's fixed input side.
const SIDE: usize = 640;
/// Detector score to accept. On 142 snapshots of two real lives, dolls and prints behind the host
/// scored up to 0.82, and 3 of the 196 real faces less than 0.85 (a face missed in one snapshot
/// costs nothing: see [`presence::GAP`]).
const SURE: f32 = 0.84;
/// Overlap above which two boxes are one face.
const OVERLAP: f32 = 0.3;
/// Cosine at or above which two faces are the same person. OpenCV's 0.363 for SFace is too low
/// here: on two real lives (191 faces, three hosts) different people reached 0.45, while a host's
/// best photo was mostly 0.6 and up. Too high only misses a snapshot now and then, which
/// [`presence::GAP`] bridges; too low gives one host another's minutes.
pub const SAME: f32 = 0.48;

/// A face's numbers: comparable, not a picture.
pub type Vector = Vec<f32>;

pub struct Picture {
    pub w: usize,
    pub h: usize,
    /// R, G, B, row by row.
    rgb: Vec<u8>,
}

impl Picture {
    pub fn from_jpeg(bytes: &[u8]) -> Result<Self, String> {
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map_err(|e| e.to_string())?
            .into_rgb8();
        Ok(Self {
            w: img.width() as usize,
            h: img.height() as usize,
            rgb: img.into_raw(),
        })
    }

    /// The part inside `(x, y, width, height)`, each a share (0–1) of the picture.
    pub fn crop(&self, (x, y, w, h): (f64, f64, f64, f64)) -> Self {
        let at = |share: f64, all: usize| (share.clamp(0.0, 1.0) * all as f64).round() as usize;
        let (x0, x1) = (at(x, self.w), at(x + w, self.w));
        let x1 = x1.max(x0);
        let (y0, y1) = (at(y, self.h), at(y + h, self.h));
        let y1 = y1.max(y0);
        let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
        for row in y0..y1 {
            rgb.extend_from_slice(&self.rgb[(row * self.w + x0) * 3..(row * self.w + x1) * 3]);
        }
        Self {
            w: x1 - x0,
            h: y1 - y0,
            rgb,
        }
    }

    /// Nothing in it: 99 of 100 samples are black (a live video that was not drawn).
    pub fn is_black(&self) -> bool {
        let (mut dark, mut all) = (0usize, 0usize);
        for p in self.rgb.as_chunks::<3>().0.iter().step_by(7) {
            all += 1;
            dark += usize::from(p.iter().all(|&c| c < 16));
        }
        dark * 100 >= all * 99
    }

    /// Bilinear; black outside.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 3];
        for (dx, dy, k) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h {
                let i = (py as usize * self.w + px as usize) * 3;
                for (o, c) in out.iter_mut().zip(&self.rgb[i..i + 3]) {
                    *o += k * f32::from(*c);
                }
            }
        }
        out
    }

    /// Smaller by a whole-picture average (no aliasing), never larger.
    fn fit(&self, side: usize) -> (Self, f32) {
        let k = side as f32 / self.w.max(self.h).max(1) as f32;
        if k >= 1.0 {
            return (
                Self {
                    w: self.w,
                    h: self.h,
                    rgb: self.rgb.clone(),
                },
                1.0,
            );
        }
        let (w, h) = (
            ((self.w as f32 * k) as usize).max(1),
            ((self.h as f32 * k) as usize).max(1),
        );
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let (y0, y1) = (
                y * self.h / h,
                ((y + 1) * self.h / h).max(y * self.h / h + 1),
            );
            for x in 0..w {
                let (x0, x1) = (
                    x * self.w / w,
                    ((x + 1) * self.w / w).max(x * self.w / w + 1),
                );
                let mut sum = [0u32; 3];
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let i = (yy * self.w + xx) * 3;
                        for (s, c) in sum.iter_mut().zip(&self.rgb[i..i + 3]) {
                            *s += u32::from(*c);
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                rgb.extend(sum.map(|s| (s / n) as u8));
            }
        }
        (Self { w, h, rgb }, w as f32 / self.w as f32)
    }
}

/// A face in picture pixels.
#[derive(Clone, Debug)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    /// Eyes, nose, mouth corners.
    points: [[f32; 2]; 5],
}

impl Face {
    pub fn side(&self) -> f32 {
        self.w.min(self.h)
    }
}

type Model = TypedRunnableModel<TypedModel>;

pub struct Engine {
    detector: Model,
    recognizer: Model,
}

fn model(path: &Path, side: usize, outputs: Option<&[String]>) -> TractResult<Model> {
    let mut m = tract_onnx::onnx()
        .model_for_path(path)?
        .with_input_fact(0, f32::fact([1, 3, side, side]).into())?;
    if let Some(names) = outputs {
        m = m.with_output_names(names)?;
    }
    m.into_optimized()?.into_runnable()
}

const STRIDES: [usize; 3] = [8, 16, 32];

impl Engine {
    /// Loads both models from `dir`.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let names: Vec<String> = ["cls", "obj", "bbox", "kps"]
            .iter()
            .flat_map(|k| STRIDES.map(|s| format!("{k}_{s}")))
            .collect();
        let err = |e: TractError| format!("{e:#}");
        Ok(Self {
            detector: model(&dir.join(DETECTOR), SIDE, Some(&names)).map_err(err)?,
            recognizer: model(&dir.join(RECOGNIZER), 112, None).map_err(err)?,
        })
    }

    /// Faces at least `smallest` pixels wide and high, best first.
    pub fn detect(&self, pic: &Picture, smallest: f32) -> Result<Vec<Face>, String> {
        let (small, k) = pic.fit(SIDE);
        // B, G, R planes, 0–255, black to the right and below.
        let mut input = Tensor::zero::<f32>(&[1, 3, SIDE, SIDE]).map_err(|e| e.to_string())?;
        {
            let data = input.as_slice_mut::<f32>().map_err(|e| e.to_string())?;
            for y in 0..small.h {
                for x in 0..small.w {
                    let i = (y * small.w + x) * 3;
                    for c in 0..3 {
                        data[c * SIDE * SIDE + y * SIDE + x] = f32::from(small.rgb[i + 2 - c]);
                    }
                }
            }
        }
        let out = self
            .detector
            .run(tvec!(input.into()))
            .map_err(|e| format!("{e:#}"))?;
        let slice = |kind: usize, s: usize| {
            out[kind * 3 + s]
                .as_slice::<f32>()
                .map_err(|e| e.to_string())
        };
        let mut found = Vec::new();
        for (si, stride) in STRIDES.into_iter().enumerate() {
            let (cls, obj, bbox, kps) =
                (slice(0, si)?, slice(1, si)?, slice(2, si)?, slice(3, si)?);
            let cols = SIDE / stride;
            for i in 0..cols * cols {
                let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                if score < SURE {
                    continue;
                }
                let (c, r, s) = ((i % cols) as f32, (i / cols) as f32, stride as f32);
                let b = &bbox[i * 4..i * 4 + 4];
                let (w, h) = (b[2].exp() * s / k, b[3].exp() * s / k);
                let (cx, cy) = ((c + b[0]) * s / k, (r + b[1]) * s / k);
                let mut points = [[0.0; 2]; 5];
                for (n, p) in points.iter_mut().enumerate() {
                    *p = [
                        (kps[i * 10 + n * 2] + c) * s / k,
                        (kps[i * 10 + n * 2 + 1] + r) * s / k,
                    ];
                }
                found.push(Face {
                    x: cx - w / 2.0,
                    y: cy - h / 2.0,
                    w,
                    h,
                    score,
                    points,
                });
            }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut kept: Vec<Face> = Vec::new();
        for f in found {
            if kept.iter().all(|k| overlap(k, &f) <= OVERLAP) {
                kept.push(f);
            }
        }
        kept.retain(|f| f.side() >= smallest);
        Ok(kept)
    }

    pub fn vector(&self, pic: &Picture, face: &Face) -> Result<Vector, String> {
        // Where SFace expects eyes, nose and mouth in its 112 × 112 input.
        const PLACE: [[f32; 2]; 5] = [
            [38.2946, 51.6963],
            [73.5318, 51.5014],
            [56.0252, 71.7366],
            [41.5493, 92.3655],
            [70.7299, 92.2041],
        ];
        let [a, b, tx, ty] = similarity(&PLACE, &face.points);
        let mut input = Tensor::zero::<f32>(&[1, 3, 112, 112]).map_err(|e| e.to_string())?;
        {
            let data = input.as_slice_mut::<f32>().map_err(|e| e.to_string())?;
            for y in 0..112 {
                for x in 0..112 {
                    let (fx, fy) = (x as f32, y as f32);
                    let p = pic.at(a * fx - b * fy + tx, b * fx + a * fy + ty);
                    for c in 0..3 {
                        data[c * 112 * 112 + y * 112 + x] = p[c];
                    }
                }
            }
        }
        let out = self
            .recognizer
            .run(tvec!(input.into()))
            .map_err(|e| format!("{e:#}"))?;
        let v = out[0].as_slice::<f32>().map_err(|e| e.to_string())?;
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        Ok(v.iter().map(|x| x / len).collect())
    }
}

fn overlap(a: &Face, b: &Face) -> f32 {
    let w = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0.0);
    let h = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0.0);
    let both = w * h;
    both / (a.w * a.h + b.w * b.h - both).max(1e-6)
}

/// Least squares turn + scale + shift taking `from` to `to`: `[a, b, tx, ty]`, with
/// `x' = a·x − b·y + tx`, `y' = b·x + a·y + ty`.
fn similarity(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let mean = |p: &[[f32; 2]; 5], i: usize| p.iter().map(|q| q[i]).sum::<f32>() / 5.0;
    let (fx, fy, gx, gy) = (mean(from, 0), mean(from, 1), mean(to, 0), mean(to, 1));
    let (mut a, mut b, mut n) = (0.0, 0.0, 0.0);
    for (p, q) in from.iter().zip(to) {
        let (px, py, qx, qy) = (p[0] - fx, p[1] - fy, q[0] - gx, q[1] - gy);
        a += px * qx + py * qy;
        b += px * qy - py * qx;
        n += px * px + py * py;
    }
    let (a, b) = (a / n, b / n);
    [a, b, gx - a * fx + b * fy, gy - b * fx - a * fy]
}

/// How alike two faces are (cosine, 1 = the same).
pub fn alike(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The hosts among `faces`, best match first; each host and each face is used once.
pub fn match_hosts<'a>(faces: &[Vector], known: &[(&'a str, &[f32])]) -> Vec<&'a str> {
    let mut pairs: Vec<(f32, usize, &str)> = faces
        .iter()
        .enumerate()
        .flat_map(|(i, f)| known.iter().map(move |(h, v)| (alike(f, v), i, *h)))
        .filter(|p| p.0 >= SAME)
        .collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut used, mut hosts) = (Vec::new(), Vec::new());
    for (_, i, h) in pairs {
        if !used.contains(&i) && !hosts.contains(&h) {
            used.push(i);
            hosts.push(h);
        }
    }
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(w: usize, h: usize, c: u8) -> Picture {
        Picture {
            w,
            h,
            rgb: vec![c; w * h * 3],
        }
    }

    #[test]
    fn black_is_only_the_video_part() {
        // A white page with a black video in the middle, as a failed snapshot looks.
        let mut p = plain(100, 50, 255);
        for y in 0..50 {
            p.rgb[(y * 100 + 25) * 3..(y * 100 + 75) * 3].fill(0);
        }
        assert!(!p.is_black());
        let video = p.crop((0.25, 0.0, 0.5, 1.0));
        assert_eq!((video.w, video.h), (50, 50));
        assert!(video.is_black());
    }

    #[test]
    fn odd_areas_do_not_panic() {
        let p = plain(10, 10, 9);
        for a in [
            (-1.0, -1.0, 5.0, 5.0),
            (0.9, 0.9, 0.0, 0.0),
            (2.0, 2.0, 1.0, 1.0),
        ] {
            let _ = p.crop(a).is_black();
        }
        assert!(p.crop((0.5, 0.5, -0.4, f64::NAN)).rgb.is_empty());
    }

    #[test]
    fn similarity_undoes_a_turn() {
        let from = [
            [0.0, 0.0],
            [10.0, 0.0],
            [5.0, 5.0],
            [0.0, 10.0],
            [10.0, 10.0],
        ];
        // Turned 90°, twice as big, moved by (3, 4).
        let to = from.map(|[x, y]: [f32; 2]| [-2.0 * y + 3.0, 2.0 * x + 4.0]);
        let got = similarity(&from, &to);
        for (g, w) in got.iter().zip([0.0, 2.0, 3.0, 4.0]) {
            assert!((g - w).abs() < 1e-4, "{got:?}");
        }
    }

    #[test]
    fn each_host_and_face_once() {
        let (a, b) = (vec![1.0, 0.0], vec![0.0, 1.0]);
        let known: [(&str, &[f32]); 3] = [("a", &a), ("a", &a), ("b", &b)];
        assert_eq!(match_hosts(&[a.clone(), a.clone()], &known), ["a"]);
        assert_eq!(
            match_hosts(&[vec![0.6, 0.8], a.clone()], &known),
            ["a", "b"]
        );
        assert!(match_hosts(&[vec![-1.0, 0.0]], &known).is_empty());
        // As alike as two different hosts can be: nobody.
        assert!(match_hosts(&[vec![0.45, 0.0]], &known).is_empty());
    }

    /// With the real models, when they are there (`node scripts/fetch-models.mjs`).
    #[test]
    fn models_load_and_see_no_face_in_nothing() {
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../phang-desktop/models"
        ));
        if !dir.join(DETECTOR).is_file() || !dir.join(RECOGNIZER).is_file() {
            eprintln!("skipped: no models");
            return;
        }
        let e = Engine::load(dir).unwrap();
        for (w, h) in [(495, 640), (1, 1), (0, 0), (3000, 200)] {
            assert!(
                e.detect(&plain(w, h, 120), 0.0).unwrap().is_empty(),
                "{w}x{h}"
            );
        }
    }
}
