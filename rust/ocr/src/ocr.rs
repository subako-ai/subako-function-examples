//! PaddleOCR's two-step pipeline: a detector marks where text is, and a
//! recognizer reads each line it found. The pre- and post-processing follow
//! PaddleOCR's own (`DBPostProcess`, `CTCLabelDecode`), in plain Rust.

use std::path::Path;

use image::RgbImage;
use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

/// The detector's probability above which a pixel is text.
const PIXEL_THRESHOLD: f32 = 0.3;
/// The mean probability a region needs to be kept.
const BOX_THRESHOLD: f32 = 0.6;
/// How far a region grows around its text, as PaddleOCR's `unclip_ratio`:
/// the detector marks a shrunk core of each line.
const UNCLIP_RATIO: f32 = 1.5;
/// The longest side of the image the detector sees, in pixels; larger images
/// are scaled down, which bounds the time a page takes.
const MAX_DETECT_SIDE: u32 = 2048;
/// Smaller images are scaled up to this shorter side, as in PaddleOCR.
const MIN_DETECT_SIDE: u32 = 64;
/// The recognizer's input height, and the narrowest batch it reads.
const LINE_HEIGHT: u32 = 48;
const MIN_LINE_WIDTH: u32 = 320;
/// Lines read in one pass of the recognizer.
const BATCH: usize = 8;

pub struct Engine {
    detector: Model,
    recognizer: Model,
    /// The recognizer's classes after the CTC blank: the dictionary, then a
    /// space.
    chars: Vec<String>,
}

/// A line of text the detector found, as a rotated rectangle in image
/// pixels: its corners clockwise from the top left.
#[derive(Debug, Clone)]
pub struct Region {
    pub corners: [(f32, f32); 4],
    /// Much taller than wide: a column of vertical text, such as Japanese.
    pub vertical: bool,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub confidence: f32,
    pub region: Region,
    /// The row of the page the line is in, counted from the top; lines side
    /// by side share one.
    pub row: usize,
}

impl Engine {
    /// Loads `det.onnx`, `rec.onnx` and `dict.txt` from `dir`.
    pub fn load(dir: &Path) -> Result<Engine, String> {
        let model = |name: &str| {
            Model::load_file(dir.join(name)).map_err(|e| format!("cannot load {name}: {e}"))
        };
        let dict = std::fs::read_to_string(dir.join("dict.txt"))
            .map_err(|e| format!("cannot read dict.txt: {e}"))?;
        let mut chars: Vec<String> = dict.lines().map(str::to_owned).collect();
        chars.push(" ".to_owned());
        Ok(Engine { detector: model("det.onnx")?, recognizer: model("rec.onnx")?, chars })
    }

    /// Finds the lines of text in `image` and reads them, in reading order.
    pub fn read(&self, image: &RgbImage) -> Result<Vec<Line>, String> {
        let regions = self.detect(image)?;
        let crops: Vec<RgbImage> = regions.iter().map(|r| crop(image, r)).collect();
        let texts = self.recognize(&crops)?;
        let mut lines: Vec<Line> = regions
            .into_iter()
            .zip(texts)
            .filter(|(_, (text, _))| !text.trim().is_empty())
            .map(|(region, (text, confidence))| Line { text, confidence, region, row: 0 })
            .collect();
        sort_reading_order(&mut lines);
        Ok(lines)
    }

    fn detect(&self, image: &RgbImage) -> Result<Vec<Region>, String> {
        let (width, height) = image.dimensions();
        let (long, short) = (width.max(height) as f32, width.min(height) as f32);
        let scale = (MIN_DETECT_SIDE as f32 / short).max(1.0).min(MAX_DETECT_SIDE as f32 / long);
        // The detector halves the image five times.
        let round = |side: u32| ((side as f32 * scale / 32.0).round() as u32).max(1) * 32;
        let (w, h) = (round(width), round(height));
        let resized = image::imageops::resize(image, w, h, image::imageops::FilterType::Triangle);

        // PaddleOCR reads images as BGR and normalizes them with ImageNet's
        // mean and deviation, in that channel order.
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        let plane = (w * h) as usize;
        let mut input = vec![0.0f32; 3 * plane];
        for (i, pixel) in resized.pixels().enumerate() {
            let [r, g, b] = pixel.0;
            for (c, value) in [b, g, r].into_iter().enumerate() {
                input[c * plane + i] = (value as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
        let input = NdTensor::from_data([1, 3, h as usize, w as usize], input);
        let output: NdTensor<f32, 4> = self
            .detector
            .run_one(input.into(), None)
            .map_err(|e| format!("text detection failed: {e}"))?
            .try_into()
            .map_err(|e| format!("text detection gave an unexpected output: {e:?}"))?;
        let probs = output.slice((0, 0)).to_vec();

        let (sx, sy) = (width as f32 / w as f32, height as f32 / h as f32);
        let mut regions = Vec::new();
        for component in components(&probs, w as usize, h as usize) {
            let score = component.iter().map(|&i| probs[i]).sum::<f32>() / component.len() as f32;
            if score < BOX_THRESHOLD {
                continue;
            }
            let Some(rect) = min_area_rect(&component, w as usize) else { continue };
            if rect.width.min(rect.height) < 3.0 {
                continue;
            }
            // PaddleOCR grows the polygon by area * ratio / perimeter.
            let grow = rect.width * rect.height * UNCLIP_RATIO / (2.0 * (rect.width + rect.height));
            let rect = Rect { width: rect.width + 2.0 * grow, height: rect.height + 2.0 * grow, ..rect };
            if rect.width.min(rect.height) < 5.0 {
                continue;
            }
            let corners = rect.corners().map(|(x, y)| {
                ((x * sx).clamp(0.0, width as f32), (y * sy).clamp(0.0, height as f32))
            });
            let vertical = rect.height * sy >= 1.5 * rect.width * sx;
            regions.push(Region { corners, vertical });
        }
        Ok(regions)
    }

    /// Reads each crop, a line of text, as `(text, confidence)`.
    fn recognize(&self, crops: &[RgbImage]) -> Result<Vec<(String, f32)>, String> {
        let mut results = vec![(String::new(), 0.0); crops.len()];
        // Lines of similar shape go in one batch, so little is padding.
        let ratio = |i: usize| crops[i].width() as f32 / crops[i].height() as f32;
        let mut order: Vec<usize> = (0..crops.len()).collect();
        order.sort_by(|&a, &b| ratio(a).total_cmp(&ratio(b)));

        for batch in order.chunks(BATCH) {
            let widths: Vec<u32> = batch
                .iter()
                .map(|&i| ((LINE_HEIGHT as f32 * ratio(i)).ceil() as u32).max(1))
                .collect();
            let width = *widths.iter().max().unwrap();
            let width = width.max(MIN_LINE_WIDTH) as usize;
            let height = LINE_HEIGHT as usize;
            let plane = width * height;
            // Normalized to -1..1, BGR; the padding on the right is 0.
            let mut input = vec![0.0f32; batch.len() * 3 * plane];
            for (n, (&i, &w)) in batch.iter().zip(&widths).enumerate() {
                let line = image::imageops::resize(
                    &crops[i],
                    w,
                    LINE_HEIGHT,
                    image::imageops::FilterType::Triangle,
                );
                for (x, y, pixel) in line.enumerate_pixels() {
                    let [r, g, b] = pixel.0;
                    for (c, value) in [b, g, r].into_iter().enumerate() {
                        input[(n * 3 + c) * plane + y as usize * width + x as usize] =
                            value as f32 / 127.5 - 1.0;
                    }
                }
            }
            let input = NdTensor::from_data([batch.len(), 3, height, width], input);
            let output: NdTensor<f32, 3> = self
                .recognizer
                .run_one(input.into(), None)
                .map_err(|e| format!("text recognition failed: {e}"))?
                .try_into()
                .map_err(|e| format!("text recognition gave an unexpected output: {e:?}"))?;
            for (n, &i) in batch.iter().enumerate() {
                results[i] = self.decode(output.slice(n));
            }
        }
        Ok(results)
    }

    /// CTC greedy decoding: the likeliest class at each step, with repeats
    /// merged and blanks dropped. The confidence is the mean probability of
    /// the characters kept.
    fn decode(&self, steps: rten_tensor::NdTensorView<f32, 2>) -> (String, f32) {
        let mut text = String::new();
        let mut probs = Vec::new();
        let mut previous = 0;
        for step in steps.axis_iter(0) {
            let (class, prob) = step
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |best, (c, &p)| if p > best.1 { (c, p) } else { best });
            if class != 0
                && class != previous
                && let Some(c) = self.chars.get(class - 1)
            {
                text.push_str(c);
                probs.push(prob);
            }
            previous = class;
        }
        let confidence = if probs.is_empty() { 0.0 } else { probs.iter().sum::<f32>() / probs.len() as f32 };
        (text, confidence)
    }
}

/// The 8-connected regions of text pixels in the probability map, each as
/// its pixels' indices.
fn components(probs: &[f32], w: usize, h: usize) -> Vec<Vec<usize>> {
    let mut seen: Vec<bool> = probs.iter().map(|&p| p <= PIXEL_THRESHOLD).collect();
    let mut found = Vec::new();
    let mut stack = Vec::new();
    for start in 0..probs.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut pixels = Vec::new();
        while let Some(i) = stack.pop() {
            pixels.push(i);
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        found.push(pixels);
    }
    found
}

/// A rotated rectangle: its center, its sides, and the direction of its
/// `width` side as a unit vector.
#[derive(Debug, Clone, Copy)]
struct Rect {
    cx: f32,
    cy: f32,
    width: f32,
    height: f32,
    ux: f32,
    uy: f32,
}

impl Rect {
    /// Top left, top right, bottom right, bottom left.
    fn corners(&self) -> [(f32, f32); 4] {
        let (hw, hh) = (self.width / 2.0, self.height / 2.0);
        // `v` points down the page from `u`.
        let (vx, vy) = (-self.uy, self.ux);
        let at = |a: f32, b: f32| (self.cx + a * self.ux + b * vx, self.cy + a * self.uy + b * vy);
        [at(-hw, -hh), at(hw, -hh), at(hw, hh), at(-hw, hh)]
    }
}

/// The smallest rectangle around a region's pixels, as OpenCV's
/// `minAreaRect`, with its `width` side the one closer to horizontal.
fn min_area_rect(pixels: &[usize], w: usize) -> Option<Rect> {
    // The hull of the pixels' squares is the hull of each row's ends.
    let mut ends: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
    for &i in pixels {
        let (x, y) = (i % w, i / w);
        let e = ends.entry(y).or_insert((x, x));
        e.0 = e.0.min(x);
        e.1 = e.1.max(x);
    }
    let mut points = Vec::new();
    for (&y, &(x0, x1)) in &ends {
        let (y, x0, x1) = (y as f32, x0 as f32, x1 as f32 + 1.0);
        points.extend([(x0, y), (x0, y + 1.0), (x1, y), (x1, y + 1.0)]);
    }
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return None;
    }

    let mut best: Option<(f32, Rect)> = None;
    for k in 0..hull.len() {
        let (a, b) = (hull[k], hull[(k + 1) % hull.len()]);
        let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if length == 0.0 {
            continue;
        }
        let (ux, uy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for &(x, y) in &hull {
            let u = x * ux + y * uy;
            let v = -x * uy + y * ux;
            (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
        }
        let area = (u1 - u0) * (v1 - v0);
        if best.is_none_or(|(a, _)| area < a) {
            let (cu, cv) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            let rect = Rect {
                cx: cu * ux - cv * uy,
                cy: cu * uy + cv * ux,
                width: u1 - u0,
                height: v1 - v0,
                ux,
                uy,
            };
            best = Some((area, rect));
        }
    }
    let mut rect = best?.1;
    // Turn the rectangle a quarter at a time until `u` points right.
    for _ in 0..4 {
        if rect.ux >= rect.uy.abs() {
            break;
        }
        rect = Rect { ux: rect.uy, uy: -rect.ux, width: rect.height, height: rect.width, ..rect };
    }
    Some(rect)
}

/// Andrew's monotone chain, counterclockwise.
fn convex_hull(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let cross = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut hull: Vec<(f32, f32)> = Vec::new();
    for pass in [points.clone(), points.into_iter().rev().collect()] {
        let start = hull.len();
        for p in pass {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// The region straightened into an upright image, as PaddleOCR's
/// `get_rotate_crop_image`. A vertical region is turned to read left to
/// right.
fn crop(image: &RgbImage, region: &Region) -> RgbImage {
    let [tl, tr, _, bl] = region.corners;
    let distance = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let width = distance(tl, tr).round().max(1.0) as u32;
    let height = distance(tl, bl).round().max(1.0) as u32;
    let (ux, uy) = ((tr.0 - tl.0) / width as f32, (tr.1 - tl.1) / width as f32);
    let (vx, vy) = ((bl.0 - tl.0) / height as f32, (bl.1 - tl.1) / height as f32);
    let out = RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        sample(image, tl.0 + x * ux + y * vx - 0.5, tl.1 + x * uy + y * vy - 0.5)
    });
    if region.vertical {
        // Counterclockwise, so the column's top comes first.
        image::imageops::rotate270(&out)
    } else {
        out
    }
}

/// Bilinear sampling, with the edge pixels repeated outside the image.
fn sample(image: &RgbImage, x: f32, y: f32) -> image::Rgb<u8> {
    let (w, h) = (image.width() as i64, image.height() as i64);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |dx: i64, dy: i64| {
        let px = (x0 as i64 + dx).clamp(0, w - 1) as u32;
        let py = (y0 as i64 + dy).clamp(0, h - 1) as u32;
        image.get_pixel(px, py).0
    };
    let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    image::Rgb(std::array::from_fn(|i| {
        let top = a[i] as f32 * (1.0 - fx) + b[i] as f32 * fx;
        let bottom = c[i] as f32 * (1.0 - fx) + d[i] as f32 * fx;
        (top * (1.0 - fy) + bottom * fy).round() as u8
    }))
}

/// Top to bottom, and left to right within a row: a line whose middle falls
/// within the first line of the row joins it. A row of vertical columns
/// reads right to left.
fn sort_reading_order(lines: &mut Vec<Line>) {
    let bounds = |l: &Line| {
        let ys = l.region.corners.map(|c| c.1);
        let xs = l.region.corners.map(|c| c.0);
        (
            xs.iter().copied().fold(f32::MAX, f32::min),
            ys.iter().copied().fold(f32::MAX, f32::min),
            ys.iter().copied().fold(f32::MIN, f32::max),
        )
    };
    lines.sort_by(|a, b| bounds(a).1.total_cmp(&bounds(b).1));
    let mut sorted: Vec<Line> = Vec::with_capacity(lines.len());
    let (mut row_start, mut rows) = (0, 0);
    let mut row = f32::MIN..=f32::MIN;
    for line in lines.drain(..) {
        let (_, top, bottom) = bounds(&line);
        if !row.contains(&((top + bottom) / 2.0)) {
            (row_start, rows) = (sorted.len(), rows + 1);
            row = top..=bottom;
        }
        sorted.push(Line { row: rows - 1, ..line });
        let row = &mut sorted[row_start..];
        if row.iter().all(|l| l.region.vertical) {
            row.sort_by(|a, b| bounds(b).0.total_cmp(&bounds(a).0));
        } else {
            row.sort_by(|a, b| bounds(a).0.total_cmp(&bounds(b).0));
        }
    }
    *lines = sorted;
}
