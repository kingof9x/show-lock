//! Face detector for the walk-away lock: MediaPipe's short-range face
//! detector (BlazeFace, 128x128), run on the processor with tract.
//!
//! It only answers "is there a face?". Pictures are never kept: the caller
//! hands in a frame, gets an answer, and drops the frame.

use tract_onnx::prelude::*;

use crate::presence::Sight;

/// The model, converted from MediaPipe's `blaze_face_short_range.tflite`
/// (Apache 2.0, see `assets/NOTICE.md`). Built into the exe.
const MODEL: &[u8] = include_bytes!("../assets/face_detector.onnx");
/// The model's input is SIZE x SIZE RGB.
pub const SIZE: usize = 128;
/// MediaPipe's default minimum confidence.
const MIN_SCORE: f32 = 0.5;

type Plan = Arc<TypedRunnableModel>;

pub struct FaceDetector {
    plan: Plan,
}

impl FaceDetector {
    pub fn new() -> Result<Self, String> {
        let plan = tract_onnx::onnx()
            .model_for_read(&mut &MODEL[..])
            .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, SIZE, SIZE]).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("Could not load the face detector: {e}"))?;
        Ok(Self { plan })
    }

    /// Look at one RGB frame (`width * height * 3` bytes).
    pub fn check(&self, rgb: &[u8], width: usize, height: usize) -> Sight {
        if width == 0 || height == 0 || rgb.len() < width * height * 3 || looks_covered(rgb) {
            return Sight::CantTell;
        }
        match self.best_score(&letterbox(rgb, width, height)) {
            Ok(s) if s >= MIN_SCORE => Sight::Face,
            Ok(_) => Sight::NoFace,
            Err(_) => Sight::CantTell,
        }
    }

    /// Highest face score (0 to 1) for a SIZE x SIZE RGB picture.
    pub fn best_score(&self, rgb128: &[u8]) -> Result<f32, String> {
        // NCHW, values -1 to 1.
        let mut input = vec![0f32; 3 * SIZE * SIZE];
        for (i, px) in rgb128
            .as_chunks::<3>()
            .0
            .iter()
            .take(SIZE * SIZE)
            .enumerate()
        {
            for (c, v) in px.iter().enumerate() {
                input[c * SIZE * SIZE + i] = *v as f32 / 127.5 - 1.0;
            }
        }
        let tensor = Tensor::from_shape(&[1, 3, SIZE, SIZE], &input).map_err(|e| e.to_string())?;
        let out = self
            .plan
            .run(tvec!(tensor.into()))
            .map_err(|e| e.to_string())?;
        // Outputs: box regressors [1, 896, 16], then scores [1, 896, 1].
        let scores = out
            .get(1)
            .ok_or("model gave no scores")?
            .try_as_plain_ram()
            .and_then(|v| {
                v.to_array_view::<f32>()
                    .map(|a| a.iter().copied().fold(f32::MIN, f32::max))
            })
            .map_err(|e| e.to_string())?;
        Ok(sigmoid(scores.clamp(-100.0, 100.0)))
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Scale a frame down to SIZE x SIZE, keeping its shape and padding with
/// black, as MediaPipe does. Nearest-neighbour averaging over each cell.
pub fn letterbox(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; SIZE * SIZE * 3];
    let scale = width.max(height) as f32 / SIZE as f32;
    let (w, h) = (
        ((width as f32 / scale).round() as usize).clamp(1, SIZE),
        ((height as f32 / scale).round() as usize).clamp(1, SIZE),
    );
    let (ox, oy) = ((SIZE - w) / 2, (SIZE - h) / 2);
    for y in 0..h {
        let y0 = (y as f32 * scale) as usize;
        let y1 = (((y + 1) as f32 * scale) as usize).clamp(y0 + 1, height);
        for x in 0..w {
            let x0 = (x as f32 * scale) as usize;
            let x1 = (((x + 1) as f32 * scale) as usize).clamp(x0 + 1, width);
            let mut sum = [0u32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * width + sx) * 3;
                    for c in 0..3 {
                        sum[c] += rgb[i + c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = ((oy + y) * SIZE + ox + x) * 3;
            for c in 0..3 {
                out[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    out
}

/// A covered lens, a privacy shutter or a dead camera gives a dark or flat
/// picture. That is "can't tell", never "nobody there".
pub fn looks_covered(rgb: &[u8]) -> bool {
    let (mut n, mut sum, mut sq) = (0f64, 0f64, 0f64);
    // Every 7th pixel is plenty.
    for px in rgb.as_chunks::<3>().0.iter().step_by(7) {
        let l = 0.299 * px[0] as f64 + 0.587 * px[1] as f64 + 0.114 * px[2] as f64;
        n += 1.0;
        sum += l;
        sq += l * l;
    }
    if n == 0.0 {
        return true;
    }
    let mean = sum / n;
    let spread = (sq / n - mean * mean).max(0.0).sqrt();
    mean < 20.0 || spread < 8.0
}

#[cfg(test)]
mod tests {
    use super::*;

    // 128x128 RGB: NASA's astronaut portrait and a rocket on the launch pad
    // (both public domain, from scikit-image's sample pictures).
    const FACE: &[u8] = include_bytes!("../tests/pictures/face-128.rgb");
    const ROCKET: &[u8] = include_bytes!("../tests/pictures/rocket-128.rgb");

    #[test]
    fn finds_the_face_and_not_the_rocket() {
        let d = FaceDetector::new().unwrap();
        let face = d.best_score(FACE).unwrap();
        let rocket = d.best_score(ROCKET).unwrap();
        assert!(face > 0.8, "face scored {face}");
        assert!(rocket < 0.2, "rocket scored {rocket}");
        assert_eq!(d.check(FACE, SIZE, SIZE), Sight::Face);
        assert_eq!(d.check(ROCKET, SIZE, SIZE), Sight::NoFace);
    }

    #[test]
    fn finds_the_face_in_a_wide_frame() {
        // The face in the middle of a 4:3 frame twice the size, grey around it.
        let (w, h) = (SIZE * 2 * 4 / 3, SIZE * 2);
        let mut frame = vec![110u8; w * h * 3];
        for y in 0..h {
            for x in 0..SIZE * 2 {
                let src = ((y / 2) * SIZE + x / 2) * 3;
                let dst = (y * w + x + (w - SIZE * 2) / 2) * 3;
                frame[dst..dst + 3].copy_from_slice(&FACE[src..src + 3]);
            }
        }
        let d = FaceDetector::new().unwrap();
        assert_eq!(d.check(&frame, w, h), Sight::Face);
    }

    #[test]
    fn covered_or_broken_frames_are_cant_tell() {
        let d = FaceDetector::new().unwrap();
        let black = vec![0u8; 640 * 480 * 3];
        assert_eq!(d.check(&black, 640, 480), Sight::CantTell);
        let flat = vec![128u8; 640 * 480 * 3];
        assert_eq!(d.check(&flat, 640, 480), Sight::CantTell);
        let short = vec![128u8; 10];
        assert_eq!(d.check(&short, 640, 480), Sight::CantTell);
        assert_eq!(d.check(&[], 0, 0), Sight::CantTell);
        assert!(!looks_covered(FACE));
        assert!(!looks_covered(ROCKET));
    }

    #[test]
    fn letterbox_keeps_shape() {
        // A white 256x128 frame becomes a white band 128x64 in the middle.
        let white = vec![255u8; 256 * 128 * 3];
        let out = letterbox(&white, 256, 128);
        let at = |x: usize, y: usize| out[(y * SIZE + x) * 3];
        assert_eq!(at(64, 10), 0);
        assert_eq!(at(64, 64), 255);
        assert_eq!(at(0, 32), 255);
        assert_eq!(at(127, 95), 255);
        assert_eq!(at(64, 120), 0);
    }
}
