# OSBox CLI

The `o` command runs locally, without OSBox.app. This package includes its engine,
intent model and native helpers. It supports Apple Silicon Macs on macOS 14 or
later; supported-version and permission testing is still incomplete.

From this extracted directory:

```sh
sh install.sh
~/.local/bin/o --help
~/.local/bin/o "find pdf files in downloads"
```

Installation defaults to `~/.local`. If its `bin` directory is not on PATH, use
the full path above or add that directory to PATH yourself. The installer does
not edit shell startup files. Use `sh install.sh --prefix /your/prefix` for a
different location. A recognized link into `/Applications/OSBox.app` is migrated;
an unrelated `o` executable or symlink is never overwritten.

To update, extract the new CLI archive and run its installer with the same prefix.
Previous runtime versions are retained until uninstall. To remove it:

```sh
o install-command --remove
```

You can also run `sh install.sh --remove --prefix /your/prefix`. Uninstall removes
this CLI's files and owned link only. It leaves the app, journals, undo records,
optional models and other shared user data intact. Homebrew installations are
managed separately with `brew upgrade osbox-cli` / `brew uninstall osbox-cli`.

For a portable run, use `./bin/o` from the extracted archive. Keep `runtime/`
beside `bin/`; copying the engine alone does not include its model or helpers.

Commands and risky operations ask for confirmation. Some reversible catalog
actions run immediately; `--json` and `Plan:` are not universal dry-run modes.
Use `--route-lines` to inspect routing without executing actions.

The CLI and app share engine code and user activity data, but each owns its own
runtime files. Either product can be removed without breaking the other. macOS
permissions depend on the launching app and signing identity; a grant to one
frontend is not a promise of access for the other.

This is a private beta, signed ad hoc, not notarized. Source, release notes and
private Homebrew instructions: https://github.com/tabladrum/osbox
Downloading from the private repository requires GitHub access; running OSBox
does not. Clean-machine permissions, UI and workflow qualification remain incomplete.
