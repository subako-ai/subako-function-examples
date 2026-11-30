#!/usr/bin/env bash
# Downloads the models the package ships in assets/ but the repository doesn't
# keep, and Subako mounts at /package: PaddleOCR's PP-OCRv5 mobile models, as
# RapidOCR converted them to ONNX, and the recognizer's character list.
set -euo pipefail
cd "$(dirname "$0")"

rapidocr="https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5"
paddleocr="https://raw.githubusercontent.com/PaddlePaddle/PaddleOCR/v3.0.0/ppocr/utils/dict"
files=(
    "$rapidocr/det/ch_PP-OCRv5_det_mobile.onnx det.onnx 4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae"
    "$rapidocr/rec/ch_PP-OCRv5_rec_mobile.onnx rec.onnx 5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5"
    "$paddleocr/ppocrv5_dict.txt dict.txt d1979e9f794c464c0d2e0b70a7fe14dd978e9dc644c0e71f14158cdf8342af1b"
)
mkdir -p assets
for entry in "${files[@]}"; do
    read -r url file sha256 <<<"$entry"
    [ -f "assets/$file" ] && continue
    curl -fsSL -o "assets/$file.partial" "$url"
    echo "$sha256  assets/$file.partial" | shasum -a 256 -c --quiet
    mv "assets/$file.partial" "assets/$file"
    echo "fetched $file"
done
