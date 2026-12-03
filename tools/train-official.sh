#!/bin/sh
# Run after official-source discovery and PDF extraction have finished.
set -eu
cd "$(dirname "$0")/.."
test -f target/apple-official-corpus/manifest.json
target/documentation-env/bin/python tools/recover-official-discovery.py
python3 tests/official_apple_corpus.py
target/documentation-env/bin/python tools/reextract-official-pdfs.py
target/documentation-env/bin/python tools/repair-official-pdf-text.py
python3 tools/apply-reviewed-pdf-text.py
if [ ! -f target/training-official-v1/manifest.json ]; then
    target/training-env/bin/python tools/make-official-data.py
fi
python3 tests/official_training_data.py target/training-official-v1
steps=$(python3 -c 'import json,math; n=json.load(open("target/training-official-v1/manifest.json"))["splits"]["train"]; print(math.ceil(n/4/200)*200)')
python3 tools/train-general.py train --steps "$steps" \
    --run-dir target/official-training-v1 --data target/training-official-v1 \
    --learning-rate 0.000005
python3 tools/train-general.py export --steps "$steps" --run-dir target/official-training-v1
printf 'Official-document candidate: target/official-training-v1/checkpoint-%s/model.gguf\n' "$steps"
python3 tools/evaluate-official.py --model "target/official-training-v1/checkpoint-$steps/model.gguf" \
    --output validation/official-training/candidate-probes.json
# The debug engine has no app Resources directory. Supply the same reference
# library the shipped planner uses to check AppleScript command purpose.
python3 tools/build-reference.py
cargo build --locked --bin osbox
OSBOX_REFERENCE_LIBRARY="$PWD/target/documentation.json.gz" \
    python3 tools/evaluate-general.py --model "target/official-training-v1/checkpoint-$steps/model.gguf" \
    --output validation/official-training/candidate-general
