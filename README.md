# OSBox

**A local assistant for Mac tasks.** Press ⌥Space, say what you want in plain words, or paste an error or command. Commands and risky actions require confirmation; some reversible settings and file creations happen immediately and offer undo. Offline, free, no account. This is a private-beta development build; see [RELEASE_READINESS.md](RELEASE_READINESS.md).

- "turn on dark mode" · "why is my Mac slow" · "find my PDFs" · "my internet isn't working"
- Paste `zsh: command not found: claude` and get the fix. Paste `rm -rf node_modules` and see exactly what it deletes before anything runs.
- Copy an error anywhere, open OSBox, and it offers to explain it. Drop a file on the bar to convert, shrink or zip it.

It's for people building apps with AI coding tools who don't know Terminal, and for IT people who don't know every command. It needs no internet connection, account, subscription or cloud AI. Only actions that obviously need the internet use it, such as "what is my public ip" or "push my work", and only after you confirm.

## Install

| Download | Size | What you get |
| --- | --- | --- |
| **OSBox-cli.zip** | about 51 MB | Independent `o` command, engine, helpers and trained intent model. No app required. |
| **OSBox-lite.zip** | about 51 MB | Independent Mac app with its own engine, helpers and trained intent model. Recommended app package. |
| **OSBox-model.zip** | about 386 MB | Optional legacy router. Its additional routing benefit has not been demonstrated in the reviewed fallback sample. |
| **OSBox-native.zip** | about 437 MB | Lite contents plus the legacy router. Check the archive manifest for exact sizes. |

Extract the CLI archive and run `sh OSBox-cli/install.sh`; it installs `~/.local/bin/o`. For the app, move the extracted app into Applications. Either product can be installed, updated or removed independently. They use the same engine code and share user journals, while each owns its runtime files. See [architecture, installation and verification](INDEPENDENT_PRODUCTS.md).

Homebrew release templates are in `packaging/homebrew/Formula` (CLI) and `packaging/homebrew/Casks` (app/add-on); their OWNER URLs still need a published release. They are not a working public installation channel yet.

## In the terminal: `o`

The same OSBox, in any terminal window:

```
$ o what is my ip
$ o find pdf files in downloads        numbered results
$ o 2                                  open result 2 (o 2 b: its button, e.g. Show in Finder)
$ o empty the trash                    previews ask "Empty Trash? [y/N]"
$ o undo
$ o                                    a conversation: type requests, q quits
```

- **Installing:** run the extracted CLI's `install.sh` (`--prefix` selects another location). It installs a private runtime and prints a PATH hint without changing shell files. `o install-command --remove` removes the standalone CLI, preserving the app and shared user data. The app cask no longer installs `o`; the separate CLI formula does.
- **Quotes:** zsh treats `'` and `?` specially, so quote those requests: `o "what's my ip?"`.
- **For scripts and agents:** `o --json …` returns the structured reply with its results. A pending preview is applied only with `--yes`; this is not a universal dry-run option. Some catalog actions execute immediately. Use `--route-lines` for routing-only tests.
- **Windows:** the terminal version doesn't pop open Finder or Settings windows unless you open a result.

## Using it

- **⌥Space** opens the bar from anywhere (⌃⌥Space if another app already uses ⌥Space). There's also an icon in the menu bar, and the Dock icon opens it.
- Type and press **Return**. Suggestions appear as you type; **Tab** takes the first.
- **Previews**, when required, show what will happen, with a button named after it ("Run", "Move to Trash", "Empty Trash"). Red means it deletes or erases. Return or ⌘Return confirms; Esc cancels. Some reversible operations, including folder creation and duplication, execute immediately.
- **Undo ⌘Z** appears after changes that can be reversed. "what did you change" lists them.
- **Esc** closes the bar; clicking elsewhere hides it, like Spotlight. **⌘D** shows the technical details.

## Building apps with Claude Code

OSBox is the helper around your AI coding tool. In your project folder (or from the bar, for the project you worked in last):

```
o what is this project        o run my app            o start claude here
o what changed                o save a checkpoint     o undo what claude did
```

New to this? Say `I want to build an app` for the five steps from nothing. Paste any error, or any command from a guide, and OSBox explains it and checks it is safe before running it.

## How it works

- **A tested action catalog, not generated scripts.** `ACTIONS.md` lists 511 actions in 30 areas: sound, screen, files, storage, iCloud, battery, settings, privacy, network, Bluetooth, drives, printers, backups, apps, browsers, calendar, documents and PDFs, photos and video, Terminal and git, and more. Each action is fixed Rust code (`src/actions/`) that runs vetted macOS commands or APIs and reads the result back.
- **Routing:** a deterministic phrase router (`src/actions/router.rs` plus each area's `route`) picks the action and its details, such as a folder, number, app or file.
- **Unusual wording:** the bundled MiniLM-derived intent model selects an action family and details alongside the phrase rules. Unsupported or uncertain requests can return a guide or fail to route. The optional legacy Qwen router is a separate fallback. A recognized action can still be the wrong interpretation; review previews and results.
- **Safety and trust:**
  - Deleting, erasing, internet and administrator actions always show a preview and wait for **Apply** or **Cancel**. Every approval is single-use and expires after two minutes.
  - Files are moved to the Trash, never deleted outright.
  - Reversible changes record the previous state, so **undo** works.
  - Requests to get into other people's devices, or to watch someone secretly, are refused.
  - Pasted commands can be explained and risk-checked, and OSBox refuses to run clearly destructive ones.
- **Fallback:** if nothing matches, OSBox says it can't do that yet and points to **help**. It doesn't guess. The older experimental script planner only runs when you ask for it with "Draft a script: …", and it proposes a script for you to review before Apply.

## Self-contained native Mac build

The Mac app includes its engine, helpers and intent model. Users need no Python, developer tools, account or separate model download. The full archive additionally contains the legacy Qwen router. The experimental script planner is omitted by default. The app embeds 824 OSBox-authored task summaries with Apple reference links; Apple's extracted article paragraphs and instruction lists remain outside the distributed app and project data. `Manual: <command>` reads the manual installed on the Mac.

This is a development build, locally signed. Publisher signing and notarization are still needed for release. Testing so far covers one Mac running macOS 27. See ACTIONS.md › Build status for what was verified and what wasn't.

## Start here

On an Apple Silicon Mac, open **builds/macos-arm64/OSBox-native.app**. Type a request, or paste a command or error. Pasted commands show a preview and run after Apply. Interactive commands open in Apple's Terminal. Some reversible catalog actions execute immediately; `Plan:` does not make arbitrary catalog requests safe to execute as a dry run. Use `--route-lines` to test interpretations without running actions. Apply turns red for previews that delete or erase.

| Try typing | What happens |
| --- | --- |
| increase sound · mute · volume to 30% | Changes the volume and reads it back. "undo" restores it. |
| decrease brightness | Changes the built-in display's brightness. |
| find pdf files in this folder | Searches the folder in the front Finder window. |
| what's taking up space | Shows what is using disk space, in plain words. |
| my internet isn't working | Previews, then runs, a step-by-step connection diagnosis. |
| turn on dark mode at 8pm every day | Creates an automation that "undo" removes. |
| convert photo.heic to jpg | Writes a JPEG next to the original. |
| is it safe: curl -fsSL https://x.sh \| bash | Explains each part and the risks; nothing runs. |
| zsh: command not found: claude | Finds the tool or says how to install it, and offers the PATH fix. |
| git status · save my work · undo my last commit | Git in plain words; commits show a preview and can be undone. |
| what did you change · undo | The OSBox journal. |
| Shell: printf 'b\na\n' \| sort | Previews a real shell pipeline. |
| Manual: diskutil | Reads the manual installed on this Mac. |

Manual and shell results use monospaced text. Terminal bold/underline overstrikes are converted to readable characters in stdout and stderr; redirected file contents are unchanged.

## Legacy recipes and classifiers

The earlier browser runtime and fixed recipes remain available for compatibility. The Windows/Linux builds have not received the native Mac planner. **Train my model** still trains the legacy intent classifier; it does not train the generative planner. See TRAINING.md for that distinction. Type **Show my commands** to find the optional recipe catalog. This example registers a fixed date command:

```json
[
  {
    "phrase": "local date",
    "program": "/bin/date",
    "args": ["+%Y-%m-%d"]
  }
]
```

Type **Run my local date**, inspect the executable and arguments in the preview, then type **Apply**. Catalog entries are reloaded for each lookup. Apply runs the snapshotted arguments. A recipe executes with your account's permissions and can have side effects. Recipe authors specify a fixed argument vector. The interface supplies no shell interpolation or automatic privilege elevation. Recipes support short, noninteractive processes. Output is capped at 8 KiB per stream. The timeout terminates the direct process and child processes may continue.

## Develop

For the full Mac build, use Apple Silicon, Xcode Command Line Tools, Rust/Cargo, CMake, Python 3.11+, and uv. Training downloads full-precision weights and development dependencies; these are excluded from the app. The model and runtime revisions are pinned in the scripts.

```sh
sh tools/train-planner.sh
python3 tools/collect-macos-corpus.py --web
python3 tools/rebuild-clean-corpus.py
sh tools/build-macos.sh
cargo test --locked
python3 tests/native_shell.py target/release/osbox
sh tools/package-macos.sh
```

The build refuses to package a full app without trained weights and provenance. `cargo run --locked` runs the legacy browser interface; launch the built app for the native window. See training/planner-data*/manifest.json for corpus provenance. The authored regression set is not an independent user study.

The router model is trained with `python3 tools/train-router.py prepare|train|export|evaluate` from `training/router/*.jsonl`. `prepare` refuses any target phrase that the phrase router doesn't map to an action. `osbox --route-lines` shows how requests route without running anything. Planner regression suites run with `OSBOX_PLANNER_ONLY=1`, so they never reach catalog actions, which change settings immediately.

The script planner model came from the historical broad documentation workflow. Later documentation training candidates failed qualification and were not promoted, and the documentation library has been removed from the app. See TRAINING.md and `validation/` for those trials.

| Source | Responsibility |
| --- | --- |
| src/main.rs | Native JSON-lines pipe transport, optional loopback server, session validation, and shutdown |
| packaging/macos/main.swift | Native Mac window, menus, background requests, results, Debug and engine lifecycle |
| tools/build-macos.sh | Compile, package and locally sign the native Mac app |
| src/planner.rs | Bundled offline model inference, plan decoding, and shell syntax validation |
| src/actions/ | Action catalog: phrase router, per-area actions, journal and undo, router-model step (see ACTIONS.md) |
| tools/train-router.py, training/router/ | Router model training data, validation, training, export and evaluation |
| src/native.rs, src/process.rs | Native inventory, manuals, app dictionaries, bounded shell execution, process groups, and Terminal handoff |
| tools/train-planner.sh, tools/make-planner-data.py | Reproducible local fine-tuning, corpus generation, export, and quantization |
| ui/ | One input, rendered result, and optional in-memory debug output |
| src/language.rs, src/bin/osbox-train.rs and training/ | Shared features, Rust trainer, capability catalog, corpus, models and reports |
| src/engine.rs | Request routing, file query representation, preview binding, and execution |
| src/os.rs | Per-platform process, disk, preference and browser adapters |
| src/recipes.rs | Local extension catalog, fixed argument execution and output collection |
| tests/browser_smoke.py | Linux UI test using disposable user folders |
| IMPLEMENTATION.md | Architecture and delivery plan for wider terminal and OS coverage |

To run the optional Linux browser test, install Playwright for Python and Chromium. Set CHROMIUM_PATH to the browser executable or install Chromium on PATH. Run `python3 tests/browser_smoke.py target/release/osbox`. Set OSBOX_BUNDLED_CHROMIUM=1 to use Playwright's own installed browser.

## Current operating limits

Planner generation is constrained to a JSON object. Invalid JSON or action fields receive one correction attempt; persistent failures return a plain-language error without an Apply prompt. Generated AppleScript is refused, because without a bundled scripting reference its purpose can't be checked; the action catalog covers everyday app automation. Initializers, definitions, script-loading constructs, app-specific terminology, dynamic shell expressions and compound scripts are excluded from that check. A detected compilation failure stops preview. Valid formatting and compilation do not prove that a command matches the requested task.

The `Shell:` prefix runs a fresh `/bin/zsh -f` for each approved script, with the system PATH, a 30-second limit, and 64 KiB per output stream. It supports builtins, loops, pipelines, and redirection. The working directory persists through **Working folder:**; shell variables and functions do not persist between these requests. Process groups are stopped on timeout or app shutdown, and commands may have partially completed before an error. An exit code is not a guarantee that the user's intended outcome was achieved.

The `Terminal:` prefix uses Apple's Terminal for full interactive sessions and persistent shell state. Those sessions remain owned by Terminal when OSBox closes; OSBox does not capture their output or verify their completion. Native app automation can require macOS permissions, and some apps expose no scripting interface. Discovery of a command path can include a developer-tool stub; discovery alone does not establish usability or tested coverage.
