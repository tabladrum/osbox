# OSBox CLI

The `o` command works on its own, without OSBox.app. This package includes the
engine, model and helpers. It needs an Apple Silicon Mac with macOS 14 or later.

From this extracted folder:

```sh
sh install.sh
~/.local/bin/o --help
~/.local/bin/o "find pdf files in downloads"
```

The installer puts `o` in `~/.local/bin` and never edits your shell files; if that
folder is not on your PATH, add it yourself or use the full path. Use
`sh install.sh --prefix /your/prefix` for another location. It never overwrites
an unrelated `o`.

To try it without installing, run `./bin/o` from this folder. Keep `runtime/`
next to `bin/`.

## Update or remove

To update, extract the new archive and run its `install.sh` with the same prefix.
Previous versions stay in `~/.local/libexec/osbox-cli/versions` until you remove
the command:

```sh
o install-command --remove
```

Removing it keeps OSBox.app and your history, undo records and optional models.
For a Homebrew install, use `brew upgrade osbox-cli` or `brew uninstall osbox-cli`
instead.

## Good to know

- Some small, reversible changes happen right away and can be undone with
  `o undo`. Other changes wait for your approval.
- `o --route-lines` shows how requests on standard input would be read, without
  running anything.
- macOS asks for permissions separately for the terminal and the app.

This is an early beta, signed ad hoc and not notarized.
Source and documentation: https://github.com/tabladrum/osbox
