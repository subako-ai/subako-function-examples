use std::path::{Path, PathBuf};

use heifer::Options;
use image::codecs::jpeg::JpegEncoder;
use image::{RgbImage, imageops};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use subako_function_sdk::{Answer, ToolError, function, package};

/// The most pixels converted, so that decoding stays within a call's 512 MiB
/// of memory: a 48-megapixel iPhone photo fits.
const MAX_PIXELS: u64 = 50_000_000;
/// The largest image file Subako shows the model.
const MAX_SHOWN_BYTES: usize = 10 * 1024 * 1024;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ConvertInput {
    /// Volume path of the HEIC or HEIF image, such as
    /// `/volume/data/photos/IMG_0180.HEIC`.
    path: String,
    /// Volume path for the JPEG. Missing directories are created and an
    /// existing file is replaced. Defaults to `/volume/tmp/heic/<name>.jpg`.
    #[serde(default)]
    output: Option<String>,
    /// JPEG quality, from 1 to 100. Defaults to 90.
    #[serde(default = "default_quality")]
    #[schemars(range(min = 1, max = 100))]
    quality: u8,
    /// Scale the image down so that neither side is longer than this many
    /// pixels. Left out, the image keeps its size; it is never enlarged.
    #[serde(default)]
    #[schemars(range(min = 1))]
    max_side: Option<u32>,
}

fn default_quality() -> u8 {
    90
}

#[derive(Debug, Serialize, JsonSchema)]
struct Converted {
    /// The JPEG's Volume path.
    path: String,
    width: u32,
    height: u32,
    /// The JPEG's size in bytes.
    bytes: usize,
}

/// Convert a HEIC or HEIF image on the Volume, such as an iPhone photo, to
/// JPEG, and show it. Use it before tools that don't read HEIC. The JPEG is
/// upright and in sRGB, with transparent parts white. It carries no EXIF, so
/// the location and date the photo was taken are left out.
#[function]
fn convert_to_jpeg(input: ConvertInput) -> Result<Answer<Converted>, ToolError> {
    let converted = convert(&input)?;
    let shown = (converted.bytes <= MAX_SHOWN_BYTES).then(|| converted.path.clone());
    let answer = Answer::new(converted);
    Ok(match shown {
        Some(path) => answer.with_image_file(path),
        None => answer,
    })
}

package! {
    name: "heic",
    description: "Converts HEIC and HEIF images, such as iPhone photos, to JPEG.",
    functions: [convert_to_jpeg],
}

fn convert(input: &ConvertInput) -> Result<Converted, ToolError> {
    if !(1..=100).contains(&input.quality) {
        return Err(ToolError::new("quality must be between 1 and 100"));
    }
    if input.max_side == Some(0) {
        return Err(ToolError::new("max_side must be at least 1"));
    }
    let source = absolute(&input.path);
    let output = match &input.output {
        Some(path) => absolute(path),
        None => default_output(&source),
    };
    if output == source {
        return Err(ToolError::new("output must not be the input image"));
    }

    let image = decode(&source)?;
    let image = match input.max_side {
        Some(max) => shrink(image, max),
        None => image,
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, input.quality)
        .encode_image(&image)
        .map_err(|e| ToolError::new(format!("cannot encode the JPEG: {e}")))?;
    write(&output, &jpeg)
        .map_err(|e| ToolError::new(format!("cannot write {}: {e}", output.display())))?;
    Ok(Converted {
        path: output.display().to_string(),
        width: image.width(),
        height: image.height(),
        bytes: jpeg.len(),
    })
}

/// The image's pixels in sRGB, turned upright.
fn decode(path: &Path) -> Result<RgbImage, ToolError> {
    let fail =
        |e: &dyn std::fmt::Display| ToolError::new(format!("cannot read {}: {e}", path.display()));
    let bytes = std::fs::read(path).map_err(|e| fail(&e))?;
    let info = heifer::read_info(&bytes).map_err(|e| fail(&e))?;
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels > MAX_PIXELS {
        return Err(fail(&format!(
            "{}x{} is over the limit of {} megapixels",
            info.width,
            info.height,
            MAX_PIXELS / 1_000_000
        )));
    }
    let options = Options::new()
        .with_max_threads(1)
        .with_max_pixels(MAX_PIXELS)
        .with_fallback_to_coded_color(true);
    let mut image = heifer::decode_srgb_rgba8(&bytes, &options).map_err(|e| fail(&e))?;
    drop(bytes);
    flatten_onto_white(&mut image.data);
    let (width, height) = (image.width, image.height);
    RgbImage::from_raw(width, height, image.into_rgb8())
        .ok_or_else(|| fail(&"the image has missing pixels"))
}

/// Blends RGBA samples onto white, as JPEG has no transparency.
fn flatten_onto_white(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        for sample in &mut pixel[..3] {
            *sample = ((u32::from(*sample) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
    }
}

/// Scales the image down to fit a square of `max` pixels a side.
fn shrink(image: RgbImage, max: u32) -> RgbImage {
    let long = image.width().max(image.height());
    if long <= max {
        return image;
    }
    let scale =
        |side: u32| ((f64::from(side) * f64::from(max) / f64::from(long)).round() as u32).max(1);
    imageops::thumbnail(&image, scale(image.width()), scale(image.height()))
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

/// Relative paths resolve from `/volume/tmp`.
fn absolute(path: &str) -> PathBuf {
    Path::new("/volume/tmp").join(path)
}

/// `/volume/tmp/heic/<name>.jpg` for `<name>.HEIC`.
fn default_output(source: &Path) -> PathBuf {
    let mut name = source.file_stem().unwrap_or_default().to_os_string();
    name.push(".jpg");
    Path::new("/volume/tmp/heic").join(name)
}

#[cfg(test)]
mod tests {
    use heifer::{EncodeOptions, EncodeSpeed, MetadataPatch, TransformAction};

    use super::*;

    /// A directory for a test's files; in wasmtime, the runner in
    /// .cargo/config.toml maps target/ to /volume/tmp.
    fn dir(test: &str) -> PathBuf {
        let base = if cfg!(target_os = "wasi") {
            PathBuf::from("/volume/tmp")
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
        };
        let dir = base.join("test-output").join(test);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn options() -> EncodeOptions {
        EncodeOptions::new()
            .with_quality(95)
            .with_speed(EncodeSpeed::Fastest)
    }

    /// A picture whose left half is `left` and right half is `right`.
    fn halves(width: u32, height: u32, left: [u8; 4], right: [u8; 4]) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| if i % width < width / 2 { left } else { right })
            .collect()
    }

    const RED: [u8; 4] = [220, 30, 30, 255];
    const BLUE: [u8; 4] = [30, 30, 220, 255];

    fn input(path: &Path) -> ConvertInput {
        let output = path.with_extension("jpg").display().to_string();
        ConvertInput {
            path: path.display().to_string(),
            output: Some(output),
            quality: 90,
            max_side: None,
        }
    }

    fn save(test: &str, heic: &[u8]) -> PathBuf {
        let path = dir(test).join("photo.HEIC");
        std::fs::write(&path, heic).unwrap();
        path
    }

    #[track_caller]
    fn assert_near(actual: &image::Rgb<u8>, expected: [u8; 3]) {
        let near = actual
            .0
            .iter()
            .zip(expected)
            .all(|(a, e)| a.abs_diff(e) <= 8);
        assert!(near, "{actual:?} is not close to {expected:?}");
    }

    #[test]
    fn converts_a_photo() {
        let heic =
            heifer::encode_rgba8(320, 200, &halves(320, 200, RED, BLUE), &options()).unwrap();
        let converted = convert(&input(&save("converts", &heic))).unwrap();
        assert_eq!((converted.width, converted.height), (320, 200));
        let bytes = std::fs::read(&converted.path).unwrap();
        assert_eq!(bytes.len(), converted.bytes);
        let jpeg = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_near(jpeg.get_pixel(60, 100), [220, 30, 30]);
        assert_near(jpeg.get_pixel(260, 100), [30, 30, 220]);
    }

    #[test]
    fn turns_a_rotated_photo_upright() {
        let heic =
            heifer::encode_rgba8(320, 200, &halves(320, 200, RED, BLUE), &options()).unwrap();
        // 270 degrees counterclockwise, as an iPhone stores a portrait photo.
        let patch = MetadataPatch::new().with_rotation(TransformAction::Set(3));
        let heic = heifer::remux_metadata(&heic, &patch).unwrap();
        let converted = convert(&input(&save("rotated", &heic))).unwrap();
        assert_eq!((converted.width, converted.height), (200, 320));
        let jpeg = image::open(&converted.path).unwrap().to_rgb8();
        // The left half becomes the top.
        assert_near(jpeg.get_pixel(100, 60), [220, 30, 30]);
        assert_near(jpeg.get_pixel(100, 260), [30, 30, 220]);
    }

    #[test]
    fn converts_display_p3_to_srgb() {
        // sRGB's (200, 100, 50) in Display P3, with P3 primaries (12), the
        // sRGB transfer (13) and the BT.601 matrix (6).
        let p3 = [188, 105, 60, 255];
        let heic = heifer::encode_rgba8(
            64,
            64,
            &halves(64, 64, p3, p3),
            &options().with_nclx(12, 13, 6),
        )
        .unwrap();
        let converted = convert(&input(&save("p3", &heic))).unwrap();
        let jpeg = image::open(&converted.path).unwrap().to_rgb8();
        assert_near(jpeg.get_pixel(32, 32), [200, 100, 50]);
    }

    #[test]
    fn scales_down_but_never_up() {
        let heic =
            heifer::encode_rgba8(320, 200, &halves(320, 200, RED, BLUE), &options()).unwrap();
        let path = save("scaled", &heic);
        let size = |max_side| {
            let converted = convert(&ConvertInput {
                max_side: Some(max_side),
                ..input(&path)
            })
            .unwrap();
            (converted.width, converted.height)
        };
        assert_eq!(size(128), (128, 80));
        assert_eq!(size(1000), (320, 200));
    }

    #[test]
    fn puts_transparent_parts_on_white() {
        let heic =
            heifer::encode_rgba8(64, 64, &halves(64, 64, [0, 0, 0, 0], RED), &options()).unwrap();
        let converted = convert(&input(&save("alpha", &heic))).unwrap();
        let jpeg = image::open(&converted.path).unwrap().to_rgb8();
        assert_near(jpeg.get_pixel(12, 32), [255, 255, 255]);
        assert_near(jpeg.get_pixel(52, 32), [220, 30, 30]);
    }

    #[test]
    fn names_the_output_after_the_input() {
        let path = default_output(Path::new("/volume/data/photos/IMG_0180.HEIC"));
        assert_eq!(path, Path::new("/volume/tmp/heic/IMG_0180.jpg"));
    }

    #[test]
    fn reports_files_it_cannot_convert() {
        let error = |input: &ConvertInput| format!("{:?}", convert(input).unwrap_err());
        let missing = error(&input(&dir("errors").join("missing.HEIC")));
        assert!(missing.contains("cannot read"), "{missing}");
        let other = error(&input(&save(
            "errors",
            b"\x89PNG\r\n\x1a\n not a HEIC file",
        )));
        assert!(other.contains("cannot read"), "{other}");

        let heic =
            heifer::encode_rgba8(320, 200, &halves(320, 200, RED, BLUE), &options()).unwrap();
        let cut = error(&input(&save("cut", &heic[..heic.len() / 2])));
        assert!(cut.contains("cannot read"), "{cut}");
        let path = save("same", &heic);
        let same = error(&ConvertInput {
            output: Some(path.display().to_string()),
            ..input(&path)
        });
        assert!(same.contains("must not be the input"), "{same}");
        let quality = error(&ConvertInput {
            quality: 0,
            ..input(&path)
        });
        assert!(quality.contains("quality"), "{quality}");
    }
}
