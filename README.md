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

Ask OSBox to find a file, explain a terminal error, change a setting or help with a project. A trained model reads each request on your Mac. There is no cloud service, subscription or account. Only actions that use the internet, such as opening a website, need a connection.

OSBox reads what you want done as well as which action you mean. "turn off wifi" does it, "how do I turn off wifi" only answers, and "don't turn off wifi" changes nothing. When it is less sure you asked for a change, it shows the change first and waits for you to apply it.

**Public beta · Apple Silicon · macOS 14+** · signed ad hoc and not notarized, so macOS may block the app's first launch.

## Two ways to use it

| | Terminal | Mac app |
|---|---|---|
| Open | `o` | **⌥Space** |
| Best for | Quick requests, scripts, terminal work | A command bar, keyboard shortcuts, file drops |
| Homebrew | `osbox-cli` formula | `osbox` cask |
| Download | About 51 MB | About 51 MB |

Each one includes the same engine and model, so you can install either or both, and update or remove one without affecting the other. They share your history and undo records.

## Try it

```sh
o "find pdf files in downloads"
o "why is my Mac slow?"
o "what changed in this project?"
o "explain: zsh: command not found: claude"
o 3        # open result 3 of the last list
o undo
```

Run `o` on its own for a conversation. The app accepts the same requests. See the [action guide](ACTIONS.md) or ask `o help` for what OSBox can do.

Some small, reversible changes happen right away and can be undone. Other changes, `Shell:` scripts and anything OSBox is unsure about wait for your approval. To see how a request would be read without running anything, pipe it to `o --route-lines`.

## Install with Homebrew

No GitHub account is needed:

```sh
brew tap tabladrum/osbox
brew install tabladrum/osbox/osbox-cli          # terminal command
brew install --cask tabladrum/osbox/osbox       # Mac app (optional)
```

If you installed `o` or the app by hand before, remove that copy first (`~/.local/bin/o install-command --remove`, or delete OSBox.app). Your history and undo records are kept.

## Install from the release

Download from the [v1.0.0-beta.1 release](https://github.com/tabladrum/osbox/releases/tag/v1.0.0-beta.1) and check the archives against `SHA256SUMS.txt`:

```sh
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

- **Terminal:** extract `OSBox-cli.zip` and run `sh OSBox-cli/install.sh`. It installs `o` in `~/.local/bin` (`--prefix` chooses another place) and never edits your shell files.
- **App:** extract `OSBox-lite.zip`, move `OSBox-native.app` to Applications as `OSBox.app`, open it and press **⌥Space**. If macOS blocks it, allow it in **System Settings → Privacy & Security**.

`OSBox-native.zip` and `OSBox-model.zip` add an optional older model (about 400 MB) that most people don't need.

## Everyday controls

- **Terminal:** quote requests that contain shell punctuation. Results are listed rather than opened; `o 3` opens one. `--json` gives a structured reply and `--yes` approves a pending preview.
- **App:** Return submits, Tab accepts a suggestion, Esc dismisses, ⌘D shows details and ⌘Z undoes supported changes.
- **Permissions:** macOS asks separately for the terminal and the app, so access granted to one may not apply to the other.

## Update or remove

```sh
brew upgrade tabladrum/osbox/osbox-cli
brew upgrade --cask tabladrum/osbox/osbox

brew uninstall tabladrum/osbox/osbox-cli
brew uninstall --cask tabladrum/osbox/osbox
```

For a manual install, run the new archive's `install.sh` to update the terminal command, and replace OSBox.app to update the app. `o install-command --remove` removes the terminal command. Each update keeps the previous terminal version in `~/.local/libexec/osbox-cli/versions` until you remove the command.

Removing either one keeps your history, undo records and optional models in `~/Library/Application Support/osbox`.

## Beta status

Accuracy was measured on sets of 320 everyday requests, each written by someone who had not seen how OSBox handles them and scored once. On the latest set, OSBox 1.0.0-beta.1 handled 287 as intended. Every "how do I" and "don't" request was handled safely, and nothing that changes the Mac ran unless the request asked for it. Of the "do something" requests, 151 of 180 did the right thing, and most of the rest asked a question instead of guessing. These are small samples, not a guarantee.

Automated checks cover how requests are read, previews, undo, and installing, updating and removing each product, including on a fresh Mac. The app's interface, permission prompts, older macOS versions and real email, calendar and admin workflows are not fully tested yet. Check what OSBox did, especially when it changes files or settings.

## Build and contribute

```sh
git clone https://github.com/tabladrum/osbox.git
cd osbox
cargo test --locked
cargo build --release --locked
```

A source build doesn't include the trained model; see the [build guide](docs/BUILDING.md) for packaging.

| Documentation | Contents |
|---|---|
| [Action guide](ACTIONS.md) | What OSBox can do, with examples |
| [Build guide](docs/BUILDING.md) | Source checks and Mac packaging |
| [CLI guide](packaging/cli/README.md) | Installing, updating and removing the terminal command |
| [THIRD_PARTY.md](THIRD_PARTY.md) | Dependency notices |

Report a problem in [Issues](https://github.com/tabladrum/osbox/issues) with your macOS version, the request and what happened. Remove personal details from anything you attach.

## License

[Apache License 2.0](LICENSE). Apple and macOS are trademarks of Apple Inc.; OSBox is an independent project.
