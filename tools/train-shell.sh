#!/bin/sh
# A reproducible full-epoch candidate. Leaves the released app/model untouched.
set -eu
cd "$(dirname "$0")/.."
test -x target/training-env/bin/python
test -f target/training-general-v4/manifest.json
if [ ! -f target/tldr-macos/manifest.json ]; then
    python3 tools/collect-shell-examples.py
fi
if [ ! -f target/training-shell-v2/manifest.json ]; then
    target/training-env/bin/python tools/make-shell-data.py
fi
python3 tests/shell_training.py target/training-shell-v2
steps=$(python3 -c 'import json,math; n=json.load(open("target/training-shell-v2/manifest.json"))["splits"]["train"]; print(math.ceil(n/4/200)*200)')
python3 tools/train-general.py train --steps "$steps" \
    --run-dir target/shell-training-v1 --data target/training-shell-v2 \
    --learning-rate 0.00005
python3 tools/train-general.py export --steps "$steps" --run-dir target/shell-training-v1
printf 'Candidate: target/shell-training-v1/checkpoint-%s/model.gguf\n' "$steps"
printf 'Evaluate before promotion; the released model has not changed.\n'
