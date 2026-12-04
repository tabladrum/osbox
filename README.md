<p align="center">
  <img src="assets/logo.png" width="128" height="128" alt="OSBox logo">
</p>

<h1 align="center">OSBox</h1>
<p align="center"><strong>Your Mac. In your words.</strong></p>
<p align="center">An offline assistant for everyday Mac tasks, available as a terminal command and a native app.</p>
<p align="center">
  <a href="https://github.com/tabladrum/osbox/releases/tag/v1.0.0-beta.1">Download beta</a> ·
  <a href="#install-with-homebrew">Install</a> ·
  <a href="ACTIONS.md">Actions</a> ·
  <a href="#beta-status">Beta status</a>
</p>

---

Ask OSBox to find a file, explain a terminal error, adjust a setting or help with a project. It interprets requests locally using a trained intent model and an action catalog. No cloud inference, subscription or runtime account is required. Actions such as visiting a website or using an online service still need a connection.

The model reads what you want done with a request as well as which action it is: "turn off wifi" does it, "how do I turn off wifi" only explains, and "don't turn off wifi" changes nothing. A change it is less sure you asked for, or one worded with "don't", is shown first and waits for you to apply it.

**Public beta · Apple Silicon · macOS 14+**

Packages are signed ad hoc and are **not notarized**; macOS may block the app's first launch. Supported-version, permission and workflow testing is still in progress. This is an early beta, not a stable release.

## Two ways to use it

| | Terminal | Mac app |
|---|---|---|
| Open | `o` | **⌥Space** |
| Best for | Terminal workflows, scripts, quick requests | A native command bar, keyboard shortcuts, file drops |
| Install | `osbox-cli` formula | `osbox` cask |
| Download | About 51 MB | About 51 MB |

Each product includes its own copy of the **same engine, model and native tools**. Install either or both. Updating or removing one does not break the other. Journals, undo records and optional user models are shared.

## Try it

```sh
o "find pdf files in downloads"
o "why is my Mac slow?"
o "what changed in this project?"
o "explain: zsh: command not found: claude"
o "Shell: printf 'hello from OSBox\n'"
o undo
```

Run `o` without arguments for a conversation. The app accepts the same requests.

OSBox can help with files, sound and display settings, system checks, apps, Git, documents and more. See the [action guide](ACTIONS.md), or ask `o help` for supported task areas.

**Confirmation is not universal.** Explicit shell commands and operations that require a preview wait for approval. Some reversible catalog actions execute immediately. Routing can be wrong, and undo is available only for supported changes. `--json` and `Plan:` are not dry-run modes; use `--route-lines` for interpretation-only checks.

## Install with Homebrew

Install from the [public Homebrew tap](https://github.com/tabladrum/homebrew-osbox). No GitHub account or token is required:

```sh
brew tap tabladrum/osbox

# Terminal command
brew install tabladrum/osbox/osbox-cli

# Native app — optional, independent of the CLI
brew install --cask tabladrum/osbox/osbox
```

If you already installed `o` manually, remove that installation with `~/.local/bin/o install-command --remove` before switching to Homebrew. Remove a manually installed OSBox.app before installing the cask. Shared user data is preserved.

## Install from the release

Get [v1.0.0-beta.1](https://github.com/tabladrum/osbox/releases/tag/v1.0.0-beta.1) in your browser, or download the CLI and checksums directly:

```sh
curl -fLO https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.1/OSBox-cli.zip
curl -fLO https://github.com/tabladrum/osbox/releases/download/v1.0.0-beta.1/SHA256SUMS.txt
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

**CLI:** extract `OSBox-cli.zip`, then run:

```sh
sh OSBox-cli/install.sh
~/.local/bin/o --help
```

The installer uses `~/.local`, prints a PATH hint when needed, and leaves shell startup files alone. Use `--prefix /your/location` to choose another location. You can also run `OSBox-cli/bin/o` directly from the complete extracted package.

**App:** extract `OSBox-lite.zip`, move `OSBox-native.app` into Applications and name it `OSBox.app`. Launch it, then press **⌥Space**. Because this beta is not notarized, first launch may need approval in **System Settings → Privacy & Security**. Grant macOS permissions only for the capabilities you choose to use.

| Release asset | Purpose |
|---|---|
| `OSBox-cli.zip` | Standalone CLI, model and helpers |
| `OSBox-lite.zip` | Recommended native app, model and helpers |
| `OSBox-native.zip` | Larger app including the optional legacy router (~437 MB) |
| `OSBox-model.zip` | Optional legacy router alone (~386 MB); unnecessary for the core experience |
| `SHA256SUMS.txt` | Checksums for the downloadable archives |

The optional legacy router has not shown additional useful recoveries in the reviewed fallback sample. Start with the CLI and/or lite app.

## Everyday controls

- **CLI:** quote requests containing shell punctuation. Use `o --json "request"` for a structured reply; `--yes` approves a pending preview.
- **App:** Return submits, Tab accepts a suggestion, Esc dismisses, ⌘D shows details, and ⌘Z invokes supported undo.
- **Shell mode:** `Shell:` runs an approved script in a fresh system zsh. It has a bounded runtime and system PATH.
- **Terminal mode:** `Terminal:` hands an interactive command to Apple's Terminal. OSBox does not capture or verify that session's completion.
- **Permissions:** macOS grants may differ between the CLI and app. Neither frontend promises to inherit the other's access.

## Update or remove

For Homebrew installs, use:

```sh
brew upgrade tabladrum/osbox/osbox-cli
brew upgrade --cask tabladrum/osbox/osbox

brew uninstall tabladrum/osbox/osbox-cli
brew uninstall --cask tabladrum/osbox/osbox
```

For a manual CLI install, run the new archive's installer with the same prefix to update, or run `o install-command --remove` to uninstall. Previous CLI versions are kept until uninstall. Remove a manual app by removing its app bundle.

These operations preserve shared user data under `~/Library/Application Support/osbox`.

## Beta status

Automated checks cover routing, arguments, shell previews, exit status, model discovery and independent installation/update/removal. Release packages are also checked on a fresh Mac runner.

Reading accuracy was measured on sets of 320 everyday requests written by someone who had not seen how OSBox handles them, each scored once. On the latest such set, OSBox 1.0.0-beta.1 handled 287 as intended. 151 of 180 "do something" requests did the right thing; most of the rest asked a question rather than guessing. Every "how do I" and "don't" request was handled safely, and nothing that changes the Mac ran for a request that didn't ask for it. These are small, synthetic samples, not a guarantee for arbitrary requests.

Visible UI, interactive permission flows, the supported macOS version matrix and real communications/admin/power workflows remain incompletely tested. Packages are signed ad hoc and are not notarized. Review requests and results, especially for actions that change files or settings.

## Build and contribute

```sh
git clone https://github.com/tabladrum/osbox.git
cd osbox
cargo test --locked
cargo build --release --locked
```

A source build alone does not include the trained intent-model weights. Complete Mac packaging requires model inputs plus Rust, Swift and CMake; end users need none of these tools. See the [build guide](docs/BUILDING.md).

This release supports macOS only. Historical Windows/Linux engine code is not currently build-qualified. Source CI checks the Mac engine; a separate workflow checks the model-inclusive release packages on a fresh Mac runner.

| Documentation | Contents |
|---|---|
| [Action guide](ACTIONS.md) | Supported task areas, examples and execution behavior |
| [Build guide](docs/BUILDING.md) | Source checks, shared runtime and Mac packaging |
| [CLI guide](packaging/cli/README.md) | Standalone installation, updates and removal |
| [THIRD_PARTY.md](THIRD_PARTY.md) | Dependency and content notices |

Report a reproducible problem in [Issues](https://github.com/tabladrum/osbox/issues), including your macOS version, the request and the result. Remove personal data before attaching logs.

## License

[Apache License 2.0](LICENSE). Apple and macOS are trademarks of Apple Inc.; OSBox is an independent project.
