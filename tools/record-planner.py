"""Record exact provenance for a locally trained, exported model."""
import hashlib
import json
import pathlib
import subprocess

root = pathlib.Path(__file__).resolve().parent.parent
def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()
base = root / "target/qwen3-base"
metadata = (base / ".cache/huggingface/download/config.json.metadata").read_text().splitlines()
manifest = json.loads((root / "training/planner-data/manifest.json").read_text())
expanded = json.loads((root / "training/planner-data-expanded/manifest.json").read_text())
documented = json.loads((root / "training/planner-data-documented/manifest.json").read_text())
provenance = {
    "model": "OSBox macOS planner, Qwen3-0.6B + LoRA",
    "base_author": "Qwen", "base_source": "https://huggingface.co/Qwen/Qwen3-0.6B",
    "base_revision": metadata[0], "base_weights_sha256": digest(base / "model.safetensors"),
    "model_license": "Apache-2.0", "quantization": "Q4_K_M",
    "sha256": digest(root / "target/osbox-trained.gguf"),
    "training": {"method": "LoRA, all layers", "iterations": 1200, "batch_size": 4,
                 "stages": [{"iterations":200,"learning_rate":0.0001,"seed":47,"corpus":manifest},
                            {"iterations":600,"learning_rate":0.00005,"seed":48,"corpus":expanded},
                            {"iterations":400,"learning_rate":0.00005,"seed":49,"corpus":documented}]},
    "runtime": "llama.cpp", "runtime_license": "MIT",
    "runtime_revision": subprocess.check_output(["git", "-C", str(root / "target/llama.cpp"), "rev-parse", "HEAD"], text=True).strip(),
    "qualification": "Experimental. Structural regression checks and state-based fixture checks do not prove complete macOS coverage."
}
(root / "target/planner-trained-provenance.json").write_text(json.dumps(provenance, indent=2) + "\n")
print(json.dumps({"sha256":provenance["sha256"],"bytes":(root / "target/osbox-trained.gguf").stat().st_size}))
