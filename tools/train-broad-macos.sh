#!/bin/sh
# Developer-only workflow. Never replaces the released model automatically.
set -eu
cd "$(dirname "$0")/.."
python3 tools/collect-macos-corpus.py --web
target/training-env/bin/python tools/make-broad-data.py
target/training-env/bin/python tools/make-broad-actions.py
target/training-env/bin/python tools/make-broad-contrast.py
target/training-env/bin/python tools/make-broad-context.py
target/training-env/bin/python tools/make-broad-arguments.py
target/training-env/bin/python tools/make-broad-search.py
target/training-env/bin/python tools/make-broad-literals.py
target/training-env/bin/python tools/train-broad.py docs
target/training-env/bin/python tools/train-broad.py align
target/training-env/bin/python tools/train-broad.py contrast
target/training-env/bin/python tools/train-broad.py context
target/training-env/bin/python tools/train-broad.py arguments
target/training-env/bin/python tools/train-broad.py search
target/training-env/bin/python tools/train-broad.py literals
target/training-env/bin/python tools/train-broad.py export --adapter-stage literals --checkpoint 500
python3 tools/record-broad-model.py
printf 'Candidate: target/osbox-broad.gguf. Run task evaluations before promotion.\n'
