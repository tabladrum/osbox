# What OSBox can do

Use the same requests in the native app or after `o` in a terminal. OSBox runs
locally and uses built-in actions, macOS tools and supported app integrations.
Some requests return instructions or open a settings page instead of making a
change. Availability depends on your macOS version, installed apps and permissions.

## Files and Finder

Find files by name or type, list folders, reveal items in Finder, and work with
selected or explicitly named files. Supported operations include renaming,
moving, duplicating and creating ZIP archives.

Examples:

- `list my downloads`
- `search my mac for budget.xlsx`
- `show this file in finder`
- `rename My Notes.txt to notes-old.txt`
- `zip my Project Files folder`

For requests such as “this file,” check the current Finder selection. Name a file
or use its complete path when the intended item might be ambiguous.

## Apps and everyday controls

Open and close apps, control supported media playback, inspect the clipboard and
run installed Shortcuts. App names refer to installed applications; websites are
separate destinations.

- `open whatsapp`
- `close safari`
- `pause the music`
- `what did i copy`
- `run shortcut Resize Images`

The named Shortcut must already exist on your Mac.

## Settings and system checks

Change supported appearance, input, Dock and Finder preferences, or inspect
system information and common performance problems. Some settings requests open
the corresponding System Settings page for you to complete.

- `turn on dark mode`
- `the dock is too big`
- `mouse is too fast`
- `what is using all my memory`
- `what is my computer name`

## Network troubleshooting

Inspect network configuration and diagnose common connectivity problems. Network
checks may contact the requested host or an online service.

- `what is my dns server`
- `my internet isnt working`
- `is google down`
- `the hotel wifi login page won't show up`

## Projects and terminal help

Inspect the current project, run supported build/development tasks, work with
Git, and explain pasted commands or errors. Project behavior depends on the
tools and configuration present in that project.

- `what is this project`
- `build my app`
- `is my app running`
- `did I save my work`
- `explain git reset --hard`
- `ModuleNotFoundError: No module named 'requests'`

For an explicit script, use `Shell:`. For an interactive terminal session, use
`Terminal:`. See the [execution modes](#execution-modes) below.

## Documents and media

Supported operations include resizing images, selected document/PDF operations,
and media conversions where the required format and tools are available.

- `reduce the size of this photo`
- `merge chapter 1.pdf and chapter 2.pdf into one`
- `extract text from this pdf`
- `convert My Holiday Video.mov to mp4`

Not every format pair is supported. Some requests, including PDF-to-Word tasks,
may return guidance rather than perform a conversion.

## Calendar, contacts and communication

OSBox includes integrations for calendars, contacts, Mail and supported
communication apps. These require configured accounts and macOS permissions.

- `what's my next meeting`
- `what's on my calendar this week`
- `phone number for Alex`
- `show my last 5 emails`
- `email sam about lunch`

Confirm the intended person, account and content before completing communication
actions. Real communication workflows remain incompletely qualified in this beta.

## Execution modes

| Input | Behavior |
|---|---|
| Plain-language request | Selects an action, returns guidance, or reports that the request is unsupported. |
| `Shell: <script>` | Previews a script for approval, then runs it in a fresh system zsh with bounded runtime and output. |
| `Terminal: <command>` | Hands an approved interactive command to Apple's Terminal; OSBox does not capture or verify that session's completion. |
| `Manual: <command>` | Reads the command's available local manual. |
| `o --route-lines` | Reads requests from standard input and reports their interpretation without executing actions. |

Quote terminal requests containing punctuation so your shell does not interpret
them before OSBox receives them.

## Confirmation, cancellation and undo

Say what you want done. "Turn on dark mode" does it, "how do I turn on dark mode"
only answers, and "don't turn on dark mode" changes nothing.

Some small, reversible changes happen right away. Other changes, `Shell:` scripts
and anything OSBox is less sure you asked for are shown first and wait for you to
apply them. `Cancel` clears a pending request but doesn't undo earlier changes.
`undo` works for supported changes only.

`--json` changes only the output format and `--yes` approves a pending preview.
Use `--route-lines` to see how a request would be read without running it.

OSBox can misread a request, so check what it did. See the
[beta status](README.md#beta-status) for what has been tested.
