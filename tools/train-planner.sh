#!/bin/sh
# Developer workflow. Requires an Apple Silicon Mac with Metal and uv/CMake.
# Training dependencies and full-precision weights are never included in the app.
set -eu
cd "$(dirname "$0")/.."
sh tools/prepare-planner.sh
uv venv --allow-existing target/training-env
uv pip install --python target/training-env/bin/python -r training/planner-requirements.txt -e target/llama.cpp/gguf-py
target/training-env/bin/python -c 'from huggingface_hub import snapshot_download; snapshot_download("Qwen/Qwen3-0.6B", revision="c1899de289a04d12100db370d81485cdf75e47ca", local_dir="target/qwen3-base", allow_patterns=["*.json", "*.safetensors", "*.txt", "LICENSE"])'
python3 tools/make-planner-data.py
target/training-env/bin/python -m mlx_lm.lora --model target/qwen3-base --train \
    --data training/planner-data --adapter-path target/planner-adapters --num-layers -1 \
    --batch-size 4 --iters 200 --learning-rate 0.0001 --mask-prompt --max-seq-length 1024 \
    --steps-per-report 10 --steps-per-eval 50 --val-batches 5 --save-every 50 --seed 47
python3 tools/make-planner-data.py --expanded
target/training-env/bin/python -m mlx_lm.lora --model target/qwen3-base --train \
    --data training/planner-data-expanded --adapter-path target/planner-adapters-expanded \
    --resume-adapter-file target/planner-adapters/adapters.safetensors --num-layers -1 \
    --batch-size 4 --iters 600 --learning-rate 0.00005 --mask-prompt --max-seq-length 1024 \
    --steps-per-report 25 --steps-per-eval 100 --val-batches 5 --save-every 100 --seed 48
python3 tools/make-documented-data.py
target/training-env/bin/python -m mlx_lm.lora --model target/qwen3-base --train \
    --data training/planner-data-documented --adapter-path target/planner-adapters-documented \
    --resume-adapter-file target/planner-adapters-expanded/adapters.safetensors --num-layers -1 \
    --batch-size 4 --iters 400 --learning-rate 0.00005 --mask-prompt --max-seq-length 1024 \
    --steps-per-report 25 --steps-per-eval 100 --val-batches 5 --save-every 100 --seed 49
target/training-env/bin/python -m mlx_lm.fuse --model target/qwen3-base \
    --adapter-path target/planner-adapters-documented --save-path target/qwen3-fused
target/training-env/bin/python target/llama.cpp/convert_hf_to_gguf.py target/qwen3-fused \
    --outfile target/planner-f16.gguf --outtype f16
cmake --build target/llama-build --config Release --target llama-quantize -j 6
target/llama-build/bin/llama-quantize target/planner-f16.gguf target/osbox-trained.gguf Q4_K_M
python3 tools/record-planner.py
printf 'Exported target/osbox-trained.gguf. Evaluate it before building a release.\n'
