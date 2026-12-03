#!/bin/sh
# Build-time downloads only. The packaged app performs no model downloads.
set -eu
cd "$(dirname "$0")/.."
runtime_revision=b80ec40d090c71399d9eb42eed17f4575ddef97c
model_sha=9acfc1e001311f34b4252001b626f2e466d592a42065f66571bff3790d4e1b14
mkdir -p target
if [ ! -d target/llama.cpp/.git ]; then
    git init target/llama.cpp
    git -C target/llama.cpp fetch --depth 1 https://github.com/ggml-org/llama.cpp.git "$runtime_revision"
    git -C target/llama.cpp checkout --detach FETCH_HEAD
fi
if [ "$(git -C target/llama.cpp rev-parse HEAD)" != "$runtime_revision" ]; then
    printf 'Unexpected inference source revision; expected %s\n' "$runtime_revision" >&2
    exit 1
fi
if [ ! -f target/osbox-planner.gguf ]; then
    curl --fail --location --retry 2 --output target/osbox-planner.gguf.download \
        https://huggingface.co/bartowski/Qwen_Qwen3-0.6B-GGUF/resolve/7bcae0b/Qwen_Qwen3-0.6B-Q4_K_M.gguf
    mv target/osbox-planner.gguf.download target/osbox-planner.gguf
fi
printf '%s  %s\n' "$model_sha" target/osbox-planner.gguf | shasum -a 256 -c -
cmake -S target/llama.cpp -B target/llama-build -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF -DGGML_NATIVE=OFF -DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON \
    -DLLAMA_CURL=OFF -DLLAMA_OPENSSL=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_SERVER=OFF \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=14.0
cmake --build target/llama-build --config Release --target llama-completion -j 6
