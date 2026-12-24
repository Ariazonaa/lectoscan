//! Which way up a photo is, found by the faces on it: for pages without enough text to tell
//! (see [`crate::orient`]).
//!
//! YuNet, a small face detector (MIT, from OpenCV's model zoo), looks at the picture in all four
//! turns. It was trained on upright faces and is less certain of others, clearly so when they are
//! small: the picture is shrunk to that, and the turn with clearly the most certain faces wins. It
//! only says where faces are, never whose, and nothing of it is kept.

use std::sync::OnceLock;

use image::{RgbImage, imageops};
use rten::{Model, NodeId};
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

/// The model: <https://github.com/opencv/opencv_zoo>, `face_detection_yunet_2023mar.onnx`.
const MODEL: &[u8] = include_bytes!("../assets/face_detection_yunet_2023mar.onnx");
/// The model's input is a square of this side (pixels).
const SIDE: u32 = 640;
/// The picture's longest side when faces are looked for: groups at the larger one; faces that fill
/// the picture are too large for the model there (it knows about 10 to 300 pixels).
const SIZES: [u32; 2] = [640, 240];
/// The faces' height when the turns are compared. The model finds large faces in any turn; small
/// ones it is only sure of when they are upright.
const COMPARED: [f32; 3] = [28.0, 36.0, 46.0];
/// The model's grids: a cell for every so many pixels.
const STRIDES: [usize; 3] = [8, 16, 32];
/// Something is a face from this certainty when faces are looked for…
const SURE: f32 = 0.6;
/// …and from this one when the turns are compared.
const SEEN: f32 = 0.3;
/// How certain the faces of the winning turn must be on average…
const WINNER: f32 = 0.7;
/// …and how much more certain than those of the runner-up.
const MARGIN: f32 = 0.2;
/// Boxes sharing more than this part of their area are the same face.
const SAME: f32 = 0.3;
/// The clockwise turns tried.
const TURNS: [u16; 4] = [0, 90, 180, 270];

/// A face found: its box (left, top, right, bottom) in shares of the model's square.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Face {
    sure: f32,
    at: [f32; 4],
}

/// Clockwise turn (0, 90, 180, 270) that puts the faces on `img` upright; `None` without a clear
/// answer.
pub fn upright(img: &RgbImage) -> Option<u16> {
    let (w, h) = img.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let long = w.max(h) as f32;
    // how many faces, and how large they are
    let (count, height) = SIZES
        .iter()
        .flat_map(|&side| {
            let k = (side as f32 / long).min(1.0);
            let small = scaled(img, k);
            TURNS.map(|turn| (k, faces(&turned(&small, turn), SURE).unwrap_or_default()))
        })
        .max_by(|a, b| total(&a.1).total_cmp(&total(&b.1)))
        .filter(|(_, f)| !f.is_empty())
        .map(|(k, f)| (f.len(), middle_height(&f) / k))?;
    let mut sure = [0.0; 4];
    for want in COMPARED {
        let small = scaled(img, (want / height).min(SIDE as f32 / long));
        for (sum, turn) in sure.iter_mut().zip(TURNS) {
            let mut seen = faces(&turned(&small, turn), SEEN).unwrap_or_default();
            seen.truncate(count);
            *sum += total(&seen) / (count * COMPARED.len()) as f32;
        }
    }
    decide(sure)
}

fn scaled(img: &RgbImage, k: f32) -> RgbImage {
    let px = |v: u32| ((v as f32 * k).round() as u32).clamp(1, SIDE);
    imageops::resize(
        img,
        px(img.width()),
        px(img.height()),
        imageops::FilterType::Triangle,
    )
}

fn turned(img: &RgbImage, turn: u16) -> RgbImage {
    match turn {
        90 => imageops::rotate90(img),
        180 => imageops::rotate180(img),
        270 => imageops::rotate270(img),
        _ => img.clone(),
    }
}

fn total(faces: &[Face]) -> f32 {
    faces.iter().map(|f| f.sure).sum()
}

/// The median height of `faces` in pixels.
fn middle_height(faces: &[Face]) -> f32 {
    let mut all: Vec<f32> = faces
        .iter()
        .map(|f| (f.at[3] - f.at[1]) * SIDE as f32)
        .collect();
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0).max(1.0)
}

/// The turn whose faces are clearly the most certain: `sure` in the order of [`TURNS`].
fn decide(sure: [f32; 4]) -> Option<u16> {
    let best = (0..4).max_by(|&a, &b| sure[a].total_cmp(&sure[b]))?;
    let second = (0..4)
        .filter(|&i| i != best)
        .map(|i| sure[i])
        .fold(0.0, f32::max);
    (sure[best] >= WINNER && sure[best] - second >= MARGIN).then_some(TURNS[best])
}

/// The model with its input and, per stride, the outputs for class, object and box.
struct Net {
    model: Model,
    input: NodeId,
    outputs: Vec<NodeId>,
}

fn net() -> Option<&'static Net> {
    static NET: OnceLock<Option<Net>> = OnceLock::new();
    NET.get_or_init(|| {
        let model = Model::load(MODEL.to_vec()).ok()?;
        let input = *model.input_ids().first()?;
        let mut outputs = Vec::new();
        for s in STRIDES {
            for name in ["cls", "obj", "bbox"] {
                outputs.push(model.node_id(&format!("{name}_{s}")).ok()?);
            }
        }
        Some(Net {
            model,
            input,
            outputs,
        })
    })
    .as_ref()
}

/// The faces on `img` (at most [`SIDE`] pixels each way) from the certainty `least`, the most
/// certain first.
fn faces(img: &RgbImage, least: f32) -> Option<Vec<Face>> {
    let net = net()?;
    let side = SIDE as usize;
    // blue, green, red from 0 to 255; what the picture does not fill stays black
    let mut data = vec![0.0f32; 3 * side * side];
    for (x, y, p) in img.enumerate_pixels() {
        let at = y as usize * side + x as usize;
        for (plane, c) in [2, 1, 0].into_iter().enumerate() {
            data[plane * side * side + at] = f32::from(p.0[c]);
        }
    }
    let input = NdTensor::from_data([1, 3, side, side], data);
    let out = net
        .model
        .run(vec![(net.input, input.view().into())], &net.outputs, None)
        .ok()?;
    let mut values = Vec::with_capacity(out.len());
    for o in out {
        let t: NdTensor<f32, 3> = o.try_into().ok()?;
        values.push(t.to_vec());
    }
    let mut all = Vec::new();
    for (grid, stride) in values.as_chunks::<3>().0.iter().zip(STRIDES) {
        all.extend(read_grid(grid, side / stride, least));
    }
    Some(apart(all))
}

/// The faces in one grid of `cells` x `cells`: certainty per cell, and the box from the cell's
/// corner.
fn read_grid(grid: &[Vec<f32>; 3], cells: usize, least: f32) -> Vec<Face> {
    let [class, object, boxes] = grid;
    let n = cells * cells;
    if class.len() < n || object.len() < n || boxes.len() < 4 * n {
        return Vec::new();
    }
    let share = |v: f32| v / cells as f32;
    (0..n)
        .filter_map(|i| {
            let sure = (class[i].clamp(0.0, 1.0) * object[i].clamp(0.0, 1.0)).sqrt();
            let (col, row) = ((i % cells) as f32, (i / cells) as f32);
            let b = &boxes[4 * i..4 * i + 4];
            let (x, y) = (col + b[0], row + b[1]);
            let (w, h) = (b[2].exp(), b[3].exp());
            (sure >= least).then_some(Face {
                sure,
                at: [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0].map(share),
            })
        })
        .collect()
}

/// Every face once: of boxes on top of each other the most certain one.
fn apart(mut all: Vec<Face>) -> Vec<Face> {
    all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut out: Vec<Face> = Vec::new();
    for f in all {
        if out.iter().all(|o| shared(&o.at, &f.at) < SAME) {
            out.push(f);
        }
    }
    out
}

/// The part of their common area two boxes share.
fn shared(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let area = |r: &[f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let both = area(&[
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    both / (area(a) + area(b) - both).max(f32::EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(sure: f32, x: f32) -> Face {
        Face {
            sure,
            at: [x, 0.1, x + 0.1, 0.2],
        }
    }

    #[test]
    fn the_turn_with_clearly_the_surest_faces_wins() {
        assert_eq!(decide([0.2, 0.0, 0.9, 0.6]), Some(180));
        assert_eq!(decide([0.2, 0.0, 0.9, 0.8]), None, "two alike");
        assert_eq!(decide([0.0, 0.5, 0.0, 0.0]), None, "not certain");
        assert_eq!(decide([0.0; 4]), None);
    }

    #[test]
    fn a_face_found_twice_counts_once() {
        let all = vec![face(0.7, 0.11), face(0.9, 0.1), face(0.8, 0.5)];
        assert_eq!(apart(all), [face(0.9, 0.1), face(0.8, 0.5)]);
    }

    #[test]
    fn a_grid_gives_certainty_and_box() {
        let grid = [
            vec![0.9; 4],
            vec![0.9, 0.1, 0.9, 0.0],
            [0.5, 0.5, 0.0, 0.0].repeat(4),
        ];
        let read = read_grid(&grid, 2, 0.6);
        assert_eq!(read.len(), 2);
        assert!((read[0].sure - 0.9).abs() < 1e-6);
        assert_eq!(read[1].at, [0.0, 0.5, 0.5, 1.0]);
        assert_eq!(middle_height(&read), 320.0);
    }

    #[test]
    fn the_model_runs_and_sees_no_face_on_an_empty_page() {
        let img = RgbImage::from_pixel(800, 600, image::Rgb([230, 225, 220]));
        assert_eq!(faces(&scaled(&img, 0.8), SEEN), Some(Vec::new()));
        assert_eq!(upright(&img), None);
    }

    /// With a photo of an upright face (`LECTOSCAN_TEST_FACE`: its path; none is in the
    /// repository): every turn of it is found.
    #[test]
    fn a_photo_is_turned_upright() {
        let Ok(path) = std::env::var("LECTOSCAN_TEST_FACE") else {
            return;
        };
        let img = image::open(path).unwrap().to_rgb8();
        assert_eq!(upright(&img), Some(0));
        assert_eq!(upright(&imageops::rotate90(&img)), Some(270));
        assert_eq!(upright(&imageops::rotate180(&img)), Some(180));
        assert_eq!(upright(&imageops::rotate270(&img)), Some(90));
    }
}
