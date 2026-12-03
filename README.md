<p align="center">
  <img src="assets/logo.png" width="128" height="128" alt="OSBox logo">
</p>

<h1 align="center">OSBox</h1>
<p align="center"><strong>Your Mac. In your words.</strong></p>
<p align="center">An offline assistant for everyday Mac tasks, available as a terminal command and a native app.</p>
<p align="center">
  <a href="https://github.com/tabladrum/osbox/releases/tag/v0.3.0-beta.1">Download beta</a> ·
  <a href="#install-with-homebrew">Install</a> ·
  <a href="ACTIONS.md">Actions</a> ·
  <a href="RELEASE_READINESS.md">Release status</a>
</p>

---

Ask OSBox to find a file, explain a terminal error, adjust a setting or help with a project. It interprets requests locally using a trained intent model and an action catalog. No cloud inference, subscription or runtime account is required. Actions such as visiting a website or using an online service still need a connection.

**Private beta · Apple Silicon · macOS 14+**

Repository access is required to download this beta. Packages are signed ad hoc and are **not notarized**; macOS may block the app's first launch. Supported-version, permission and workflow testing is still in progress.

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

OSBox can help with files, sound and display settings, system checks, apps, Git, documents and more. See the [action catalog](ACTIONS.md) for scope and limitations.

**Confirmation is not universal.** Explicit shell commands and operations that require a preview wait for approval. Some reversible catalog actions execute immediately. Routing can be wrong, and undo is available only for supported changes. `--json` and `Plan:` are not dry-run modes; use `--route-lines` for interpretation-only checks.

## Install with Homebrew

You need access to both [this repository](https://github.com/tabladrum/osbox) and the [private Homebrew tap](https://github.com/tabladrum/homebrew-osbox).

Authenticate GitHub CLI once, then use your existing GitHub credentials for the private downloads:

```sh
# If GitHub CLI is not installed: brew install gh
gh auth login
gh auth setup-git
export HOMEBREW_GITHUB_API_TOKEN="$(gh auth token)"

brew tap tabladrum/osbox

# Terminal command
brew install tabladrum/osbox/osbox-cli

# Native app — optional, independent of the CLI
brew install --cask tabladrum/osbox/osbox
```

Keep the token out of scripts and repository files. Set it again in a new shell before private Homebrew downloads or upgrades. OSBox itself does not use this token.

If you already installed `o` manually, remove that installation with `~/.local/bin/o install-command --remove` before switching to Homebrew. Remove a manually installed OSBox.app before installing the cask. Shared user data is preserved.

## Install from the release

Get [v0.3.0-beta.1](https://github.com/tabladrum/osbox/releases/tag/v0.3.0-beta.1) while signed in, or download with GitHub CLI:

```sh
gh release download v0.3.0-beta.1 --repo tabladrum/osbox \
  --pattern OSBox-cli.zip --pattern OSBox-lite.zip --pattern SHA256SUMS.txt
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

For Homebrew installs, authenticate as above and use:

```sh
brew upgrade tabladrum/osbox/osbox-cli
brew upgrade --cask tabladrum/osbox/osbox

brew uninstall tabladrum/osbox/osbox-cli
brew uninstall --cask tabladrum/osbox/osbox
```

For a manual CLI install, run the new archive's installer with the same prefix to update, or run `o install-command --remove` to uninstall. Previous CLI versions are kept until uninstall. Remove a manual app by removing its app bundle.

These operations preserve shared user data under `~/Library/Application Support/osbox`.

## What has been checked

The common runtime passed **179 Rust tests** and **15 lifecycle check groups**, including independent installation, update, uninstall, damaged-upgrade rejection and model discovery. Across **1,656 acceptance requests**, the CLI, app and preceding engine routed identically. Package checks also cover signatures, dependencies and argument fidelity.

These are regression results, not an independent accuracy percentage. Visible UI, clean-machine permission flows and real communications/admin/power workflows remain incompletely tested. [Validation](VALIDATION.md) and [release readiness](RELEASE_READINESS.md) describe the evidence and gaps.

## Build and contribute

```sh
git clone https://github.com/tabladrum/osbox.git
cd osbox
cargo test --locked
cargo build --release --locked
```

A source build alone does not include the approved intent-model weights. Complete Mac packaging requires those model inputs plus Rust, Swift and CMake; end users need none of these tools. See [independent product builds](INDEPENDENT_PRODUCTS.md) and [training](TRAINING.md).

This release supports macOS only. Historical Windows/Linux engine code is not currently build-qualified. Source CI checks the Mac engine; a separate workflow checks the model-inclusive release packages on a fresh Mac runner.

| Documentation | Contents |
|---|---|
| [ACTIONS.md](ACTIONS.md) | Capabilities and supported operations |
| [INDEPENDENT_PRODUCTS.md](INDEPENDENT_PRODUCTS.md) | Shared runtime, packaging and lifecycle |
| [VALIDATION.md](VALIDATION.md) | Tests and their limits |
| [RELEASE_READINESS.md](RELEASE_READINESS.md) | Remaining public-release work |
| [TRAINING.md](TRAINING.md) | Model development and evaluation |
| [THIRD_PARTY.md](THIRD_PARTY.md) | Dependency and content notices |

Report a reproducible problem in [Issues](https://github.com/tabladrum/osbox/issues), including your macOS version, the request and the result. Remove personal data before attaching logs.

## License

[Apache License 2.0](LICENSE). Apple and macOS are trademarks of Apple Inc.; OSBox is an independent project.
