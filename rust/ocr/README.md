# ocr

A Subako function package that reads the text in images (OCR): scans, photos of documents and signs, screenshots, receipts. It reads Japanese, Chinese and English, vertical Japanese included, with [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)'s PP-OCRv5 mobile models. They run in [RTen](https://github.com/robertknight/rten), a machine learning runtime written in Rust that loads ONNX models, so the module needs nothing but WASI.

## Function

### `read_text`

| Input | |
| --- | --- |
| `path` | Volume path of the image: PNG, JPEG, WebP, GIF, BMP or TIFF |
| `min_confidence` | Optional. Lines read with a lower confidence, from 0 to 1, are left out; 0.5 by default |

```json
{ "path": "/volume/data/photos/sign.jpg" }
```

returns

```json
{
  "text": "営業時間10:00-19:00\nOpen daily",
  "image": { "width": 1000, "height": 560 },
  "lines": [
    { "text": "営業時間10:00-19:00", "confidence": 0.998, "corners": [[157, 118], [586, 170], [578, 232], [149, 180]] },
    { "text": "Open daily", "confidence": 0.983, "corners": [[147, 201], [378, 227], [370, 293], [139, 267]] }
  ]
}
```

That image is `tests/images/sign.jpg`, a sign tilted 7° and stored on its side, as a phone saves a photo with an EXIF orientation.

- `text` is all the text, a line per row of the image. Lines side by side in one row are joined with a space.
- `lines` lists each line in reading order: top to bottom, left to right, and right to left for columns of vertical text.
- `corners` gives each line's box in image pixels, clockwise from its top left. The box is tilted when the text is.
- `image` gives the image's size once it is turned upright.

## What it reads

The recognizer covers simplified and traditional Chinese, Japanese (kana and kanji) and English, 18,383 characters in all. It reads printed text best. Handwriting, stylized display fonts and very small text come out less well, and a line with low confidence may be wrong. The mobile models make mistakes the larger server models wouldn't. On a dense A4 page they read 一 (one) as ー (the long-vowel mark) and dropped a letter from "WebAssembly". Spaces between Japanese and Latin text are often dropped.

Tilted lines are straightened before they are read. A line much taller than wide counts as a column of vertical text and is turned to read along. Upside-down images aren't turned.

Images larger than 2048 pixels on their long side are scaled down for detection. Lines are still read from the full-size image. A dense A4 page scanned at 300 dpi (2480 × 3508, 47 lines of Japanese) takes about 17 seconds and under 512 MB of memory. A screenshot or a photo of a sign takes under a second. Times are from an M-series Mac in wasmtime.

## How it works

`src/ocr.rs` follows PaddleOCR's pipeline in two steps:

1. **Detection.** The detector (`det.onnx`, 4.8 MB) gives each pixel a probability of being text. Connected regions above 0.3 become lines. Each gets the smallest rotated rectangle around it, grown by PaddleOCR's unclip ratio, because the detector marks a shrunk core of each line.
2. **Recognition.** Each line is cut out straightened, scaled to 48 pixels high, and read by the recognizer (`rec.onnx`, 16.6 MB) in batches of 8. CTC decoding then turns the recognizer's output into text through `dict.txt`, the character list.

`src/main.rs` opens the image, applies its EXIF orientation, runs the pipeline, and joins the lines into text.

The module is built with WebAssembly SIMD (`.cargo/config.toml`), which Subako supports. It reads the A4 page above in 17 seconds instead of 39.

## Build

```sh
./fetch-assets.sh                              # once; package.sh also runs it
cargo test                                     # the tests, on this machine
cargo test --target wasm32-wasip1              # the same tests in wasmtime
./package.sh                                   # dist/ocr-function.tar.gz
subako function create dist/ocr-function.tar.gz
```

`fetch-assets.sh` downloads the models into `assets/` and checks their hashes:

- the PP-OCRv5 mobile detection and recognition models, as [RapidOCR](https://github.com/RapidAI/RapidOCR) converted them to ONNX (v3.10.0, from ModelScope)
- `ppocrv5_dict.txt` from PaddleOCR v3.0.0

The bundle is about 20 MB. The test images in `tests/images` were drawn with Inter and Noto Sans JP / Noto Serif JP.

To try the module directly:

```sh
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"read_text","arguments":{"path":"/tests/images/japanese.png"}}}' |
    wasmtime run --argv0 ocr --dir assets::/package --dir tests::/tests \
    target/wasm32-wasip1/release/ocr-function.wasm
```

The PaddleOCR models and the dictionary are under the Apache License 2.0. RTen is under the MIT or Apache 2.0 license.
