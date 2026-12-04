# Building OSBox

The supported product targets Apple Silicon Macs on macOS 14 or newer. End users
should use the [release downloads](https://github.com/tabladrum/osbox/releases)
or Homebrew. Source builds require Rust; Mac packaging also requires Apple's
command-line developer tools, Swift, Python 3.11+ and CMake.

## Source checks

```sh
cargo test --locked
cargo build --release --locked
python3 tests/public_docs.py
```

The source build produces developer executables under `target/release/`. It does
not include the trained intent-model weights. Windows/Linux desktop builds are
not supported by this release; the portable trainer has separate CI checks.

## Common runtime

The CLI and native app use the same Rust engine, action catalog, intent model and
native helpers. Each product ships its own runtime copy, so either can be updated
or removed independently. The app communicates with its engine through the
JSON-lines `--stdio` transport. The `o` entry point selects terminal mode.

Runtime layout:

```text
MacOS/                 engine, trainer, inference and Contacts/EventKit helpers
Resources/intent.bin   trained intent model
Resources/runtime.json version and file hashes
Resources/             dependency notices
```

The CLI puts this layout under `runtime/`; the app puts it under `Contents/` and
adds its native frontend and icon. User journals, undo records and optional models
remain under `~/Library/Application Support/osbox` and are preserved by uninstall.

## Mac packaging

Provide these model inputs before building:

- `target/intent/intent.bin` — trained intent weights.
- `target/minilm-base/README.md` — the model notice.
- For full/optional-router packages, `target/router-v1/export/router.gguf` and
  `target/router-v1/export/provenance.json`.

The intent weights and model notice are available inside the released CLI package
at `runtime/Resources/intent.bin` and `runtime/Resources/MiniLM-README.md`. Check the
release archive checksum before using them as build inputs. The optional model
archive contains the legacy router and its provenance file.

```sh
# Build the common runtime once.
sh tools/build-runtime-macos.sh target/macos-runtime

# Package the CLI independently.
sh tools/package-cli-macos.sh target/macos-runtime builds/macos-arm64/OSBox-cli.zip

# Build the app independently, without the optional legacy router.
OSBOX_INCLUDE_ROUTER=0 sh tools/build-macos.sh builds/macos-arm64/OSBox-native.app target/macos-runtime

# Build all package variants when the optional model inputs are available.
sh tools/build-products-macos.sh
sh tools/make-casks.sh
```

The runtime builder downloads pinned inference build dependencies. Installed
products do not download models automatically. Local packaging signs ad hoc;
publisher signing and notarization are separate distribution steps.

`tests/independent_products.py` verifies CLI/app lifecycle and routing without
executing catalog actions. `tools/verify-routing-package.py` checks app package
integrity and routing. GitHub Actions runs source checks and separately verifies
published packages. These checks do not replace interactive UI, permission or
real-workflow testing.
