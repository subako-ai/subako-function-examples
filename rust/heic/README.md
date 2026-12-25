# heic

A Subako function package that converts HEIC and HEIF images to JPEG. iPhones save photos as HEIC, which many tools and models don't read. It decodes them with [heifer](https://github.com/HarpeLm/Heifer), a HEIF and HEVC decoder in safe Rust, so the module needs nothing but WASI.

## Function

### `convert_to_jpeg`

| Input | |
| --- | --- |
| `path` | Volume path of the HEIC or HEIF image |
| `output` | Optional. Volume path for the JPEG; `/volume/tmp/heic/<name>.jpg` by default. Missing directories are created and an existing file is replaced |
| `quality` | Optional. JPEG quality, from 1 to 100; 90 by default |
| `max_side` | Optional. Scales the image down so that neither side is longer than this many pixels. It is never enlarged |

```json
{ "path": "/volume/data/photos/IMG_0180.HEIC", "max_side": 2000 }
```

returns

```json
{ "path": "/volume/tmp/heic/IMG_0180.jpg", "width": 1500, "height": 2000, "bytes": 780853 }
```

and shows the model the JPEG, unless it is over 10 MB, the largest image Subako shows.

## The JPEG

- It is upright: the rotation and mirroring a phone stores beside the pixels are applied.
- Its colors are sRGB, converted from the image's own color space, such as an iPhone's Display P3. An HDR photo comes out in its standard range.
- Transparent parts are white.
- It carries no EXIF, so the location and date the photo was taken are left out.

An image over 50 megapixels is refused, which keeps decoding within the 512 MB of memory a call has. Only the main image of a file is converted: not the video of a Live Photo, nor the other frames of a burst. AVIF is not read.

A 24-megapixel iPhone photo takes about 1.4 seconds and a 48-megapixel image about 3 seconds, on a cloud machine.

## Build

```sh
cargo test                                     # the tests, on this machine
cargo test --target wasm32-wasip1              # the same tests in wasmtime
./package.sh                                   # dist/heic-function.tar.gz
subako function create dist/heic-function.tar.gz
```

The bundle is about 0.5 MB. The tests encode the HEIC files they convert.

To try the module on a photo, with the [Subako CLI](https://github.com/subako-ai/subako-cli) and a directory standing in for the Volume:

```sh
mkdir -p volume/tmp && cp IMG_0180.HEIC volume/tmp/
subako function run dist/heic-function.tar.gz convert_to_jpeg '{"path":"/volume/tmp/IMG_0180.HEIC"}' --volume volume
```

HEIC images are compressed with HEVC, which is covered by patents. Check whether you need a license before you distribute a product that decodes them.
