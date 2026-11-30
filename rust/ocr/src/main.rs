use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use subako_function_sdk::{ToolError, function, package};

mod ocr;

/// The widest or tallest image read, in pixels.
const MAX_SIDE: u32 = 16_384;
/// The most memory decoding an image may take.
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OcrInput {
    /// Volume path of the image: PNG, JPEG, WebP, GIF, BMP or TIFF, such as
    /// `/volume/data/scans/receipt.jpg`.
    path: String,
    /// Lines read with a lower confidence, from 0 to 1, are left out.
    /// Defaults to 0.5.
    #[serde(default = "default_min_confidence")]
    min_confidence: f32,
}

fn default_min_confidence() -> f32 {
    0.5
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Recognized {
    /// All the text, a line per row of the image, top to bottom; lines side
    /// by side are joined with a space.
    text: String,
    /// The image's size in pixels, after its EXIF orientation is applied.
    image: Size,
    /// Each line of text found, in reading order.
    lines: Vec<Line>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Size {
    width: u32,
    height: u32,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Line {
    text: String,
    /// How sure the recognizer is, from 0 to 1.
    confidence: f64,
    /// The line's corners in image pixels, `[x, y]` clockwise from its top
    /// left; tilted for tilted text.
    corners: [[u32; 2]; 4],
}

/// Read the text in an image on the Volume (OCR): scans, photos of documents
/// or signs, screenshots, receipts. Reads Japanese, Chinese (simplified and
/// traditional) and English, including vertical Japanese text and slightly
/// tilted lines, with PaddleOCR's PP-OCRv5 mobile models. Returns the text
/// and each line with its position and confidence. Handwriting and
/// stylized fonts are read less well; lines with low confidence may be wrong.
#[function]
fn read_text(input: OcrInput) -> Result<Recognized, ToolError> {
    read(input, Path::new("/package"))
}

package! {
    name: "ocr",
    description: "Reads the text in images (OCR), in Japanese, Chinese and English, with PaddleOCR's models.",
    functions: [read_text],
}

fn read(input: OcrInput, models: &Path) -> Result<Recognized, ToolError> {
    if !(0.0..=1.0).contains(&input.min_confidence) {
        return Err(ToolError::new("min_confidence must be between 0 and 1"));
    }
    let image = load(&absolute(&input.path))?.to_rgb8();
    let engine = ocr::Engine::load(models).map_err(ToolError::new)?;
    let mut found = engine.read(&image).map_err(ToolError::new)?;
    found.retain(|line| line.confidence >= input.min_confidence);
    let lines = found
        .iter()
        .map(|line| Line {
            text: line.text.clone(),
            confidence: (f64::from(line.confidence) * 1000.0).round() / 1000.0,
            corners: line.region.corners.map(|(x, y)| [x.round() as u32, y.round() as u32]),
        })
        .collect();
    Ok(Recognized {
        text: join_rows(&found),
        image: Size { width: image.width(), height: image.height() },
        lines,
    })
}

/// Opens an image, turned upright as its EXIF orientation says, as phone
/// photos need.
fn load(path: &Path) -> Result<DynamicImage, ToolError> {
    let fail = |e: &dyn std::fmt::Display| ToolError::new(format!("cannot read {}: {e}", path.display()));
    let mut reader = ImageReader::open(path).map_err(|e| fail(&e))?.with_guessed_format().map_err(|e| fail(&e))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| fail(&e))?;
    let orientation = decoder.orientation().map_err(|e| fail(&e))?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| fail(&e))?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// The lines as text, a line per row and a space between lines in a row.
fn join_rows(lines: &[ocr::Line]) -> String {
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            text.push(if line.row == lines[i - 1].row { ' ' } else { '\n' });
        }
        text.push_str(&line.text);
    }
    text
}

/// Relative paths resolve from `/volume/tmp`.
fn absolute(path: &str) -> PathBuf {
    Path::new("/volume/tmp").join(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository's directories; in wasmtime, mounted where the runner
    /// in .cargo/config.toml puts them.
    fn dir(native: &str, wasm: &str) -> PathBuf {
        if cfg!(target_os = "wasi") {
            PathBuf::from(wasm)
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join(native)
        }
    }

    fn read_image(name: &str) -> Recognized {
        let path = dir("tests/images", "/tests/images").join(name);
        let input = OcrInput { path: path.display().to_string(), min_confidence: 0.5 };
        let result = read(input, &dir("assets", "/package")).unwrap();
        eprintln!("{name}: {:#?}", result);
        result
    }

    #[test]
    fn reads_english() {
        let result = read_image("english.png");
        assert_eq!(result.text, "Invoice 2026-0142\nTotal due: $1,280.50\nPay by October 31, 2026.");
        assert_eq!((result.image.width, result.image.height), (900, 260));
        let first = &result.lines[0];
        assert!(first.confidence > 0.9);
        // The line starts near (40, 30) and ends before the image's middle.
        let [tl, tr, ..] = first.corners;
        assert!(tl[0] < 45 && tl[1] < 45 && tr[0] < 450, "{:?}", first.corners);
    }

    #[test]
    fn reads_japanese() {
        let result = read_image("japanese.png");
        assert_eq!(result.text, "請求書のお知らせ\nお支払い期限は十月三十一日です。\n合計金額 12,800円");
    }

    #[test]
    fn reads_vertical_japanese_right_to_left() {
        let result = read_image("vertical.png");
        assert_eq!(result.text, "吾輩は猫である 名前はまだ無い");
    }

    #[test]
    fn reads_a_tilted_photo_stored_sideways() {
        let result = read_image("sign.jpg");
        // EXIF orientation 6 turns the stored 560x1000 image upright.
        assert_eq!((result.image.width, result.image.height), (1000, 560));
        assert_eq!(result.text, "営業時間10:00-19:00\nOpen daily");
    }

    #[test]
    fn reports_a_missing_image() {
        let input = OcrInput { path: "/volume/tmp/missing.png".into(), min_confidence: 0.5 };
        let error = read(input, &dir("assets", "/package")).unwrap_err();
        assert!(format!("{error:?}").contains("cannot read /volume/tmp/missing.png"), "{error:?}");
    }
}
